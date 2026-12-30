//! Visual document editing through the shared scene and transaction controller.
use super::*;
use multi_launcher::diagram::{
    CanvasConnectorEnd, CanvasHandleKind, CanvasHit, CanvasMapping, ScenePoint, SceneRect, VisualObject, VisualObjectDraft,
    CanvasGuide, CanvasGuideAxis,
    VisualLayerId, VisualLineStyle, VisualObjectId, VisualObjectKind, VisualOperation, VisualPrimitiveShape, VisualScene,
    VisualStyle, VisualSwimlaneOrientation, VisualTransform, VisualTransformMode, DEFAULT_LAYER_ID,
    preview_visual_transforms, project_visual_scene, visual_canvas_hit_test, visual_canvas_selection_handles,
    visual_canvas_connector_target_hit_test, visual_canvas_selection_bounds,
    VisualAnchor, VisualConnector, VisualConnectorDirection, VisualConnectorEndpoint,
    VisualConnectorRoute, VisualColor, VisualOwnedLabel, VisualManualRoute, VisualRoutePoint, VisualSceneProjection,
    VisualPresetDraft, VisualPresetId, MAX_VISUAL_PRESET_COMPONENTS,
    VisualAlign, VisualDistribution, MAX_VISUAL_TRANSACTION_OPERATIONS,
    visual_canvas_align_selection, visual_canvas_distribute_selection, visual_canvas_resolve_membership,
    visual_canvas_marquee_selection, visual_canvas_snap_translation_delta,
    visual_frame_can_parent, visual_frame_draft,
    VisualClipboardFragment,
    MAX_VISUAL_CONNECTOR_POINTS, MAX_VISUAL_COORDINATE_ABS, MAX_VISUAL_LAYERS, TITLE_OBJECT_ID,
};
use multi_launcher::clipboard_modify::clipboard::{ArboardClipboardBackend, ClipboardBackend};
use std::{cell::{Cell, RefCell}, collections::BTreeSet, rc::Rc};
mod assets;

pub(super) struct MinimapDrag {
    pub(super) layout: multi_launcher::diagram::CanvasMinimap,
    pub(super) capture: Rc<Cell<bool>>,
    offset: ScenePoint,
    unchanged_press: Option<(ScenePoint, ScenePoint)>,
}

struct EditorMinimap {
    drag: MinimapDrag,
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    revision: u64,
    bounds: gpui::Bounds<Pixels>,
    visible: gpui::Bounds<Pixels>,
    _activation: Option<Subscription>,
}

struct Marquee {
    capture: Rc<Cell<bool>>,
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    revision: u64,
    bounds: gpui::Bounds<Pixels>,
    visible: gpui::Bounds<Pixels>,
    mapping: CanvasMapping,
    projection: Arc<VisualSceneProjection>,
    initial: BTreeSet<VisualObjectId>,
    initial_primary: Option<VisualObjectId>,
    extend: bool,
    start: ScenePoint,
    end: ScenePoint,
    moved: bool,
    _activation: Option<Subscription>,
}

fn marquee_point(map: CanvasMapping, point: ScenePoint) -> ScenePoint {
    ScenePoint { x: point.x.clamp(map.clip.min.x, map.clip.max.x), y: point.y.clamp(map.clip.min.y, map.clip.max.y) }
}

fn marquee_selection_result(drag: &Marquee) -> BTreeSet<VisualObjectId> {
    let mut selected = if drag.extend { drag.initial.clone() } else { BTreeSet::new() };
    if drag.moved {
        let rect = SceneRect { min: drag.mapping.screen_to_world(drag.start), max: drag.mapping.screen_to_world(drag.end) };
        selected.extend(visual_canvas_marquee_selection(&drag.projection, drag.projection.items.len(), rect));
    }
    selected
}

fn marquee_primary(drag: &Marquee, selected: &BTreeSet<VisualObjectId>) -> Option<VisualObjectId> {
    if drag.extend && !drag.moved { drag.initial_primary } else { selected.last().copied() }
}

fn captured_marquee_current(drag: Option<&Marquee>, capture: &Rc<Cell<bool>>, mount: &utility_mount::MountReceipt,
    identity: &RenderDocumentIdentity, revision: Option<u64>, bounds: gpui::Bounds<Pixels>, visible: gpui::Bounds<Pixels>,
    selected: &BTreeSet<VisualObjectId>, primary: Option<VisualObjectId>) -> bool {
    drag.is_some_and(|d| Rc::ptr_eq(&d.capture, capture) && d.mount.is_current() && d.mount.matches(mount)
        && &d.identity == identity && Some(d.revision) == revision && d.bounds == bounds && d.visible == visible && &d.initial == selected && d.initial_primary == primary)
}

fn update_marquee(drag: &mut Marquee, pointer: ScenePoint) {
    if !pointer.x.is_finite() || !pointer.y.is_finite() { return; }
    let pointer = marquee_point(drag.mapping, pointer);
    drag.moved |= (pointer.x - drag.start.x).hypot(pointer.y - drag.start.y) > 1.5;
    drag.end = pointer;
}

fn paint_marquee(start: ScenePoint, end: ScenePoint, window: &mut Window) {
    let rect = gpui::Bounds::from_corners(gpui::point(px(start.x.min(end.x) as f32), px(start.y.min(end.y) as f32)),
        gpui::point(px(start.x.max(end.x) as f32), px(start.y.max(end.y) as f32)));
    window.paint_quad(gpui::quad(rect, px(0.), gpui::rgba(0x2675d825), px(1.), gpui::rgb(0x2675d8), gpui::BorderStyle::Solid));
}

fn captured_minimap_current(drag: Option<&EditorMinimap>, capture: &Rc<Cell<bool>>, mount: &utility_mount::MountReceipt,
    identity: &RenderDocumentIdentity, revision: Option<u64>, bounds: gpui::Bounds<Pixels>, visible: gpui::Bounds<Pixels>) -> bool {
    drag.is_some_and(|drag| Rc::ptr_eq(&drag.drag.capture, capture) && drag.mount.is_current()
        && drag.mount.matches(mount) && &drag.identity == identity && Some(drag.revision) == revision && drag.bounds == bounds && drag.visible == visible)
}

pub(super) fn minimap_mapping(bounds: gpui::Bounds<Pixels>, visible: gpui::Bounds<Pixels>, center: ScenePoint, zoom: f64) -> CanvasMapping {
    let mut map = mapping(bounds, center, zoom);
    map.clip = mapping(visible, center, zoom).viewport;
    map
}

pub(super) fn minimap_layout(projection: &VisualSceneProjection, map: CanvasMapping) -> Option<multi_launcher::diagram::CanvasMinimap> {
    let clip = map.clip;
    let width = (clip.width() - 12.).min(136.);
    let height = (clip.height() - 12.).min(92.);
    if width < 48. || height < 40. { return None; }
    let frame = SceneRect { min: ScenePoint { x: clip.max.x - width - 6., y: clip.max.y - height - 6. },
        max: ScenePoint { x: clip.max.x - 6., y: clip.max.y - 6. } };
    let a = map.screen_to_world(clip.min);
    let b = map.screen_to_world(clip.max);
    let visible = SceneRect { min: ScenePoint { x: a.x.min(b.x), y: a.y.min(b.y) },
        max: ScenePoint { x: a.x.max(b.x), y: a.y.max(b.y) } };
    multi_launcher::diagram::visual_canvas_minimap_layout(projection, visible, frame)
}

impl MinimapDrag {
    pub(super) fn begin(layout: multi_launcher::diagram::CanvasMinimap, pointer: ScenePoint, center: ScenePoint, capture: Rc<Cell<bool>>) -> Option<Self> {
        let world = layout.screen_to_world(pointer)?;
        let unchanged_press = layout.viewport.contains_point(pointer).then_some((pointer, center));
        let offset = if unchanged_press.is_some() {
            ScenePoint { x: center.x - world.x, y: center.y - world.y }
        } else { ScenePoint::default() };
        Some(Self { layout, capture, offset, unchanged_press })
    }
    pub(super) fn center_at(&self, pointer: ScenePoint) -> Option<ScenePoint> {
        if !pointer.x.is_finite() || !pointer.y.is_finite() { return None; }
        if let Some((start, center)) = self.unchanged_press && start == pointer { return Some(center); }
        let frame = self.layout.frame;
        let world = self.layout.screen_to_world(ScenePoint { x: pointer.x.clamp(frame.min.x, frame.max.x),
            y: pointer.y.clamp(frame.min.y, frame.max.y) })?;
        let center = ScenePoint { x: world.x + self.offset.x, y: world.y + self.offset.y };
        (center.x.is_finite() && center.y.is_finite()).then_some(center)
    }
}

pub(super) fn paint_minimap(layout: &multi_launcher::diagram::CanvasMinimap, window: &mut Window) {
    let rect = |r: SceneRect| gpui::Bounds::from_corners(gpui::point(px(r.min.x as f32), px(r.min.y as f32)),
        gpui::point(px(r.max.x as f32), px(r.max.y as f32)));
    let at = |p: ScenePoint| gpui::point(px(p.x as f32), px(p.y as f32));
    window.paint_quad(gpui::fill(rect(layout.frame), gpui::rgb(0xfafafa)));
    for (paths, closed, color) in [(&layout.outlines, true, 0x999999), (&layout.open_paths, false, 0x777777)] {
        for points in paths {
            if points.len() < 2 { continue; }
            let mut path = gpui::PathBuilder::stroke(px(0.8));
            path.move_to(at(points[0]));
            for point in &points[1..] { path.line_to(at(*point)); }
            if closed { path.close(); }
            if let Ok(path) = path.build() { window.paint_path(path, gpui::rgb(color)); }
        }
    }
    window.paint_quad(gpui::quad(rect(layout.viewport), px(0.), gpui::rgba(0x2470c923), px(1.3), gpui::rgb(0x2470c9), gpui::BorderStyle::Solid));
    window.paint_quad(gpui::quad(rect(layout.frame), px(3.), gpui::transparent_black(), px(1.), gpui::rgb(0x696969), gpui::BorderStyle::Solid));
}

/// Committed projection and exact parent-owned image keys for a read-only viewer.
#[derive(Clone)]
pub(super) struct VisualViewerSnapshot {
    projection: Result<Arc<VisualSceneProjection>, String>,
    images: assets::Images,
}

impl VisualViewerSnapshot {
    pub(super) fn minimap(&self, bounds: gpui::Bounds<Pixels>, visible: gpui::Bounds<Pixels>, center: ScenePoint, zoom: f64) -> Option<multi_launcher::diagram::CanvasMinimap> {
        minimap_layout(self.projection.as_ref().ok()?, minimap_mapping(bounds, visible, center, zoom))
    }
    pub(super) fn bounds(&self) -> Option<SceneRect> {
        self.projection.as_ref().ok()?.bounds
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.projection.as_ref().err().map(String::as_str)
    }

    pub(super) fn paint(&self, bounds: gpui::Bounds<Pixels>, center: ScenePoint, zoom: f64, window: &mut Window, app: &mut App) {
        if let Ok(projection) = &self.projection {
            paint_projection(projection, &BTreeSet::new(), &self.images, bounds, mapping(bounds, center, zoom), window, app);
        }
    }
}

impl DiagramStudio {
    pub(super) fn initialize_visual_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
            .is_some_and(|scene| scene.objects.iter().any(|object| object.id == TITLE_OBJECT_ID))
        {
            self.visual.selected = BTreeSet::from([TITLE_OBJECT_ID]);
            self.visual.set_primary(Some(TITLE_OBJECT_ID));
            self.visual_inspector.reveal();
            self.open_visual_properties(TITLE_OBJECT_ID, window, cx);
        }
    }

    pub(super) fn visual_clipboard_shortcut(&mut self, action: VisualClipboardAction, window: &mut Window, cx: &mut Context<Self>) {
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        let Some(revision) = self.document.as_ref().and_then(DiagramDocumentController::visual_revision) else { return; };
        let selection = self.visual.selected.clone();
        if window.has_active_prompt() || !self.visual_current(&mount, &identity, Some(revision), window, cx)
            || self.visual.drag.is_some() || !self.settle_visual_properties(cx) { return; }
        let (Some(native), Some(root)) = (self.native, self.root.upgrade()) else { return; };
        let visibility = root.read(cx).root_visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.admission.clone();
        let popout = self.popout;
        let current = || mount.is_current() && !admission.is_fenced()
            && visibility.request_revision.load(Ordering::Acquire) == visibility_revision
            && current_foreground_identity() == Some(native.identity)
            && json_utility::native_host_current(&visibility, visibility_revision, Some(native), popout);
        let Some(scene) = self.document.as_ref().and_then(DiagramDocumentController::visual_scene) else { return; };
        let effect = prepare_visual_clipboard(action, scene, &selection, self.visual.last_paste.as_ref(), &ArboardClipboardBackend, &current);
        if !current() || window.has_active_prompt() || !self.visual_current(&mount, &identity, Some(revision), window, cx)
            || self.visual.selected != selection { return; }
        match effect {
            Ok(VisualClipboardEffect::Select(selected)) => {
                self.visual.set_primary(selected.last().copied());
                self.visual.selected = selected;
            }
            Ok(VisualClipboardEffect::Copied) => { self.visual.last_paste = None; self.message = None; }
            Ok(VisualClipboardEffect::Cut(ids)) => {
                self.visual.last_paste = None;
                self.delete_visual_selection(ids, cx);
            }
            Ok(VisualClipboardEffect::Delete(ids)) => self.delete_visual_selection(ids, cx),
            Ok(VisualClipboardEffect::Paste { fragment, text, count }) => {
                let Some(document) = self.document.as_mut() else { return; };
                let result = document.apply_visual_transaction(&[VisualOperation::InsertClipboard {
                    fragment, offset: f64::from(count) * 24.,
                }]);
                match result {
                    Ok(outcome) => {
                        self.visual.last_paste = Some((text, count));
                        self.visual.set_primary(outcome.created_objects.last().copied());
                        self.visual.selected = outcome.created_objects.into_iter().collect();
                        self.message = None;
                        self.publish_viewer(cx);
                    }
                    Err(error) => self.message = Some(error.to_string()),
                }
            }
            Err(error) => self.message = Some(error),
        }
        cx.notify();
    }

    fn delete_visual_selection(&mut self, ids: Vec<VisualObjectId>, cx: &mut Context<Self>) {
        if ids.is_empty() { return; }
        self.visual_apply(&[VisualOperation::DeleteSelection(ids)], cx);
        self.visual.selected.retain(|id| self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
            .is_some_and(|scene| scene.objects.iter().any(|object| object.id == *id)));
        self.visual.set_primary(self.visual.selected.last().copied());
    }

    pub(super) fn visual_viewer_snapshot(&self) -> Option<VisualViewerSnapshot> {
        let scene = self.document.as_ref()?.visual_scene()?;
        let projection = project_visual_scene(scene).map(Arc::new).map_err(|error| error.to_string());
        let images = projection.as_ref().ok().into_iter().flat_map(|projection| projection.items.iter())
            .filter_map(|item| {
                let asset = item.image_asset.as_ref()?;
                let key = assets::image_key(asset.id(), item.transform, item.style.opacity);
                Some((key.clone(), self.visual.assets.images.get(&key)?.clone()))
            }).collect();
        Some(VisualViewerSnapshot { projection, images })
    }
}

pub(super) struct CanvasState {
    connector_tool: Option<ConnectorTool>,
    frame_target: Option<FrameMembershipRequest>,
    selected: BTreeSet<VisualObjectId>,
    primary: Option<VisualObjectId>,
    selected_preset: Option<VisualPresetId>,
    last_paste: Option<(String, u32)>,
    drag: Option<Drag>,
    minimap: Option<EditorMinimap>,
    marquee: Option<Marquee>,
    inline: Option<InlineLabel>,
    center: ScenePoint,
    zoom: f64,
    fit_pending: Rc<Cell<bool>>,
    bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    keyboard_frame: Rc<RefCell<Option<VisualKeyboardFrame>>>,
    properties: Option<Properties>,
    assets: assets::Cache,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            connector_tool: None, frame_target: None, selected: BTreeSet::new(), primary: None, selected_preset: None, last_paste: None, drag: None, minimap: None, marquee: None, inline: None, center: ScenePoint::default(), zoom: 1.0,
            fit_pending: Rc::new(Cell::new(true)), bounds: Rc::new(Cell::new(None)), keyboard_frame: Rc::new(RefCell::new(None)), properties: None, assets: assets::Cache::default(),
        }
    }
}

#[derive(Clone)]
struct VisualKeyboardFrame {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    revision: u64,
    visible: gpui::Bounds<Pixels>,
    minimap: Option<SceneRect>,
}

fn selected_primitives(scene: &VisualScene, selection: &BTreeSet<VisualObjectId>) -> Vec<VisualObject> {
    scene.objects.iter().filter(|object| selection.contains(&object.id) && matches!(object.kind, VisualObjectKind::Primitive { .. }))
        .take(MAX_VISUAL_PRESET_COMPONENTS + 1).cloned().collect()
}

fn current_preset(scene: &VisualScene, selected: Option<VisualPresetId>) -> Option<VisualPresetId> {
    selected.filter(|id| scene.presets.iter().any(|preset| preset.id == *id))
        .or_else(|| scene.presets.first().map(|preset| preset.id))
}

fn preset_draft(scene: &VisualScene, selection: &BTreeSet<VisualObjectId>) -> Result<VisualPresetDraft, String> {
    VisualPresetDraft::from_primitives(format!("Preset {}", scene.presets.len() + 1), &selected_primitives(scene, selection))
        .map_err(|error| error.to_string())
}

