use super::*;
use multi_launcher::diagram::{
    DiagramDocument, DiagramScene, EdgeId, FlowDirection, GraphOperation, GroupId, MAX_DIAGRAM_EDGES, MAX_DIAGRAM_GROUPS,
    MAX_DIAGRAM_NODES, MAX_LABEL_BYTES, MermaidColor, MermaidNodeStyle, NodeId, NodeShape,
    SceneError, SceneMetrics, ScenePoint, SceneRect, CubicBezier, NodePosition, build_scene, moved_positions, next_mermaid_group, next_mermaid_node,
};
use std::collections::BTreeSet;
use super::preview_camera::{NodeDragAnchor, PaintedMapping};
use gpui_kit::component::{Sizable as _, button::ButtonVariants as _};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum StructureKind { Nodes, Edges, Groups }

impl StructureKind {
    const ALL: [Self; 3] = [Self::Nodes, Self::Edges, Self::Groups];

    fn title(self) -> &'static str {
        match self { Self::Nodes => "Nodes", Self::Edges => "Edges", Self::Groups => "Groups" }
    }

    fn count(self, graph: &DiagramDocument) -> usize {
        match self { Self::Nodes => graph.nodes.len(), Self::Edges => graph.edges.len(), Self::Groups => graph.groups.len() }
    }

    fn rows(self, graph: &DiagramDocument) -> Vec<(GraphElement, String)> {
        match self {
            Self::Nodes => graph.nodes.iter().map(|node| (GraphElement::Node(node.id.clone()),
                format!("{}  {}", node.id, node.label.replace('\n', " ")))).collect(),
            Self::Edges => graph.edges.iter().map(|edge| (GraphElement::Edge(edge.id),
                format!("{} → {}  {}", edge.from, edge.to, edge.label.as_deref().unwrap_or("(unlabeled)")))).collect(),
            Self::Groups => graph.groups.iter().map(|group| (GraphElement::Group(group.id.clone()),
                format!("{}  {}", group.id, group.label))).collect(),
        }
    }
}

/// Stock collapsing headers retain their state for each title/count combination.
#[derive(Default)]
pub(super) struct StructureLists {
    expanded: BTreeSet<(StructureKind, usize)>,
}

impl StructureLists {
    fn open(&self, kind: StructureKind, count: usize) -> bool { self.expanded.contains(&(kind, count)) }

    fn toggle(&mut self, kind: StructureKind, count: usize) {
        if !self.expanded.remove(&(kind, count)) { self.expanded.insert((kind, count)); }
    }
}

#[derive(Clone)]
struct StructureDisplayReceipt {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    mode: ViewMode,
    key: PreviewKey,
    lifecycle: u64,
    graph: Option<GraphReceipt>,
}

impl StructureDisplayReceipt {
    fn current(&self, studio: &DiagramStudio, window: &mut Window, cx: &mut Context<DiagramStudio>) -> bool {
        self.mount.is_current() && self.mount.matches(&studio.mount) && self.host == studio.host.window_id()
            && self.host == window.window_handle().window_id() && self.native == studio.native
            && self.identity == studio.identity && self.mode == studio.mode && !studio.mode.is_source()
            && studio.preview.lifecycle() == self.lifecycle
            && studio.preview.structural_view().is_some_and(|(key, _, _, _)| *key == self.key)
            && !studio.busy() && !studio.pending() && !studio.source_split_active()
            && !studio.editor_camera.structural_capture_active() && !studio.inline_label_active()
            && !studio.visual.connector_tool_active() && !studio.visual.template_interaction_blocked()
            && !window.has_active_prompt() && studio.input_owner_current(window, cx)
            && !studio.source.read(cx).has_active_composition()
            && studio.mermaid_graph_rehost_ready(cx) && studio.mermaid_colors_rehost_ready(cx)
    }
}

#[derive(Default)]
pub(super) struct GraphPanel {
    selection: GraphSelection,
    selection_token: Rc<()>,
    draft: Option<GraphDraft>,
    nudge_preview: Option<NudgePreview>,
}

struct NudgePreview {
    continuation: NudgeContinuation,
    receipt: GraphReceipt,
}

// A keyboard nudge may outpace raster rendering. Only a successful nudge can
// carry authority forward while this exact structural display remains shown.
struct NudgeContinuation {
    display: PreviewKey,
    lifecycle: u64,
    revision: u64,
}

impl NudgeContinuation {
    fn admits(&self, action: GraphShortcut, display: &PreviewKey, lifecycle: u64, revision: u64) -> bool {
        matches!(action, GraphShortcut::Nudge { .. }) && self.display == *display
            && self.lifecycle == lifecycle && self.revision == revision
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct GraphSelection {
    primary: Option<GraphElement>,
    nodes: BTreeSet<NodeId>,
}

impl GraphSelection {
    fn pick(&mut self, element: Option<GraphElement>, extend: bool) {
        match element {
            Some(GraphElement::Node(id)) if extend => {
                if self.nodes.remove(&id) {
                    self.primary = self.nodes.last().cloned().map(GraphElement::Node);
                } else {
                    self.nodes.insert(id.clone());
                    self.primary = Some(GraphElement::Node(id));
                }
            }
            Some(GraphElement::Node(id)) => {
                self.nodes.clear();
                self.nodes.insert(id.clone());
                self.primary = Some(GraphElement::Node(id));
            }
            other => {
                self.nodes.clear();
                self.primary = other;
            }
        }
    }

    fn all_nodes(graph: &DiagramDocument) -> Self {
        let nodes: BTreeSet<_> = graph.nodes.iter().map(|node| node.id.clone()).collect();
        let primary = nodes.last().cloned().map(GraphElement::Node);
        Self { primary, nodes }
    }

    fn removal(&self) -> Option<GraphOperation> {
        if !self.nodes.is_empty() {
            return Some(GraphOperation::RemoveNodes { ids: self.nodes.iter().cloned().collect() });
        }
        match &self.primary {
            Some(GraphElement::Node(id)) => Some(GraphOperation::RemoveNode { id: id.clone() }),
            Some(GraphElement::Edge(id)) => Some(GraphOperation::RemoveEdge { id: *id }),
            Some(GraphElement::Group(id)) => Some(GraphOperation::RemoveGroup { id: id.clone() }),
            None => None,
        }
    }

    fn positions(&self, graph: &DiagramDocument) -> Vec<NodePosition> {
        graph.nodes.iter().filter(|node| self.nodes.contains(&node.id))
            .map(|node| NodePosition { id: node.id.clone(), position: node.position }).collect()
    }

    fn exists_in(&self, graph: &DiagramDocument) -> bool {
        self.primary.as_ref().is_none_or(|element| element.exists(graph))
            && graph.nodes.iter().filter(|node| self.nodes.contains(&node.id)).count() == self.nodes.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GraphShortcut { SelectAll, Remove, Nudge { dx: i32, dy: i32 } }

fn node_move_operation(original: &[NodePosition], delta: ScenePoint) -> Result<Option<GraphOperation>, String> {
    if original.is_empty() { return Ok(None); }
    let positions = moved_positions(original, delta)?;
    Ok((positions.as_slice() != original).then_some(GraphOperation::MoveNodes { positions }))
}

fn screen_bounds(rect: SceneRect, mapping: PaintedMapping) -> SceneRect {
    SceneRect { min: mapping.world_to_screen(rect.min), max: mapping.world_to_screen(rect.max) }
}

fn expand(rect: SceneRect, padding: f64) -> SceneRect {
    SceneRect {
        min: ScenePoint { x: rect.min.x - padding, y: rect.min.y - padding },
        max: ScenePoint { x: rect.max.x + padding, y: rect.max.y + padding },
    }
}

fn curve_points(curve: CubicBezier, mapping: PaintedMapping) -> [ScenePoint; 21] {
    std::array::from_fn(|index| {
        let t = index as f64 / 20.;
        let u = 1. - t;
        mapping.world_to_screen(ScenePoint {
            x: curve.start.x * u.powi(3) + 3. * curve.control1.x * u.powi(2) * t + 3. * curve.control2.x * u * t.powi(2) + curve.end.x * t.powi(3),
            y: curve.start.y * u.powi(3) + 3. * curve.control1.y * u.powi(2) * t + 3. * curve.control2.y * u * t.powi(2) + curve.end.y * t.powi(3),
        })
    })
}

fn points_bounds(points: &[ScenePoint]) -> Option<SceneRect> {
    let first = *points.first()?;
    Some(points.iter().skip(1).fold(SceneRect { min: first, max: first }, |bounds, point| SceneRect {
        min: ScenePoint { x: bounds.min.x.min(point.x), y: bounds.min.y.min(point.y) },
        max: ScenePoint { x: bounds.max.x.max(point.x), y: bounds.max.y.max(point.y) },
    }))
}

fn graph_hit_test(scene: &DiagramScene, mapping: PaintedMapping, point: ScenePoint) -> Option<GraphElement> {
    if !mapping.contains_image(point) { return None; }
    // Reverse the paint order so the topmost item receives the click.
    if let Some(node) = scene.nodes.iter().rev().find(|node| screen_bounds(node.bounds, mapping).contains_point(point)) {
        return Some(GraphElement::Node(node.id.clone()));
    }
    if let Some(edge) = scene.edges.iter().rev().find(|edge| {
        points_bounds(&curve_points(edge.path, mapping)).is_some_and(|bounds| expand(bounds, 8.).contains_point(point))
    }) {
        return Some(GraphElement::Edge(edge.id));
    }
    scene.groups.iter().rev().find(|group| expand(screen_bounds(group.label_bounds, mapping), 4.).contains_point(point))
        .map(|group| GraphElement::Group(group.id.clone()))
}

fn same_canvas_target(pressed_map: PaintedMapping, pressed: &Option<GraphElement>,
    released_map: PaintedMapping, released: &Option<GraphElement>,
) -> bool {
    pressed_map == released_map && pressed == released
}

pub(super) struct GraphPress {
    receipt: GraphReceipt,
    mapping: PaintedMapping,
    target: Option<GraphElement>,
}

impl GraphPress {
    pub(super) fn mapping(&self) -> PaintedMapping { self.mapping }
}

#[derive(Clone, PartialEq)]
pub(super) struct DragFrame {
    pub(super) serial: u64,
    pub(super) mapping: PaintedMapping,
    pub(super) delta: ScenePoint,
    pub(super) nodes: Arc<[NodeId]>,
}

pub(super) struct GraphDrag {
    receipt: GraphReceipt,
    mapping: PaintedMapping,
    anchor: NodeDragAnchor,
    delta: ScenePoint,
    original: Vec<NodePosition>,
    nodes: Arc<[NodeId]>,
}

impl GraphDrag {
    pub(super) fn mapping(&self) -> PaintedMapping { self.mapping }

    pub(super) fn document_current(&self, studio: &DiagramStudio, cx: &App) -> bool {
        self.receipt.document_current(studio, cx)
    }

    pub(super) fn frame(&self, serial: u64) -> DragFrame {
        DragFrame { serial, mapping: self.mapping, delta: self.delta, nodes: self.nodes.clone() }
    }
}

pub(super) fn project_graph_drag(scene: &DiagramScene, frame: &DragFrame) -> DiagramScene {
    let mut scene = scene.clone();
    let nodes: BTreeSet<_> = frame.nodes.iter().collect();
    let translate = |rect: SceneRect| SceneRect {
        min: ScenePoint { x: rect.min.x + frame.delta.x, y: rect.min.y + frame.delta.y },
        max: ScenePoint { x: rect.max.x + frame.delta.x, y: rect.max.y + frame.delta.y },
    };
    for node in &mut scene.nodes {
        if nodes.contains(&node.id) {
            node.bounds = translate(node.bounds);
            node.label_bounds = translate(node.label_bounds);
        }
    }
    scene
}

pub(super) fn canvas_frame_is_current(expected: Option<&PreviewKey>, painted: &PreviewKey) -> bool {
    expected == Some(painted)
}

pub(super) fn paint_graph_selection(scene: &DiagramScene, selection: &GraphSelection, mapping: PaintedMapping,
    clip: gpui::Bounds<Pixels>, window: &mut Window,
) {
    let Some(visible) = mapping.visible_bounds() else { return; };
    let clip = clip.intersect(&visible);
    let point = |p: ScenePoint| gpui::point(px(p.x as f32), px(p.y as f32));
    let rect = |r: SceneRect| {
        let r = screen_bounds(r, mapping);
        gpui::Bounds::from_corners(point(r.min), point(r.max))
    };
    let color = gpui::rgb(0x326cbe);
    window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| {
        for group in &scene.groups {
            if selection.primary.as_ref() == Some(&GraphElement::Group(group.id.clone())) {
                window.paint_quad(gpui::quad(rect(group.bounds), px(10.), gpui::transparent_black(), px(2.), color, gpui::BorderStyle::Solid));
            }
        }
        for edge in &scene.edges {
            if selection.primary.as_ref() != Some(&GraphElement::Edge(edge.id)) { continue; }
            let points = curve_points(edge.path, mapping);
            let mut path = gpui::PathBuilder::stroke(px(2.5));
            path.move_to(point(points[0]));
            for p in &points[1..] { path.line_to(point(*p)); }
            if let Ok(path) = path.build() { window.paint_path(path, color); }
            let arrow = edge.arrowhead;
            let mut path = gpui::PathBuilder::stroke(px(1.6));
            path.move_to(point(mapping.world_to_screen(arrow.left)));
            path.line_to(point(mapping.world_to_screen(arrow.tip)));
            path.line_to(point(mapping.world_to_screen(arrow.right)));
            if let Ok(path) = path.build() { window.paint_path(path, color); }
        }
        for node in &scene.nodes {
            if !selection.nodes.contains(&node.id) { continue; }
            let bounds = screen_bounds(node.bounds, mapping);
            if node.shape == NodeShape::Diamond {
                let center = bounds.center();
                let mut path = gpui::PathBuilder::stroke(px(2.));
                path.move_to(point(ScenePoint { x: center.x, y: bounds.min.y }));
                path.line_to(point(ScenePoint { x: bounds.max.x, y: center.y }));
                path.line_to(point(ScenePoint { x: center.x, y: bounds.max.y }));
                path.line_to(point(ScenePoint { x: bounds.min.x, y: center.y }));
                path.close();
                if let Ok(path) = path.build() { window.paint_path(path, color); }
            } else {
                let radius = if node.shape == NodeShape::Rounded { 12. } else { 2. };
                window.paint_quad(gpui::quad(rect(node.bounds), px(radius), gpui::transparent_black(), px(2.), color, gpui::BorderStyle::Solid));
            }
        }
    });
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum GraphElement {
    Node(NodeId),
    Edge(EdgeId),
    Group(GroupId),
}

impl GraphElement {
    fn label(&self) -> String {
        match self {
            Self::Node(id) => format!("Node {}", id.as_str()),
            Self::Edge(id) => format!("Edge #{}", id.get()),
            Self::Group(id) => format!("Group {}", id.as_str()),
        }
    }

    fn exists(&self, graph: &DiagramDocument) -> bool {
        match self {
            Self::Node(id) => graph.nodes.iter().any(|node| &node.id == id),
            Self::Edge(id) => graph.edges.iter().any(|edge| &edge.id == id),
            Self::Group(id) => graph.groups.iter().any(|group| &group.id == id),
        }
    }
}

struct GraphDraft {
    receipt: Rc<()>,
    revision: u64,
    element: GraphElement,
    label: Entity<InputState>,
    fields: DraftFields,
}

enum DraftFields {
    Node { colors: [Entity<InputState>; 3], shape: NodeShape, group: Option<GroupId> },
    Edge { from: NodeId, to: NodeId },
    Group,
}

#[derive(Clone, Copy)]
enum EdgeEnd { From, To }

fn default_edge_operation(graph: &DiagramDocument) -> Option<GraphOperation> {
    if graph.edges.len() >= MAX_DIAGRAM_EDGES { return None; }
    let [from, to, ..] = graph.nodes.as_slice() else { return None; };
    Some(GraphOperation::AddEdge { from: from.id.clone(), to: to.id.clone(), label: None })
}

fn new_group_operation(graph: &DiagramDocument) -> Result<(GraphElement, GraphOperation), String> {
    let id = next_mermaid_group(graph)?;
    Ok((GraphElement::Group(id.clone()), GraphOperation::AddGroup { id, label: "New group".into() }))
}

fn edge_operations(id: EdgeId, label: String, from: NodeId, to: NodeId) -> [GraphOperation; 2] {
    [
        GraphOperation::SetEdgeLabel { id, label: (!label.is_empty()).then_some(label) },
        GraphOperation::ReconnectEdge { id, from, to },
    ]
}

const COLORS: [&str; 3] = ["Fill", "Border", "Text"];
const SHAPES: [(NodeShape, &str); 3] = [
    (NodeShape::Rectangle, "Rectangle"), (NodeShape::Rounded, "Rounded"), (NodeShape::Diamond, "Diamond"),
];
const DIRECTIONS: [FlowDirection; 5] = [
    FlowDirection::TopDown, FlowDirection::TopBottom, FlowDirection::LeftRight,
    FlowDirection::RightLeft, FlowDirection::BottomTop,
];

fn direction_operation(current: FlowDirection, expected: FlowDirection, choice: FlowDirection) -> Option<GraphOperation> {
    (current == expected && choice != current).then_some(GraphOperation::SetDirection(choice))
}

fn node_placement_center(graph: &DiagramDocument, accepted: Option<ScenePoint>) -> Result<ScenePoint, SceneError> {
    if let Some(center) = accepted { return Ok(center); }
    Ok(build_scene(graph, SceneMetrics::default())?.bounds.map_or_else(ScenePoint::default, |bounds| bounds.center()))
}

struct NodeValues {
    label: String,
    colors: [String; 3],
    shape: NodeShape,
    group: Option<GroupId>,
}

impl NodeValues {
    fn operations(&self, id: &NodeId) -> Result<[GraphOperation; 4], String> {
        let color = |raw: &str| {
            let raw = raw.trim();
            if raw.is_empty() { Ok(None) } else { MermaidColor::parse(raw).map(Some).map_err(str::to_owned) }
        };
        let [fill, stroke, text] = &self.colors;
        let style = MermaidNodeStyle { fill: color(fill)?, stroke: color(stroke)?, color: color(text)? };
        Ok([
            GraphOperation::SetNodeStyle { id: id.clone(), style },
            GraphOperation::SetNodeLabel { id: id.clone(), label: self.label.clone() },
            GraphOperation::SetNodeShape { id: id.clone(), shape: self.shape },
            GraphOperation::SetNodeGroup { id: id.clone(), group: self.group.clone() },
        ])
    }
}

impl GraphDraft {
    fn new(element: &GraphElement, graph: &DiagramDocument, revision: u64, window: &mut Window, cx: &mut Context<DiagramStudio>) -> Option<Self> {
        let (text, fields) = match element {
            GraphElement::Node(id) => {
                let node = graph.nodes.iter().find(|node| &node.id == id)?;
                let style = graph.node_styles.get(id).cloned().unwrap_or_default();
                let color = |value: Option<MermaidColor>| value.map_or_else(String::new, MermaidColor::hex);
                let colors = [style.fill, style.stroke, style.color].map(|value| {
                    cx.new(|cx| InputState::new(window, cx).character_limit(7).default_value(color(value)))
                });
                (node.label.clone(), DraftFields::Node { colors, shape: node.shape, group: node.group.clone() })
            }
            GraphElement::Edge(id) => {
                let edge = graph.edges.iter().find(|edge| &edge.id == id)?;
                (edge.label.clone().unwrap_or_default(), DraftFields::Edge { from: edge.from.clone(), to: edge.to.clone() })
            }
            GraphElement::Group(id) => {
                let group = graph.groups.iter().find(|group| &group.id == id)?;
                (group.label.clone(), DraftFields::Group)
            }
        };
        let label = cx.new(|cx| InputState::new(window, cx).character_limit(MAX_LABEL_BYTES).default_value(text));
        Some(Self { receipt: Rc::new(()), revision, element: element.clone(), label, fields })
    }

    fn inputs(&self) -> impl Iterator<Item = &Entity<InputState>> {
        let colors: &[Entity<InputState>] = match &self.fields {
            DraftFields::Node { colors, .. } => colors,
            DraftFields::Edge { .. } | DraftFields::Group => &[],
        };
        std::iter::once(&self.label).chain(colors)
    }

    fn operations(&self, cx: &App) -> Result<Vec<GraphOperation>, String> {
        let label = self.label.read(cx).value().to_string();
        match (&self.element, &self.fields) {
            (GraphElement::Node(id), DraftFields::Node { colors, shape, group }) => {
                NodeValues { label, colors: colors.each_ref().map(|input| input.read(cx).value().to_string()),
                    shape: *shape, group: group.clone() }.operations(id).map(Vec::from)
            }
            (GraphElement::Edge(id), DraftFields::Edge { from, to }) => {
                Ok(Vec::from(edge_operations(*id, label, from.clone(), to.clone())))
            }
            (GraphElement::Group(id), DraftFields::Group) => {
                Ok(vec![GraphOperation::SetGroupLabel { id: id.clone(), label }])
            }
            _ => Err("The graph property draft no longer matches its selection.".into()),
        }
    }
}

#[derive(Clone)]
pub(super) struct GraphReceipt {
    mount: utility_mount::MountReceipt,
    native: Option<NativeWindow>,
    host: WindowId,
    identity: RenderDocumentIdentity,
    editor: Entity<TextareaState>,
    revision: u64,
    selection: GraphSelection,
    selection_token: Rc<()>,
}

impl GraphReceipt {
    fn document_current(&self, studio: &DiagramStudio, cx: &App) -> bool {
        self.mount.is_current() && studio.mount.matches(&self.mount) && studio.host.window_id() == self.host
            && studio.native == self.native && studio.identity == self.identity && studio.source == self.editor
            && studio.mermaid_graph.selection == self.selection && !studio.busy() && !studio.pending()
            && Rc::ptr_eq(&studio.mermaid_graph.selection_token, &self.selection_token)
            && !studio.inline_label_active() && !studio.visual.connector_tool_active()
            && studio.mermaid_graph_rehost_ready(cx) && studio.mermaid_colors_rehost_ready(cx)
            && !studio.source.read(cx).has_active_composition()
            && studio.document.as_ref().and_then(DiagramDocumentController::session).is_some_and(|session| {
                session.revision() == self.revision && session.draft() == studio.source.read(cx).value().as_str()
                    && session.current_graph().is_some_and(|graph| self.selection.exists_in(graph))
            })
    }

    fn current(&self, studio: &DiagramStudio, window: &mut Window, cx: &mut Context<DiagramStudio>) -> bool {
        self.document_current(studio, cx) && window.window_handle().window_id() == self.host
            && !window.has_active_prompt() && studio.input_owner_current(window, cx)
    }
}

#[derive(Clone)]
enum GraphChoice {
    Select(Option<GraphElement>),
    Shape(NodeShape),
    Group(Option<GroupId>),
    Endpoint { end: EdgeEnd, expected: NodeId, node: NodeId },
    Direction { expected: FlowDirection, choice: FlowDirection },
}

impl DiagramStudio {
    pub(super) fn mermaid_structure_panel(&self, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let mut panel = div().flex().flex_col().gap_1().min_w_0()
            .child(Label::new("Structure").id("diagram-structure-heading"))
            .child(Label::new("Click list entries or nodes to inspect them.").id("diagram-structure-hint").whitespace_normal());
        let (Some((key, _, _, _)), Some(graph)) = (self.preview.structural_view(), self.preview.structural_graph()) else {
            return panel.child(Label::new("No valid graph preview.").id("diagram-structure-no-preview"));
        };
        let current = self.native_graph().filter(|(revision, _)| {
            canvas_frame_is_current(self.mermaid_preview_key(*revision).as_ref(), key)
        }).map(|(revision, _)| self.graph_receipt(revision));
        let receipt = StructureDisplayReceipt {
            mount: self.mount.clone(), host: self.host.window_id(), native: self.native, identity: self.identity.clone(),
            mode: self.mode, key: key.clone(), lifecycle: self.preview.lifecycle(), graph: current,
        };
        let blocked = locked || self.source.read(cx).has_active_composition() || !self.mermaid_graph_rehost_ready(cx)
            || !self.mermaid_colors_rehost_ready(cx) || self.source_split_active() || self.editor_camera.structural_capture_active();
        for kind in StructureKind::ALL {
            let count = kind.count(graph);
            let open = self.structure_lists.open(kind, count);
            let header = receipt.clone();
            let title = format!("{} ({count})", kind.title());
            panel = panel.child(Button::new(format!("diagram-mermaid-structure-{kind:?}-{count}"))
                .small().ghost().label(format!("{} {title}", if open { "▾" } else { "▸" }))
                .accessibility_label(format!("{} {title}", if open { "Collapse" } else { "Expand" }))
                .disabled(blocked).on_click(cx.listener(move |studio, _, window, cx| {
                    if !header.current(studio, window, cx) { return; }
                    studio.structure_lists.toggle(kind, count);
                    cx.notify();
                })));
            if !open { continue; }
            for (element, label) in kind.rows(graph) {
                let selected = match &element {
                    GraphElement::Node(id) => self.mermaid_graph.selection.nodes.contains(id),
                    _ => self.mermaid_graph.selection.primary.as_ref() == Some(&element),
                };
                let row = receipt.clone();
                let id = format!("diagram-mermaid-structure-row-{}", element.label());
                let accessible = format!("{} · {label}", element.label());
                panel = panel.child(Button::new(id).small().ghost().label(label).accessibility_label(accessible)
                    .selected(selected).disabled(blocked || receipt.graph.is_none())
                    .on_click(cx.listener(move |studio, event: &gpui::ClickEvent, window, cx| {
                        let modifiers = event.modifiers();
                        let extend = modifiers.shift || if cfg!(target_os = "macos") { modifiers.platform } else { modifiers.control };
                        studio.pick_mermaid_structure(&row, element.clone(), extend, window, cx);
                    })));
            }
        }
        panel
    }

    fn pick_mermaid_structure(&mut self, receipt: &StructureDisplayReceipt, element: GraphElement, extend: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !receipt.current(self, window, cx) { return; }
        let Some(graph_receipt) = &receipt.graph else { return; };
        if !graph_receipt.current(self, window, cx)
            || !canvas_frame_is_current(self.mermaid_preview_key(graph_receipt.revision).as_ref(), &receipt.key)
            || !self.native_graph().is_some_and(|(_, graph)| element.exists(graph))
        { return; }
        let mut next = self.mermaid_graph.selection.clone();
        next.pick(Some(element), extend);
        self.set_mermaid_selection(next, window, cx);
    }

    pub(super) fn graph_receipt(&self, revision: u64) -> GraphReceipt {
        GraphReceipt {
            mount: self.mount.clone(), native: self.native, host: self.host.window_id(),
            identity: self.identity.clone(), editor: self.source.clone(), revision,
            selection: self.mermaid_graph.selection.clone(),
            selection_token: self.mermaid_graph.selection_token.clone(),
        }
    }

    pub(super) fn native_graph(&self) -> Option<(u64, &DiagramDocument)> {
        let session = self.document.as_ref()?.session()?;
        Some((session.revision(), session.current_graph()?))
    }

    pub(super) fn mermaid_graph_rehost_ready(&self, cx: &App) -> bool {
        self.mermaid_graph.draft.as_ref().is_none_or(|draft| {
            draft.inputs().all(|input| !input.read(cx).has_active_composition())
        })
    }

    pub(super) fn mermaid_graph_focused(&self, window: &Window, cx: &App) -> bool {
        self.mermaid_graph.draft.as_ref().is_some_and(|draft| {
            draft.inputs().any(|input| input.focus_handle(cx).is_focused(window))
        })
    }

    pub(super) fn rebind_mermaid_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mermaid_graph_rehost_ready(cx) { return; }
        let Some(draft) = self.mermaid_graph.draft.as_mut() else { return; };
        let mut rebind = |original: &Entity<InputState>, limit| {
            let previous = original.read(cx);
            let value = previous.value();
            let range = previous.selected_range();
            let reversed = previous.is_selection_reversed();
            let input = cx.new(|cx| InputState::new(window, cx).character_limit(limit).default_value(value));
            input.update(cx, |input, cx| input.set_selected_range_with_direction(range, reversed, cx));
            input
        };
        draft.label = rebind(&draft.label, MAX_LABEL_BYTES);
        if let DraftFields::Node { colors, .. } = &mut draft.fields {
            *colors = colors.each_ref().map(|input| rebind(input, 7));
        }
        draft.receipt = Rc::new(());
    }

    pub(super) fn reconcile_mermaid_graph(&mut self) {
        if self.busy() { return; }
        let graph = self.document.as_ref().and_then(DiagramDocumentController::session)
            .and_then(|session| session.preview_graph());
        if self.mermaid_graph.selection.primary.as_ref().is_some_and(|element| !graph.is_some_and(|graph| element.exists(graph))) {
            self.mermaid_graph = GraphPanel::default();
        } else {
            let old_len = self.mermaid_graph.selection.nodes.len();
            self.mermaid_graph.selection.nodes.retain(|id| graph.is_some_and(|graph| graph.nodes.iter().any(|node| &node.id == id)));
            if self.mermaid_graph.selection.nodes.len() != old_len { self.mermaid_graph.selection_token = Rc::new(()); }
        }
    }

    pub(super) fn mermaid_graph_controls(&self, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let controls = div().flex().flex_wrap().gap_1();
        let Some((revision, graph)) = self.native_graph() else {
            return controls.child(Button::new("diagram-mermaid-add-node").label("Add node").disabled(true))
                .child(Button::new("diagram-mermaid-add-edge").label("Add edge").disabled(true))
                .child(Button::new("diagram-mermaid-add-group").label("Add group").disabled(true))
                .child(Button::new("diagram-mermaid-remove-selection").label("Remove selection").disabled(true))
                .child(Button::new("diagram-mermaid-auto-layout").label("Auto-layout").disabled(true))
                .child(Button::new("diagram-mermaid-direction").label("Direction").disabled(true));
        };
        let receipt = self.graph_receipt(revision);
        let add_receipt = receipt.clone();
        let edge_receipt = receipt.clone();
        let group_receipt = receipt.clone();
        let remove_receipt = receipt.clone();
        let layout_receipt = receipt.clone();
        let directions = DIRECTIONS.into_iter().map(|choice| {
            (GraphChoice::Direction { expected: graph.direction, choice }, choice.as_mermaid().to_owned(), choice == graph.direction)
        }).collect();
        let locked = locked || !self.mermaid_graph_rehost_ready(cx) || self.source.read(cx).has_active_composition();
        let selected = self.mermaid_graph.selection.primary.as_ref();
        let mut rows = vec![(GraphChoice::Select(None), "None".to_owned(), selected.is_none())];
        rows.extend(graph.nodes.iter().map(|node| {
            let element = GraphElement::Node(node.id.clone());
            let checked = selected == Some(&element);
            (GraphChoice::Select(Some(element.clone())), element.label(), checked)
        }));
        rows.extend(graph.edges.iter().map(|edge| {
            let element = GraphElement::Edge(edge.id);
            let checked = selected == Some(&element);
            let label = format!("{} · {} → {}", element.label(), edge.from.as_str(), edge.to.as_str());
            (GraphChoice::Select(Some(element)), label, checked)
        }));
        rows.extend(graph.groups.iter().map(|group| {
            let element = GraphElement::Group(group.id.clone());
            let checked = selected == Some(&element);
            (GraphChoice::Select(Some(element.clone())), element.label(), checked)
        }));
        let action = |button: Button, id, label, order, enabled: bool| {
            self.jump.button(button.label(label).disabled(!enabled), id, label, order, enabled, cx)
        };
        controls.child(action(Button::new("diagram-mermaid-add-node")
            .on_click(cx.listener(move |studio, _, window, cx| studio.add_mermaid_node(&add_receipt, window, cx))),
            "node", "Add node", 5, !locked && graph.nodes.len() < MAX_DIAGRAM_NODES))
            .child(action(Button::new("diagram-mermaid-add-edge")
                .on_click(cx.listener(move |studio, _, window, cx| studio.add_mermaid_edge(&edge_receipt, window, cx))),
                "edge", "Add edge", 6, !locked && default_edge_operation(graph).is_some()))
            .child(action(Button::new("diagram-mermaid-add-group")
                .on_click(cx.listener(move |studio, _, window, cx| studio.add_mermaid_group(&group_receipt, window, cx))),
                "group", "Add group", 7, !locked && graph.groups.len() < MAX_DIAGRAM_GROUPS))
            .child(action(Button::new("diagram-mermaid-remove-selection")
                .on_click(cx.listener(move |studio, _, window, cx| studio.remove_mermaid_selection(&remove_receipt, window, cx))),
                "remove", "Remove selection", 8, !locked && selected.is_some()))
            .child(action(Button::new("diagram-mermaid-auto-layout")
                .on_click(cx.listener(move |studio, _, window, cx| studio.auto_layout_mermaid_graph(&layout_receipt, window, cx))),
                "layout", "Auto-layout", 9, !locked))
            .child(self.graph_picker("diagram-mermaid-direction", format!("Direction: {}", graph.direction.as_mermaid()),
                directions, receipt.clone(), None, locked, cx))
            .child(self.graph_picker("diagram-mermaid-select-element", selected.map_or("Selection: None".into(), GraphElement::label),
                rows, receipt, None, locked, cx))
    }

    fn graph_picker(&self, id: &'static str, label: String, rows: Vec<(GraphChoice, String, bool)>,
        receipt: GraphReceipt, draft_token: Option<Rc<()>>, locked: bool, cx: &Context<Self>,
    ) -> impl IntoElement {
        let owner = cx.weak_entity();
        let order = match id {
            "diagram-mermaid-direction" => 10,
            "diagram-mermaid-select-element" => 11,
            "diagram-mermaid-node-shape" | "diagram-mermaid-edge-from" => 110,
            _ => 111,
        };
        let menu = self.jump.bind(Button::new(id).label(label.clone()).disabled(locked), id, !locked, cx)
            .dropdown_menu(move |mut menu, _, _| {
            for (choice, label, checked) in &rows {
                let selected = choice.clone();
                let owner = owner.clone();
                let receipt = receipt.clone();
                let draft_token = draft_token.clone();
                menu = menu.item(PopupMenuItem::new(label.clone()).checked(*checked)
                    .on_click(move |_, window, app| {
                        let selected = selected.clone();
                        let owner = owner.clone();
                        let receipt = receipt.clone();
                        let draft_token = draft_token.clone();
                        window.defer(app, move |window, app| {
                            let _ = owner.update(app, |studio, cx| {
                                if !studio.owns_focus(window, cx) || !receipt.current(studio, window, cx) { return; }
                                match selected {
                                    GraphChoice::Select(id) => {
                                        let mut selection = GraphSelection::default();
                                        selection.pick(id.clone(), false);
                                        if studio.mermaid_graph.selection != selection {
                                            studio.select_mermaid_element(id, window, cx);
                                        }
                                    }
                                    GraphChoice::Shape(shape) => {
                                        if let Some(GraphDraft { fields: DraftFields::Node { shape: current, .. }, .. }) =
                                            studio.current_graph_draft(draft_token.as_ref(), receipt.revision)
                                        { *current = shape; }
                                    }
                                    GraphChoice::Group(group) => {
                                        if let Some(GraphDraft { fields: DraftFields::Node { group: current, .. }, .. }) =
                                            studio.current_graph_draft(draft_token.as_ref(), receipt.revision)
                                        { *current = group; }
                                    }
                                    GraphChoice::Endpoint { end, expected, node } => {
                                        if let Some(GraphDraft { fields: DraftFields::Edge { from, to }, .. }) =
                                            studio.current_graph_draft(draft_token.as_ref(), receipt.revision)
                                        {
                                            let current = match end { EdgeEnd::From => from, EdgeEnd::To => to };
                                            if *current == expected { *current = node; }
                                        }
                                    }
                                    GraphChoice::Direction { expected, choice } => {
                                        if let Some((_, graph)) = studio.native_graph()
                                            && let Some(operation) = direction_operation(graph.direction, expected, choice)
                                        {
                                            studio.apply_mermaid_graph_transaction(&[operation], None, window, cx);
                                        }
                                    }
                                }
                                cx.notify();
                            });
                        });
                    }));
            }
            menu
        });
        self.jump.wrap(menu, id, &label, order, !locked, cx)
    }

    fn current_graph_draft(&mut self, token: Option<&Rc<()>>, revision: u64) -> Option<&mut GraphDraft> {
        let token = token?;
        let selected = self.mermaid_graph.selection.primary.as_ref();
        self.mermaid_graph.draft.as_mut().filter(|draft| {
            Rc::ptr_eq(&draft.receipt, token) && draft.revision == revision
                && selected == Some(&draft.element)
        })
    }

    pub(super) fn mermaid_graph_panel(&self, locked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        let draft = self.mermaid_graph.draft.as_ref()?;
        let current = self.native_graph();
        let stale = current.is_none_or(|(revision, _)| revision != draft.revision);
        let mut panel = div().id("diagram-mermaid-graph-properties").flex().flex_col().gap_1()
            .child(Label::new(draft.element.label()).id("diagram-graph-property-selection"));
        let Some((revision, graph)) = current else {
            return Some(panel.child(Label::new("Resolve the current Mermaid source before editing graph properties.").id("diagram-graph-properties-invalid")));
        };
        let receipt = self.graph_receipt(revision);
        let token = draft.receipt.clone();
        let actions_locked = locked || !self.mermaid_graph_rehost_ready(cx) || self.source.read(cx).has_active_composition();
        if stale {
            return Some(panel.child(Label::new("Source changed. Reload properties before applying.").id("diagram-graph-properties-stale"))
                .child(Button::new("diagram-mermaid-graph-reload").label("Reload properties").disabled(actions_locked)
                    .on_click(cx.listener(move |studio, _, window, cx| {
                        if receipt.current(studio, window, cx) && studio.mermaid_graph.draft.as_ref().is_some_and(|draft| Rc::ptr_eq(&draft.receipt, &token)) {
                            studio.reload_mermaid_draft(window, cx);
                            cx.notify();
                        }
                    }))));
        }
        let label = if matches!(draft.element, GraphElement::Edge(_)) { "Label (blank removes label)" } else { "Label" };
        panel = panel.child(div().flex().items_center().gap_1().child(Label::new(label).id("diagram-graph-property-label")).child(Input::new(&draft.label).disabled(locked)));
        let mut controls = div().flex().flex_wrap().gap_1();
        match &draft.fields {
            DraftFields::Node { colors, shape, group } => {
                panel = panel.child(Label::new("Node colors use #RGB or #RRGGBB. Blank inherits.").id("diagram-graph-colors-hint"));
                for (index, (label, input)) in COLORS.into_iter().zip(colors).enumerate() {
                    panel = panel.child(div().id(("diagram-graph-color-row", index)).flex().items_center().gap_1()
                        .child(Label::new(label).id("diagram-graph-color-label")).child(Input::new(input).disabled(locked)));
                }
                let shape_label = SHAPES.iter().find(|(item, _)| item == shape).map_or("Rectangle", |(_, label)| *label);
                let shapes = SHAPES.into_iter().map(|(item, label)| (GraphChoice::Shape(item), label.to_owned(), &item == shape)).collect();
                let mut groups = vec![(GraphChoice::Group(None), "None".into(), group.is_none())];
                groups.extend(graph.groups.iter().map(|candidate| {
                    (GraphChoice::Group(Some(candidate.id.clone())), candidate.id.as_str().to_owned(), group.as_ref() == Some(&candidate.id))
                }));
                controls = controls
                    .child(self.graph_picker("diagram-mermaid-node-shape", format!("Shape: {shape_label}"), shapes, receipt.clone(), Some(token.clone()), actions_locked, cx))
                    .child(self.graph_picker("diagram-mermaid-node-group", format!("Group: {}", group.as_ref().map_or("None", GroupId::as_str)),
                        groups, receipt.clone(), Some(token.clone()), actions_locked, cx));
            }
            DraftFields::Edge { from, to } => {
                for (end, id, label, current) in [
                    (EdgeEnd::From, "diagram-mermaid-edge-from", "From", from),
                    (EdgeEnd::To, "diagram-mermaid-edge-to", "To", to),
                ] {
                    let rows = graph.nodes.iter().map(|node| {
                        (GraphChoice::Endpoint { end, expected: current.clone(), node: node.id.clone() },
                            node.id.as_str().to_owned(), &node.id == current)
                    }).collect();
                    controls = controls.child(self.graph_picker(id, format!("{label}: {}", current.as_str()), rows,
                        receipt.clone(), Some(token.clone()), actions_locked, cx));
                }
            }
            DraftFields::Group => {}
        }
        let cancel_receipt = receipt.clone();
        let cancel_token = token.clone();
        panel = panel.child(controls
            .child(Button::new("diagram-mermaid-graph-apply").label("Apply properties").disabled(actions_locked)
                .on_click(cx.listener(move |studio, _, window, cx| studio.apply_mermaid_properties(&receipt, &token, window, cx))))
            .child(Button::new("diagram-mermaid-graph-cancel").label("Cancel").disabled(actions_locked)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if cancel_receipt.current(studio, window, cx)
                        && studio.current_graph_draft(Some(&cancel_token), cancel_receipt.revision).is_some()
                    {
                        studio.reload_mermaid_draft(window, cx);
                        cx.notify();
                    }
                }))));
        Some(panel)
    }