fn preset_instance(scene: &VisualScene, id: VisualPresetId) -> Option<VisualObjectDraft> {
    if !scene.presets.iter().any(|preset| preset.id == id) { return None; }
    let index = scene.objects.len().saturating_sub(1);
    Some(VisualObjectDraft {
        layer_id: DEFAULT_LAYER_ID,
        transform: VisualTransform { x: ((index % 4) as f64 - 1.5) * 190., y: (index / 4) as f64 * 130.,
            width: 150., height: 150., rotation_degrees: 0. },
        style: VisualStyle::default(), kind: VisualObjectKind::PresetInstance { preset_id: id },
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VisualClipboardAction { SelectAll, Copy, Cut, Paste, Delete }

enum VisualClipboardEffect {
    Select(BTreeSet<VisualObjectId>),
    Copied,
    Cut(Vec<VisualObjectId>),
    Delete(Vec<VisualObjectId>),
    Paste { fragment: VisualClipboardFragment, text: String, count: u32 },
}

fn prepare_visual_clipboard(
    action: VisualClipboardAction, scene: &VisualScene, selection: &BTreeSet<VisualObjectId>,
    last_paste: Option<&(String, u32)>, clipboard: &dyn ClipboardBackend, current: &dyn Fn() -> bool,
) -> Result<VisualClipboardEffect, String> {
    if !current() { return Err("Visual clipboard request was superseded.".into()); }
    match action {
        VisualClipboardAction::SelectAll => Ok(VisualClipboardEffect::Select(scene.objects.iter()
            .filter(|object| object.id != TITLE_OBJECT_ID).map(|object| object.id).collect())),
        VisualClipboardAction::Delete => Ok(VisualClipboardEffect::Delete(selection.iter().copied().filter(|id| *id != TITLE_OBJECT_ID).collect())),
        VisualClipboardAction::Copy | VisualClipboardAction::Cut => {
            let text = VisualClipboardFragment::capture(scene, selection).and_then(|fragment| fragment.encode())
                .map_err(|error| error.to_string())?;
            let written = clipboard.write_text_if(&text, current).map_err(|error| error.to_string())?;
            if !written || !current() { return Err("Visual clipboard request was superseded.".into()); }
            if action == VisualClipboardAction::Cut { Ok(VisualClipboardEffect::Cut(selection.iter().copied().filter(|id| *id != TITLE_OBJECT_ID).collect())) }
            else { Ok(VisualClipboardEffect::Copied) }
        }
        VisualClipboardAction::Paste => {
            let text = clipboard.read_text().map_err(|error| error.to_string())?;
            if !current() { return Err("Visual clipboard request was superseded.".into()); }
            let fragment = VisualClipboardFragment::decode(&text).map_err(|error| error.to_string())?;
            let count = last_paste.filter(|(previous, _)| previous == &text).map_or(1, |(_, count)| count.saturating_add(1));
            Ok(VisualClipboardEffect::Paste { fragment, text, count })
        }
    }
}

#[derive(Clone, Copy)]
enum PresetAction { Create, Instance(VisualPresetId) }

struct PresetRequest {
    revision: u64,
    selection: BTreeSet<VisualObjectId>,
    action: PresetAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutAction { Align(VisualAlign), Distribute(VisualDistribution) }

struct LayoutRequest {
    revision: u64,
    selection: BTreeSet<VisualObjectId>,
    primary: Option<VisualObjectId>,
    action: LayoutAction,
}

impl LayoutRequest {
    fn current(&self, revision: Option<u64>, selection: &BTreeSet<VisualObjectId>, primary: Option<VisualObjectId>) -> bool {
        revision == Some(self.revision) && selection == &self.selection && primary == self.primary
    }

    fn operations(&self, scene: &VisualScene, projection: &VisualSceneProjection) -> Option<Vec<VisualOperation>> {
        let operations = match self.action {
            LayoutAction::Align(align) => visual_canvas_align_selection(scene, projection, &self.selection, projection.items.len(), align),
            LayoutAction::Distribute(distribute) => visual_canvas_distribute_selection(scene, projection, &self.selection, projection.items.len(), distribute),
        }?;
        (operations.len() <= MAX_VISUAL_TRANSACTION_OPERATIONS).then_some(operations)
    }
}

impl PresetRequest {
    fn current(&self, scene: &VisualScene, revision: Option<u64>, selection: &BTreeSet<VisualObjectId>, preset: Option<VisualPresetId>) -> bool {
        revision == Some(self.revision) && selection == &self.selection && match self.action {
            PresetAction::Create => true,
            PresetAction::Instance(id) => preset == Some(id) && scene.presets.iter().any(|p| p.id == id),
        }
    }
}

struct Properties {
    token: Rc<()>,
    id: VisualObjectId,
    revision: u64,
    fields: Vec<Entity<TextareaState>>,
    initial: Vec<String>,
    orientation: Option<SwimlaneOrientationDraft>,
    endpoints: Option<ConnectorEndpointDraft>,
    appearance: VisualAppearanceDraft,
}

#[derive(Clone, PartialEq)]
struct VisualAppearance {
    layer: VisualLayerId,
    font: String,
    line: VisualLineStyle,
    label_font: Option<String>,
}

impl VisualAppearance {
    fn from_object(object: &VisualObject) -> Self {
        Self {
            layer: object.layer_id, font: object.style.font_family.clone(), line: object.style.line_style,
            label_font: object.owned_label.as_ref().map(|label| label.style.font_family.clone()),
        }
    }

    fn apply(&self, object: &mut VisualObject) {
        object.layer_id = self.layer;
        object.style.font_family = self.font.clone();
        object.style.line_style = self.line;
        if let (Some(label), Some(font)) = (object.owned_label.as_mut(), self.label_font.as_ref()) {
            label.style.font_family = font.clone();
        }
    }
}

#[derive(Clone)]
struct VisualAppearanceDraft {
    initial: VisualAppearance,
    current: VisualAppearance,
}

#[derive(Clone)]
pub(super) struct VisualMenuChoice {
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    revision: Option<u64>,
    action: VisualMenuAction,
}

#[derive(Clone)]
enum VisualMenuAction {
    Object { id: VisualObjectId, selection: BTreeSet<VisualObjectId>, primary: Option<VisualObjectId> },
    Preset { id: VisualPresetId, expected: Option<VisualPresetId> },
    Frame(FrameMembershipRequest),
    Endpoint { object: VisualObjectId, token: Rc<()>, index: usize, expected: VisualConnectorEndpoint, choice: VisualConnectorEndpoint },
    Orientation { object: VisualObjectId, token: Rc<()>, expected: VisualSwimlaneOrientation, choice: VisualSwimlaneOrientation },
    Field { object: VisualObjectId, token: Rc<()>, index: usize, expected: String, value: &'static str },
    Appearance { object: VisualObjectId, token: Rc<()>, expected: VisualAppearance, choice: AppearanceChoice },
}

#[derive(Clone, Copy)]
enum AppearanceChoice {
    Layer(VisualLayerId),
    Font(&'static str),
    Line(VisualLineStyle),
    LabelFont(&'static str),
}

struct VisualInspectorReceipt {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    revision: Option<u64>,
    visibility: super::source_split::VisualInspectorVisibility,
}

#[derive(Clone, Copy)]
struct ConnectorEndpointDraft {
    initial: [VisualConnectorEndpoint; 2],
    current: [VisualConnectorEndpoint; 2],
}

impl ConnectorEndpointDraft {
    fn is_dirty(self) -> bool { self.current != self.initial }

    fn apply(self, connector: &mut VisualConnector, scene: &VisualScene) -> bool {
        if self.initial != [connector.from, connector.to]
            || !self.current.iter().all(|endpoint| connector_endpoint_target_exists(scene, endpoint.object_id))
        {
            return false;
        }
        let [from, to] = self.current;
        connector.from = from;
        connector.to = to;
        true
    }
}

fn connector_endpoint_target_exists(scene: &VisualScene, id: VisualObjectId) -> bool {
    scene.objects.iter().any(|object| object.id == id && !matches!(object.kind, VisualObjectKind::Connector { .. }))
}

const CONNECTOR_ANCHORS: [(VisualAnchor, &str); 8] = [
    (VisualAnchor::North, "North"), (VisualAnchor::NorthEast, "North east"),
    (VisualAnchor::East, "East"), (VisualAnchor::SouthEast, "South east"),
    (VisualAnchor::South, "South"), (VisualAnchor::SouthWest, "South west"),
    (VisualAnchor::West, "West"), (VisualAnchor::NorthWest, "North west"),
];

#[derive(Clone, Copy)]
struct SwimlaneOrientationDraft {
    initial: VisualSwimlaneOrientation,
    current: VisualSwimlaneOrientation,
}

impl SwimlaneOrientationDraft {
    fn is_dirty(self) -> bool { self.initial != self.current }

    fn apply(self, orientation: &mut VisualSwimlaneOrientation) -> bool {
        if *orientation != self.initial { return false; }
        *orientation = self.current;
        true
    }
}

fn swimlane_orientation_label(orientation: VisualSwimlaneOrientation) -> &'static str {
    match orientation {
        VisualSwimlaneOrientation::Horizontal => "Horizontal",
        VisualSwimlaneOrientation::Vertical => "Vertical",
    }
}

struct InlineLabel {
    token: Rc<()>, mount: utility_mount::MountReceipt, identity: RenderDocumentIdentity, revision: u64,
    original: VisualObject, label: VisualOwnedLabel, field: Entity<TextareaState>, rect: Option<SceneRect>,
    _blur: Option<Subscription>,
}

fn inline_label_rect(object: &VisualObject, map: CanvasMapping) -> Option<SceneRect> {
    let center = map.world_to_screen(ScenePoint { x: object.transform.x, y: object.transform.y });
    let width = (object.transform.width * map.zoom).clamp(120., 300.);
    let height = (object.transform.height * map.zoom).clamp(48., 140.);
    let rect = SceneRect { min: ScenePoint { x: (center.x - width / 2.).max(map.clip.min.x), y: (center.y - height / 2.).max(map.clip.min.y) },
        max: ScenePoint { x: (center.x + width / 2.).min(map.clip.max.x), y: (center.y + height / 2.).min(map.clip.max.y) } };
    (rect.width() > 0. && rect.height() > 0.).then_some(rect)
}

fn inline_source_current(expected_mount: &utility_mount::MountReceipt, expected_identity: &RenderDocumentIdentity,
    expected_revision: u64, original: &VisualObject, mount: &utility_mount::MountReceipt,
    identity: &RenderDocumentIdentity, revision: Option<u64>, selected: &BTreeSet<VisualObjectId>,
    primary: Option<VisualObjectId>, scene: Option<&VisualScene>) -> bool {
    expected_mount.is_current() && expected_mount.matches(mount) && expected_identity == identity
        && revision == Some(expected_revision) && selected.len() == 1 && selected.contains(&original.id)
        && primary == Some(original.id) && scene.is_some_and(|scene| scene.objects.iter().any(|o| o == original))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum InlineTarget { Label, Properties, Unsupported }

fn inline_target(object: &VisualObject) -> InlineTarget {
    match &object.kind {
        VisualObjectKind::Primitive { .. } => InlineTarget::Label,
        VisualObjectKind::Connector { .. } => InlineTarget::Properties,
        _ => InlineTarget::Unsupported,
    }
}

fn object_picker_label(object: &VisualObject) -> String {
    let (kind, text) = match &object.kind {
        VisualObjectKind::Primitive { shape } => (
            match shape {
                VisualPrimitiveShape::Rectangle => "Rectangle",
                VisualPrimitiveShape::RoundRect => "Rounded rectangle",
                VisualPrimitiveShape::Diamond => "Diamond",
                VisualPrimitiveShape::Circle => "Circle",
                VisualPrimitiveShape::Ellipse => "Ellipse",
                VisualPrimitiveShape::Cylinder => "Cylinder",
                VisualPrimitiveShape::Parallelogram => "Parallelogram",
                VisualPrimitiveShape::Triangle => "Triangle",
            },
            object.owned_label.as_ref().map(|label| label.text.as_str()),
        ),
        VisualObjectKind::Text { text } if object.id == TITLE_OBJECT_ID => ("Title", Some(text.as_str())),
        VisualObjectKind::Text { text } => ("Text", Some(text.as_str())),
        VisualObjectKind::PresetInstance { .. } => ("Preset instance", None),
        VisualObjectKind::ImageReference { .. } => ("Image reference", None),
        VisualObjectKind::Connector { .. } => ("Connector", None),
        VisualObjectKind::Container { label } => ("Container", Some(label.as_str())),
        VisualObjectKind::Swimlane { label, orientation } => (
            match orientation {
                VisualSwimlaneOrientation::Horizontal => "Horizontal lane",
                VisualSwimlaneOrientation::Vertical => "Vertical lane",
            },
            Some(label.as_str()),
        ),
    };
    let normalized = text.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let excerpt: String = chars.by_ref().take(32).collect();
    let id = object.id.get();
    if excerpt.is_empty() {
        format!("{kind} #{id}")
    } else {
        let ellipsis = if chars.next().is_some() { "…" } else { "" };
        format!("{kind} — {excerpt}{ellipsis} #{id}")
    }
}

#[derive(Clone)]
struct FrameMembershipRequest {
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    revision: Option<u64>,
    child: VisualObjectId,
    original: Option<VisualObjectId>,
    target: Option<VisualObjectId>,
}

fn frame_membership_operation(
    scene: &VisualScene,
    child: VisualObjectId,
    original: Option<VisualObjectId>,
    target: Option<VisualObjectId>,
) -> Option<VisualOperation> {
    if child == TITLE_OBJECT_ID || original == target
        || scene.parent_by_child.get(&child).copied() != original
        || !scene.objects.iter().any(|object| object.id == child && !matches!(object.kind, VisualObjectKind::Connector { .. }))
        || target.is_some_and(|parent| !visual_frame_can_parent(scene, child, parent))
    {
        return None;
    }
    Some(VisualOperation::SetParent { child, parent: target })
}

fn inline_label_decision(key: &str, modified: bool, composing: bool) -> Option<bool> {
    if composing {
        return None;
    }
    match key {
        "escape" => Some(true),
        "enter" if !modified => Some(false),
        _ => None,
    }
}

fn inline_replacement(original: &VisualObject, label: &VisualOwnedLabel, text: &str) -> Result<Option<VisualObject>, &'static str> {
    if text.len() > multi_launcher::diagram::MAX_VISUAL_TEXT_BYTES { return Err("The label exceeds the text byte limit."); }
    if text == label.text { return Ok(None); }
    let mut object = original.clone();
    object.owned_label = Some(VisualOwnedLabel { text: text.to_owned(), style: label.style.clone() });
    Ok(Some(object))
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
    nearest_visual_anchor(object, ScenePoint { x: target.transform.x, y: target.transform.y })
}

fn nearest_visual_anchor(object: &VisualObject, target: ScenePoint) -> VisualAnchor {
    let dx = target.x - object.transform.x;
    let dy = target.y - object.transform.y;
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

fn connector_target(scene: &VisualScene, projection: &VisualSceneProjection, map: CanvasMapping, screen: ScenePoint) -> Option<VisualConnectorEndpoint> {
    let CanvasHit::Object(id) = visual_canvas_connector_target_hit_test(
        projection, projection.items.len(), map, screen, 9.0,
    ) else { return None; };
    let object = scene.objects.iter().find(|object| object.id == id
        && !matches!(object.kind, VisualObjectKind::Connector { .. }))?;
    Some(VisualConnectorEndpoint { object_id: id, anchor: nearest_visual_anchor(object, map.screen_to_world(screen)) })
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
    Some(connector_endpoint_draft(
        VisualConnectorEndpoint { object_id: objects[0].id, anchor: connector_anchor(objects[0], objects[1]) },
        VisualConnectorEndpoint { object_id: objects[1].id, anchor: connector_anchor(objects[1], objects[0]) },
    ))
}

fn connector_endpoint_draft(from: VisualConnectorEndpoint, to: VisualConnectorEndpoint) -> VisualObjectDraft {
    let connector = VisualConnector {
        from, to,
        route: VisualConnectorRoute::Elbow, direction: VisualConnectorDirection::Forward,
        label: String::new(), manual_route: None,
    };
    VisualObjectDraft {
        layer_id: DEFAULT_LAYER_ID, transform: VisualTransform::default(), style: VisualStyle::default(),
        kind: VisualObjectKind::Connector { connector },
    }
}

struct ConnectorTool {
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    revision: Option<u64>,
    mapping: CanvasMapping,
    press: Option<ScenePoint>,
    source: Option<VisualConnectorEndpoint>,
    hover: Option<VisualConnectorEndpoint>,
    _activation: Subscription,
}

fn connector_tool_target(scene: &VisualScene, projection: &VisualSceneProjection, map: CanvasMapping, minimap_frame: Option<SceneRect>, screen: ScenePoint) -> Option<VisualConnectorEndpoint> {
    if !map.contains_screen_point(screen) { return None; }
    if minimap_frame.is_some_and(|frame| frame.contains_point(screen)) { return None; }
    connector_target(scene, projection, map, screen)
}

fn connector_tool_click(press: ScenePoint, release: ScenePoint) -> bool {
    (press.x - release.x).hypot(press.y - release.y) <= 3.
}

struct Drag {
    token: Rc<()>,
    capture: Rc<Cell<bool>>,
    _activation: Option<Subscription>,
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    revision: u64,
    start: ScenePoint,
    current: ScenePoint,
    objects: Vec<VisualObject>,
    connector: Option<ConnectorPointDrag>,
    endpoint: Option<ConnectorEndpointDrag>,
    transform: Option<TransformDrag>,
}

struct ConnectorPointDrag {
    index: usize,
    route: VisualManualRoute,
    mapping: CanvasMapping,
}

struct ConnectorEndpointDrag {
    end: CanvasConnectorEnd,
    mapping: CanvasMapping,
    projection: Arc<VisualSceneProjection>,
    target: Option<VisualConnectorEndpoint>,
}

struct TransformDrag {
    mode: VisualTransformMode,
    mapping: CanvasMapping,
    selection: BTreeSet<VisualObjectId>,
    translation: Option<TranslationSnap>,
}

struct TranslationSnap {
    base: Arc<VisualSceneProjection>,
    guides: Vec<CanvasGuide>,
}

impl CanvasState {
    fn reset_zoom(&mut self) {
        self.fit_pending.set(false);
        self.zoom = 1.0;
    }

    pub(super) fn retire_keyboard_frame(&self) { self.keyboard_frame.borrow_mut().take(); }

    pub(super) fn reset_for_document(&mut self) {
        self.retire_keyboard_frame();
        // The retired cache still owns any outstanding hydration receipt.
        // Keep it until that worker completes, even when the document changes.
        let assets = std::mem::take(&mut self.assets);
        *self = Self { assets, ..Self::default() };
    }

    pub(super) fn cancel_drag(&mut self) {
        self.drag = None;
        self.minimap = None;
        self.marquee = None;
    }

    pub(super) fn cancel_minimap(&mut self) -> bool {
        let minimap = self.minimap.take().is_some();
        self.marquee.take().is_some() || minimap
    }
    pub(super) fn cancel_canvas_drag(&mut self) -> bool { self.drag.take().is_some() }
    pub(super) fn minimap_active(&self) -> bool { self.minimap.is_some() || self.marquee.is_some() }
    pub(super) fn connector_tool_active(&self) -> bool { self.connector_tool.is_some() }
    pub(super) fn cancel_connector_tool(&mut self) -> bool { self.connector_tool.take().is_some() }
    pub(super) fn template_interaction_blocked(&self) -> bool {
        self.drag.is_some() || self.minimap.is_some() || self.marquee.is_some() || self.properties.is_some() || self.inline.is_some() || self.connector_tool_active()
    }

    fn set_primary(&mut self, primary: Option<VisualObjectId>) {
        if self.primary != primary {
            self.frame_target = None;
            self.primary = primary;
        }
    }

    pub(super) fn cancel_edit(&mut self) {
        self.cancel_drag();
        self.cancel_connector_tool();
        self.properties = None;
        self.frame_target = None;
        self.selected.clear();
        self.set_primary(None);
    }
}

pub(super) fn mapping(bounds: gpui::Bounds<Pixels>, center: ScenePoint, zoom: f64) -> CanvasMapping {
    let rect = SceneRect {
        min: ScenePoint { x: bounds.origin.x.as_f32() as f64, y: bounds.origin.y.as_f32() as f64 },
        max: ScenePoint {
            x: (bounds.origin.x + bounds.size.width).as_f32() as f64,
            y: (bounds.origin.y + bounds.size.height).as_f32() as f64,
        },
    };
    CanvasMapping { viewport: rect, clip: rect, center, zoom }
}

pub(super) fn point(position: gpui::Point<Pixels>) -> ScenePoint {
    ScenePoint { x: position.x.as_f32() as f64, y: position.y.as_f32() as f64 }
}

fn drag_current(drag: &Drag, mount: &utility_mount::MountReceipt, identity: &RenderDocumentIdentity, revision: Option<u64>) -> bool {
    drag.mount.matches(mount) && drag.identity == *identity && revision == Some(drag.revision)
}

fn same_drag(drag: Option<&Drag>, token: Option<&Rc<()>>) -> bool {
    drag.zip(token).is_some_and(|(drag, token)| Rc::ptr_eq(&drag.token, token))
}

fn captured_drag_token(
    drag: Option<&Drag>, capture: &Rc<Cell<bool>>, mount: &utility_mount::MountReceipt,
    identity: &RenderDocumentIdentity, revision: Option<u64>,
) -> Option<Rc<()>> {
    let drag = drag?;
    (Rc::ptr_eq(&drag.capture, capture) && drag_current(drag, mount, identity, revision))
        .then(|| drag.token.clone())
}

fn fit_view(bounds: gpui::Bounds<Pixels>, content: SceneRect) -> Option<(ScenePoint, f64)> {
    // Stock reserves a 12 px canvas inset and 24 px fit padding on each side.
    let width = f64::from(bounds.size.width.as_f32()) - 72.0;
    let height = f64::from(bounds.size.height.as_f32()) - 72.0;
    if width <= 0.0 || height <= 0.0 { return None; }
    let zoom = (width / content.width().max(1.0)).min(height / content.height().max(1.0)).clamp(0.025, 8.0);
    let center = ScenePoint {
        x: (content.min.x + content.max.x) / 2.0,
        y: (content.min.y + content.max.y) / 2.0,
    };
    (zoom.is_finite() && zoom > 0.0 && center.x.is_finite() && center.y.is_finite()).then_some((center, zoom))
}

fn drag_objects(drag: &Drag) -> Option<Vec<VisualObject>> {
    if let Some(endpoint) = &drag.endpoint {
        if drag.current == drag.start { return None; }
        let target = endpoint.target?;
        let mut object = drag.objects.first()?.clone();
        let VisualObjectKind::Connector { connector } = &mut object.kind else { return None; };
        let current = match endpoint.end { CanvasConnectorEnd::From => &mut connector.from, CanvasConnectorEnd::To => &mut connector.to };
        if *current == target { return None; }
        *current = target;
        return Some(vec![object]);
    }
    if let Some(point_drag) = &drag.connector {
        let dx = drag.current.x - drag.start.x;
        let dy = drag.current.y - drag.start.y;
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) { return None; }
        let mut object = drag.objects.first()?.clone();
        let VisualObjectKind::Connector { connector } = &mut object.kind else { return None; };
        let mut route = point_drag.route.clone();
        let target = match &mut route {
            VisualManualRoute::Polyline { points } => points.get_mut(point_drag.index),
            VisualManualRoute::Cubic { control1, control2 } => match point_drag.index {
                0 => Some(control1), 1 => Some(control2), _ => None,
            },
        }?;
        target.x += dx;
        target.y += dy;
        if !target.x.is_finite() || !target.y.is_finite()
            || target.x.abs() > MAX_VISUAL_COORDINATE_ABS || target.y.abs() > MAX_VISUAL_COORDINATE_ABS { return None; }
        connector.manual_route = Some(route);
        return Some(vec![object]);
    }
    if drag.start == drag.current { return None; }
    let mode = drag.transform.as_ref().map_or(VisualTransformMode::Translate, |transform| transform.mode);
    let objects = preview_visual_transforms(&drag.objects, mode, drag.start, drag.current)?;
    (objects != drag.objects).then_some(objects)
}

fn drag_source_current(drag: &Drag, scene: &VisualScene, selected: &BTreeSet<VisualObjectId>) -> bool {
    if let Some(transform) = &drag.transform {
        return transform.selection == *selected && !drag.objects.is_empty()
            && drag.objects.iter().all(|original| scene.objects.iter().find(|object| object.id == original.id) == Some(original));
    }
    if drag.connector.is_none() && drag.endpoint.is_none() { return true; }
    let Some(original) = drag.objects.first() else { return false; };
    selected.len() == 1 && selected.contains(&original.id)
        && scene.objects.iter().find(|object| object.id == original.id) == Some(original)
}

fn drag_preview(scene: &VisualScene, drag: &Drag) -> Option<VisualScene> {
    let objects = drag_objects(drag)?;
    let mut preview = scene.clone();
    for object in objects {
        let id = object.id;
        *preview.objects.iter_mut().find(|item| item.id == id)? = object;
    }
    if drag.connector.is_some() || drag.endpoint.is_some() || drag.transform.is_some() { project_visual_scene(&preview).ok()?; }
    Some(preview)
}

fn update_drag_pointer(drag: &mut Drag, scene: Option<&VisualScene>, fallback: CanvasMapping, screen: ScenePoint) {
    let map = drag.endpoint.as_ref().map(|endpoint| endpoint.mapping)
        .or_else(|| drag.connector.as_ref().map(|point| point.mapping))
        .or_else(|| drag.transform.as_ref().map(|transform| transform.mapping)).unwrap_or(fallback);
    drag.current = map.screen_to_world(screen);
    if let Some(transform) = &mut drag.transform && let Some(translation) = &mut transform.translation {
        let delta = ScenePoint { x: drag.current.x - drag.start.x, y: drag.current.y - drag.start.y };
        translation.guides.clear();
        if let Some(snapped) = scene.and_then(|scene| visual_canvas_snap_translation_delta(
            scene, &translation.base, &transform.selection, translation.base.items.len(), delta, map.zoom,
        )) {
            drag.current = ScenePoint { x: drag.start.x + snapped.delta.x, y: drag.start.y + snapped.delta.y };
            translation.guides = snapped.guides;
        }
    }
    if let Some(endpoint) = &mut drag.endpoint {
        endpoint.target = scene.and_then(|scene| connector_target(scene, &endpoint.projection, map, screen));
    }
}

fn drag_mapping_current(drag: &Drag, map: CanvasMapping) -> bool {
    drag.transform.as_ref().is_none_or(|transform| transform.translation.is_none() || transform.mapping == map)
}

fn paint_translation_guides(guides: &[CanvasGuide], map: CanvasMapping, window: &mut Window) {
    let clip = map.clip;
    for guide in guides {
        let (min, max) = match guide.axis {
            CanvasGuideAxis::Vertical => {
                let x = map.world_to_screen(ScenePoint { x: guide.coordinate, y: 0. }).x;
                if x < clip.min.x || x > clip.max.x { continue; }
                (ScenePoint { x: (x - 0.5).max(clip.min.x), y: clip.min.y },
                    ScenePoint { x: (x + 0.5).min(clip.max.x), y: clip.max.y })
            }
            CanvasGuideAxis::Horizontal => {
                let y = map.world_to_screen(ScenePoint { x: 0., y: guide.coordinate }).y;
                if y < clip.min.y || y > clip.max.y { continue; }
                (ScenePoint { x: clip.min.x, y: (y - 0.5).max(clip.min.y) },
                    ScenePoint { x: clip.max.x, y: (y + 0.5).min(clip.max.y) })
            }
        };
        let rect = gpui::Bounds::from_corners(gpui::point(px(min.x as f32), px(min.y as f32)),
            gpui::point(px(max.x as f32), px(max.y as f32)));
        window.paint_quad(gpui::fill(rect, gpui::rgb(0xe04c39)));
    }
}

fn transform_handle_mode(
    scene: &VisualScene, projection: &VisualSceneProjection, selection: &BTreeSet<VisualObjectId>, kind: CanvasHandleKind,
) -> Option<(VisualTransformMode, Vec<VisualObject>)> {
    let membership = multi_launcher::diagram::visual_canvas_resolve_membership(scene, selection)?;
    let objects: Vec<_> = scene.objects.iter().filter(|object| membership.expanded.contains(&object.id)
        && !matches!(object.kind, VisualObjectKind::Connector { .. })).cloned().collect();
    let mode = match kind {
        CanvasHandleKind::ResizeCorner { object_id, sign_x, sign_y } if objects.len() == 1 && objects[0].id == object_id =>
            VisualTransformMode::ResizeCorner { sign_x, sign_y },
        CanvasHandleKind::RotateObject { object_id } if objects.len() == 1 && objects[0].id == object_id =>
            VisualTransformMode::RotateObject,
        CanvasHandleKind::ResizeSelection | CanvasHandleKind::RotateSelection if objects.len() > 1 => {
            let bounds = visual_canvas_selection_bounds(scene, projection, selection, projection.items.len())?;
            let pivot = ScenePoint { x: (bounds.min.x + bounds.max.x) / 2.0, y: (bounds.min.y + bounds.max.y) / 2.0 };
            if kind == CanvasHandleKind::ResizeSelection { VisualTransformMode::ResizeSelection { pivot } }
            else { VisualTransformMode::RotateSelection { pivot } }
        }
        _ => return None,
    };
    Some((mode, objects))
}

fn paint_scene(scene: &VisualScene, selected: &BTreeSet<VisualObjectId>, target: Option<VisualConnectorEndpoint>, images: &assets::Images, bounds: gpui::Bounds<Pixels>, map: CanvasMapping, window: &mut Window, app: &mut App) {
    window.paint_quad(gpui::fill(bounds, gpui::rgb(0xffffff)));
    let Ok(projection) = project_visual_scene(scene) else { return; };
    let handles = visual_canvas_selection_handles(scene, &projection, selected, projection.items.len(), map);
    let target_point = target.and_then(|target| scene.objects.iter().find(|object| object.id == target.object_id)
        .and_then(|object| multi_launcher::diagram::visual_connector_attachment(&projection, object, target.anchor)));
    paint_projection(&projection, selected, images, bounds, map, window, app);
    for handle in handles {
        let center = map.world_to_screen(handle.center);
        if let CanvasHandleKind::ConnectorEndpoint { end, .. } = handle.kind {
            let color = if end == CanvasConnectorEnd::From { gpui::rgb(0x269155) } else { gpui::rgb(0xdc7022) };
            let rect = gpui::Bounds::from_corners(
                gpui::point(px(center.x as f32 - 7.0), px(center.y as f32 - 7.0)),
                gpui::point(px(center.x as f32 + 7.0), px(center.y as f32 + 7.0)),
            );
            window.paint_quad(gpui::quad(rect, px(7.0), color, px(1.0), gpui::rgb(0x2675d8), gpui::BorderStyle::Solid));
            let size = px(9.0);
            let run = gpui::TextRun {
                len: 1, font: gpui::font("Arial"), color: gpui::rgb(0xffffff).into(),
                background_color: None, underline: None, strikethrough: None,
            };
            let text = if end == CanvasConnectorEnd::From { "F" } else { "T" };
            let shaped = window.text_system().shape_line(text.into(), size, &[run], None);
            let _ = shaped.paint(gpui::point(px(center.x as f32 - 3.5), px(center.y as f32 - 5.0)), size, gpui::TextAlign::Left, None, window, app);
            continue;
        }
        if matches!(handle.kind, CanvasHandleKind::ResizeCorner { .. } | CanvasHandleKind::ResizeSelection
            | CanvasHandleKind::RotateObject { .. } | CanvasHandleKind::RotateSelection)
        {
            let radius = if matches!(handle.kind, CanvasHandleKind::RotateObject { .. } | CanvasHandleKind::RotateSelection) { 5.0 } else { 0.0 };
            let rect = gpui::Bounds::from_corners(
                gpui::point(px(center.x as f32 - 5.0), px(center.y as f32 - 5.0)),
                gpui::point(px(center.x as f32 + 5.0), px(center.y as f32 + 5.0)),
            );
            window.paint_quad(gpui::quad(rect, px(radius), gpui::rgb(0xffffff), px(1.5), gpui::rgb(0x2675d8), gpui::BorderStyle::Solid));
            continue;
        }
        if !matches!(handle.kind, CanvasHandleKind::ConnectorPoint { .. }) { continue; }
        let rect = gpui::Bounds::from_corners(
            gpui::point(px(center.x as f32 - 4.0), px(center.y as f32 - 4.0)),
            gpui::point(px(center.x as f32 + 4.0), px(center.y as f32 + 4.0)),
        );
        window.paint_quad(gpui::quad(rect, px(4.0), gpui::rgb(0xffffff),
            px(1.0), gpui::rgb(0x2675d8), gpui::BorderStyle::Solid));
    }
    if let Some(point) = target_point {
        let center = map.world_to_screen(point);
        let rect = gpui::Bounds::from_corners(
            gpui::point(px(center.x as f32 - 9.0), px(center.y as f32 - 9.0)),
            gpui::point(px(center.x as f32 + 9.0), px(center.y as f32 + 9.0)),
        );
        window.paint_quad(gpui::quad(rect, px(9.0), gpui::transparent_black(), px(2.0), gpui::rgb(0x269155), gpui::BorderStyle::Solid));
    }
}

fn paint_projection(projection: &VisualSceneProjection, selected: &BTreeSet<VisualObjectId>, images: &assets::Images, bounds: gpui::Bounds<Pixels>, map: CanvasMapping, window: &mut Window, app: &mut App) {
    window.paint_quad(gpui::fill(bounds, gpui::rgb(0xffffff)));
    let at = |p: ScenePoint| {
        let screen = map.world_to_screen(p);
        gpui::point(px(screen.x as f32), px(screen.y as f32))
    };
    let color = |c: multi_launcher::diagram::VisualColor, opacity: f64| {
        let alpha = (f64::from(c.alpha) * opacity).clamp(0.0, 255.0) as u8;
        gpui::rgba(u32::from_be_bytes([c.red, c.green, c.blue, alpha]))
    };
    for item in &projection.items {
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
        if let Some(text) = item.text.as_ref() {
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
    pub(super) fn camera_composition_ready(&self, cx: &App) -> bool {
        !self.source.read(cx).has_active_composition() && self.mermaid_graph_rehost_ready(cx)
            && self.mermaid_colors_rehost_ready(cx)
            && self.visual.properties.as_ref().is_none_or(|draft| draft.fields.iter().all(|field| !field.read(cx).has_active_composition()))
    }

    pub(super) fn visual_camera_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.preview_focus.is_focused(window) || self.document.as_ref().and_then(DiagramDocumentController::visual_revision).is_none() {
            return false;
        }
        let Some(action) = super::camera_keyboard::navigation(event.keystroke.key.as_str(), event.keystroke.modifiers, cfg!(target_os = "macos")) else { return false; };
        let frame = self.visual.keyboard_frame.borrow().clone();
        let current = frame.as_ref().is_some_and(|frame| frame.mount.is_current() && self.mount.matches(&frame.mount)
            && frame.host == self.host.window_id() && frame.host == window.window_handle().window_id() && frame.native == self.native
            && frame.visible.size.width > px(0.) && frame.visible.size.height > px(0.)
            && self.visual_current(&frame.mount, &frame.identity, Some(frame.revision), window, cx));
        if current && !window.has_active_prompt() && !self.source_split_active() && !self.editor_camera.structural_capture_active()
            && self.visual_inspector_ready(cx) && self.camera_composition_ready(cx)
            && !super::camera_keyboard::over_minimap(frame.as_ref().and_then(|frame| frame.minimap), window.mouse_position())
            && let Some((center, zoom)) = action.apply(self.visual.center, self.visual.zoom)
        {
            self.visual.fit_pending.set(false);
            self.visual.center = center;
            self.visual.zoom = zoom;
            cx.notify();
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    pub(super) fn visual_inspector_ready(&self, cx: &App) -> bool {
        self.visual.drag.is_none() && self.visual.minimap.is_none() && self.visual.marquee.is_none()
            && self.visual.inline.is_none() && !self.visual.connector_tool_active()
            && self.visual.properties.as_ref().is_none_or(|draft| {
                draft.fields.iter().all(|field| !field.read(cx).has_active_composition())
            })
    }

    fn toggle_visual_inspector(&mut self, receipt: &VisualInspectorReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.mount.is_current() || !self.mount.matches(&receipt.mount) || receipt.host != self.host.window_id()
            || receipt.host != window.window_handle().window_id() || receipt.native != self.native
            || receipt.identity != self.identity || receipt.visibility != self.visual_inspector
            || !self.visual_current(&receipt.mount, &receipt.identity, receipt.revision, window, cx)
            || window.has_active_prompt() || self.source_split_active() || self.editor_camera.structural_capture_active()
            || !self.visual_inspector_ready(cx)
        { return; }
        self.reset_visual_split(window, cx);
        if self.visual_inspector.is_open() && self.visual_property_focused(window, cx) { self.focus.focus(window, cx); }
        self.visual_inspector.toggle_from(receipt.visibility);
        cx.notify();
    }

    fn reveal_visual_properties(&mut self, id: VisualObjectId, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.document.as_ref().and_then(DiagramDocumentController::visual_revision);
        if !self.visual.properties.as_ref().is_some_and(|draft| draft.id == id && Some(draft.revision) == revision) {
            self.open_visual_properties(id, window, cx);
        }
        if self.visual.properties.as_ref().is_some_and(|draft| draft.id == id && Some(draft.revision) == revision)
            && !self.visual_inspector.is_open()
        {
            self.reset_visual_split(window, cx);
            self.visual_inspector.reveal();
        }
    }

    fn begin_visual_drag(&mut self, mut drag: Drag, window: &mut Window, cx: &mut Context<Self>) {
        if self.visual.drag.is_some() || self.visual.minimap_active() || drag.capture.replace(true) { return; }
        if drag.transform.as_ref().is_some_and(|transform| transform.translation.is_some()) {
            self.preview_focus.focus(window, cx);
        }
        let watch = drag.token.clone();
        drag._activation = Some(cx.observe_window_activation(window, move |studio, window, cx| {
            if !window.is_window_active() && same_drag(studio.visual.drag.as_ref(), Some(&watch)) {
                studio.visual.cancel_drag();
                cx.notify();
            }
        }));
        self.visual.drag = Some(drag);
        cx.notify();
    }

    fn visual_drag_valid(&self, token: &Rc<()>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(drag) = self.visual.drag.as_ref().filter(|drag| Rc::ptr_eq(&drag.token, token)) else { return false; };
        self.visual_current(&drag.mount, &drag.identity, Some(drag.revision), window, cx)
            && drag_current(drag, &self.mount, &self.identity, Some(drag.revision))
            && self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                .is_some_and(|scene| drag_source_current(drag, scene, &self.visual.selected))
    }

    fn move_visual_drag(&mut self, token: &Rc<()>, event: &gpui::MouseMoveEvent, map: CanvasMapping, window: &mut Window, cx: &mut Context<Self>) {
        if !same_drag(self.visual.drag.as_ref(), Some(token)) { return; }
        let live_map = CanvasMapping { center: self.visual.center, zoom: self.visual.zoom, ..map };
        if event.pressed_button != Some(MouseButton::Left) || !self.visual_drag_valid(token, window, cx)
            || self.visual.drag.as_ref().is_some_and(|drag| !drag_mapping_current(drag, live_map))
        {
            self.visual.cancel_drag();
        } else if let Some(drag) = self.visual.drag.as_mut() {
            let scene = self.document.as_ref().and_then(DiagramDocumentController::visual_scene);
            update_drag_pointer(drag, scene, map, point(event.position));
        }
        cx.notify();
    }

    fn finish_visual_drag(&mut self, token: &Rc<()>, event: &gpui::MouseUpEvent, map: CanvasMapping, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left || !same_drag(self.visual.drag.as_ref(), Some(token)) { return; }
        let valid = self.visual_drag_valid(token, window, cx);
        let Some(mut drag) = self.visual.drag.take() else { return; };
        let live_map = CanvasMapping { center: self.visual.center, zoom: self.visual.zoom, ..map };
        if valid && drag_mapping_current(&drag, live_map) {
            let scene = self.document.as_ref().and_then(DiagramDocumentController::visual_scene);
            update_drag_pointer(&mut drag, scene, map, point(event.position));
            let valid_preview = self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                .is_some_and(|scene| drag_preview(scene, &drag).is_some());
            if valid_preview {
                if let Some(objects) = drag_objects(&drag) {
                    let operations: Vec<_> = objects.into_iter().map(VisualOperation::ReplaceObject).collect();
                    if let Some(document) = self.document.as_mut() {
                        if let Err(error) = document.apply_visual_transaction(&operations) { self.message = Some(error.to_string()); }
                    }
                }
            }
        }
        self.publish_viewer(cx);
        cx.notify();
    }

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
            properties.orientation.is_some_and(SwimlaneOrientationDraft::is_dirty)
                || properties.endpoints.is_some_and(ConnectorEndpointDraft::is_dirty)
                || properties.appearance.initial != properties.appearance.current
                || properties.fields.iter().zip(&properties.initial).any(|(field, initial)| {
                let field = field.read(cx);
                property_changed(field.value().as_str(), initial, field.has_active_composition())
            })
        })
    }

    pub(super) fn settle_visual_properties(&mut self, cx: &mut Context<Self>) -> bool {
        if self.visual.connector_tool_active() { return false; }
        if self.visual.inline.is_some() {
            self.message = Some("Finish or cancel the inline label first.".into());
            cx.notify();
            return false;
        }
        if self.visual.properties.is_some() {
            if !self.visual_properties_dirty(cx) {
                self.visual.properties = None;
                return true;
            }
            self.message = Some("Apply or cancel object properties first.".into());
            cx.notify();
            return false;
        }
        true
    }

    fn open_inline_label(&mut self, object: VisualObject, map: CanvasMapping, window: &mut Window, cx: &mut Context<Self>) {
        let Some(revision) = self.document.as_ref().and_then(DiagramDocumentController::visual_revision) else { return; };
        let Some(rect) = inline_label_rect(&object, map) else { return; };
        let mut style = object.style.clone();
        style.fill = VisualColor::rgba(0, 0, 0, 0);
        style.border_width = 0.;
        let label = object.owned_label.clone().unwrap_or(VisualOwnedLabel { text: String::new(), style });
        let field = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 6));
        field.update(cx, |field, cx| field.set_value(label.text.clone(), window, cx));
        let focus = field.focus_handle(cx);
        let token = Rc::new(());
        let watch = token.clone();
        let blur = cx.on_focus_out(&focus, window, move |studio, _, window, cx| {
            if studio.visual.inline.as_ref().is_some_and(|d| Rc::ptr_eq(&d.token, &watch)) {
                studio.finish_inline_label(false, window, cx);
            }
        });
        self.visual.selected = BTreeSet::from([object.id]);
        self.visual.set_primary(Some(object.id));
        self.visual.inline = Some(InlineLabel { token, mount: self.mount.clone(), identity: self.identity.clone(),
            revision, original: object, label, field, rect: Some(rect), _blur: Some(blur) });
        focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn inline_label_active(&self) -> bool { self.visual.inline.is_some() }

    fn finish_inline_label(&mut self, cancel: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.visual.inline.as_ref() else { return; };
        if !self.visual_current(&draft.mount, &draft.identity, Some(draft.revision), window, cx)
            || !inline_source_current(&draft.mount, &draft.identity, draft.revision, &draft.original,
                &self.mount, &self.identity, self.document.as_ref().and_then(DiagramDocumentController::visual_revision),
                &self.visual.selected, self.visual.primary, self.document.as_ref().and_then(DiagramDocumentController::visual_scene)) { return; }
        let field = draft.field.read(cx);
        if field.has_active_composition() { return; }
        let text = field.value().to_string();
        if !cancel && inline_replacement(&draft.original, &draft.label, &text).is_err() {
            self.message = Some("The label exceeds the text byte limit.".into());
            draft.field.focus_handle(cx).focus(window, cx);
            cx.notify(); return;
        }
        let draft = self.visual.inline.take().unwrap();
        if !cancel && let Ok(Some(object)) = inline_replacement(&draft.original, &draft.label, &text) {
            self.visual_apply(&[VisualOperation::ReplaceObject(object)], cx);
        }
        cx.notify();
    }

    pub(super) fn inline_label_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(draft) = self.visual.inline.as_ref() else { return false; };
        if !draft.field.focus_handle(cx).is_focused(window) { return false; }
        let modifiers = event.keystroke.modifiers;
        let modified = modifiers.shift || modifiers.control || modifiers.platform || modifiers.alt || modifiers.function;
        if let Some(cancel) = inline_label_decision(&event.keystroke.key, modified, draft.field.read(cx).has_active_composition()) {
            self.finish_inline_label(cancel, window, cx);
            window.prevent_default();
            cx.stop_propagation();
        }
        // Focused text input owns the remaining keys, including editing shortcuts and IME.
        true
    }

    fn inline_label_view(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let draft = self.visual.inline.as_ref()?;
        let rect = draft.rect?;
        let bounds = self.visual.bounds.get()?;
        let x = rect.min.x - f64::from(bounds.origin.x.as_f32());
        let y = rect.min.y - f64::from(bounds.origin.y.as_f32());
        let _ = cx;
        Some(div().absolute().left(px(x as f32)).top(px(y as f32)).w(px(rect.width() as f32))
            .h(px(rect.height() as f32)).child(Textarea::new(&draft.field).h_full()))
    }

    pub(super) fn rebind_visual_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(properties) = self.visual.properties.as_ref() else { return; };
        let id = properties.id;
        let revision = properties.revision;
        let initial = properties.initial.clone();
        let orientation = properties.orientation;
        let endpoints = properties.endpoints;
        let appearance = properties.appearance.clone();
        let values: Vec<_> = properties.fields.iter().map(|field| field.read(cx).value()).collect();
        self.open_visual_properties(id, window, cx);
        if let Some(properties) = self.visual.properties.as_mut().filter(|p| p.id == id && p.revision == revision) {
            properties.initial = initial;
            properties.orientation = orientation;
            properties.endpoints = endpoints;
            properties.appearance = appearance;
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

    fn connector_endpoint_controls(&self, properties: &Properties, endpoints: ConnectorEndpointDraft, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let targets = self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
            .map(|scene| scene.objects.iter().filter(|object| !matches!(object.kind, VisualObjectKind::Connector { .. }))
                .map(|object| (object.id, object_picker_label(object))).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut controls = div().flex().flex_wrap().gap_1();
        for (index, end, object_menu, anchor_menu) in [
            (0, "From", super::popup_jump::Menu::VisualFromObject, super::popup_jump::Menu::VisualFromAnchor),
            (1, "To", super::popup_jump::Menu::VisualToObject, super::popup_jump::Menu::VisualToAnchor),
        ] {
            let endpoint = endpoints.current[index];
            let object_rows = targets.iter().map(|(id, label)| {
                (VisualConnectorEndpoint { object_id: *id, ..endpoint }, label.clone())
            }).collect();
            let anchor_rows = CONNECTOR_ANCHORS.iter().map(|(anchor, label)| {
                (VisualConnectorEndpoint { anchor: *anchor, ..endpoint }, (*label).to_owned())
            }).collect();
            let caption = targets.iter().find(|(id, _)| *id == endpoint.object_id)
                .map_or_else(|| format!("Missing #{}", endpoint.object_id.get()), |(_, label)| label.clone());
            let object_label = format!("{end} object: {caption}");
            let anchor = CONNECTOR_ANCHORS.iter().find(|(anchor, _)| *anchor == endpoint.anchor)
                .map_or("Unknown", |(_, label)| *label);
            let anchor_label = format!("{end} anchor: {anchor}");
            for (id, label, rows) in [(object_menu, object_label, object_rows), (anchor_menu, anchor_label, anchor_rows)] {
                controls = controls.child(self.connector_endpoint_picker(properties, index, endpoint, id, label, rows, locked, cx));
            }
        }
        controls
    }

    fn connector_endpoint_picker(&self, properties: &Properties, index: usize, expected: VisualConnectorEndpoint,
        menu: super::popup_jump::Menu, label: String, rows: Vec<(VisualConnectorEndpoint, String)>, locked: bool, cx: &Context<Self>,
    ) -> impl IntoElement {
        let disabled = locked || rows.is_empty();
        let items = rows.into_iter().map(|(choice, label)| {
            self.visual_menu_item(Some(properties.revision), VisualMenuAction::Endpoint {
                object: properties.id, token: properties.token.clone(), index, expected, choice,
            }, label, expected == choice)
        }).collect();
        self.diagram_picker_button(menu, label, items, disabled, cx)
    }

    fn visual_field_picker(&self, properties: &Properties, index: usize, menu: super::popup_jump::Menu,
        caption: &str, choices: &[(&'static str, &'static str)], locked: bool, cx: &Context<Self>,
    ) -> AnyElement {
        let Some(field) = properties.fields.get(index) else { return div().into_any_element(); };
        let current = field.read(cx).value().to_string();
        let items = choices.iter().map(|(value, label)| {
            self.visual_menu_item(Some(properties.revision), VisualMenuAction::Field {
                object: properties.id, token: properties.token.clone(), index, expected: current.clone(), value: *value,
            }, *label, current.trim().eq_ignore_ascii_case(value))
        }).collect();
        self.diagram_picker_button(menu, format!("{caption}: {current}"), items, locked, cx)
    }

    fn visual_property_choices(&self, properties: &Properties, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        use super::popup_jump::Menu;
        let mut controls = div().flex().flex_wrap().gap_1();
        let Some(scene) = self.document.as_ref().and_then(DiagramDocumentController::visual_scene) else { return controls; };
        let Some(object) = scene.objects.iter().find(|object| object.id == properties.id) else { return controls; };
        let appearance = &properties.appearance.current;
        let appearance_item = |choice, label: String, checked| {
            self.visual_menu_item(Some(properties.revision), VisualMenuAction::Appearance {
                object: properties.id, token: properties.token.clone(), expected: appearance.clone(), choice,
            }, label, checked)
        };
        if let Some(layer) = scene.layers.iter().find(|layer| layer.id == appearance.layer) {
            let items = scene.layers.iter().map(|candidate| {
                appearance_item(AppearanceChoice::Layer(candidate.id), candidate.name.clone(), candidate.id == appearance.layer)
            }).collect();
            controls = controls.child(self.diagram_picker_button(Menu::VisualLayer, format!("Layer: {}", layer.name), items, locked, cx));
        }
        if matches!(object.kind, VisualObjectKind::Primitive { .. } | VisualObjectKind::ImageReference { .. } | VisualObjectKind::Connector { .. }) {
            let items = [
                (VisualLineStyle::Solid, "Solid"), (VisualLineStyle::Dashed, "Dashed"), (VisualLineStyle::Dotted, "Dotted"),
            ].into_iter().map(|(line, label)| appearance_item(AppearanceChoice::Line(line), label.to_owned(), line == appearance.line)).collect();
            let line = match appearance.line { VisualLineStyle::Solid => "Solid", VisualLineStyle::Dashed => "Dashed", VisualLineStyle::Dotted => "Dotted" };
            controls = controls.child(self.diagram_picker_button(Menu::VisualLine, format!("Line style: {line}"), items, locked, cx));
        }
        if matches!(object.kind, VisualObjectKind::Text { .. } | VisualObjectKind::Connector { .. }) {
            let items = [("sans-serif", "Sans serif"), ("monospace", "Monospace")].into_iter().map(|(font, label)| {
                appearance_item(AppearanceChoice::Font(font), label.to_owned(), appearance.font.eq_ignore_ascii_case(font))
            }).collect();
            controls = controls.child(self.diagram_picker_button(Menu::VisualFont, format!("Font: {}", appearance.font), items, locked, cx));
        }
        if let Some(current) = appearance.label_font.as_ref() {
            let items = [("sans-serif", "Sans serif"), ("monospace", "Monospace")].into_iter().map(|(font, label)| {
                appearance_item(AppearanceChoice::LabelFont(font), label.to_owned(), current.eq_ignore_ascii_case(font))
            }).collect();
            controls = controls.child(self.diagram_picker_button(Menu::VisualLabelFont, format!("Label font: {current}"), items, locked, cx));
        }
        if properties.endpoints.is_some() {
            controls = controls.child(self.visual_field_picker(properties, 10, Menu::VisualRoute, "Route",
                &[("straight", "Straight"), ("elbow", "Elbow"), ("curved", "Curved")], locked, cx));
            controls = controls.child(self.visual_field_picker(properties, 11, Menu::VisualDirection, "Arrows",
                &[("none", "None"), ("forward", "Forward"), ("reverse", "Reverse"), ("both", "Both")], locked, cx));
        }
        controls
    }

    fn visual_properties_view(&self, locked: bool, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let properties = self.visual.properties.as_ref()?;
        let mut form = div().flex().flex_col().gap_1().child(Label::new("Object properties"));
        let labels = ["X", "Y", "Width", "Height", "Rotation", "Fill #RRGGBBAA", "Border #RRGGBBAA", if properties.id == TITLE_OBJECT_ID { "Title" } else { "Text / label" }, "Border width", "Opacity", "Route (straight / elbow / curved)", "Arrows (none / forward / reverse / both)"];
        let order: Vec<usize> = if properties.id == TITLE_OBJECT_ID {
            std::iter::once(7).chain((0..properties.fields.len()).filter(|index| *index != 7)).collect()
        } else { (0..properties.fields.len()).collect() };
        for index in order.into_iter().filter(|index| *index < 10) {
            let label = labels[index];
            let field = &properties.fields[index];
            form = form.child(div().id(("diagram-visual-property-row", index)).flex().gap_1()
                .child(Label::new(label).id("diagram-visual-property-label")).child(Textarea::new(field).disabled(locked)));
        }
        let id = properties.id;
        let revision = properties.revision;
        let token = properties.token.clone();
        let cancel_token = token.clone();
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        if let Some(endpoints) = properties.endpoints {
            form = form.child(self.connector_endpoint_controls(properties, endpoints, locked, cx));
        }
        form = form.child(self.visual_property_choices(properties, locked, cx));
        if let Some(orientation) = properties.orientation {
            let items = [VisualSwimlaneOrientation::Horizontal, VisualSwimlaneOrientation::Vertical].into_iter().map(|choice| {
                self.visual_menu_item(Some(revision), VisualMenuAction::Orientation {
                    object: id, token: token.clone(), expected: orientation.current, choice,
                }, swimlane_orientation_label(choice), orientation.current == choice)
            }).collect();
            form = form.child(self.diagram_picker_button(super::popup_jump::Menu::VisualOrientation,
                format!("Lane orientation: {}", swimlane_orientation_label(orientation.current)), items, locked, cx));
        }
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

    fn visual_apply(&mut self, operations: &[VisualOperation], cx: &mut Context<Self>) {
        self.visual.cancel_drag();
        if let Some(document) = self.document.as_mut() {
            match document.apply_visual_transaction(operations) {
                Ok(outcome) => {
                    self.visual.properties = None;
                    if let Some(preset) = outcome.created_presets.last().copied() { self.visual.selected_preset = Some(preset); }
                    if !outcome.created_objects.is_empty() {
                        self.visual.set_primary(outcome.created_objects.last().copied());
                        self.visual.selected = outcome.created_objects.into_iter().collect();
                    }
                    self.message = None;
                }
                Err(error) => self.message = Some(error.to_string()),
            }
        }
        self.publish_viewer(cx);
    }

    pub(super) fn open_visual_properties(&mut self, id: VisualObjectId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document.as_ref() else { return; };
        let Some(revision) = document.visual_revision() else { return; };
        let Some(object) = document.visual_scene().and_then(|scene| scene.objects.iter().find(|object| object.id == id)) else { return; };
        let transform = object.transform;
        let orientation = match &object.kind {
            VisualObjectKind::Swimlane { orientation, .. } => Some(SwimlaneOrientationDraft { initial: *orientation, current: *orientation }),
            _ => None,
        };
        let endpoints = match &object.kind {
            VisualObjectKind::Connector { connector } => {
                let pair = [connector.from, connector.to];
                Some(ConnectorEndpointDraft { initial: pair, current: pair })
            }
            _ => None,
        };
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
        let appearance = VisualAppearance::from_object(object);
        let appearance = VisualAppearanceDraft { initial: appearance.clone(), current: appearance };
        self.visual.properties = Some(Properties { token: Rc::new(()), id, revision, fields, initial: values, orientation, endpoints, appearance });
    }

    fn visual_menu_item(&self, revision: Option<u64>, action: VisualMenuAction, label: impl Into<String>, checked: bool) -> super::popup_jump::Item {
        let choice = VisualMenuChoice { mount: self.mount.clone(), identity: self.identity.clone(), revision, action };
        super::popup_jump::Item::action(label, super::popup_jump::Command::Visual(choice), true, checked)
    }

    pub(super) fn apply_visual_menu_choice(&mut self, choice: VisualMenuChoice, window: &mut Window, cx: &mut Context<Self>) {
        let VisualMenuChoice { mount, identity, revision, action } = choice;
        if window.has_active_prompt() || !self.visual_current(&mount, &identity, revision, window, cx) {
            return;
        }
        match action {
            VisualMenuAction::Object { id, selection, primary } => {
                if self.visual.template_interaction_blocked() || self.visual.selected != selection || self.visual.primary != primary
                    || !self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                        .is_some_and(|scene| scene.objects.iter().any(|object| object.id == id))
                { return; }
                self.visual.selected = BTreeSet::from([id]);
                self.visual.set_primary(Some(id));
                self.reveal_visual_properties(id, window, cx);
            }
            VisualMenuAction::Preset { id, expected } => {
                if self.visual.selected_preset != expected || self.visual.drag.is_some() || !self.settle_visual_properties(cx)
                    || !self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                        .is_some_and(|scene| scene.presets.iter().any(|preset| preset.id == id))
                { return; }
                self.visual.selected_preset = Some(id);
            }
            VisualMenuAction::Frame(request) => {
                if self.current_frame_operation(&request, window, cx).is_none() { return; }
                self.visual.frame_target = Some(request);
            }
            VisualMenuAction::Endpoint { object, token, index, expected, choice } => {
                if index >= 2 || !self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                    .is_some_and(|scene| connector_endpoint_target_exists(scene, choice.object_id)) { return; }
                let Some(draft) = self.visual.properties.as_mut().filter(|draft| {
                    draft.id == object && Some(draft.revision) == revision
                        && Rc::ptr_eq(&draft.token, &token)
                }).and_then(|draft| draft.endpoints.as_mut()) else { return; };
                if draft.current[index] != expected { return; }
                draft.current[index] = choice;
            }
            VisualMenuAction::Orientation { object, token, expected, choice } => {
                let Some(draft) = self.visual.properties.as_mut().filter(|draft| {
                    draft.id == object && Some(draft.revision) == revision && Rc::ptr_eq(&draft.token, &token)
                }).and_then(|draft| draft.orientation.as_mut()) else { return; };
                if draft.current != expected { return; }
                draft.current = choice;
            }
            VisualMenuAction::Field { object, token, index, expected, value } => {
                let Some(field) = self.visual.properties.as_ref().filter(|draft| {
                    draft.id == object && Some(draft.revision) == revision && Rc::ptr_eq(&draft.token, &token)
                }).and_then(|draft| draft.fields.get(index)).cloned() else { return; };
                if field.read(cx).has_active_composition() || field.read(cx).value().as_str() != expected { return; }
                field.update(cx, |field, cx| field.set_value(value, window, cx));
            }
            VisualMenuAction::Appearance { object, token, expected, choice: appearance } => {
                if let AppearanceChoice::Layer(id) = appearance
                    && !self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                        .is_some_and(|scene| scene.layers.iter().any(|layer| layer.id == id))
                { return; }
                let Some(draft) = self.visual.properties.as_mut().filter(|draft| {
                    draft.id == object && Some(draft.revision) == revision && Rc::ptr_eq(&draft.token, &token)
                        && draft.appearance.current == expected
                }) else { return; };
                match appearance {
                    AppearanceChoice::Layer(id) => draft.appearance.current.layer = id,
                    AppearanceChoice::Font(font) => draft.appearance.current.font = font.to_owned(),
                    AppearanceChoice::Line(line) => draft.appearance.current.line = line,
                    AppearanceChoice::LabelFont(font) => {
                        let Some(current) = draft.appearance.current.label_font.as_mut() else { return; };
                        *current = font.to_owned();
                    }
                }
            }
        }
        cx.notify();
    }

    fn current_frame_operation(&self, request: &FrameMembershipRequest, window: &mut Window, cx: &mut Context<Self>) -> Option<VisualOperation> {
        if window.has_active_prompt()
            || !self.visual_current(&request.mount, &request.identity, request.revision, window, cx)
            || self.visual.template_interaction_blocked()
            || self.visual.primary != Some(request.child)
            || self.visual.selected != BTreeSet::from([request.child])
        {
            return None;
        }
        let scene = self.document.as_ref()?.visual_scene()?;
        frame_membership_operation(scene, request.child, request.original, request.target)
    }

    fn visual_frame_membership(&self, locked: bool, mount: &utility_mount::MountReceipt, identity: &RenderDocumentIdentity, revision: Option<u64>, cx: &Context<Self>) -> Option<impl IntoElement> {
        let child = self.visual.primary.filter(|id| self.visual.selected.len() == 1 && self.visual.selected.contains(id))?;
        let scene = self.document.as_ref()?.visual_scene()?;
        if child == TITLE_OBJECT_ID || scene.objects.iter().find(|object| object.id == child)
            .is_none_or(|object| matches!(object.kind, VisualObjectKind::Connector { .. }))
        {
            return None;
        }
        let original = scene.parent_by_child.get(&child).copied();
        let request = FrameMembershipRequest {
            mount: mount.clone(), identity: identity.clone(), revision, child, original, target: None,
        };
        let rows: Vec<_> = scene.objects.iter().filter(|object| {
            Some(object.id) != original
                && matches!(object.kind, VisualObjectKind::Container { .. } | VisualObjectKind::Swimlane { .. })
                && visual_frame_can_parent(scene, child, object.id)
        }).map(|object| (object.id, object_picker_label(object))).collect();
        let staged = self.visual.frame_target.as_ref().filter(|candidate| {
            candidate.mount.matches(mount) && candidate.identity == *identity && candidate.revision == revision
                && candidate.child == child && candidate.original == original
                && rows.iter().any(|(id, _)| Some(*id) == candidate.target)
        }).cloned();
        let label = original.map_or_else(|| "Frame: None".to_owned(), |id| format!("Frame: #{}", id.get()));
        let target_label = staged.as_ref().and_then(|candidate| candidate.target)
            .map_or_else(|| "Choose parent frame".to_owned(), |id| format!("Parent target: #{}", id.get()));
        let blocked = locked || self.visual.template_interaction_blocked();
        let selected_target = staged.as_ref().and_then(|candidate| candidate.target);
        let disabled = blocked || rows.is_empty();
        let items = rows.into_iter().map(|(id, label)| {
            let candidate = FrameMembershipRequest { target: Some(id), ..request.clone() };
            self.visual_menu_item(revision, VisualMenuAction::Frame(candidate), label, selected_target == Some(id))
        }).collect();
        let picker = self.diagram_picker_button(super::popup_jump::Menu::VisualFrame,
            target_label, items, disabled, cx);
        Some(div().flex().items_center().gap_1().child(label).child(picker)
            .child(Button::new("diagram-visual-frame-assign").label("Assign / reparent")
                .disabled(blocked || staged.is_none())
                .on_click(cx.listener(move |studio, _, window, cx| {
                    let Some(candidate) = staged.as_ref() else { return; };
                    if studio.visual.frame_target.as_ref().is_none_or(|current| {
                        !current.mount.matches(&candidate.mount) || current.identity != candidate.identity
                            || current.revision != candidate.revision || current.child != candidate.child
                            || current.original != candidate.original || current.target != candidate.target
                    }) { return; }
                    let Some(operation) = studio.current_frame_operation(candidate, window, cx) else { return; };
                    studio.visual.frame_target = None;
                    studio.visual_apply(&[operation], cx);
                    cx.notify();
                })))
            .child(Button::new("diagram-visual-frame-detach").label("Detach from frame")
                .disabled(blocked || original.is_none())
                .on_click(cx.listener(move |studio, _, window, cx| {
                    let Some(operation) = studio.current_frame_operation(&request, window, cx) else { return; };
                    studio.visual.frame_target = None;
                    studio.visual_apply(&[operation], cx);
                    cx.notify();
                }))))
    }

    fn visual_object_picker(&self, locked: bool, revision: Option<u64>, cx: &Context<Self>) -> impl IntoElement {
        let rows = self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
            .map(|scene| scene.objects.iter().map(|object| (object.id, object_picker_label(object))).collect::<Vec<_>>())
            .unwrap_or_default();
        let primary = self.visual.primary;
        let selection = self.visual.selected.clone();
        let label = primary.map_or_else(|| "Object: None".to_owned(), |id| format!("Object: #{}", id.get()));
        let disabled = locked || rows.is_empty() || self.visual.template_interaction_blocked();
        let items = rows.into_iter().map(|(id, label)| {
            self.visual_menu_item(revision, VisualMenuAction::Object { id, selection: selection.clone(), primary },
                label, primary == Some(id))
        }).collect();
        self.diagram_picker_button(super::popup_jump::Menu::VisualObject, label, items, disabled, cx)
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
        if properties.appearance.initial != VisualAppearance::from_object(&object) { return; }
        object.transform = VisualTransform {
            x: numbers[0], y: numbers[1], width: numbers[2], height: numbers[3], rotation_degrees: numbers[4],
        };
        object.style.fill = fill;
        object.style.border = border;
        object.style.border_width = border_width;
        object.style.opacity = opacity;
        match &mut object.kind {
            VisualObjectKind::Text { text } => *text = values[7].clone(),
            VisualObjectKind::Container { label } => *label = values[7].clone(),
            VisualObjectKind::Swimlane { orientation, label } => {
                if !properties.orientation.is_some_and(|draft| draft.apply(orientation)) { return; }
                *label = values[7].clone();
            }
            VisualObjectKind::Connector { connector } => {
                let Some(scene) = document.visual_scene() else { return; };
                if !properties.endpoints.is_some_and(|draft| draft.apply(connector, scene)) { return; }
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
        properties.appearance.current.apply(&mut object);
        let id = properties.id;
        self.visual_apply(&[VisualOperation::ReplaceObject(object)], cx);
        if self.visual.properties.is_none() && self.visual.primary == Some(id) {
            self.open_visual_properties(id, window, cx);
        }
        cx.notify();
    }

    fn visual_start_connector(&mut self, selection: &BTreeSet<VisualObjectId>, mount: &utility_mount::MountReceipt, identity: &RenderDocumentIdentity,
        revision: Option<u64>, mapping: Option<CanvasMapping>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.visual.template_interaction_blocked() || window.has_active_prompt() { return; }
        let Some(scene) = self.document.as_ref().and_then(DiagramDocumentController::visual_scene) else { return; };
        if let Some(draft) = connector_draft(scene, selection) {
            self.visual_apply(&[VisualOperation::AddObject(draft)], cx);
        } else if let Some(mapping) = mapping {
            let activation = cx.observe_window_activation(window, |studio, window, cx| {
                if !window.is_window_active() && studio.visual.cancel_connector_tool() { cx.notify(); }
            });
            self.visual.connector_tool = Some(ConnectorTool {
                mount: mount.clone(), identity: identity.clone(), revision, mapping,
                press: None, source: None, hover: None, _activation: activation,
            });
            self.focus.focus(window, cx);
        }
    }

    fn update_connector_tool(&mut self, map: CanvasMapping, mount: &utility_mount::MountReceipt, identity: &RenderDocumentIdentity, revision: Option<u64>,
        projection: Option<&VisualSceneProjection>, minimap_frame: Option<SceneRect>, screen: ScenePoint, release: bool, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(tool) = self.visual.connector_tool.as_ref() else { return false; };
        if !tool.mount.matches(mount) || tool.identity != *identity || tool.revision != revision { return false; }
        if window.has_active_prompt() || tool.mapping != map || self.visual.center != map.center || self.visual.zoom != map.zoom
            || !self.visual_current(&tool.mount, &tool.identity, tool.revision, window, cx)
        {
            self.visual.cancel_connector_tool();
            cx.notify();
            return true;
        }
        let Some(scene) = self.document.as_ref().and_then(DiagramDocumentController::visual_scene) else { return true; };
        let target = projection.and_then(|projection| connector_tool_target(scene, projection, map, minimap_frame, screen));
        let source = tool.source;
        let source_valid = source.is_none_or(|source| connector_endpoint_target_exists(scene, source.object_id));
        let Some(tool) = self.visual.connector_tool.as_mut() else { return true; };
        if !release {
            if tool.press.is_some_and(|press| !connector_tool_click(press, screen)) {
                tool.press = None;
            }
            if tool.hover != target {
                tool.hover = target;
                cx.notify();
            }
            return true;
        }
        let Some(press) = tool.press.take() else { return true; };
        if !connector_tool_click(press, screen) { return true; }
        let Some(target) = target else { return true; };
        if let Some(source) = source {
            self.visual.cancel_connector_tool();
            if source_valid { self.visual_apply(&[VisualOperation::AddObject(connector_endpoint_draft(source, target))], cx); }
        } else {
            tool.source = Some(target);
        }
        cx.notify();
        true
    }

    fn visual_group_selected(&mut self, selection: &BTreeSet<VisualObjectId>, cx: &mut Context<Self>) {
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
        self.visual_apply(&[VisualOperation::Group { frame, members: membership.roots }], cx);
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
                self.visual.set_primary(outcome.created_objects.last().copied());
                self.visual.selected = outcome.created_objects.into_iter().collect();
                self.message = None;
            }
            Err(error) => self.message = Some(error.to_string()),
        }
        self.publish_viewer(cx);
        cx.notify();
    }

    pub(super) fn visual_canvas_view(&mut self, locked: bool, split_layout: super::source_split::Layout,
        frame: super::source_split_view::Frame, cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.visual.retire_keyboard_frame();
        self.hydrate_visual_assets(cx);
        if let Some(scene) = self.document.as_ref().and_then(DiagramDocumentController::visual_scene) {
            self.visual.selected_preset = current_preset(scene, self.visual.selected_preset);
        }
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        let revision = self.document.as_ref().and_then(DiagramDocumentController::visual_revision);
        if self.visual.minimap.as_ref().is_some_and(|drag| !drag.mount.is_current()
            || !drag.mount.matches(&mount) || drag.identity != identity || Some(drag.revision) != revision) {
            self.visual.minimap = None;
        }
        if self.visual.marquee.as_ref().is_some_and(|drag| !drag.mount.is_current() || !drag.mount.matches(&mount)
            || drag.identity != identity || Some(drag.revision) != revision || drag.initial != self.visual.selected || drag.initial_primary != self.visual.primary) {
            self.visual.marquee = None;
        }
        if self.visual.drag.as_ref().is_some_and(|drag| {
            !drag_current(drag, &mount, &identity, revision)
                || !self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                    .is_some_and(|scene| drag_source_current(drag, scene, &self.visual.selected))
        }) {
            self.visual.cancel_drag();
        }
        let mut scene = self.document.as_ref().and_then(DiagramDocumentController::visual_scene).cloned();
        let mut translation_paint = None;
        if let (Some(base), Some(drag)) = (&scene, &self.visual.drag) {
            if drag_current(drag, &mount, &identity, revision)
                && drag_source_current(drag, base, &self.visual.selected) {
                if let Some(preview) = drag_preview(base, drag) {
                    if let Some(transform) = &drag.transform && let Some(snap) = &transform.translation {
                        translation_paint = scene.take().map(|base| (transform.mapping, snap.guides.clone(), base));
                    }
                    scene = Some(preview);
                }
            }
        }
        let selected = self.visual.selected.clone();
        let target = self.visual.drag.as_ref().and_then(|drag| drag.endpoint.as_ref()).and_then(|endpoint| endpoint.target)
            .or_else(|| self.visual.connector_tool.as_ref().and_then(|tool| tool.hover.or(tool.source)));
        let down_selected = selected.clone();
        let scene = Arc::new(scene);
        let bounds = self.visual.bounds.clone();
        let keyboard_frame = self.visual.keyboard_frame.clone();
        let keyboard_mount = mount.clone();
        let keyboard_identity = identity.clone();
        let keyboard_native = self.native;
        let center = self.visual.center;
        let zoom = self.visual.zoom;
        let fit_pending = self.visual.fit_pending.clone();
        let capture = self.visual.marquee.as_ref().map(|drag| drag.capture.clone())
            .or_else(|| self.visual.minimap.as_ref().map(|drag| drag.drag.capture.clone()))
            .or_else(|| self.visual.drag.as_ref().map(|drag| drag.capture.clone()))
            .unwrap_or_else(|| Rc::new(Cell::new(false)));
        let paint_capture = capture.clone();
        let paint_mount = mount.clone();
        let paint_identity = identity.clone();
        let paint_bounds = bounds.clone();
        let painted_bounds = Rc::new(Cell::new(None));
        let render_bounds = painted_bounds.clone();
        let painted = scene.clone();
        let marquee_paint = self.visual.marquee.as_ref().filter(|d| d.moved).map(|d| (d.start, d.end));
        let images = self.visual.assets.images.clone();
        let drag_view = cx.weak_entity();
        let inline_token = self.visual.inline.as_ref().map(|draft| draft.token.clone());
        let translation_token = self.visual.drag.as_ref().filter(|drag| {
            drag.transform.as_ref().is_some_and(|transform| transform.translation.is_some())
        }).map(|drag| drag.token.clone());
        let canvas = gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
            let visible = bounds.intersect(&window.content_mask().bounds);
            let tool_mapping = minimap_mapping(bounds, visible, center, zoom);
            let (paint_scene_source, translation_guides) = match translation_paint.as_ref() {
                Some((map, _, base)) if *map != tool_mapping => (Some(base), &[][..]),
                Some((_, guides, _)) => (painted.as_ref().as_ref(), guides.as_slice()),
                None => (painted.as_ref().as_ref(), &[][..]),
            };
            let projection = paint_scene_source.and_then(|scene| project_visual_scene(scene).ok()).map(Arc::new);
            let fit_content = projection.as_ref().and_then(|projection| projection.bounds);
            let fit_pending = fit_pending.clone();
            let fit_mount = paint_mount.clone();
            let minimap = projection.as_deref().and_then(|projection| minimap_layout(projection, tool_mapping));
            *keyboard_frame.borrow_mut() = revision.filter(|_| projection.is_some()).map(|revision| VisualKeyboardFrame {
                mount: keyboard_mount.clone(), host: window.window_handle().window_id(), native: keyboard_native,
                identity: keyboard_identity.clone(), revision, visible, minimap: minimap.as_ref().map(|layout| layout.frame),
            });
            let minimap_frame = minimap.as_ref().map(|layout| layout.frame);
            paint_bounds.set(Some(bounds));
            render_bounds.set(Some((bounds, visible)));
            let resize_view = drag_view.clone();
            let resize_capture = paint_capture.clone();
            window.defer(app, move |_, app| {
                let _ = resize_view.update(app, |studio, cx| {
                    if fit_mount.is_current() && studio.mount.matches(&fit_mount)
                        && Rc::ptr_eq(&studio.visual.fit_pending, &fit_pending) && fit_pending.get()
                        && studio.document.as_ref().and_then(DiagramDocumentController::visual_revision) == revision
                        && studio.visual.center == center && studio.visual.zoom == zoom
                        && let Some((fit_center, fit_zoom)) = fit_content.and_then(|content| fit_view(bounds, content))
                    {
                        fit_pending.set(false);
                        studio.visual.center = fit_center;
                        studio.visual.zoom = fit_zoom;
                        cx.notify();
                    }
                    if studio.visual.connector_tool.as_ref().is_some_and(|tool| tool.mapping != tool_mapping) {
                        studio.visual.cancel_connector_tool();
                        cx.notify();
                    }
                    if studio.visual.drag.as_ref().is_some_and(|drag| {
                        translation_token.as_ref().is_some_and(|token| Rc::ptr_eq(&drag.token, token))
                            && !drag_mapping_current(drag, tool_mapping)
                    }) {
                        studio.visual.cancel_canvas_drag();
                        cx.notify();
                    }
                    if studio.visual.minimap.as_ref().is_some_and(|d| Rc::ptr_eq(&d.drag.capture, &resize_capture) && (d.bounds != bounds || d.visible != visible)) {
                        studio.visual.minimap = None;
                        cx.notify();
                    }
                    if studio.visual.marquee.as_ref().is_some_and(|d| Rc::ptr_eq(&d.capture, &resize_capture) && (d.bounds != bounds || d.visible != visible)) {
                        studio.visual.marquee = None; cx.notify();
                    }
                    if let Some(draft) = studio.visual.inline.as_mut().filter(|draft| inline_token.as_ref().is_some_and(|token| Rc::ptr_eq(&draft.token, token))) {
                        let rect = inline_label_rect(&draft.original, minimap_mapping(bounds, visible, center, zoom));
                        if draft.rect != rect { draft.rect = rect; cx.notify(); }
                    }
                });
            });
            // Register before mouse-down so a release before the next paint is observed.
            let view = drag_view.clone();
            let receipt = paint_capture.clone();
            let mount = paint_mount.clone();
            let identity = paint_identity.clone();
            let move_projection = projection.clone();
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    let _ = view.update(cx, |studio, cx| {
                        if captured_marquee_current(studio.visual.marquee.as_ref(), &receipt, &mount, &identity, revision, bounds, visible, &studio.visual.selected, studio.visual.primary) {
                            if event.pressed_button != Some(MouseButton::Left) || !studio.visual_current(&mount, &identity, revision, window, cx) {
                                studio.visual.marquee = None;
                            } else if let Some(drag) = &mut studio.visual.marquee { update_marquee(drag, point(event.position)); }
                            cx.notify(); return;
                        }
                        if captured_minimap_current(studio.visual.minimap.as_ref(), &receipt, &mount, &identity, revision, bounds, visible) {
                            if event.pressed_button != Some(MouseButton::Left) || !studio.visual_current(&mount, &identity, revision, window, cx) {
                                studio.visual.minimap = None;
                            } else if let Some(center) = studio.visual.minimap.as_ref().and_then(|drag| drag.drag.center_at(point(event.position))) {
                                studio.visual.center = center;
                            }
                            cx.notify();
                            return;
                        }
                        if studio.update_connector_tool(tool_mapping, &mount, &identity, revision, move_projection.as_deref(), minimap_frame, point(event.position), false, window, cx) { return; }
                        if let Some(token) = captured_drag_token(studio.visual.drag.as_ref(), &receipt, &mount, &identity, revision) {
                            studio.move_visual_drag(&token, event, tool_mapping, window, cx);
                        }
                    });
                }
            });
            let view = drag_view.clone();
            let receipt = paint_capture.clone();
            let mount = paint_mount.clone();
            let identity = paint_identity.clone();
            let release_projection = projection.clone();
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Left {
                    let _ = view.update(cx, |studio, cx| {
                        if captured_marquee_current(studio.visual.marquee.as_ref(), &receipt, &mount, &identity, revision, bounds, visible, &studio.visual.selected, studio.visual.primary) {
                            if studio.visual_current(&mount, &identity, revision, window, cx) {
                                if let Some(mut drag) = studio.visual.marquee.take() {
                                    update_marquee(&mut drag, point(event.position));
                                    studio.visual.selected = marquee_selection_result(&drag);
                                    studio.visual.set_primary(marquee_primary(&drag, &studio.visual.selected));
                                }
                            } else { studio.visual.marquee = None; }
                            cx.notify(); return;
                        }
                        if captured_minimap_current(studio.visual.minimap.as_ref(), &receipt, &mount, &identity, revision, bounds, visible) {
                            if studio.visual_current(&mount, &identity, revision, window, cx) {
                                if let Some(center) = studio.visual.minimap.as_ref().and_then(|drag| drag.drag.center_at(point(event.position))) { studio.visual.center = center; }
                            }
                            studio.visual.minimap = None;
                            cx.notify();
                            return;
                        }
                        if studio.update_connector_tool(tool_mapping, &mount, &identity, revision, release_projection.as_deref(), minimap_frame, point(event.position), true, window, cx) { return; }
                        if let Some(token) = captured_drag_token(studio.visual.drag.as_ref(), &receipt, &mount, &identity, revision) {
                            studio.finish_visual_drag(&token, event, tool_mapping, window, cx);
                        }
                    });
                }
            });
            let view = drag_view.clone();
            let receipt = paint_capture.clone();
            let mount = paint_mount.clone();
            let identity = paint_identity.clone();
            window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    let _ = view.update(cx, |studio, cx| {
                        if captured_marquee_current(studio.visual.marquee.as_ref(), &receipt, &mount, &identity, revision, bounds, visible, &studio.visual.selected, studio.visual.primary) {
                            studio.visual.marquee = None; cx.notify(); return;
                        }
                        if captured_minimap_current(studio.visual.minimap.as_ref(), &receipt, &mount, &identity, revision, bounds, visible) {
                            studio.visual.minimap = None;
                            cx.notify();
                            return;
                        }
                        if let Some(tool) = studio.visual.connector_tool.as_mut() {
                            tool.press = None;
                            tool.hover = None;
                            cx.notify();
                            return;
                        }
                        if captured_drag_token(studio.visual.drag.as_ref(), &receipt, &mount, &identity, revision).is_some() {
                            studio.visual.cancel_drag();
                            cx.notify();
                        }
                    });
                }
            });
            if let Some(scene) = paint_scene_source {
                let map = mapping(bounds, center, zoom);
                paint_scene(scene, &selected, target, &images, bounds, map, window, app);
                paint_translation_guides(translation_guides, tool_mapping, window);
                if let Some((start, end)) = marquee_paint { paint_marquee(start, end, window); }
                if let Some(layout) = minimap { paint_minimap(&layout, window); }
            }
        }).w_full().h_full();
        let down_mount = mount.clone();
        let down_identity = identity.clone();
        let down_bounds = painted_bounds.clone();
        let down_scene = scene.clone();
        let surface = div().id("diagram-visual-canvas").aria_label("Visual diagram canvas").track_focus(&self.preview_focus)
            .flex_1().min_h_0().w_full().child(canvas)
            .on_mouse_down(MouseButton::Left, cx.listener(move |studio, event: &MouseDownEvent, window, cx| {
                if let Some(draft) = studio.visual.inline.as_ref() {
                    if !draft.rect.is_some_and(|rect| rect.contains_point(point(event.position))) { studio.finish_inline_label(false, window, cx); }
                    return;
                }
                if !studio.visual_current(&down_mount, &down_identity, revision, window, cx) { return; }
                if !studio.visual.connector_tool_active() && !studio.settle_visual_properties(cx) { return; }
                if !studio.visual_current(&down_mount, &down_identity, revision, window, cx) { return; }
                let Some((bounds, visible)) = down_bounds.get() else { return; };
                if capture.get() { return; }
                if studio.visual.center != center || studio.visual.zoom != zoom { return; }
                let Some(scene) = down_scene.as_ref() else { return; };
                let Ok(projection) = project_visual_scene(scene) else { return; };
                if visible.contains(&event.position) { studio.preview_focus.focus(window, cx); }
                let map = mapping(bounds, center, zoom);
                let screen = point(event.position);
                if let Some(tool) = studio.visual.connector_tool.as_mut() {
                    let current = tool.mapping == minimap_mapping(bounds, visible, center, zoom);
                    if current {
                        if !minimap_layout(&projection, tool.mapping).is_some_and(|layout| layout.frame.contains_point(screen)) {
                            tool.press = Some(screen);
                            return;
                        }
                        tool.press = None;
                        tool.hover = None;
                    } else {
                        studio.visual.cancel_connector_tool();
                        cx.notify();
                    }
                }
                if let Some(layout) = minimap_layout(&projection, minimap_mapping(bounds, visible, center, zoom)).filter(|layout| layout.frame.contains_point(screen)) {
                    if studio.visual.drag.is_some() || studio.visual.minimap.is_some() { return; }
                    let Some(revision) = revision else { return; };
                    let Some(drag) = MinimapDrag::begin(layout, screen, studio.visual.center, capture.clone()) else { return; };
                    let Some(center) = drag.center_at(screen) else { return; };
                    capture.set(true);
                    let watch = capture.clone();
                    let activation = cx.observe_window_activation(window, move |studio, window, cx| {
                        if !window.is_window_active() && studio.visual.minimap.as_ref().is_some_and(|d| Rc::ptr_eq(&d.drag.capture, &watch)) {
                            studio.visual.minimap = None;
                            cx.notify();
                        }
                    });
                    studio.visual.fit_pending.set(false);
                    studio.visual.center = center;
                    studio.visual.minimap = Some(EditorMinimap { drag, mount: down_mount.clone(), identity: down_identity.clone(), revision, bounds, visible, _activation: Some(activation) });
                    cx.notify();
                    return;
                }
                if studio.visual.drag.is_some() {
                    studio.visual.cancel_drag();
                    cx.notify();
                    return;
                }
                if studio.document.as_ref().and_then(DiagramDocumentController::visual_scene) != Some(scene) { return; }
                if studio.visual.selected != down_selected { return; }
                if event.click_count == 2 && !studio.visual.minimap_active() {
                    let handles = visual_canvas_selection_handles(scene, &projection, &down_selected, projection.items.len(), map);
                    if let CanvasHit::Object(id) = visual_canvas_hit_test(&projection, projection.items.len(), &handles, map, screen, 9.)
                        && let Some(object) = scene.objects.iter().find(|object| object.id == id).cloned()
                    {
                        match inline_target(&object) {
                            InlineTarget::Label => {
                                studio.open_inline_label(object, minimap_mapping(bounds, visible, center, zoom), window, cx);
                                return;
                            }
                            InlineTarget::Properties => {
                                studio.visual.selected = BTreeSet::from([id]);
                                studio.visual.set_primary(Some(id));
                                studio.reveal_visual_properties(id, window, cx);
                                cx.notify();
                                return;
                            }
                            InlineTarget::Unsupported => {}
                        }
                    }
                }
                if studio.visual.selected == down_selected {
                    let handles = visual_canvas_selection_handles(scene, &projection, &down_selected, projection.items.len(), map);
                    let hit = visual_canvas_hit_test(&projection, projection.items.len(), &handles, map, screen, 8.0);
                    if let CanvasHit::Handle(CanvasHandleKind::ConnectorPoint { object_id, index }) = hit {
                        let Some(object) = scene.objects.iter().find(|object| object.id == object_id) else { return; };
                        let VisualObjectKind::Connector { connector } = &object.kind else { return; };
                        let Some(item) = projection.items.iter().find(|item| item.object_id == object_id) else { return; };
                        let Some(route) = multi_launcher::diagram::seed_manual_route(connector, item) else { return; };
                        let start = map.screen_to_world(screen);
                        studio.begin_visual_drag(Drag {
                            token: Rc::new(()), capture: capture.clone(), _activation: None, mount: down_mount.clone(),
                            identity: down_identity.clone(), revision: revision.unwrap(), start, current: start,
                            objects: vec![object.clone()], connector: Some(ConnectorPointDrag { index, route, mapping: map }), endpoint: None, transform: None,
                        }, window, cx);
                        return;
                    }
                    if let CanvasHit::Handle(CanvasHandleKind::ConnectorEndpoint { object_id, end }) = hit {
                        let Some(object) = scene.objects.iter().find(|object| object.id == object_id) else { return; };
                        studio.begin_visual_drag(Drag {
                            token: Rc::new(()), capture: capture.clone(), _activation: None, mount: down_mount.clone(),
                            identity: down_identity.clone(), revision: revision.unwrap(), start: map.screen_to_world(screen),
                            current: map.screen_to_world(screen), objects: vec![object.clone()], connector: None,
                            endpoint: Some(ConnectorEndpointDrag { end, mapping: map, projection: Arc::new(projection), target: None }), transform: None,
                        }, window, cx);
                        return;
                    }
                    if let CanvasHit::Handle(kind) = hit {
                        if let Some((mode, objects)) = transform_handle_mode(scene, &projection, &down_selected, kind) {
                            let start = map.screen_to_world(screen);
                            studio.begin_visual_drag(Drag {
                                token: Rc::new(()), capture: capture.clone(), _activation: None, mount: down_mount.clone(),
                                identity: down_identity.clone(), revision: revision.unwrap(), start, current: start, objects,
                                connector: None, endpoint: None,
                                transform: Some(TransformDrag { mode, mapping: map, selection: down_selected.clone(), translation: None }),
                            }, window, cx);
                            return;
                        }
                    }
                }
                studio.visual.cancel_drag();
                let hit = visual_canvas_hit_test(&projection, projection.items.len(), &[], map, screen, 9.0);
                if matches!(&hit, CanvasHit::Empty) {
                    let map = minimap_mapping(bounds, visible, center, zoom);
                    let Some(revision) = revision else { return; };
                    if !map.contains_screen_point(screen) { return; }
                    capture.set(true);
                    let watch = capture.clone();
                    let activation = cx.observe_window_activation(window, move |studio, window, cx| {
                        if !window.is_window_active() && studio.visual.marquee.as_ref().is_some_and(|d| Rc::ptr_eq(&d.capture, &watch)) {
                            studio.visual.marquee = None; cx.notify();
                        }
                    });
                    let extend = event.modifiers.shift || if cfg!(target_os = "macos") { event.modifiers.platform } else { event.modifiers.control };
                    studio.visual.marquee = Some(Marquee { capture: capture.clone(), mount: down_mount.clone(), identity: down_identity.clone(),
                        revision, bounds, visible, mapping: map, projection: Arc::new(projection), initial: studio.visual.selected.clone(), initial_primary: studio.visual.primary,
                        extend, start: screen, end: screen, moved: false, _activation: Some(activation) });
                    cx.notify(); return;
                }
                studio.visual.properties = None;
                if !event.modifiers.shift {
                    studio.visual.selected.clear();
                }
                if let CanvasHit::Object(id) = hit {
                    if event.modifiers.shift && studio.visual.selected.contains(&id) {
                        studio.visual.selected.remove(&id);
                        if studio.visual.primary == Some(id) {
                            studio.visual.set_primary(studio.visual.selected.last().copied());
                        }
                        cx.notify();
                        return;
                    }
                    studio.visual.selected.insert(id);
                    studio.visual.set_primary(Some(id));
                    let Some(membership) = multi_launcher::diagram::visual_canvas_resolve_membership(scene, &studio.visual.selected) else { return; };
                    let objects: Vec<_> = scene.objects.iter().filter(|object| membership.expanded.contains(&object.id)
                        && !matches!(object.kind, VisualObjectKind::Connector { .. })).cloned().collect();
                    if objects.is_empty() { cx.notify(); return; }
                    let map = minimap_mapping(bounds, visible, center, zoom);
                    let start = map.screen_to_world(screen);
                    let selection = studio.visual.selected.clone();
                    studio.begin_visual_drag(Drag {
                        token: Rc::new(()), capture: capture.clone(), _activation: None,
                        mount: down_mount.clone(), identity: down_identity.clone(), revision: revision.unwrap(),
                        start, current: start, objects, connector: None, endpoint: None,
                        transform: Some(TransformDrag {
                            mode: VisualTransformMode::Translate, mapping: map, selection,
                            translation: Some(TranslationSnap { base: Arc::new(projection), guides: Vec::new() }),
                        }),
                    }, window, cx);
                } else if !event.modifiers.shift {
                    studio.visual.set_primary(None);
                }
                cx.notify();
            }));
        let surface = surface.relative().when_some(self.inline_label_view(cx), |surface, label| surface.child(label));
        let mut tools = div().flex().flex_wrap().gap_1();
        tools = tools.when_some(self.visual_height_control(locked, cx), |tools, control| tools.child(control));
        tools = tools.child(Label::new(format!("{:.0}%", self.visual.zoom * 100.)).id("diagram-visual-zoom-readout"));
        let inspector = VisualInspectorReceipt { mount: mount.clone(), host: self.host.window_id(), native: self.native,
            identity: identity.clone(), revision, visibility: self.visual_inspector };
        tools = tools.child(Button::new("diagram-visual-toggle-properties")
            .label(if self.visual_inspector.is_open() { "Hide properties ▸" } else { "Show properties ◂" })
            .disabled(locked || !self.visual_inspector_ready(cx) || self.source_split_active())
            .on_click(cx.listener(move |studio, _, window, cx| studio.toggle_visual_inspector(&inspector, window, cx))));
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
                    if studio.visual.minimap_active() || studio.visual.inline.is_some() { return; }
                    studio.visual.fit_pending.set(false);
                    studio.visual.cancel_drag();
                    studio.visual.center.x += dx / studio.visual.zoom;
                    studio.visual.center.y += dy / studio.visual.zoom;
                    studio.visual.zoom = (studio.visual.zoom * factor).clamp(0.025, 8.0);
                    cx.notify();
                })));
        }
        let selection = self.visual.selected.clone();
        let primary = self.visual.primary;
        let layout = self.document.as_ref().and_then(DiagramDocumentController::visual_scene).and_then(|scene| {
            let membership = visual_canvas_resolve_membership(scene, &selection)?;
            if membership.roots.len() < 2 { return None; }
            let projection = project_visual_scene(scene).ok()?;
            visual_canvas_selection_bounds(scene, &projection, &selection, projection.items.len())?;
            Some((Arc::new(projection), membership.roots.len()))
        });
        let layout_locked = locked || self.visual.properties.is_some() || self.visual.drag.is_some();
        for (id, label, action, minimum) in [
            ("diagram-visual-align-left", "Align left", LayoutAction::Align(VisualAlign::Left), 2),
            ("diagram-visual-align-center-x", "Align center X", LayoutAction::Align(VisualAlign::HorizontalCenter), 2),
            ("diagram-visual-align-right", "Align right", LayoutAction::Align(VisualAlign::Right), 2),
            ("diagram-visual-align-top", "Align top", LayoutAction::Align(VisualAlign::Top), 2),
            ("diagram-visual-align-center-y", "Align center Y", LayoutAction::Align(VisualAlign::VerticalCenter), 2),
            ("diagram-visual-align-bottom", "Align bottom", LayoutAction::Align(VisualAlign::Bottom), 2),
            ("diagram-visual-distribute-horizontal", "Distribute horizontal", LayoutAction::Distribute(VisualDistribution::Horizontal), 3),
            ("diagram-visual-distribute-vertical", "Distribute vertical", LayoutAction::Distribute(VisualDistribution::Vertical), 3),
        ] {
            let enabled = !layout_locked && layout.as_ref().is_some_and(|(_, roots)| *roots >= minimum);
            let projection = layout.as_ref().map(|(projection, _)| projection.clone());
            let request = revision.map(|revision| LayoutRequest { revision, selection: selection.clone(), primary, action });
            let mount = mount.clone();
            let identity = identity.clone();
            tools = tools.child(Button::new(id).label(label).disabled(!enabled).on_click(cx.listener(move |studio, _, window, cx| {
                if window.has_active_prompt() || !studio.visual_current(&mount, &identity, revision, window, cx)
                    || studio.visual.drag.is_some() || !studio.settle_visual_properties(cx) { return; }
                let (Some(request), Some(projection), Some(document)) = (&request, &projection, studio.document.as_ref()) else { return; };
                if !request.current(document.visual_revision(), &studio.visual.selected, studio.visual.primary) { return; }
                let Some(scene) = document.visual_scene() else { return; };
                match request.operations(scene, projection) {
                    Some(operations) if operations.is_empty() => {}
                    Some(operations) => studio.visual_apply(&operations, cx),
                    None => studio.message = Some("Could not lay out the selected objects because their transformed outlines are unavailable or outside the supported range.".into()),
                }
                cx.notify();
            })));
        }
        tools = tools.child(self.visual_object_picker(locked, revision, cx))
            .when_some(self.visual_frame_membership(locked, &mount, &identity, revision, cx), |tools, menu| tools.child(menu));
        let presets = self.document.as_ref().and_then(DiagramDocumentController::visual_scene)
            .map(|scene| scene.presets.iter().map(|preset| (preset.id, preset.name.clone())).collect::<Vec<_>>()).unwrap_or_default();
        let selected_preset = self.visual.selected_preset;
        let can_create_preset = self.document.as_ref().and_then(DiagramDocumentController::visual_scene).is_some_and(|scene| {
            let count = selected_primitives(scene, &selection).len();
            count > 0 && count <= MAX_VISUAL_PRESET_COMPONENTS
        });
        let preset_locked = locked || self.visual.properties.is_some() || self.visual.drag.is_some();
        let create_mount = mount.clone();
        let create_identity = identity.clone();
        let create_request = revision.map(|revision| PresetRequest { revision, selection: selection.clone(), action: PresetAction::Create });
        tools = tools.child(Button::new("diagram-visual-create-preset").label("Create preset from selection")
            .disabled(preset_locked || !can_create_preset).on_click(cx.listener(move |studio, _, window, cx| {
                if !studio.visual_current(&create_mount, &create_identity, revision, window, cx)
                    || studio.visual.drag.is_some() || !studio.settle_visual_properties(cx) { return; }
                let (Some(request), Some(document)) = (&create_request, studio.document.as_ref()) else { return; };
                let Some(scene) = document.visual_scene() else { return; };
                if !request.current(scene, document.visual_revision(), &studio.visual.selected, studio.visual.selected_preset) { return; }
                match preset_draft(scene, &request.selection) {
                    Ok(preset) => studio.visual_apply(&[VisualOperation::AddPreset(preset)], cx),
                    Err(error) => studio.message = Some(error),
                }
                cx.notify();
            })));
        let preset_name = presets.iter().find(|(id, _)| Some(*id) == selected_preset)
            .map_or_else(|| "No preset".to_owned(), |(_, name)| name.clone());
        let preset_disabled = preset_locked || presets.is_empty();
        let items = presets.into_iter().map(|(id, name)| {
            self.visual_menu_item(revision, VisualMenuAction::Preset { id, expected: selected_preset },
                name, selected_preset == Some(id))
        }).collect();
        tools = tools.child(self.diagram_picker_button(super::popup_jump::Menu::VisualPreset,
            format!("Preset: {preset_name}"), items, preset_disabled, cx));
        let instance_mount = mount.clone();
        let instance_identity = identity.clone();
        let instance_request = revision.zip(selected_preset).map(|(revision, id)| PresetRequest {
            revision, selection: selection.clone(), action: PresetAction::Instance(id),
        });
        tools = tools.child(Button::new("diagram-visual-add-preset").label("Add preset instance")
            .disabled(preset_locked || selected_preset.is_none()).on_click(cx.listener(move |studio, _, window, cx| {
                if !studio.visual_current(&instance_mount, &instance_identity, revision, window, cx)
                    || studio.visual.drag.is_some() || !studio.settle_visual_properties(cx) { return; }
                let (Some(request), Some(document)) = (&instance_request, studio.document.as_ref()) else { return; };
                let Some(scene) = document.visual_scene() else { return; };
                if !request.current(scene, document.visual_revision(), &studio.visual.selected, studio.visual.selected_preset) { return; }
                let PresetAction::Instance(id) = request.action else { return; };
                let Some(draft) = preset_instance(scene, id) else { return; };
                studio.visual_apply(&[VisualOperation::AddObject(draft)], cx);
                cx.notify();
            })));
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
                        studio.visual_apply(&[intent.operation()], cx);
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
                            studio.visual_apply(&[request.intent.clone().operation()], cx);
                            cx.notify();
                        }
                    })));
            }
        }
        for (label, action, enabled) in [
            ("Add connector", 0, true),
            ("Group", 1, selection.len() >= 2),
            ("Ungroup", 2, selection.len() == 1),
            ("Properties", 3, selection.len() == 1),
            ("Delete selection", 4, !selection.is_empty()),
        ] {
            let mount = mount.clone();
            let identity = identity.clone();
            let selection = selection.clone();
            let painted_bounds = painted_bounds.clone();
            tools = tools.child(Button::new(label).label(label).disabled(locked || !enabled)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if !studio.visual_current(&mount, &identity, revision, window, cx)
                        || studio.visual.selected != selection { return; }
                    let existing = action == 3 && selection.first().is_some_and(|id| {
                        studio.visual.properties.as_ref().is_some_and(|draft| draft.id == *id && Some(draft.revision) == revision)
                    });
                    if !existing && !studio.settle_visual_properties(cx) { return; }
                    match action {
                        0 => {
                            let mapping = painted_bounds.get().map(|(bounds, visible)| minimap_mapping(bounds, visible, center, zoom));
                            studio.visual_start_connector(&selection, &mount, &identity, revision, mapping, window, cx);
                        }
                        1 => studio.visual_group_selected(&selection, cx),
                        2 => {
                            if let Some(id) = selection.first().copied() {
                                let is_frame = studio.document.as_ref().and_then(DiagramDocumentController::visual_scene)
                                    .and_then(|scene| scene.objects.iter().find(|object| object.id == id))
                                    .is_some_and(|object| matches!(object.kind, VisualObjectKind::Container { .. } | VisualObjectKind::Swimlane { .. }));
                                if is_frame { studio.visual_apply(&[VisualOperation::Ungroup(id)], cx); }
                            }
                        }
                        3 => { if let Some(id) = selection.first().copied() { studio.reveal_visual_properties(id, window, cx); } }
                        4 => {
                            let ids: Vec<_> = selection.iter().copied().filter(|id| *id != TITLE_OBJECT_ID).collect();
                            if !ids.is_empty() {
                                studio.visual_apply(&[VisualOperation::DeleteSelection(ids)], cx);
                                studio.visual.selected.clear();
                                studio.visual.set_primary(None);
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
                if studio.visual.minimap_active() || studio.visual.inline.is_some() { return; }
                let Some(bounds) = studio.visual.bounds.get() else { return; };
                let Some(content) = studio.document.as_ref()
                    .and_then(DiagramDocumentController::visual_scene)
                    .and_then(|scene| project_visual_scene(scene).ok())
                    .and_then(|projection| projection.bounds) else { return; };
                if let Some((center, zoom)) = fit_view(bounds, content) {
                    studio.visual.fit_pending.set(false);
                    studio.visual.cancel_drag();
                    studio.visual.center = center;
                    studio.visual.zoom = zoom;
                    cx.notify();
                }
            })));
        let reset_mount = mount.clone();
        let reset_identity = identity.clone();
        let reset = Button::new("diagram-visual-zoom-100").label("100%").disabled(locked || self.visual.drag.is_some())
            .on_click(cx.listener(move |studio, _, window, cx| {
                if !studio.visual_current(&reset_mount, &reset_identity, revision, window, cx)
                    || studio.visual.drag.is_some() || studio.visual.minimap_active() || studio.visual.inline.is_some() { return; }
                studio.visual.reset_zoom();
                cx.notify();
            }));
        tools = tools.child(self.jump.button(reset, "visual-zoom-100", "100%", 3000,
            !locked && self.visual.drag.is_none(), cx));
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
        for (id, label, orientation) in [
            ("diagram-visual-add-container", "Add container", None),
            ("diagram-visual-add-horizontal-lane", "Add horizontal lane", Some(VisualSwimlaneOrientation::Horizontal)),
            ("diagram-visual-add-vertical-lane", "Add vertical lane", Some(VisualSwimlaneOrientation::Vertical)),
        ] {
            let mount = mount.clone();
            let identity = identity.clone();
            tools = tools.child(Button::new(id).label(label).disabled(locked || self.visual.template_interaction_blocked())
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if window.has_active_prompt() || studio.visual.template_interaction_blocked()
                        || !studio.visual_current(&mount, &identity, revision, window, cx)
                    {
                        return;
                    }
                    let Some(scene) = studio.document.as_ref().and_then(DiagramDocumentController::visual_scene) else { return; };
                    let draft = visual_frame_draft(Some(scene), orientation);
                    studio.visual_apply(&[VisualOperation::AddObject(draft)], cx);
                    cx.notify();
                })));
        }
        let body = if self.visual_inspector.is_open() {
            let mut inspector = div().id("diagram-visual-properties").flex().flex_col().min_h_0().min_w_0()
                .overflow_scroll().child(div().min_w(px(240.)).flex().flex_col().gap_1().child(Label::new("Properties"))
                    .when_some(self.visual_properties_view(locked, cx), |view, properties| view.child(properties))
                    .when(self.visual.properties.is_none(), |view| view.child(Label::new("Select an object and choose Properties."))));
            let mut body = div().relative().flex().w_full().h(px(self.visual_body_height())).flex_shrink_0().min_w_0();
            match split_layout {
                super::source_split::Layout::Wide(panes) => {
                    let canvas = div().flex().flex_col().min_h_0().min_w_0().w(px(panes.source)).h_full().flex_shrink_0().child(surface);
                    inspector = inspector.w(px(panes.preview)).h_full().flex_shrink_0();
                    body = body.child(canvas).child(self.split_grip(super::source_split::SplitSpec::VisualProperties, panes, frame.clone(), cx))
                        .child(inspector);
                }
                super::source_split::Layout::Stacked => {
                    // Measure the body before the first paint of the divider.
                    body = body.child(div().flex().flex_col().flex_1().min_h_0().min_w_0().child(surface))
                        .child(inspector.w(px(240.)).h_full().flex_shrink_0());
                }
            }
            let panes = match split_layout { super::source_split::Layout::Wide(panes) => Some(panes), super::source_split::Layout::Stacked => None };
            body.child(self.split_measurement(super::source_split::SplitSpec::VisualProperties, panes, frame, cx))
        } else {
            div().relative().flex().w_full().h(px(self.visual_body_height())).flex_shrink_0().min_w_0().child(surface)
        };
        div().flex().flex_col().flex_1().min_h_0().min_w_0().child(tools.flex_shrink_0())
            .child(self.visual_height_slot(body, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn connector_property_endpoint_draft_edits_exact_pair_with_one_undo() {
        let (mut document, id) = route_test_document();
        let scene = document.visual_scene().unwrap();
        let original = scene.objects.iter().find(|object| object.id == id).unwrap().clone();
        let mut replacement = original.clone();
        let VisualObjectKind::Connector { connector } = &mut replacement.kind else { panic!("Expected connector") };
        let initial = [connector.from, connector.to];
        let mut draft = ConnectorEndpointDraft { initial, current: initial };
        assert!(!draft.is_dirty());
        draft.current[0].object_id = id;
        assert!(!draft.apply(connector, scene));
        let mut missing_scene = scene.clone();
        missing_scene.objects.retain(|object| object.id != initial[0].object_id);
        draft.current = initial;
        assert!(!draft.apply(connector, &missing_scene));
        draft.current = [
            VisualConnectorEndpoint { object_id: initial[1].object_id, anchor: VisualAnchor::North },
            VisualConnectorEndpoint { object_id: initial[0].object_id, anchor: VisualAnchor::SouthWest },
        ];
        assert!(draft.is_dirty());
        assert!(draft.apply(connector, scene));
        assert_eq!([connector.from, connector.to], draft.current);
        assert!(!draft.apply(connector, scene));
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(replacement.clone())]).unwrap();
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == id), Some(&replacement));
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == id), Some(&original));
        assert!(document.redo().unwrap());
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == id), Some(&replacement));
    }

    #[::core::prelude::v1::test]
    fn connector_canvas_click_limits_motion_and_undoes_exact_anchors() {
        let origin = ScenePoint { x: 0., y: 0. };
        assert!(connector_tool_click(origin, ScenePoint { x: 3., y: 0. }));
        assert!(!connector_tool_click(origin, ScenePoint { x: 3., y: 1. }));
        let (mut document, id) = route_test_document();
        let scene = document.visual_scene().unwrap();
        let viewport = SceneRect {
            min: ScenePoint { x: 0., y: 0. },
            max: ScenePoint { x: 1000., y: 700. },
        };
        let map = CanvasMapping { viewport, clip: viewport, center: origin, zoom: 1. };
        let projection = project_visual_scene(scene).unwrap();
        let minimap = minimap_layout(&projection, map).unwrap();
        assert_eq!(connector_tool_target(scene, &projection, map, Some(minimap.frame), minimap.frame.min), None);
        assert_eq!(connector_tool_target(scene, &projection, map, Some(minimap.frame), ScenePoint { x: -1., y: 20. }), None);
        let VisualObjectKind::Connector { connector } = &scene.objects.iter().find(|object| object.id == id).unwrap().kind else { panic!("Expected connector") };
        let from = VisualConnectorEndpoint { anchor: VisualAnchor::NorthWest, ..connector.from };
        let to = VisualConnectorEndpoint { anchor: VisualAnchor::SouthEast, ..connector.to };
        let draft = connector_endpoint_draft(from, to);
        let new_id = document.apply_visual_transaction(&[VisualOperation::AddObject(draft)]).unwrap().created_objects[0];
        let scene = document.visual_scene().unwrap();
        let VisualObjectKind::Connector { connector } = &scene.objects.iter().find(|object| object.id == new_id).unwrap().kind else { panic!("Expected connector") };
        assert_eq!((connector.from, connector.to), (from, to));
        assert!(document.undo().unwrap());
        assert!(!document.visual_scene().unwrap().objects.iter().any(|object| object.id == new_id));
    }

    #[::core::prelude::v1::test]
    fn swimlane_orientation_draft_reverts_and_applies_in_one_undoable_edit() {
        use VisualSwimlaneOrientation::{Horizontal, Vertical};
        let (mut document, _) = route_test_document();
        let draft = visual_frame_draft(document.visual_scene(), Some(Horizontal));
        let id = document.apply_visual_transaction(&[VisualOperation::AddObject(draft)]).unwrap().created_objects[0];
        let original = document.visual_scene().unwrap().objects.iter().find(|object| object.id == id).unwrap().clone();
        let mut replacement = original.clone();
        let mut draft = SwimlaneOrientationDraft { initial: Horizontal, current: Horizontal };
        assert!(!draft.is_dirty());
        draft.current = Vertical;
        assert!(draft.is_dirty());
        let mut stale = Vertical;
        assert!(!draft.apply(&mut stale));
        draft.current = Horizontal;
        assert!(!draft.is_dirty());
        draft.current = Vertical;
        let VisualObjectKind::Swimlane { orientation, .. } = &mut replacement.kind else { panic!("Expected lane") };
        assert!(draft.apply(orientation));
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(replacement.clone())]).unwrap();
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == id), Some(&replacement));
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == id), Some(&original));
        assert!(document.redo().unwrap());
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == id), Some(&replacement));
    }

    #[::core::prelude::v1::test]
    fn standalone_frame_drafts_use_stock_defaults_and_individual_history() {
        let (mut document, _) = route_test_document();
        for (orientation, label) in [
            (None, "Container"),
            (Some(VisualSwimlaneOrientation::Horizontal), "Horizontal lane"),
            (Some(VisualSwimlaneOrientation::Vertical), "Vertical lane"),
        ] {
            let scene = document.visual_scene().unwrap();
            let child = scene.objects.iter().find(|object| matches!(object.kind, VisualObjectKind::Primitive { .. })).unwrap().id;
            let position = multi_launcher::diagram::next_visual_object_transform(Some(scene));
            let draft = visual_frame_draft(Some(scene), orientation);
            assert_eq!(draft.layer_id, DEFAULT_LAYER_ID);
            assert_eq!(draft.transform, VisualTransform { width: 320.0, height: 220.0, ..position });
            assert_eq!(draft.style.fill, VisualColor::rgba(84, 130, 176, 48));
            let id = document.apply_visual_transaction(&[VisualOperation::AddObject(draft)]).unwrap().created_objects[0];
            let scene = document.visual_scene().unwrap();
            let object = scene.objects.iter().find(|object| object.id == id).unwrap();
            match (&object.kind, orientation) {
                (VisualObjectKind::Container { label: text }, None) => assert_eq!(text, label),
                (VisualObjectKind::Swimlane { orientation: actual, label: text }, Some(expected)) => {
                    assert_eq!(*actual, expected);
                    assert_eq!(text, label);
                }
                _ => panic!("Unexpected standalone frame kind"),
            }
            assert!(frame_membership_operation(scene, child, None, Some(id)).is_some());
            assert!(document.undo().unwrap());
            assert!(!document.visual_scene().unwrap().objects.iter().any(|object| object.id == id));
            assert!(document.redo().unwrap());
            assert!(document.visual_scene().unwrap().objects.iter().any(|object| object.id == id));
        }
    }

    #[::core::prelude::v1::test]
    fn staged_frame_target_clears_on_primary_change_and_edit_cancel() {
        let (document, _) = route_test_document();
        let mut ids = document.visual_scene().unwrap().objects.iter()
            .filter(|object| matches!(object.kind, VisualObjectKind::Primitive { .. }))
            .map(|object| object.id);
        let (first, second) = (ids.next().unwrap(), ids.next().unwrap());
        let mount_owner = utility_mount::MountOwner::default();
        let candidate = FrameMembershipRequest {
            mount: mount_owner.attach(),
            identity: RenderDocumentIdentity::fresh(),
            revision: document.visual_revision(),
            child: first,
            original: None,
            target: Some(second),
        };
        let mut canvas = CanvasState::default();
        canvas.set_primary(Some(first));
        canvas.frame_target = Some(candidate.clone());
        canvas.set_primary(Some(first));
        assert!(canvas.frame_target.is_some());
        canvas.set_primary(Some(second));
        canvas.set_primary(Some(first));
        assert!(canvas.frame_target.is_none());
        canvas.frame_target = Some(candidate);
        canvas.cancel_edit();
        assert!(canvas.frame_target.is_none());
    }

    #[::core::prelude::v1::test]
    fn frame_membership_rejects_stale_parent_and_cycles_and_uses_one_undo() {
        let (mut document, connector) = route_test_document();
        let frame = || VisualOperation::AddObject(VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID,
            transform: VisualTransform::default(),
            style: VisualStyle::default(),
            kind: VisualObjectKind::Container { label: "Frame".into() },
        });
        let ids = document.apply_visual_transaction(&[frame(), frame()]).unwrap().created_objects;
        let (child, parent) = (ids[0], ids[1]);
        let scene = document.visual_scene().unwrap();
        assert!(frame_membership_operation(scene, connector, None, Some(parent)).is_none());
        assert!(frame_membership_operation(scene, child, None, Some(child)).is_none());
        let assign = frame_membership_operation(scene, child, None, Some(parent)).unwrap();
        document.apply_visual_transaction(&[assign]).unwrap();
        let scene = document.visual_scene().unwrap();
        assert_eq!(scene.parent_by_child.get(&child), Some(&parent));
        assert!(frame_membership_operation(scene, parent, None, Some(child)).is_none());
        assert!(frame_membership_operation(scene, child, None, Some(parent)).is_none());
        let detach = frame_membership_operation(scene, child, Some(parent), None).unwrap();
        document.apply_visual_transaction(&[detach]).unwrap();
        assert!(!document.visual_scene().unwrap().parent_by_child.contains_key(&child));
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene().unwrap().parent_by_child.get(&child), Some(&parent));
    }

    #[::core::prelude::v1::test]
    fn visual_object_picker_disambiguates_duplicate_labels_by_stable_id() {
        let (document, _) = route_test_document();
        let mut objects = document.visual_scene().unwrap().objects.iter()
            .filter(|object| matches!(object.kind, VisualObjectKind::Primitive { .. })).cloned();
        let mut first = objects.next().unwrap();
        let mut second = objects.next().unwrap();
        let label = VisualOwnedLabel { text: "Same\n   name".into(), style: VisualStyle::default() };
        first.owned_label = Some(label.clone());
        second.owned_label = Some(label);
        assert_eq!(object_picker_label(&first), format!("Rectangle — Same name #{}", first.id.get()));
        assert_eq!(object_picker_label(&second), format!("Rectangle — Same name #{}", second.id.get()));
        assert_ne!(object_picker_label(&first), object_picker_label(&second));
        second.kind = VisualObjectKind::Primitive { shape: VisualPrimitiveShape::RoundRect };
        assert_eq!(object_picker_label(&second), format!("Rounded rectangle — Same name #{}", second.id.get()));
    }

    #[::core::prelude::v1::test]
    fn inline_label_only_claims_commit_and_cancel_outside_composition() {
        assert_eq!(inline_label_decision("enter", false, false), Some(false));
        assert_eq!(inline_label_decision("escape", false, false), Some(true));
        assert_eq!(inline_label_decision("enter", true, false), None);
        assert_eq!(inline_label_decision("enter", false, true), None);
        assert_eq!(inline_label_decision("escape", false, true), None);
        assert_eq!(inline_label_decision("backspace", false, false), None);
        for key in ["a", "c", "x", "v", "z", "y"] {
            assert_eq!(inline_label_decision(key, true, false), None);
        }
    }

    #[::core::prelude::v1::test]
    fn inline_label_rejects_stale_source_and_routes_connectors_to_properties() {
        let (document, connector) = route_test_document();
        let scene = document.visual_scene().unwrap();
        let original = scene.objects.iter().find(|o| matches!(o.kind, VisualObjectKind::Primitive { .. })).unwrap();
        let connector = scene.objects.iter().find(|o| o.id == connector).unwrap();
        assert_eq!(inline_target(original), InlineTarget::Label);
        assert_eq!(inline_target(connector), InlineTarget::Properties);
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let identity = RenderDocumentIdentity::fresh();
        let revision = document.visual_revision().unwrap();
        let selected = BTreeSet::from([original.id]);
        let current = |live_mount: &utility_mount::MountReceipt, live_identity: &RenderDocumentIdentity, live_revision, selection: &BTreeSet<_>, primary, live_scene: Option<&VisualScene>| {
            inline_source_current(&mount, &identity, revision, original, live_mount, live_identity, live_revision, selection, primary, live_scene)
        };
        assert!(current(&mount, &identity, Some(revision), &selected, Some(original.id), Some(scene)));
        assert!(!current(&mount, &RenderDocumentIdentity::fresh(), Some(revision), &selected, Some(original.id), Some(scene)));
        assert!(!current(&mount, &identity, Some(revision.wrapping_add(1)), &selected, Some(original.id), Some(scene)));
        assert!(!current(&mount, &identity, Some(revision), &BTreeSet::from([original.id, connector.id]), Some(original.id), Some(scene)));
        assert!(!current(&mount, &identity, Some(revision), &selected, Some(connector.id), Some(scene)));
        assert!(!current(&mount, &identity, Some(revision), &selected, Some(original.id), None));
        let mut changed = scene.clone();
        changed.objects.iter_mut().find(|o| o.id == original.id).unwrap().transform.x += 1.;
        assert!(!current(&mount, &identity, Some(revision), &selected, Some(original.id), Some(&changed)));
        let replacement = owner.attach();
        assert!(!current(&replacement, &identity, Some(revision), &selected, Some(original.id), Some(scene)));
        assert!(!current(&mount, &identity, Some(revision), &selected, Some(original.id), Some(scene)));
    }

    #[::core::prelude::v1::test]
    fn inline_label_reclips_on_resize_without_changing_camera_origin() {
        let (document, _) = route_test_document();
        let object = document.visual_scene().unwrap().objects.iter().find(|o| matches!(o.kind, VisualObjectKind::Primitive { .. })).unwrap();
        let bounds = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(800.), px(600.)));
        let center = ScenePoint { x: object.transform.x, y: object.transform.y };
        let visible = gpui::Bounds::from_corners(gpui::point(px(400.), px(300.)), gpui::point(px(450.), px(320.)));
        let rect = inline_label_rect(object, minimap_mapping(bounds, visible, center, 1.)).unwrap();
        assert_eq!(rect.min, ScenePoint { x: 400., y: 300. });
        assert_eq!(rect.max, ScenePoint { x: 450., y: 320. });
        let offscreen = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(20.), px(20.)));
        assert!(inline_label_rect(object, minimap_mapping(bounds, offscreen, center, 1.)).is_none());
    }

    #[::core::prelude::v1::test]
    fn inline_label_preserves_style_and_commits_only_valid_changes() {
        let (mut document, _) = route_test_document();
        let original = document.visual_scene().unwrap().objects.iter()
            .find(|o| matches!(o.kind, VisualObjectKind::Primitive { .. })).unwrap().clone();
        let mut style = original.style.clone();
        style.fill = VisualColor::rgba(0, 0, 0, 0);
        style.border_width = 0.;
        let label = VisualOwnedLabel { text: String::new(), style: style.clone() };
        assert!(inline_replacement(&original, &label, "").unwrap().is_none());
        assert!(inline_replacement(&original, &label, &"界".repeat(multi_launcher::diagram::MAX_VISUAL_TEXT_BYTES)).is_err());
        let replacement = inline_replacement(&original, &label, "日本語\nsecond line").unwrap().unwrap();
        assert_eq!(replacement.owned_label.as_ref().unwrap().style, style);
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(replacement)]).unwrap();
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|o| o.id == original.id), Some(&original));
    }

    #[::core::prelude::v1::test]
    fn marquee_uses_shared_geometry_threshold_extension_and_capture() {
        let (document, connector) = route_test_document();
        let projection = Arc::new(project_visual_scene(document.visual_scene().unwrap()).unwrap());
        let rect = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 2000., y: 1200. } };
        let map = CanvasMapping { viewport: rect, clip: rect, center: ScenePoint::default(), zoom: 1. };
        let bounds = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(2000.), px(1200.)));
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let identity = RenderDocumentIdentity::fresh();
        let capture = Rc::new(Cell::new(true));
        let item = &projection.items[0];
        let id = item.object_id;
        let start = map.world_to_screen(ScenePoint { x: item.bounds.min.x - 2., y: item.bounds.min.y - 2. });
        let end = map.world_to_screen(ScenePoint { x: item.bounds.max.x + 2., y: item.bounds.max.y + 2. });
        let initial = BTreeSet::from([connector]);
        let mut drag = Marquee { capture: capture.clone(), mount: mount.clone(), identity: identity.clone(), revision: 1,
            bounds, visible: bounds, mapping: map, projection: projection.clone(), initial: initial.clone(), initial_primary: Some(connector), extend: false,
            start: end, end, moved: false, _activation: None };
        assert!(marquee_selection_result(&drag).is_empty());
        drag.extend = true;
        drag.initial.insert(id);
        drag.initial_primary = Some(id);
        assert_ne!(drag.initial.last().copied(), drag.initial_primary);
        assert_eq!(marquee_primary(&drag, &marquee_selection_result(&drag)), Some(id));
        drag.start = ScenePoint { x: 0., y: 20. };
        update_marquee(&mut drag, ScenePoint { x: -100., y: 20. });
        assert!(!drag.moved);
        assert_eq!(marquee_primary(&drag, &marquee_selection_result(&drag)), Some(id));
        drag.extend = false;
        drag.initial = initial.clone();
        drag.initial_primary = Some(connector);
        drag.start = end;
        drag.end = end;
        update_marquee(&mut drag, ScenePoint { x: end.x - 1., y: end.y });
        assert!(!drag.moved);
        update_marquee(&mut drag, start);
        assert!(drag.moved);
        assert!(marquee_selection_result(&drag).contains(&id));
        drag.extend = true;
        assert!(marquee_selection_result(&drag).contains(&connector));
        assert_eq!(marquee_primary(&drag, &marquee_selection_result(&drag)), marquee_selection_result(&drag).last().copied());
        assert!(captured_marquee_current(Some(&drag), &capture, &mount, &identity, Some(1), bounds, bounds, &initial, Some(connector)));
        assert!(!captured_marquee_current(Some(&drag), &Rc::new(Cell::new(true)), &mount, &identity, Some(1), bounds, bounds, &initial, Some(connector)));
        assert!(!captured_marquee_current(Some(&drag), &capture, &mount, &identity, Some(2), bounds, bounds, &initial, Some(connector)));
        assert!(!captured_marquee_current(Some(&drag), &capture, &mount, &identity, Some(1), bounds, bounds, &BTreeSet::new(), Some(connector)));
        assert!(!captured_marquee_current(Some(&drag), &capture, &mount, &identity, Some(1), bounds, bounds, &initial, None));
        update_marquee(&mut drag, ScenePoint { x: -100., y: 2000. });
        assert_eq!(drag.end, ScenePoint { x: 0., y: 1200. });
        owner.retire();
        assert!(!captured_marquee_current(Some(&drag), &capture, &mount, &identity, Some(1), bounds, bounds, &initial, Some(connector)));
    }

    #[::core::prelude::v1::test]
    fn template_admission_rejects_a_pointer_started_after_menu_paint() {
        let (document, connector) = route_test_document();
        let viewport = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 800., y: 600. } };
        let map = CanvasMapping { viewport, clip: viewport, center: ScenePoint::default(), zoom: 1. };
        let mut canvas = CanvasState::default();
        assert!(!canvas.template_interaction_blocked());
        canvas.drag = Some(point_test_drag(&document, connector, 0, map, utility_mount::MountOwner::default().attach(), RenderDocumentIdentity::fresh()));
        assert!(canvas.template_interaction_blocked());
        canvas.cancel_drag();
        assert!(!canvas.template_interaction_blocked());
    }

    #[::core::prelude::v1::test]
    fn minimap_uses_visible_clip_without_changing_canvas_camera() {
        let (document, _) = route_test_document();
        let projection = project_visual_scene(document.visual_scene().unwrap()).unwrap();
        let bounds = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(900.), px(700.)));
        let visible = gpui::Bounds::from_corners(gpui::point(px(100.), px(80.)), gpui::point(px(400.), px(280.)));
        let center = ScenePoint { x: 200., y: -50. };
        let map = minimap_mapping(bounds, visible, center, 2.);
        assert_eq!(map.viewport, mapping(bounds, center, 2.).viewport);
        let layout = minimap_layout(&projection, map).unwrap();
        assert_eq!(layout.frame.max, ScenePoint { x: 394., y: 274. });
        let screen_center = ScenePoint { x: (layout.viewport.min.x + layout.viewport.max.x) / 2.,
            y: (layout.viewport.min.y + layout.viewport.max.y) / 2. };
        let actual = layout.screen_to_world(screen_center).unwrap();
        let expected = map.screen_to_world(ScenePoint { x: 250., y: 180. });
        assert!((actual.x - expected.x).abs() < 1e-8 && (actual.y - expected.y).abs() < 1e-8);
        let tiny = gpui::Bounds::from_corners(gpui::point(px(100.), px(80.)), gpui::point(px(140.), px(110.)));
        assert!(minimap_layout(&projection, minimap_mapping(bounds, tiny, center, 2.)).is_none());
    }

    #[::core::prelude::v1::test]
    fn minimap_press_offset_recenter_clamp_and_independent_cameras() {
        let (document, _) = route_test_document();
        let projection = project_visual_scene(document.visual_scene().unwrap()).unwrap();
        let viewport = SceneRect { min: ScenePoint { x: 0., y: 0. }, max: ScenePoint { x: 600., y: 400. } };
        let center = ScenePoint { x: 25., y: 40. };
        let map = CanvasMapping { viewport, clip: viewport, center, zoom: 1. };
        let layout = minimap_layout(&projection, map).unwrap();
        let inside = ScenePoint { x: (layout.viewport.min.x + layout.viewport.max.x) / 2.,
            y: (layout.viewport.min.y + layout.viewport.max.y) / 2. };
        let editor = MinimapDrag::begin(layout.clone(), inside, center, Rc::new(Cell::new(false))).unwrap();
        assert_eq!(editor.center_at(inside), Some(center));
        let outside = layout.frame.min;
        assert!(!layout.viewport.contains_point(outside));
        let viewer = MinimapDrag::begin(layout.clone(), outside, center, Rc::new(Cell::new(false))).unwrap();
        assert_eq!(viewer.center_at(outside), layout.screen_to_world(outside));
        let beyond = ScenePoint { x: layout.frame.max.x + 100., y: layout.frame.max.y + 100. };
        assert_eq!(viewer.center_at(beyond), viewer.center_at(layout.frame.max));
        assert!(viewer.center_at(ScenePoint { x: f64::NAN, y: 0. }).is_none());
        assert!(!Rc::ptr_eq(&editor.capture, &viewer.capture));
        // A release before repaint still uses the original mapping and offset.
        assert_eq!(editor.center_at(beyond), editor.center_at(layout.frame.max));
    }

    #[::core::prelude::v1::test]
    fn minimap_rejects_tiny_canvas_and_stale_capture() {
        let (document, _) = route_test_document();
        let projection = project_visual_scene(document.visual_scene().unwrap()).unwrap();
        let tiny = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 40., y: 30. } };
        assert!(minimap_layout(&projection, CanvasMapping { viewport: tiny, clip: tiny, center: ScenePoint::default(), zoom: 1. }).is_none());
        let bounds = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(600.), px(400.)));
        let rect = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 600., y: 400. } };
        let layout = minimap_layout(&projection, CanvasMapping { viewport: rect, clip: rect, center: ScenePoint::default(), zoom: 1. }).unwrap();
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let identity = RenderDocumentIdentity::fresh();
        let capture = Rc::new(Cell::new(true));
        let drag = EditorMinimap { drag: MinimapDrag::begin(layout.clone(), layout.frame.min, ScenePoint::default(), capture.clone()).unwrap(),
            mount: mount.clone(), identity: identity.clone(), revision: 1, bounds, visible: bounds, _activation: None };
        assert!(captured_minimap_current(Some(&drag), &capture, &mount, &identity, Some(1), bounds, bounds));
        assert!(!captured_minimap_current(Some(&drag), &Rc::new(Cell::new(true)), &mount, &identity, Some(1), bounds, bounds));
        assert!(!captured_minimap_current(Some(&drag), &capture, &mount, &identity, Some(2), bounds, bounds));
        assert!(!captured_minimap_current(Some(&drag), &capture, &mount, &RenderDocumentIdentity::fresh(), Some(1), bounds, bounds));
        let resized = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(601.), px(400.)));
        assert!(!captured_minimap_current(Some(&drag), &capture, &mount, &identity, Some(1), resized, resized));
        assert!(!captured_minimap_current(Some(&drag), &capture, &mount, &identity, Some(1), bounds, resized));
        owner.retire();
        assert!(!captured_minimap_current(Some(&drag), &capture, &mount, &identity, Some(1), bounds, bounds));
    }

    #[::core::prelude::v1::test]
    fn layout_uses_expanded_groups_rotated_bounds_and_one_undo() {
        let (mut document, connector) = route_test_document();
        let primitives: Vec<_> = document.visual_scene().unwrap().objects.iter()
            .filter(|object| matches!(object.kind, VisualObjectKind::Primitive { .. })).map(|object| object.id).collect();
        let initial = document.visual_scene().unwrap().clone();
        let projection = project_visual_scene(&initial).unwrap();
        let revision = document.visual_revision().unwrap();
        let selection = BTreeSet::from([primitives[0], primitives[1], connector]);
        let no_op = LayoutRequest { revision, selection: selection.clone(), primary: Some(primitives[0]), action: LayoutAction::Align(VisualAlign::Top) };
        assert!(no_op.operations(&initial, &projection).unwrap().is_empty());
        assert!(!no_op.current(Some(revision + 1), &selection, Some(primitives[0])));
        assert!(!no_op.current(Some(revision), &selection, Some(primitives[1])));
        assert!(!no_op.current(Some(revision), &BTreeSet::new(), Some(primitives[0])));
        let frame = document.apply_visual_transaction(&[VisualOperation::Group {
            frame: VisualObjectDraft { layer_id: DEFAULT_LAYER_ID, transform: VisualTransform::default(),
                style: VisualStyle::default(), kind: VisualObjectKind::Container { label: "Group".into() } },
            members: primitives.clone(),
        }]).unwrap().created_objects[0];
        let rotated = document.apply_visual_transaction(&[VisualOperation::AddObject(VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID, transform: VisualTransform { x: 700., y: 400., rotation_degrees: 45., ..VisualTransform::default() },
            style: VisualStyle::default(), kind: VisualObjectKind::Primitive { shape: VisualPrimitiveShape::Rectangle },
        })]).unwrap().created_objects[0];
        let before = document.visual_scene().unwrap().clone();
        let projection = project_visual_scene(&before).unwrap();
        let selection = BTreeSet::from([frame, primitives[0], rotated, connector]);
        let membership = visual_canvas_resolve_membership(&before, &selection).unwrap();
        assert_eq!(membership.roots.len(), 2);
        assert!(membership.expanded.contains(&primitives[1]));
        assert!(!membership.expanded.contains(&connector));
        let request = LayoutRequest { revision: document.visual_revision().unwrap(), selection, primary: Some(rotated), action: LayoutAction::Align(VisualAlign::Top) };
        let operations = request.operations(&before, &projection).unwrap();
        assert!(!operations.is_empty());
        document.apply_visual_transaction(&operations).unwrap();
        let after = document.visual_scene().unwrap().clone();
        assert_eq!(after.objects.iter().find(|object| object.id == rotated).unwrap().transform.rotation_degrees, 45.);
        assert_eq!(after.objects.iter().find(|object| object.id == connector), before.objects.iter().find(|object| object.id == connector));
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene(), Some(&before));
        assert!(document.redo().unwrap());
        assert_eq!(document.visual_scene(), Some(&after));
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("layout.mld");
        document.save_as(&path).unwrap();
        let mut reopened = DiagramDocumentController::new();
        assert_eq!(reopened.request_open(path).unwrap(), TransitionOutcome::Applied);
        assert_eq!(reopened.visual_scene(), Some(&after));
    }

    #[::core::prelude::v1::test]
    fn distribution_requires_three_roots_and_uses_shared_projection() {
        let (mut document, connector) = route_test_document();
        let mut selected: BTreeSet<_> = document.visual_scene().unwrap().objects.iter()
            .filter(|object| matches!(object.kind, VisualObjectKind::Primitive { .. } | VisualObjectKind::Connector { .. }))
            .map(|object| object.id).collect();
        let scene = document.visual_scene().unwrap();
        let projection = project_visual_scene(scene).unwrap();
        let mut request = LayoutRequest { revision: document.visual_revision().unwrap(), selection: selected.clone(), primary: None,
            action: LayoutAction::Distribute(VisualDistribution::Horizontal) };
        assert!(request.operations(scene, &projection).is_none());
        let third = document.apply_visual_transaction(&[VisualOperation::AddObject(VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID, transform: VisualTransform { x: 100., y: 200., rotation_degrees: 30., ..VisualTransform::default() },
            style: VisualStyle::default(), kind: VisualObjectKind::Primitive { shape: VisualPrimitiveShape::Rectangle },
        })]).unwrap().created_objects[0];
        selected.insert(third);
        request.selection = selected;
        request.revision = document.visual_revision().unwrap();
        let scene = document.visual_scene().unwrap();
        let projection = project_visual_scene(scene).unwrap();
        let operations = request.operations(scene, &projection).unwrap();
        assert!(!operations.is_empty());
        assert!(operations.iter().all(|op| matches!(op, VisualOperation::ReplaceObject(object) if object.id != connector)));
    }

    struct FakeVisualClipboard {
        text: std::sync::Mutex<String>,
        fail_write: bool,
        revoke_on_write: bool,
        revoked: std::sync::atomic::AtomicBool,
    }

    impl FakeVisualClipboard {
        fn new(fail_write: bool, revoke_on_write: bool) -> Self {
            Self { text: Default::default(), fail_write, revoke_on_write, revoked: Default::default() }
        }
    }

    impl ClipboardBackend for FakeVisualClipboard {
        fn read_text(&self) -> Result<String, multi_launcher::clipboard_modify::clipboard::ClipboardError> {
            Ok(self.text.lock().unwrap().clone())
        }
        fn write_text(&self, text: &str) -> Result<(), multi_launcher::clipboard_modify::clipboard::ClipboardError> {
            if self.fail_write { return Err(multi_launcher::clipboard_modify::clipboard::ClipboardError::Permanent("write failed".into())); }
            *self.text.lock().unwrap() = text.into();
            if self.revoke_on_write { self.revoked.store(true, std::sync::atomic::Ordering::Release); }
            Ok(())
        }
    }

    #[::core::prelude::v1::test]
    fn visual_clipboard_writes_before_cut_and_repeats_only_identical_text() {
        let (mut document, _) = route_test_document();
        let scene = document.visual_scene().unwrap().clone();
        let selection: BTreeSet<_> = scene.objects.iter().map(|object| object.id).collect();
        let clipboard = FakeVisualClipboard::new(true, false);
        assert!(prepare_visual_clipboard(VisualClipboardAction::Cut, &scene, &selection, None, &clipboard, &|| true).is_err());
        assert_eq!(document.visual_scene(), Some(&scene));
        let clipboard = FakeVisualClipboard::new(false, false);
        let VisualClipboardEffect::Select(all) = prepare_visual_clipboard(VisualClipboardAction::SelectAll, &scene, &selection, None, &clipboard, &|| true).unwrap() else { panic!("expected selection") };
        assert!(!all.contains(&TITLE_OBJECT_ID));
        assert!(matches!(prepare_visual_clipboard(VisualClipboardAction::Copy, &scene, &all, None, &clipboard, &|| true).unwrap(), VisualClipboardEffect::Copied));
        let VisualClipboardEffect::Paste { text, count, .. } = prepare_visual_clipboard(VisualClipboardAction::Paste, &scene, &all, None, &clipboard, &|| true).unwrap() else { panic!("expected paste") };
        assert_eq!(count, 1);
        let last = (text, count);
        let VisualClipboardEffect::Paste { fragment, count, .. } = prepare_visual_clipboard(VisualClipboardAction::Paste, &scene, &all, Some(&last), &clipboard, &|| true).unwrap() else { panic!("expected paste") };
        assert_eq!(count, 2);
        let created = document.apply_visual_transaction(&[VisualOperation::InsertClipboard { fragment, offset: f64::from(count) * 24. }]).unwrap().created_objects;
        assert!(!created.is_empty());
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene(), Some(&scene));
        *clipboard.text.lock().unwrap() = "invalid".into();
        assert!(prepare_visual_clipboard(VisualClipboardAction::Paste, &scene, &all, Some(&last), &clipboard, &|| true).is_err());
        assert!(prepare_visual_clipboard(VisualClipboardAction::Cut, &scene, &all, None, &clipboard, &|| false).is_err());
        assert_eq!(*clipboard.text.lock().unwrap(), "invalid");
    }

    #[::core::prelude::v1::test]
    fn visual_cut_revalidates_after_write_and_deletes_once_with_undo() {
        let (mut document, _) = route_test_document();
        let scene = document.visual_scene().unwrap().clone();
        let selection: BTreeSet<_> = scene.objects.iter().map(|object| object.id).collect();
        let revoked = FakeVisualClipboard::new(false, true);
        let current = || !revoked.revoked.load(std::sync::atomic::Ordering::Acquire);
        assert!(prepare_visual_clipboard(VisualClipboardAction::Cut, &scene, &selection, None, &revoked, &current).is_err());
        assert_eq!(document.visual_scene(), Some(&scene));
        let clipboard = FakeVisualClipboard::new(false, false);
        let VisualClipboardEffect::Cut(ids) = prepare_visual_clipboard(VisualClipboardAction::Cut, &scene, &selection, None, &clipboard, &|| true).unwrap() else { panic!("expected cut") };
        assert!(!ids.contains(&TITLE_OBJECT_ID));
        document.apply_visual_transaction(&[VisualOperation::DeleteSelection(ids)]).unwrap();
        assert_eq!(document.visual_scene().unwrap().objects.len(), 1);
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene(), Some(&scene));
        let no_clipboard = FakeVisualClipboard::new(true, false);
        let VisualClipboardEffect::Delete(ids) = prepare_visual_clipboard(VisualClipboardAction::Delete, &scene, &selection, None, &no_clipboard, &|| true).unwrap() else { panic!("expected delete") };
        assert!(!ids.contains(&TITLE_OBJECT_ID));
        assert!(no_clipboard.text.lock().unwrap().is_empty());
    }

    #[::core::prelude::v1::test]
    fn presets_filter_selection_bind_identity_and_roundtrip_instances() {
        let (mut document, connector) = route_test_document();
        let scene = document.visual_scene().unwrap();
        let selection: BTreeSet<_> = scene.objects.iter().map(|object| object.id).collect();
        let primitives = selected_primitives(scene, &selection);
        assert_eq!(primitives.len(), 2);
        assert!(primitives.iter().all(|object| object.id != connector));
        let draft = preset_draft(scene, &selection).unwrap();
        assert_eq!(draft.name, "Preset 1");
        assert_eq!(draft.components.len(), 2);
        let preset = document.apply_visual_transaction(&[VisualOperation::AddPreset(draft)]).unwrap().created_presets[0];
        let revision = document.visual_revision().unwrap();
        let scene = document.visual_scene().unwrap();
        assert_eq!(current_preset(scene, None), Some(preset));
        let request = PresetRequest { revision, selection: selection.clone(), action: PresetAction::Instance(preset) };
        assert!(request.current(scene, Some(revision), &selection, Some(preset)));
        assert!(!request.current(scene, Some(revision + 1), &selection, Some(preset)));
        assert!(!request.current(scene, Some(revision), &BTreeSet::new(), Some(preset)));
        assert!(!request.current(scene, Some(revision), &selection, None));
        let instance = preset_instance(scene, preset).unwrap();
        assert_eq!((instance.transform.width, instance.transform.height), (150., 150.));
        assert_eq!(instance.layer_id, DEFAULT_LAYER_ID);
        let id = document.apply_visual_transaction(&[VisualOperation::AddObject(instance)]).unwrap().created_objects[0];
        let projected = project_visual_scene(document.visual_scene().unwrap()).unwrap();
        assert_eq!(projected.items.iter().filter(|item| item.object_id == id && item.component_index.is_some()).count(), 2);
        assert!(document.undo().unwrap());
        assert!(document.undo().unwrap());
        assert_eq!(current_preset(document.visual_scene().unwrap(), Some(preset)), None);
        assert!(preset_instance(document.visual_scene().unwrap(), preset).is_none());
        assert!(document.redo().unwrap());
        assert!(document.redo().unwrap());
        let scene = document.visual_scene().unwrap().clone();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("presets.mld");
        document.save_as(&path).unwrap();
        let mut reopened = DiagramDocumentController::new();
        assert_eq!(reopened.request_open(path).unwrap(), TransitionOutcome::Applied);
        assert_eq!(reopened.visual_scene(), Some(&scene));
        assert_eq!(current_preset(reopened.visual_scene().unwrap(), Some(preset)), Some(preset));
    }

    #[::core::prelude::v1::test]
    fn preset_component_limit_and_missing_selection_are_rejected() {
        let (document, _) = route_test_document();
        let mut scene = document.visual_scene().unwrap().clone();
        let primitive = scene.objects.iter().find(|object| matches!(object.kind, VisualObjectKind::Primitive { .. })).unwrap().clone();
        let selection = BTreeSet::from([primitive.id]);
        assert!(preset_draft(&scene, &BTreeSet::new()).is_err());
        scene.objects.extend(std::iter::repeat_n(primitive, MAX_VISUAL_PRESET_COMPONENTS));
        assert_eq!(selected_primitives(&scene, &selection).len(), MAX_VISUAL_PRESET_COMPONENTS + 1);
        assert!(preset_draft(&scene, &selection).is_err());
    }

    #[::core::prelude::v1::test]
    fn viewer_projection_uses_committed_scene_without_selection_handles() {
        let (document, _) = route_test_document();
        let scene = document.visual_scene().unwrap();
        let projection = project_visual_scene(scene).unwrap();
        let snapshot = VisualViewerSnapshot { projection: Ok(Arc::new(projection.clone())), images: Default::default() };
        assert_eq!(snapshot.bounds(), projection.bounds);
        assert_eq!(snapshot.projection.as_ref().unwrap().as_ref(), &projection);
        assert!(snapshot.error().is_none());
    }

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
    fn visual_appearance_choices_preserve_object_data_and_undo_as_one_edit() {
        let (mut document, _) = route_test_document();
        let original = document.visual_scene().unwrap().objects.iter()
            .find(|object| matches!(object.kind, VisualObjectKind::Primitive { .. })).unwrap().clone();
        let mut updated = original.clone();
        updated.owned_label = Some(VisualOwnedLabel { text: "Label".into(), style: VisualStyle::default() });
        let mut appearance = VisualAppearance::from_object(&updated);
        appearance.font = "monospace".into();
        appearance.label_font = Some("monospace".into());
        appearance.line = VisualLineStyle::Dashed;
        appearance.apply(&mut updated);
        assert_eq!(updated.id, original.id);
        assert_eq!(updated.kind, original.kind);
        assert_eq!(updated.transform, original.transform);
        assert_eq!(updated.style.font_family, "monospace");
        assert_eq!(updated.style.line_style, VisualLineStyle::Dashed);
        assert_eq!(updated.owned_label.as_ref().unwrap().style.font_family, "monospace");
        assert_eq!(updated.owned_label.as_ref().unwrap().text, "Label");
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(updated.clone())]).unwrap();
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == original.id), Some(&updated));
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == original.id), Some(&original));
    }

    #[::core::prelude::v1::test]
    fn visual_appearance_draft_keeps_original_values_until_applied() {
        let (document, id) = route_test_document();
        let object = document.visual_scene().unwrap().objects.iter().find(|object| object.id == id).unwrap();
        let original = VisualAppearance::from_object(object);
        let mut draft = VisualAppearanceDraft { initial: original.clone(), current: original.clone() };
        assert!(draft.initial == draft.current);
        draft.current.line = match original.line {
            VisualLineStyle::Solid => VisualLineStyle::Dashed,
            _ => VisualLineStyle::Solid,
        };
        assert!(draft.initial != draft.current);
        assert!(VisualAppearance::from_object(object) == original);
    }

    fn point_test_drag(
        document: &DiagramDocumentController, id: VisualObjectId, index: usize, map: CanvasMapping,
        mount: utility_mount::MountReceipt, identity: RenderDocumentIdentity,
    ) -> Drag {
        let scene = document.visual_scene().unwrap();
        let projection = project_visual_scene(scene).unwrap();
        let selected = BTreeSet::from([id]);
        let handles = visual_canvas_selection_handles(scene, &projection, &selected, projection.items.len(), map);
        let handle = handles.iter().find(|handle| handle.kind == (CanvasHandleKind::ConnectorPoint { object_id: id, index })).unwrap();
        let screen = map.world_to_screen(handle.center);
        let start = map.screen_to_world(ScenePoint { x: screen.x + 3.0, y: screen.y - 2.0 });
        let object = scene.objects.iter().find(|object| object.id == id).unwrap().clone();
        let VisualObjectKind::Connector { connector } = &object.kind else { panic!("expected connector"); };
        let item = projection.items.iter().find(|item| item.object_id == id).unwrap();
        let route = multi_launcher::diagram::seed_manual_route(connector, item).unwrap();
        Drag {
            token: Rc::new(()), capture: Rc::new(Cell::new(true)), _activation: None, mount, identity, revision: document.visual_revision().unwrap(),
            start, current: start, objects: vec![object], connector: Some(ConnectorPointDrag { index, route, mapping: map }), endpoint: None, transform: None,
        }
    }

    fn endpoint_test_drag(document: &DiagramDocumentController, id: VisualObjectId, end: CanvasConnectorEnd, map: CanvasMapping) -> Drag {
        let scene = document.visual_scene().unwrap();
        let projection = Arc::new(project_visual_scene(scene).unwrap());
        let handles = visual_canvas_selection_handles(scene, &projection, &BTreeSet::from([id]), projection.items.len(), map);
        let handle = handles.iter().find(|handle| handle.kind == (CanvasHandleKind::ConnectorEndpoint { object_id: id, end })).unwrap();
        let start = handle.center;
        Drag {
            token: Rc::new(()), capture: Rc::new(Cell::new(true)), _activation: None,
            mount: utility_mount::MountOwner::default().attach(), identity: RenderDocumentIdentity::fresh(),
            revision: document.visual_revision().unwrap(), start, current: start,
            objects: vec![scene.objects.iter().find(|object| object.id == id).unwrap().clone()],
            connector: None, endpoint: Some(ConnectorEndpointDrag { end, mapping: map, projection, target: None }), transform: None,
        }
    }

    #[::core::prelude::v1::test]
    fn connector_endpoints_reconnect_to_rotated_targets_without_changing_route() {
        let (mut document, id) = route_test_document();
        let map = CanvasMapping {
            viewport: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 1200.0, y: 1000.0 } },
            clip: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 1200.0, y: 1000.0 } },
            center: ScenePoint::default(), zoom: 1.0,
        };
        let route = VisualManualRoute::Polyline { points: vec![VisualRoutePoint { x: 0.0, y: 300.0 }] };
        document.apply_visual_transaction(&[VisualOperation::SetConnectorManualRoute { id, route: Some(route.clone()) }]).unwrap();
        let screen = map.world_to_screen(ScenePoint { x: 0.0, y: 300.0 });
        let scene = document.visual_scene().unwrap();
        let projection = project_visual_scene(scene).unwrap();
        assert!(connector_target(scene, &projection, map, screen).is_none(), "connector alone is not a target");
        let target_id = document.apply_visual_transaction(&[VisualOperation::AddObject(VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID,
            transform: VisualTransform { x: 0.0, y: 300.0, rotation_degrees: 90.0, ..VisualTransform::default() },
            style: VisualStyle::default(), kind: VisualObjectKind::Primitive { shape: VisualPrimitiveShape::Rectangle },
        })]).unwrap().created_objects[0];
        for end in [CanvasConnectorEnd::From, CanvasConnectorEnd::To] {
            let scene = document.visual_scene().unwrap();
            let original = scene.objects.iter().find(|object| object.id == id).unwrap().clone();
            let VisualObjectKind::Connector { connector: before } = &original.kind else { panic!("expected connector"); };
            let mut drag = endpoint_test_drag(&document, id, end, map);
            assert!(drag_objects(&drag).is_none());
            update_drag_pointer(&mut drag, Some(scene), map, ScenePoint { x: -1.0, y: -1.0 });
            assert!(drag_objects(&drag).is_none());
            update_drag_pointer(&mut drag, Some(scene), map, map.world_to_screen(ScenePoint { x: 0.0, y: 320.0 }));
            let edited = drag_objects(&drag).unwrap().remove(0);
            let VisualObjectKind::Connector { connector: after } = &edited.kind else { panic!("expected connector"); };
            let expected = VisualConnectorEndpoint { object_id: target_id, anchor: VisualAnchor::East };
            match end {
                CanvasConnectorEnd::From => { assert_eq!(after.from, expected); assert_eq!(after.to, before.to); }
                CanvasConnectorEnd::To => { assert_eq!(after.to, expected); assert_eq!(after.from, before.from); }
            }
            assert_eq!(after.manual_route.as_ref(), Some(&route));
            assert!(drag_preview(scene, &drag).is_some());
            document.apply_visual_transaction(&[VisualOperation::ReplaceObject(edited)]).unwrap();
            assert!(!drag_source_current(&drag, document.visual_scene().unwrap(), &BTreeSet::from([id])));
            assert!(document.undo().unwrap());
            assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == id), Some(&original));
        }
    }

    #[::core::prelude::v1::test]
    fn coincident_connector_endpoints_have_distinct_hit_targets() {
        let (mut document, id) = route_test_document();
        let mut object = document.visual_scene().unwrap().objects.iter().find(|object| object.id == id).unwrap().clone();
        let VisualObjectKind::Connector { connector } = &mut object.kind else { panic!("expected connector"); };
        connector.to = connector.from;
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(object)]).unwrap();
        let scene = document.visual_scene().unwrap();
        let projection = project_visual_scene(scene).unwrap();
        let map = CanvasMapping {
            viewport: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 1200.0, y: 1000.0 } },
            clip: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 1200.0, y: 1000.0 } },
            center: ScenePoint::default(), zoom: 1.0,
        };
        let handles = visual_canvas_selection_handles(scene, &projection, &BTreeSet::from([id]), projection.items.len(), map);
        for end in [CanvasConnectorEnd::From, CanvasConnectorEnd::To] {
            let kind = CanvasHandleKind::ConnectorEndpoint { object_id: id, end };
            let handle = handles.iter().find(|handle| handle.kind == kind).unwrap();
            assert_eq!(visual_canvas_hit_test(&projection, projection.items.len(), &handles, map, map.world_to_screen(handle.center), 1.0), CanvasHit::Handle(kind));
        }
    }

    #[::core::prelude::v1::test]
    fn rotated_corner_and_object_rotation_use_shared_transform_geometry() {
        let (mut document, _) = route_test_document();
        let mut object = document.visual_scene().unwrap().objects.iter()
            .find(|object| matches!(object.kind, VisualObjectKind::Primitive { .. })).unwrap().clone();
        object.transform.rotation_degrees = 90.0;
        let id = object.id;
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(object.clone())]).unwrap();
        let scene = document.visual_scene().unwrap();
        let projection = project_visual_scene(scene).unwrap();
        let selected = BTreeSet::from([id]);
        let (mode, objects) = transform_handle_mode(scene, &projection, &selected,
            CanvasHandleKind::ResizeCorner { object_id: id, sign_x: 1, sign_y: 1 }).unwrap();
        let resized = preview_visual_transforms(&objects, mode, ScenePoint::default(), ScenePoint { x: -10.0, y: 20.0 }).unwrap();
        assert!((resized[0].transform.width - object.transform.width - 20.0).abs() < 1e-8);
        assert!((resized[0].transform.height - object.transform.height - 10.0).abs() < 1e-8);
        let (mode, objects) = transform_handle_mode(scene, &projection, &selected, CanvasHandleKind::RotateObject { object_id: id }).unwrap();
        let center = ScenePoint { x: object.transform.x, y: object.transform.y };
        let rotated = preview_visual_transforms(&objects, mode,
            ScenePoint { x: center.x + 50.0, y: center.y }, ScenePoint { x: center.x, y: center.y + 50.0 }).unwrap();
        assert!((rotated[0].transform.rotation_degrees + 180.0).abs() < 1e-8);
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(rotated[0].clone())]).unwrap();
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|item| item.id == id), Some(&object));
    }

    #[::core::prelude::v1::test]
    fn group_and_multi_transform_handles_use_expanded_bounds_and_exclude_connectors() {
        let (mut document, connector) = route_test_document();
        let ids: Vec<_> = document.visual_scene().unwrap().objects.iter()
            .filter(|object| matches!(object.kind, VisualObjectKind::Primitive { .. })).map(|object| object.id).collect();
        let grouped = document.apply_visual_transaction(&[VisualOperation::Group {
            frame: VisualObjectDraft {
                layer_id: DEFAULT_LAYER_ID, transform: VisualTransform::default(),
                style: VisualStyle::default(), kind: VisualObjectKind::Container { label: "Group".into() },
            }, members: ids.clone(),
        }]).unwrap().created_objects[0];
        let scene = document.visual_scene().unwrap();
        let projection = project_visual_scene(scene).unwrap();
        let selection = BTreeSet::from([grouped, connector]);
        let bounds = visual_canvas_selection_bounds(scene, &projection, &selection, projection.items.len()).unwrap();
        let (mode, objects) = transform_handle_mode(scene, &projection, &selection, CanvasHandleKind::RotateSelection).unwrap();
        let pivot = ScenePoint { x: (bounds.min.x + bounds.max.x) / 2.0, y: (bounds.min.y + bounds.max.y) / 2.0 };
        assert_eq!(mode, VisualTransformMode::RotateSelection { pivot });
        assert_eq!(objects.len(), 3);
        assert!(objects.iter().all(|object| object.id != connector));
        let (mode, _) = transform_handle_mode(scene, &projection, &selection, CanvasHandleKind::ResizeSelection).unwrap();
        assert_eq!(mode, VisualTransformMode::ResizeSelection { pivot });
        let mut drag = Drag {
            token: Rc::new(()), capture: Rc::new(Cell::new(true)), _activation: None,
            mount: utility_mount::MountOwner::default().attach(), identity: RenderDocumentIdentity::fresh(),
            revision: document.visual_revision().unwrap(), start: pivot, current: pivot, objects,
            connector: None, endpoint: None,
            transform: Some(TransformDrag { mode, mapping: CanvasMapping {
                viewport: bounds, clip: bounds, center: pivot, zoom: 1.0,
            }, selection: selection.clone(), translation: None }),
        };
        assert!(drag_objects(&drag).is_none());
        assert!(drag_source_current(&drag, scene, &selection));
        assert!(!drag_source_current(&drag, scene, &BTreeSet::from([grouped])));
        drag.start = ScenePoint { x: pivot.x + 100.0, y: pivot.y };
        drag.current = ScenePoint { x: f64::NAN, y: pivot.y };
        assert!(drag_objects(&drag).is_none());
        drag.current = ScenePoint { x: pivot.x + 200.0, y: pivot.y };
        let edited = drag_objects(&drag).unwrap();
        assert!(drag_preview(scene, &drag).is_some());
        let operations: Vec<_> = edited.into_iter().map(VisualOperation::ReplaceObject).collect();
        document.apply_visual_transaction(&operations).unwrap();
        assert!(!drag_source_current(&drag, document.visual_scene().unwrap(), &selection));
        assert!(document.undo().unwrap());
        assert!(drag_source_current(&drag, document.visual_scene().unwrap(), &selection));
    }

    #[::core::prelude::v1::test]
    fn visual_translation_snap_freezes_preview_and_fast_release_geometry() {
        let (mut document, _) = route_test_document();
        let scene = document.visual_scene().unwrap();
        let mut primitives = scene.objects.iter().filter(|object| matches!(object.kind, VisualObjectKind::Primitive { .. }));
        let original = primitives.next().unwrap().clone();
        let target = primitives.next().unwrap().clone();
        let base = Arc::new(project_visual_scene(scene).unwrap());
        let selection = BTreeSet::from([original.id]);
        let viewport = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 1000., y: 700. } };
        let map = CanvasMapping { viewport, clip: viewport, center: ScenePoint::default(), zoom: 1. };
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let identity = RenderDocumentIdentity::fresh();
        let revision = document.visual_revision().unwrap();
        let start = ScenePoint { x: original.transform.x, y: original.transform.y };
        let release = map.world_to_screen(ScenePoint { x: target.transform.x - 3., y: target.transform.y });
        let build = || Drag {
            token: Rc::new(()), capture: Rc::new(Cell::new(true)), _activation: None,
            mount: mount.clone(), identity: identity.clone(), revision, start, current: start,
            objects: vec![original.clone()], connector: None, endpoint: None,
            transform: Some(TransformDrag {
                mode: VisualTransformMode::Translate, mapping: map, selection: selection.clone(),
                translation: Some(TranslationSnap { base: base.clone(), guides: Vec::new() }),
            }),
        };
        let mut moved = build();
        update_drag_pointer(&mut moved, Some(scene), map, release);
        let preview = drag_preview(scene, &moved).unwrap();
        let snapped = preview.objects.iter().find(|object| object.id == original.id).unwrap().clone();
        assert_eq!(snapped.transform.x, target.transform.x);
        assert!(moved.transform.as_ref().unwrap().translation.as_ref().unwrap().guides
            .iter().any(|guide| guide.target_object == target.id));
        update_drag_pointer(&mut moved, Some(scene), map, map.world_to_screen(start));
        assert!(moved.transform.as_ref().unwrap().translation.as_ref().unwrap().guides.is_empty());
        assert!(drag_objects(&moved).is_none());

        let mut immediate_release = build();
        update_drag_pointer(&mut immediate_release, Some(scene), map, release);
        assert_eq!(drag_objects(&immediate_release).unwrap(), vec![snapped.clone()]);
        assert!(drag_mapping_current(&immediate_release, map));
        let narrower = SceneRect { max: ScenePoint { x: 500., y: 700. }, ..viewport };
        assert!(!drag_mapping_current(&immediate_release, CanvasMapping { clip: narrower, ..map }));
        assert!(!drag_mapping_current(&immediate_release, CanvasMapping { zoom: 2., ..map }));
        let mut canvas = CanvasState::default();
        canvas.drag = Some(immediate_release);
        assert!(canvas.cancel_canvas_drag());
        assert_eq!(document.visual_revision(), Some(revision));
        assert!(canvas.drag.is_none());
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(snapped.clone())]).unwrap();
        assert_eq!(document.visual_revision(), Some(revision + 1));
        assert!(document.undo().unwrap());
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == original.id), Some(&original));
        assert!(document.redo().unwrap());
        assert_eq!(document.visual_scene().unwrap().objects.iter().find(|object| object.id == snapped.id), Some(&snapped));
    }

    #[::core::prelude::v1::test]
    fn capture_receipt_handles_release_or_exit_before_repaint_without_consuming_replacement() {
        let (document, id) = route_test_document();
        let mount = utility_mount::MountOwner::default().attach();
        let identity = RenderDocumentIdentity::fresh();
        let map = CanvasMapping {
            viewport: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 800.0, y: 600.0 } },
            clip: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 800.0, y: 600.0 } },
            center: ScenePoint::default(), zoom: 1.0,
        };
        // The painted listeners own this receipt before mouse-down occurs.
        let painted = Rc::new(Cell::new(false));
        let mut drag = point_test_drag(&document, id, 0, map, mount.clone(), identity.clone());
        drag.capture = painted.clone();
        painted.set(true);
        let revision = document.visual_revision();
        let token = captured_drag_token(Some(&drag), &painted, &mount, &identity, revision).unwrap();
        assert!(same_drag(Some(&drag), Some(&token))); // release or exit before another paint
        assert!(captured_drag_token(Some(&drag), &painted, &mount, &identity, None).is_none());
        assert!(captured_drag_token(None, &painted, &mount, &identity, revision).is_none());
        assert!(painted.replace(true)); // a consumed receipt cannot start another gesture
        let replacement = point_test_drag(&document, id, 0, map, mount.clone(), identity.clone());
        assert!(captured_drag_token(Some(&replacement), &painted, &mount, &identity, revision).is_none());
        assert!(!same_drag(Some(&replacement), Some(&token)));
    }

    #[::core::prelude::v1::test]
    fn connector_point_drag_uses_frozen_mapping_and_commits_once() {
        let (mut document, id) = route_test_document();
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let identity = RenderDocumentIdentity::fresh();
        let map = CanvasMapping {
            viewport: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 800.0, y: 600.0 } },
            clip: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 800.0, y: 600.0 } },
            center: ScenePoint::default(), zoom: 2.0,
        };
        let selected = BTreeSet::from([id]);
        let mut drag = point_test_drag(&document, id, 0, map, mount.clone(), identity.clone());
        assert!(drag_objects(&drag).is_none());
        assert!(drag_source_current(&drag, document.visual_scene().unwrap(), &selected));
        assert!(!drag_source_current(&drag, document.visual_scene().unwrap(), &BTreeSet::new()));
        assert!(!same_drag(Some(&drag), Some(&Rc::new(()))));
        let screen = map.world_to_screen(drag.start);
        drag.current = drag.connector.as_ref().unwrap().mapping.screen_to_world(ScenePoint { x: screen.x + 20.0, y: screen.y - 10.0 });
        let original = &drag.connector.as_ref().unwrap().route;
        let VisualManualRoute::Polyline { points: before } = original else { panic!("expected polyline"); };
        let edited = drag_objects(&drag).unwrap().remove(0);
        let VisualObjectKind::Connector { connector } = &edited.kind else { panic!("expected connector"); };
        let Some(VisualManualRoute::Polyline { points: after }) = &connector.manual_route else { panic!("expected polyline"); };
        assert!((after[0].x - before[0].x - 10.0).abs() < 1e-8);
        assert!((after[0].y - before[0].y + 5.0).abs() < 1e-8);
        assert!(drag_preview(document.visual_scene().unwrap(), &drag).is_some());
        let revision = document.visual_revision();
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(edited)]).unwrap();
        assert!(!drag_current(&drag, &mount, &identity, document.visual_revision()));
        assert!(!drag_source_current(&drag, document.visual_scene().unwrap(), &selected));
        assert!(document.undo().unwrap());
        assert!(document.redo().unwrap());
        assert_ne!(revision, document.visual_revision());
        drag.current.x = f64::INFINITY;
        assert!(drag_objects(&drag).is_none());
    }

    #[::core::prelude::v1::test]
    fn connector_cubic_handles_seed_and_preserve_other_control() {
        let (mut document, id) = route_test_document();
        let mut object = document.visual_scene().unwrap().objects.iter().find(|object| object.id == id).unwrap().clone();
        let VisualObjectKind::Connector { connector } = &mut object.kind else { panic!("expected connector"); };
        connector.route = VisualConnectorRoute::Curved;
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(object)]).unwrap();
        let map = CanvasMapping {
            viewport: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 800.0, y: 600.0 } },
            clip: SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 800.0, y: 600.0 } },
            center: ScenePoint::default(), zoom: 1.0,
        };
        let mut drag = point_test_drag(&document, id, 1, map, utility_mount::MountOwner::default().attach(), RenderDocumentIdentity::fresh());
        let VisualManualRoute::Cubic { control1, control2 } = drag.connector.as_ref().unwrap().route.clone() else { panic!("expected cubic"); };
        drag.current.x += 12.0;
        let edited = drag_objects(&drag).unwrap().remove(0);
        let VisualObjectKind::Connector { connector } = &edited.kind else { panic!("expected connector"); };
        let Some(VisualManualRoute::Cubic { control1: actual1, control2: actual2 }) = connector.manual_route.as_ref() else { panic!("expected cubic"); };
        assert_eq!(*actual1, control1);
        assert_eq!(actual2.x, control2.x + 12.0);
        assert_eq!(actual2.y, control2.y);
        document.apply_visual_transaction(&[VisualOperation::ReplaceObject(edited)]).unwrap();
        let existing = point_test_drag(&document, id, 0, map, utility_mount::MountOwner::default().attach(), RenderDocumentIdentity::fresh());
        let VisualManualRoute::Cubic { control2: retained, .. } = existing.connector.unwrap().route else { panic!("expected cubic"); };
        assert_eq!(retained.x, control2.x + 12.0);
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
            token: Rc::new(()), capture: Rc::new(Cell::new(true)), _activation: None,
            mount: mount.clone(), identity: identity.clone(), revision,
            start: ScenePoint::default(), current: ScenePoint { x: 20.0, y: 10.0 },
            objects: document.visual_scene().unwrap().objects.iter()
                .filter(|object| object.id == outcome.created_objects[0]).cloned().collect(),
            connector: None, endpoint: None, transform: None,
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
    fn reset_zoom_preserves_canvas_center() {
        let mut canvas = CanvasState::default();
        canvas.center = ScenePoint { x: 123.0, y: -456.0 };
        canvas.zoom = 0.25;
        canvas.reset_zoom();
        assert_eq!(canvas.zoom, 1.0);
        assert_eq!(canvas.center, ScenePoint { x: 123.0, y: -456.0 });
        assert!(!canvas.fit_pending.get());
    }

    #[::core::prelude::v1::test]
    fn new_visual_fits_above_native_scale_and_reset_retires_old_fit() {
        let mut document = DiagramDocumentController::new();
        document.request_new_visual().unwrap();
        let projection = project_visual_scene(document.visual_scene().unwrap()).unwrap();
        let content = projection.bounds.unwrap();
        let bounds = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(816.), px(440.)));
        let (center, zoom) = fit_view(bounds, content).unwrap();
        assert_eq!(center, content.center());
        assert!(zoom > 1.0);
        let mut canvas = CanvasState::default();
        let retired = canvas.fit_pending.clone();
        canvas.reset_for_document();
        assert!(canvas.fit_pending.get());
        assert!(!Rc::ptr_eq(&retired, &canvas.fit_pending));
        canvas.reset_zoom();
        assert!(!canvas.fit_pending.get());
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