    fn select_mermaid_element(&mut self, selected: Option<GraphElement>, window: &mut Window, cx: &mut Context<Self>) {
        let draft = selected.as_ref().and_then(|element| {
            let (revision, graph) = self.native_graph()?;
            GraphDraft::new(element, graph, revision, window, cx)
        });
        if selected.is_none() || draft.is_some() {
            let mut selection = GraphSelection::default();
            selection.pick(selected, false);
            self.mermaid_graph = GraphPanel { selection, selection_token: Rc::new(()), draft, nudge_preview: None };
        }
    }

    fn reload_mermaid_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.mermaid_graph.selection.primary.as_ref().and_then(|element| {
            let (revision, graph) = self.native_graph()?;
            GraphDraft::new(element, graph, revision, window, cx)
        });
        if self.mermaid_graph.selection.primary.is_none() || draft.is_some() {
            self.mermaid_graph.draft = draft;
        }
    }

    fn set_mermaid_selection(&mut self, next: GraphSelection, window: &mut Window, cx: &mut Context<Self>) {
        if next == self.mermaid_graph.selection { return; }
        if next.primary != self.mermaid_graph.selection.primary {
            self.select_mermaid_element(next.primary.clone(), window, cx);
            if self.mermaid_graph.selection.primary != next.primary { return; }
        }
        if next != self.mermaid_graph.selection { self.mermaid_graph.selection_token = Rc::new(()); }
        self.mermaid_graph.selection = next;
        cx.notify();
    }

    pub(super) fn mermaid_canvas_shortcut(&mut self, action: GraphShortcut, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((revision, _)) = self.native_graph() else { return false; };
        let Some((source, _, _, _)) = self.preview.structural_view() else { return false; };
        let display = source.clone();
        if !canvas_frame_is_current(self.mermaid_preview_key(revision).as_ref(), &display) {
            let continuing_nudge = self.mermaid_graph.nudge_preview.as_ref().is_some_and(|preview| {
                preview.continuation.admits(action, &display, self.preview.lifecycle(), revision)
                    && preview.receipt.current(self, window, cx)
            });
            if !continuing_nudge { return false; }
        }
        let receipt = self.graph_receipt(revision);
        if !receipt.current(self, window, cx) { return false; }
        match action {
            GraphShortcut::SelectAll => {
                if let Some((_, graph)) = self.native_graph() {
                    let next = GraphSelection::all_nodes(graph);
                    self.set_mermaid_selection(next, window, cx);
                }
            }
            GraphShortcut::Remove => self.remove_mermaid_selection(&receipt, window, cx),
            GraphShortcut::Nudge { dx, dy } => self.nudge_mermaid_selection(&receipt, display, dx, dy, window, cx),
        }
        true
    }

    pub(super) fn mermaid_canvas_selection(&self) -> GraphSelection {
        self.mermaid_graph.selection.clone()
    }

    pub(super) fn begin_mermaid_canvas(&self, receipt: &GraphReceipt, mapping: PaintedMapping,
        point: ScenePoint, window: &mut Window, cx: &mut Context<Self>,
    ) -> Option<GraphPress> {
        if !receipt.current(self, window, cx) || !mapping.contains(point) { return None; }
        let (source, _, scene, _) = self.preview.structural_view()?;
        if !canvas_frame_is_current(self.mermaid_preview_key(receipt.revision).as_ref(), source) { return None; }
        Some(GraphPress { receipt: receipt.clone(), mapping, target: graph_hit_test(scene, mapping, point) })
    }

    pub(super) fn begin_mermaid_node_drag(&mut self, press: GraphPress, threshold_position: ScenePoint, extend: bool, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<GraphDrag> {
        if !press.receipt.current(self, window, cx) { return None; }
        let Some(GraphElement::Node(id)) = press.target else { return None; };
        let (source, _, _, _) = self.preview.structural_view()?;
        if !canvas_frame_is_current(self.mermaid_preview_key(press.receipt.revision).as_ref(), source) { return None; }
        if !self.mermaid_graph.selection.nodes.contains(&id) {
            let mut next = self.mermaid_graph.selection.clone();
            next.pick(Some(GraphElement::Node(id.clone())), extend);
            self.select_mermaid_element(next.primary.clone(), window, cx);
            if self.mermaid_graph.selection.primary != next.primary { return None; }
            self.mermaid_graph.selection = next;
        }
        let (revision, graph) = self.native_graph()?;
        let original = self.mermaid_graph.selection.positions(graph);
        if original.is_empty() || !original.iter().any(|node| node.id == id) { return None; }
        let nodes = original.iter().map(|node| node.id.clone()).collect::<Vec<_>>().into();
        cx.notify();
        Some(GraphDrag { receipt: self.graph_receipt(revision), mapping: press.mapping,
            anchor: NodeDragAnchor::new(press.mapping, threshold_position), delta: ScenePoint::default(), original, nodes })
    }

    pub(super) fn update_mermaid_node_drag(&self, drag: &mut GraphDrag, point: ScenePoint, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !drag.receipt.current(self, window, cx) { return false; }
        let Some((source, _, _, _)) = self.preview.structural_view() else { return false; };
        if !canvas_frame_is_current(self.mermaid_preview_key(drag.receipt.revision).as_ref(), source) { return false; }
        let Some(delta) = drag.anchor.delta(drag.mapping, point) else { return false; };
        drag.delta = delta;
        true
    }

    pub(super) fn finish_mermaid_node_drag(&mut self, mut drag: GraphDrag, point: ScenePoint, window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.update_mermaid_node_drag(&mut drag, point, window, cx) { return; }
        match node_move_operation(&drag.original, drag.delta) {
            Ok(Some(operation)) => self.apply_mermaid_graph_transaction(&[operation], None, window, cx),
            Ok(None) => {}
            Err(error) => { self.message = Some(error); cx.notify(); }
        }
    }

    pub(super) fn finish_mermaid_canvas(&mut self, press: GraphPress, mapping: PaintedMapping,
        point: ScenePoint, extend: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !press.receipt.current(self, window, cx) || !mapping.contains(point) { return; }
        let Some((source, _, scene, _)) = self.preview.structural_view() else { return; };
        if !canvas_frame_is_current(self.mermaid_preview_key(press.receipt.revision).as_ref(), source) { return; }
        let released = graph_hit_test(scene, mapping, point);
        if !same_canvas_target(press.mapping, &press.target, mapping, &released) { return; }
        let mut next = self.mermaid_graph.selection.clone();
        next.pick(press.target, extend);
        self.set_mermaid_selection(next, window, cx);
        self.preview_focus.focus(window, cx);
        cx.notify();
    }

    fn add_mermaid_node(&mut self, receipt: &GraphReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx) { return; }
        let Some((revision, graph)) = self.native_graph() else { return; };
        if graph.nodes.len() >= MAX_DIAGRAM_NODES { return; }
        let accepted = self.editor_camera.placement_center()
            .or_else(|| self.mermaid_preview_key(revision).and_then(|key| self.preview.structural_center(&key)));
        let placement = node_placement_center(graph, accepted).map_err(|error| error.to_string())
            .and_then(|center| next_mermaid_node(graph, center));
        match placement {
            Ok((id, position)) => {
                let operation = GraphOperation::AddNode { id: id.clone(), label: "New node".into(), shape: NodeShape::Rectangle, position, group: None };
                self.apply_mermaid_graph_transaction(&[operation], Some(GraphElement::Node(id)), window, cx);
            }
            Err(error) => { self.message = Some(error); cx.notify(); }
        }
    }

    fn add_mermaid_edge(&mut self, receipt: &GraphReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx) { return; }
        let Some((_, graph)) = self.native_graph() else { return; };
        let Some(operation) = default_edge_operation(graph) else { return; };
        self.apply_mermaid_graph_transaction(&[operation], None, window, cx);
    }

    fn add_mermaid_group(&mut self, receipt: &GraphReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx) { return; }
        let Some((_, graph)) = self.native_graph() else { return; };
        match new_group_operation(graph) {
            Ok((element, operation)) => self.apply_mermaid_graph_transaction(&[operation], Some(element), window, cx),
            Err(error) => { self.message = Some(error); cx.notify(); }
        }
    }

    fn remove_mermaid_selection(&mut self, receipt: &GraphReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx) { return; }
        if let Some(operation) = receipt.selection.removal() {
            self.apply_mermaid_graph_transaction(&[operation], None, window, cx);
        }
    }

    fn nudge_mermaid_selection(&mut self, receipt: &GraphReceipt, display: PreviewKey, dx: i32, dy: i32,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !receipt.current(self, window, cx) { return; }
        let Some((_, graph)) = self.native_graph() else { return; };
        let original = receipt.selection.positions(graph);
        match node_move_operation(&original, ScenePoint { x: f64::from(dx), y: f64::from(dy) }) {
            Ok(Some(operation)) => {
                self.apply_mermaid_graph_transaction(&[operation], None, window, cx);
                if let Some((revision, _)) = self.native_graph()
                    && receipt.revision.checked_add(1) == Some(revision)
                    && Rc::ptr_eq(&receipt.selection_token, &self.mermaid_graph.selection_token)
                {
                    self.mermaid_graph.nudge_preview = Some(NudgePreview {
                        continuation: NudgeContinuation { display, lifecycle: self.preview.lifecycle(), revision },
                        receipt: self.graph_receipt(revision),
                    });
                }
            }
            Ok(None) => {}
            Err(error) => { self.message = Some(error); cx.notify(); }
        }
    }

    fn apply_mermaid_properties(&mut self, receipt: &GraphReceipt, token: &Rc<()>, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx) { return; }
        let Some(draft) = self.current_graph_draft(Some(token), receipt.revision) else { return; };
        let element = draft.element.clone();
        match draft.operations(cx) {
            Ok(operations) => self.apply_mermaid_graph_transaction(&operations, Some(element), window, cx),
            Err(error) => { self.message = Some(error); cx.notify(); }
        }
    }

    fn apply_mermaid_graph_transaction(&mut self, operations: &[GraphOperation], select: Option<GraphElement>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document.as_mut() else { return; };
        match document.apply_transaction(operations) {
            Ok(true) => {
                self.message = None;
                self.reconcile_mermaid_graph();
                self.sync_mermaid_graph_edit(select, window, cx);
            }
            Ok(false) => {}
            Err(error) => self.message = Some(error.to_string()),
        }
        cx.notify();
    }

    fn auto_layout_mermaid_graph(&mut self, receipt: &GraphReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx) { return; }
        let Some(document) = self.document.as_mut() else { return; };
        match document.auto_layout() {
            Ok(true) => {
                if let Some(session) = document.session() {
                    self.editor_camera.request_fit_for_revision(session.revision());
                }
                self.message = Some("Automatic layout applied.".into());
                self.sync_mermaid_graph_edit(None, window, cx);
            }
            Ok(false) => return,
            Err(error) => self.message = Some(error.to_string()),
        }
        cx.notify();
    }

    fn sync_mermaid_graph_edit(&mut self, select: Option<GraphElement>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.document.as_ref().and_then(DiagramDocumentController::session) else { return; };
        let source = session.draft().to_owned();
        let editor = self.source.read(cx);
        if editor.value().as_str() != source {
            let range = editor.selected_range();
            let reversed = editor.is_selection_reversed();
            self.source.update(cx, |editor, cx| {
                editor.set_value(source, window, cx);
                editor.set_selected_range_with_direction(range, reversed, cx);
            });
        }
        if let Some(element) = select { self.select_mermaid_element(Some(element), window, cx); }
        self.refresh_preview(cx);
        self.publish_viewer(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DIRECTIONS, DiagramDocumentController, FlowDirection, GraphElement, GraphOperation, MermaidColor,
        NodeShape, NodeValues, default_edge_operation, direction_operation, edge_operations, new_group_operation,
        next_mermaid_node, node_placement_center, graph_hit_test, canvas_frame_is_current, same_canvas_target,
        project_graph_drag, node_move_operation, DragFrame, GraphSelection, GraphShortcut, NudgeContinuation,
        PaintedMapping, PreviewKey, StructureKind, StructureLists, gpui, px,
    };
    use multi_launcher::diagram::{CanvasMapping, CubicBezier, NodeId, NodePosition, Position, RasterSize, RenderDocumentIdentity, RenderKey, RenderOptions, SceneMetrics, ScenePoint, SceneRect, build_scene, moved_positions, parse_mermaid};
    use std::sync::Arc;

    #[::core::prelude::v1::test]
    fn structure_rows_keep_graph_order_ids_and_stock_labels() {
        let mut graph = parse_mermaid("flowchart TD\nsubgraph G[\"Group\"]\nB --> A\nB --> A\nend\nC\n").unwrap();
        graph.nodes[0].label = "first\nsecond".into();
        graph.edges[1].label = Some("route".into());
        let nodes = StructureKind::Nodes.rows(&graph);
        assert_eq!(nodes[0], (GraphElement::Node(graph.nodes[0].id.clone()),
            format!("{}  first second", graph.nodes[0].id)));
        assert_eq!(nodes.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
            graph.nodes.iter().map(|node| GraphElement::Node(node.id.clone())).collect::<Vec<_>>());
        let edges = StructureKind::Edges.rows(&graph);
        assert_ne!(edges[0].0, edges[1].0);
        assert_eq!(edges[0], (GraphElement::Edge(graph.edges[0].id),
            format!("{} → {}  (unlabeled)", graph.edges[0].from, graph.edges[0].to)));
        assert_eq!(edges[1], (GraphElement::Edge(graph.edges[1].id),
            format!("{} → {}  route", graph.edges[1].from, graph.edges[1].to)));
        assert_eq!(StructureKind::Groups.rows(&graph)[0], (GraphElement::Group(graph.groups[0].id.clone()),
            format!("{}  {}", graph.groups[0].id, graph.groups[0].label)));
    }

    #[::core::prelude::v1::test]
    fn structure_headers_keep_independent_count_keyed_state() {
        let mut lists = StructureLists::default();
        assert!(!lists.open(StructureKind::Nodes, 2));
        lists.toggle(StructureKind::Nodes, 2);
        assert!(lists.open(StructureKind::Nodes, 2));
        assert!(!lists.open(StructureKind::Nodes, 3));
        assert!(!lists.open(StructureKind::Edges, 2));
        lists.toggle(StructureKind::Edges, 2);
        lists.toggle(StructureKind::Nodes, 2);
        assert!(!lists.open(StructureKind::Nodes, 2));
        assert!(lists.open(StructureKind::Edges, 2));
    }

    #[::core::prelude::v1::test]
    fn structure_picks_toggle_nodes_and_clear_them_for_exact_edges_and_groups() {
        let graph = parse_mermaid("flowchart TD\nsubgraph G[\"Group\"]\nB --> A\nB --> A\nend\n").unwrap();
        let mut selection = GraphSelection::default();
        let first = GraphElement::Node(graph.nodes[0].id.clone());
        let second = GraphElement::Node(graph.nodes[1].id.clone());
        selection.pick(Some(first.clone()), false);
        selection.pick(Some(second.clone()), true);
        assert_eq!(selection.nodes.len(), 2);
        selection.pick(Some(second), true);
        assert_eq!(selection.primary, Some(first));
        assert_eq!(selection.nodes.len(), 1);
        selection.pick(Some(GraphElement::Edge(graph.edges[1].id)), true);
        assert!(selection.nodes.is_empty());
        assert_eq!(selection.primary, Some(GraphElement::Edge(graph.edges[1].id)));
        selection.pick(Some(GraphElement::Group(graph.groups[0].id.clone())), true);
        assert!(selection.nodes.is_empty());
        assert_eq!(selection.primary, Some(GraphElement::Group(graph.groups[0].id.clone())));
    }

    #[test]
    fn mermaid_nudge_uses_graph_order_and_one_atomic_move() {
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart LR\nC --> A\nB\n").unwrap();
        let session = document.session().unwrap();
        let graph = session.current_graph().unwrap();
        let mut selection = GraphSelection::all_nodes(graph);
        let original = selection.positions(graph);
        assert_eq!(original.iter().map(|node| &node.id).collect::<Vec<_>>(), graph.nodes.iter().map(|node| &node.id).collect::<Vec<_>>());
        assert!(original.iter().map(|node| node.id.as_str()).collect::<Vec<_>>() != ["A", "B", "C"]);
        let revision = session.revision();
        let history = session.undo_depth();
        let operation = node_move_operation(&original, ScenePoint { x: 40., y: -10. }).unwrap().unwrap();
        let GraphOperation::MoveNodes { positions } = &operation else { panic!("Expected node move") };
        for (before, after) in original.iter().zip(positions) {
            assert_eq!(after.id, before.id);
            assert_eq!(after.position, Position::new(before.position.x + 40., before.position.y - 10.).unwrap());
        }
        assert!(document.apply_transaction(&[operation]).unwrap());
        assert_eq!(document.session().unwrap().revision(), revision + 1);
        assert_eq!(document.session().unwrap().undo_depth(), history + 1);
        assert!(document.undo().unwrap());
        assert_eq!(selection.positions(document.session().unwrap().current_graph().unwrap()), original);
        let mut missing = document.session().unwrap().current_graph().unwrap().clone();
        missing.nodes.pop();
        assert!(!selection.exists_in(&missing));
        selection.pick(Some(GraphElement::Edge(document.session().unwrap().current_graph().unwrap().edges[0].id)), false);
        assert!(node_move_operation(&selection.positions(document.session().unwrap().current_graph().unwrap()), ScenePoint { x: 10., y: 0. }).unwrap().is_none());
    }

    #[test]
    fn mermaid_rapid_nudges_continue_from_the_known_display_and_undo_independently() {
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart LR\nC --> A\nB\n").unwrap();
        let session = document.session().unwrap();
        let graph = session.current_graph().unwrap();
        let selection = GraphSelection::all_nodes(graph);
        let original = selection.positions(graph);
        let revision = session.revision();
        let depth = session.undo_depth();
        let display = PreviewKey {
            render: RenderKey::new(RenderDocumentIdentity::fresh(), revision, RenderOptions::default()),
            size: RasterSize::new(960, 720).unwrap(),
        };
        let action = GraphShortcut::Nudge { dx: 10, dy: 0 };
        let first = node_move_operation(&original, ScenePoint { x: 10., y: 0. }).unwrap().unwrap();
        assert!(document.apply_transaction(&[first]).unwrap());
        let session = document.session().unwrap();
        let after_first = selection.positions(session.current_graph().unwrap());
        let continuation = NudgeContinuation { display: display.clone(), lifecycle: 2, revision: session.revision() };
        assert!(continuation.admits(action, &display, 2, revision + 1));
        assert!(!continuation.admits(GraphShortcut::Remove, &display, 2, revision + 1));
        assert!(!continuation.admits(GraphShortcut::SelectAll, &display, 2, revision + 1));
        assert!(!continuation.admits(action, &display, 3, revision + 1));
        assert!(!continuation.admits(action, &display, 2, revision + 2));
        let mut other_display = display.clone();
        other_display.render.document = RenderDocumentIdentity::fresh();
        assert!(!continuation.admits(action, &other_display, 2, revision + 1));

        // The displayed raster remains at its original revision for both key events.
        let second = node_move_operation(&after_first, ScenePoint { x: 10., y: 0. }).unwrap().unwrap();
        assert!(document.apply_transaction(&[second]).unwrap());
        let session = document.session().unwrap();
        assert_eq!(session.revision(), revision + 2);
        assert_eq!(session.undo_depth(), depth + 2);
        assert_ne!(selection.positions(session.current_graph().unwrap()), after_first);
        assert!(!continuation.admits(action, &display, 2, session.revision()));
        assert!(document.undo().unwrap());
        assert_eq!(selection.positions(document.session().unwrap().current_graph().unwrap()), after_first);
        assert!(document.undo().unwrap());
        assert_eq!(selection.positions(document.session().unwrap().current_graph().unwrap()), original);
    }

    #[test]
    fn mermaid_nudge_rejects_the_entire_group_at_the_coordinate_boundary() {
        let original = [
            NodePosition { id: NodeId::new("A").unwrap(), position: Position::new(0., 0.).unwrap() },
            NodePosition { id: NodeId::new("B").unwrap(), position: Position::new(multi_launcher::diagram::MAX_POSITION_ABS, 0.).unwrap() },
        ];
        assert!(node_move_operation(&original, ScenePoint { x: 10., y: 0. }).is_err());
        assert!(node_move_operation(&original, ScenePoint { x: 0., y: 0. }).unwrap().is_none());
        assert!(node_move_operation(&[], ScenePoint { x: 40., y: 0. }).unwrap().is_none());
    }

    #[test]
    fn mermaid_select_all_and_removal_use_stable_node_edge_and_group_ids() {
        let graph = parse_mermaid("flowchart TD\nsubgraph G[\"Group\"]\nB --> A\nend\nC\n").unwrap();
        let mut selection = GraphSelection::all_nodes(&graph);
        assert_eq!(selection.primary, Some(GraphElement::Node(NodeId::new("C").unwrap())));
        assert_eq!(selection.removal(), Some(GraphOperation::RemoveNodes {
            ids: ["A", "B", "C"].map(|id| NodeId::new(id).unwrap()).into(),
        }));
        selection.pick(Some(GraphElement::Edge(graph.edges[0].id)), false);
        assert_eq!(selection.removal(), Some(GraphOperation::RemoveEdge { id: graph.edges[0].id }));
        selection.pick(Some(GraphElement::Group(graph.groups[0].id.clone())), true);
        assert_eq!(selection.removal(), Some(GraphOperation::RemoveGroup { id: graph.groups[0].id.clone() }));
        selection.pick(None, false);
        assert!(selection.removal().is_none());
    }

    #[test]
    fn mermaid_drag_preview_moves_only_selected_nodes_without_changing_document() {
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart LR\nsubgraph G[\"Group\"]\nA[\"First\"] --> B[\"Second\"]\nend\n").unwrap();
        let session = document.session().unwrap();
        let graph = session.current_graph().unwrap();
        let source = session.draft().to_owned();
        let revision = session.revision();
        let history = session.undo_depth();
        let scene = build_scene(graph, SceneMetrics::default()).unwrap();
        let viewport = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 200., y: 100. } };
        let raster = CanvasMapping { viewport, clip: viewport, center: viewport.center(), zoom: 1. };
        let bounds = gpui::Bounds::from_corners(gpui::point(px(0.), px(0.)), gpui::point(px(200.), px(100.)));
        let mapping = PaintedMapping::new(raster, bounds, bounds);
        let delta = ScenePoint { x: 14.25, y: -5.5 };
        let frame = DragFrame { serial: 1, mapping, delta, nodes: Arc::from([scene.nodes[0].id.clone()]) };
        let projected = project_graph_drag(&scene, &frame);
        assert_eq!(projected.nodes[0].bounds.min.x, scene.nodes[0].bounds.min.x + delta.x);
        assert_eq!(projected.nodes[0].label_bounds.max.y, scene.nodes[0].label_bounds.max.y + delta.y);
        assert_eq!(projected.nodes[1], scene.nodes[1]);
        assert_eq!(projected.edges, scene.edges);
        assert_eq!(projected.groups, scene.groups);
        assert_eq!(session.draft(), source);
        assert_eq!(session.revision(), revision);
        assert_eq!(session.undo_depth(), history);
    }

    #[test]
    fn mermaid_drag_release_snaps_one_group_delta_and_undoes_once() {
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart LR\nA --> B\n").unwrap();
        let session = document.session().unwrap();
        let original: Vec<_> = session.current_graph().unwrap().nodes.iter()
            .map(|node| NodePosition { id: node.id.clone(), position: node.position }).collect();
        let revision = session.revision();
        let depth = session.undo_depth();
        let delta = ScenePoint { x: 14.25, y: -5.5 };
        let positions = moved_positions(&original, delta).unwrap();
        for (before, after) in original.iter().zip(&positions) {
            assert_eq!(after.id, before.id);
            assert_eq!(after.position, Position::new(before.position.x + 10., before.position.y - 10.).unwrap());
        }
        assert_eq!(moved_positions(&original, ScenePoint { x: 4.99, y: -4.99 }).unwrap(), original);
        assert!(moved_positions(&[NodePosition {
            id: original[0].id.clone(), position: Position::new(multi_launcher::diagram::MAX_POSITION_ABS, 0.).unwrap(),
        }], ScenePoint { x: 10., y: 0. }).is_err());
        assert!(document.apply_transaction(&[GraphOperation::MoveNodes { positions }]).unwrap());
        assert_eq!(document.session().unwrap().revision(), revision + 1);
        assert_eq!(document.session().unwrap().undo_depth(), depth + 1);
        assert!(document.undo().unwrap());
        let restored: Vec<_> = document.session().unwrap().current_graph().unwrap().nodes.iter()
            .map(|node| NodePosition { id: node.id.clone(), position: node.position }).collect();
        assert_eq!(restored, original);
    }

    #[test]
    fn mermaid_canvas_rejects_a_last_good_frame_from_another_revision_or_document() {
        let key = PreviewKey {
            render: RenderKey::new(RenderDocumentIdentity::fresh(), 8, RenderOptions::default()),
            size: RasterSize::new(960, 720).unwrap(),
        };
        let mut older = key.clone();
        older.render.accepted_revision -= 1;
        let mut replaced = key.clone();
        replaced.render.document = RenderDocumentIdentity::fresh();
        assert!(canvas_frame_is_current(Some(&key), &key));
        assert!(!canvas_frame_is_current(None, &key));
        assert!(!canvas_frame_is_current(Some(&key), &older));
        assert!(!canvas_frame_is_current(Some(&key), &replaced));
    }

    #[test]
    fn mermaid_canvas_release_requires_the_pressed_target_and_painted_mapping() {
        let bounds = |left, top, right, bottom| gpui::Bounds::from_corners(
            gpui::point(px(left), px(top)), gpui::point(px(right), px(bottom)),
        );
        let viewport = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 200., y: 100. } };
        let raster = CanvasMapping { viewport, clip: viewport, center: viewport.center(), zoom: 1. };
        let clip = bounds(0., 0., 200., 100.);
        let painted = PaintedMapping::new(raster, clip, clip);
        let repainted = PaintedMapping::new(raster, bounds(10., 0., 210., 100.), clip);
        let a = Some(GraphElement::Node(NodeId::new("A").unwrap()));
        let b = Some(GraphElement::Node(NodeId::new("B").unwrap()));
        assert!(same_canvas_target(painted, &a, painted, &a));
        assert!(same_canvas_target(painted, &None, painted, &None));
        assert!(!same_canvas_target(painted, &a, painted, &b));
        assert!(!same_canvas_target(painted, &a, painted, &None));
        assert!(!same_canvas_target(painted, &None, painted, &a));
        assert!(!same_canvas_target(painted, &a, repainted, &a));
        assert!(!same_canvas_target(painted, &None, repainted, &None));
    }

    #[test]
    fn mermaid_canvas_selection_toggles_nodes_and_keeps_stock_primary_order() {
        let node = |id| GraphElement::Node(NodeId::new(id).unwrap());
        let graph = parse_mermaid("flowchart TD\nA --> B\nC\n").unwrap();
        let edge = GraphElement::Edge(graph.edges[0].id);
        let mut selection = GraphSelection::default();
        selection.pick(Some(node("C")), false);
        selection.pick(Some(node("A")), true);
        selection.pick(Some(node("B")), true);
        assert_eq!(selection.primary, Some(node("B")));
        assert_eq!(selection.nodes.iter().map(NodeId::as_str).collect::<Vec<_>>(), ["A", "B", "C"]);
        selection.pick(Some(node("B")), true);
        assert_eq!(selection.primary, Some(node("C")));
        selection.pick(Some(edge.clone()), true);
        assert_eq!(selection.primary, Some(edge));
        assert!(selection.nodes.is_empty());
        selection.pick(Some(node("A")), true);
        selection.pick(Some(node("A")), true);
        assert_eq!(selection, GraphSelection::default());
        selection.pick(Some(node("A")), false);
        selection.pick(Some(node("C")), true);
        selection.pick(Some(node("C")), false);
        assert_eq!(selection.nodes.len(), 1);
        selection.pick(None, true);
        assert_eq!(selection, GraphSelection::default());
    }

    #[test]
    fn mermaid_canvas_hits_follow_painted_fallback_clip_and_layer_order() {
        let graph = parse_mermaid("flowchart LR\nsubgraph G[\"Group\"]\nA[\"First\"]\nB[\"Second\"]\nend\nA --> B\nA --> B\n").unwrap();
        let mut scene = build_scene(&graph, SceneMetrics::default()).unwrap();
        let point = |x, y| ScenePoint { x, y };
        let bounds = |x, y, right, bottom| SceneRect { min: point(x, y), max: point(right, bottom) };
        scene.nodes[0].bounds = bounds(20., 20., 50., 50.);
        scene.nodes[1].bounds = bounds(35., 35., 65., 65.);
        scene.groups[0].label_bounds = bounds(70., 70., 100., 90.);
        for edge in &mut scene.edges {
            edge.path = CubicBezier { start: point(80., 80.), control1: point(90., 80.), control2: point(110., 80.), end: point(120., 80.) };
        }
        let rect = |x, y, right, bottom| gpui::Bounds::from_corners(gpui::point(px(x), px(y)), gpui::point(px(right), px(bottom)));
        let raster = CanvasMapping { viewport: bounds(0., 0., 200., 160.), clip: bounds(0., 0., 200., 160.), center: point(100., 80.), zoom: 1. };
        let mapping = PaintedMapping::new(raster, rect(20., 30., 420., 350.), rect(90., 50., 450., 370.));
        let at = |x, y| mapping.world_to_screen(point(x, y));
        assert_eq!(at(40., 40.), point(100., 110.));
        assert_eq!(graph_hit_test(&scene, mapping, at(40., 40.)), Some(GraphElement::Node(scene.nodes[1].id.clone())));
        assert_eq!(graph_hit_test(&scene, mapping, at(25., 35.)), None);
        assert_eq!(graph_hit_test(&scene, mapping, at(95., 83.)), Some(GraphElement::Edge(scene.edges[1].id)));
        assert_eq!(graph_hit_test(&scene, mapping, at(72., 72.)), Some(GraphElement::Group(scene.groups[0].id.clone())));
        assert_eq!(graph_hit_test(&scene, mapping, at(130., 110.)), None);
        assert!(mapping.contains(point(440., 360.)));
        assert!(!mapping.contains_image(point(440., 360.)));
        assert!(!mapping.contains(point(70., 100.)));
    }

    #[test]
    fn mermaid_direction_checks_current_choice_and_preserves_positions_and_history() {
        assert_eq!(DIRECTIONS.map(FlowDirection::as_mermaid), ["TD", "TB", "LR", "RL", "BT"]);
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart LR\nA[\"First\"] --> B[\"Second\"]\n").unwrap();
        let graph = document.session().unwrap().current_graph().unwrap();
        let node_id = graph.nodes[0].id.clone();
        document.apply_transaction(&[GraphOperation::MoveNodes {
            positions: vec![NodePosition { id: node_id, position: Position::new(760., -240.).unwrap() }],
        }]).unwrap();
        let graph = document.session().unwrap().current_graph().unwrap();
        let nodes = graph.nodes.clone();
        let edges = graph.edges.clone();
        let depth = document.session().unwrap().undo_depth();
        let source = document.session().unwrap().draft().to_owned();
        let mut current = graph.direction;
        assert!(direction_operation(current, FlowDirection::TopDown, FlowDirection::BottomTop).is_none());
        assert!(direction_operation(current, current, current).is_none());
        assert_eq!(document.session().unwrap().undo_depth(), depth);
        for direction in DIRECTIONS {
            let operation = direction_operation(current, current, direction).unwrap();
            assert!(document.apply_transaction(&[operation]).unwrap());
            let session = document.session().unwrap();
            let graph = session.current_graph().unwrap();
            assert_eq!(graph.direction, direction);
            assert_eq!(graph.nodes, nodes);
            assert_eq!(graph.edges, edges);
            assert!(session.draft().starts_with(&format!("flowchart {}\n", direction.as_mermaid())));
            current = direction;
        }
        assert_eq!(document.session().unwrap().undo_depth(), depth + DIRECTIONS.len());
        for _ in DIRECTIONS { assert!(document.undo().unwrap()); }
        assert_eq!(document.session().unwrap().draft(), source);
        for _ in DIRECTIONS { assert!(document.redo().unwrap()); }
        let graph = document.session().unwrap().current_graph().unwrap();
        assert_eq!(graph.direction, FlowDirection::BottomTop);
        assert_eq!(graph.nodes, nodes);
    }

    #[test]
    fn mermaid_auto_layout_updates_retained_preview_once_and_preserves_graph_ids() {
        use multi_launcher::diagram::{RasterSize, format_mermaid, render_structural_mermaid_preview};

        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart LR\nA --> B\nA --> C\n").unwrap();
        let canonical = format_mermaid(document.session().unwrap().current_graph().unwrap()).unwrap();
        document.replace_source(&canonical).unwrap();
        let manual = document.session().unwrap().current_graph().unwrap().nodes.iter().enumerate().map(|(index, node)| NodePosition {
            id: node.id.clone(), position: Position::new(560. + index as f32 * 75., 720. + index as f32 * 180.).unwrap(),
        }).collect();
        document.apply_transaction(&[GraphOperation::MoveNodes { positions: manual }]).unwrap();
        let capture = |document: &DiagramDocumentController| {
            let graph = document.session().unwrap().current_graph().unwrap();
            render_structural_mermaid_preview(graph, RasterSize::new(320, 240).unwrap()).unwrap().raster.rgba
        };
        let before = capture(&document);
        let revision = document.session().unwrap().revision();
        let depth = document.session().unwrap().undo_depth();
        let edge = document.session().unwrap().current_graph().unwrap().edges[0].id;
        let selection = GraphElement::Edge(edge);
        assert!(document.auto_layout().unwrap());
        let after = capture(&document);
        assert_ne!(before, after);
        assert_eq!(document.session().unwrap().draft(), canonical);
        assert!(selection.exists(document.session().unwrap().current_graph().unwrap()));
        assert!(!document.auto_layout().unwrap());
        assert_eq!(document.session().unwrap().revision(), revision + 1);
        assert_eq!(document.session().unwrap().undo_depth(), depth + 1);
        assert!(document.undo().unwrap());
        assert_eq!(capture(&document), before);
        assert!(document.redo().unwrap());
        assert_eq!(capture(&document), after);
    }

    #[test]
    fn mermaid_add_node_without_current_raster_uses_far_offset_retained_scene() {
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart TD\nA[\"First\"] --> B[\"Second\"]\n").unwrap();
        let graph = document.session().unwrap().current_graph().unwrap();
        let positions = graph.nodes.iter().enumerate().map(|(index, node)| NodePosition {
            id: node.id.clone(),
            position: Position::new(12_000. + index as f32 * 200., -9_000.).unwrap(),
        }).collect();
        document.apply_transaction(&[GraphOperation::MoveNodes { positions }]).unwrap();
        let graph = document.session().unwrap().current_graph().unwrap();
        let center = node_placement_center(graph, None).unwrap();
        assert!(center.x > 12_000. && center.y < -8_900.);
        let (_, position) = next_mermaid_node(graph, center).unwrap();
        assert!(position.x > 11_000. && position.y < -8_000.);
        let accepted = ScenePoint { x: 123., y: 456. };
        assert_eq!(node_placement_center(graph, Some(accepted)).unwrap(), accepted);
    }

    #[test]
    fn mermaid_graph_add_node_uses_stable_id_and_staged_properties_are_one_undo() {
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart TD\nNode1[\"Existing\"]\nsubgraph Node2[\"Cluster\"]\nMember[\"Member\"]\nend\n").unwrap();
        let graph = document.session().unwrap().current_graph().unwrap();
        let center = ScenePoint { x: f64::from(graph.nodes[0].position.x), y: f64::from(graph.nodes[0].position.y) };
        let (id, position) = next_mermaid_node(graph, center).unwrap();
        assert_eq!(id.as_str(), "Node3");
        assert_ne!(position, graph.nodes[0].position);
        let group = graph.groups[0].id.clone();
        let start = document.session().unwrap().undo_depth();
        assert!(document.apply_transaction(&[GraphOperation::AddNode {
            id: id.clone(), label: "New node".into(), shape: NodeShape::Rectangle, position, group: None,
        }]).unwrap());
        let draft = NodeValues {
            label: "東京".into(), colors: ["#abc".into(), "#123456".into(), String::new()],
            shape: NodeShape::Diamond, group: Some(group.clone()),
        };
        let original = document.session().unwrap().draft().to_owned();
        let operations = draft.operations(&id).unwrap();
        assert_eq!(document.session().unwrap().draft(), original);
        assert!(document.apply_transaction(&operations).unwrap());
        let graph = document.session().unwrap().current_graph().unwrap();
        let changed = graph.nodes.iter().find(|node| node.id == id).unwrap();
        assert_eq!(changed.label, "東京");
        assert_eq!(changed.shape, NodeShape::Diamond);
        assert_eq!(changed.group.as_ref(), Some(&group));
        assert_eq!(changed.position, position);
        assert_eq!(graph.node_styles[&id].fill, Some(MermaidColor([0xaa, 0xbb, 0xcc])));
        assert_eq!(document.session().unwrap().undo_depth(), start + 2);
        assert!(document.undo().unwrap());
        assert_eq!(document.session().unwrap().draft(), original);
        assert!(document.redo().unwrap());
        let stale_source = "flowchart TD\nNode3 --> [\n";
        document.replace_source(stale_source).unwrap();
        assert!(document.apply_transaction(&operations).is_err());
        assert_eq!(document.session().unwrap().draft(), stale_source);
    }

    #[test]
    fn mermaid_graph_edge_add_and_properties_keep_parallel_identity_and_history() {
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart LR\nA[\"First\"] --> B[\"Second\"]\nC[\"Third\"]\n").unwrap();
        let graph = document.session().unwrap().current_graph().unwrap();
        let old = graph.edges[0].clone();
        let operation = default_edge_operation(graph).unwrap();
        assert_eq!(operation, GraphOperation::AddEdge { from: graph.nodes[0].id.clone(), to: graph.nodes[1].id.clone(), label: None });
        let mut too_few = graph.clone();
        too_few.nodes.truncate(1);
        assert!(default_edge_operation(&too_few).is_none());
        let mut at_limit = graph.clone();
        at_limit.edges.resize(super::MAX_DIAGRAM_EDGES, old.clone());
        assert!(default_edge_operation(&at_limit).is_none());
        document.apply_transaction(&[operation]).unwrap();

        let graph = document.session().unwrap().current_graph().unwrap();
        let added = graph.edges.iter().find(|edge| edge.id != old.id).unwrap().clone();
        assert_eq!((&added.from, &added.to), (&old.from, &old.to));
        let third = graph.nodes.iter().find(|node| node.id.as_str() == "C").unwrap().id.clone();
        let original_source = document.session().unwrap().draft().to_owned();
        let undo_depth = document.session().unwrap().undo_depth();
        let operations = edge_operations(added.id, "接続".into(), third.clone(), third.clone());
        assert!(document.apply_transaction(&operations).unwrap());
        assert_eq!(document.session().unwrap().undo_depth(), undo_depth + 1);
        let graph = document.session().unwrap().current_graph().unwrap();
        assert_eq!(graph.edges.iter().find(|edge| edge.id == old.id), Some(&old));
        let changed = graph.edges.iter().find(|edge| edge.id == added.id).unwrap();
        assert_eq!((&changed.from, &changed.to, changed.label.as_deref()), (&third, &third, Some("接続")));
        assert!(document.undo().unwrap());
        assert_eq!(document.session().unwrap().draft(), original_source);
        assert!(document.redo().unwrap());
        let missing = multi_launcher::diagram::NodeId::new("Missing").unwrap();
        assert!(document.apply_transaction(&edge_operations(added.id, "bad".into(), missing, third.clone())).is_err());
        let clear = edge_operations(added.id, String::new(), third.clone(), third);
        assert!(document.apply_transaction(&clear).unwrap());
        assert!(document.session().unwrap().current_graph().unwrap().edges.iter().find(|edge| edge.id == added.id).unwrap().label.is_none());
    }

    #[test]
    fn mermaid_graph_add_group_uses_shared_namespace_and_exact_label_history() {
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart TD\nGroup1[\"Node\"]\nsubgraph Group2[\"Existing\"]\nA[\"Member\"]\nend\n").unwrap();
        let graph = document.session().unwrap().current_graph().unwrap();
        let (element, add) = new_group_operation(graph).unwrap();
        let GraphElement::Group(group) = &element else { panic!("Expected group selection") };
        assert_eq!(group.as_str(), "Group3");
        assert!(!element.exists(graph));
        let original_group = graph.groups[0].clone();
        let mut at_limit = graph.clone();
        at_limit.groups.resize(super::MAX_DIAGRAM_GROUPS, original_group.clone());
        assert!(new_group_operation(&at_limit).is_err());
        assert!(document.apply_transaction(&[add]).unwrap());
        let graph = document.session().unwrap().current_graph().unwrap();
        assert!(element.exists(graph));
        assert_eq!(graph.groups.last().unwrap().label, "New group");
        let before = document.session().unwrap().draft().to_owned();
        let depth = document.session().unwrap().undo_depth();
        let edit = GraphOperation::SetGroupLabel { id: group.clone(), label: "東京".into() };
        assert!(document.apply_transaction(&[edit]).unwrap());
        let graph = document.session().unwrap().current_graph().unwrap();
        assert_eq!(graph.groups.iter().find(|candidate| &candidate.id == group).unwrap().label, "東京");
        assert_eq!(graph.groups[0], original_group);
        assert!(graph.nodes.iter().any(|node| node.group.as_ref() == Some(&original_group.id)));
        assert_eq!(document.session().unwrap().undo_depth(), depth + 1);
        assert!(document.undo().unwrap());
        assert_eq!(document.session().unwrap().draft(), before);
        assert!(document.redo().unwrap());
        assert!(document.session().unwrap().draft().contains("東京"));
    }
}
