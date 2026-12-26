use super::*;
use multi_launcher::diagram::{
    DiagramDocument, EdgeId, FlowDirection, GraphOperation, GroupId, MAX_DIAGRAM_EDGES, MAX_DIAGRAM_GROUPS,
    MAX_DIAGRAM_NODES, MAX_LABEL_BYTES, MermaidColor, MermaidNodeStyle, NodeId, NodeShape,
    SceneError, SceneMetrics, ScenePoint, build_scene, next_mermaid_group, next_mermaid_node,
};

#[derive(Default)]
pub(super) struct GraphPanel {
    selected: Option<GraphElement>,
    draft: Option<GraphDraft>,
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
struct GraphReceipt {
    mount: utility_mount::MountReceipt,
    native: Option<NativeWindow>,
    host: WindowId,
    identity: RenderDocumentIdentity,
    editor: Entity<TextareaState>,
    revision: u64,
    selected: Option<GraphElement>,
}

impl GraphReceipt {
    fn current(&self, studio: &DiagramStudio, window: &mut Window, cx: &mut Context<DiagramStudio>) -> bool {
        self.mount.is_current() && studio.mount.matches(&self.mount) && studio.host.window_id() == self.host
            && window.window_handle().window_id() == self.host && studio.native == self.native
            && studio.identity == self.identity && studio.source == self.editor
            && studio.mermaid_graph.selected == self.selected && !studio.busy() && !studio.pending()
            && !window.has_active_prompt() && studio.input_owner_current(window, cx)
            && studio.mermaid_graph_rehost_ready(cx) && studio.mermaid_colors_rehost_ready(cx)
            && !studio.source.read(cx).has_active_composition()
            && studio.document.as_ref().and_then(DiagramDocumentController::session).is_some_and(|session| {
                session.revision() == self.revision && session.draft() == studio.source.read(cx).value().as_str()
                    && session.current_graph().is_some()
            })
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
    fn graph_receipt(&self, revision: u64) -> GraphReceipt {
        GraphReceipt {
            mount: self.mount.clone(), native: self.native, host: self.host.window_id(),
            identity: self.identity.clone(), editor: self.source.clone(), revision,
            selected: self.mermaid_graph.selected.clone(),
        }
    }

    fn native_graph(&self) -> Option<(u64, &DiagramDocument)> {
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
        if let Some(element) = &self.mermaid_graph.selected
            && !self.document.as_ref().and_then(DiagramDocumentController::session)
                .and_then(|session| session.preview_graph()).is_some_and(|graph| element.exists(graph))
            && !self.busy()
        {
            self.mermaid_graph = GraphPanel::default();
        }
    }

    pub(super) fn mermaid_graph_controls(&self, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let controls = div().flex().flex_wrap().gap_1();
        let Some((revision, graph)) = self.native_graph() else {
            return controls.child(Button::new("diagram-mermaid-add-node").label("Add node").disabled(true))
                .child(Button::new("diagram-mermaid-add-edge").label("Add edge").disabled(true))
                .child(Button::new("diagram-mermaid-add-group").label("Add group").disabled(true))
                .child(Button::new("diagram-mermaid-auto-layout").label("Auto-layout").disabled(true))
                .child(Button::new("diagram-mermaid-direction").label("Direction").disabled(true));
        };
        let receipt = self.graph_receipt(revision);
        let add_receipt = receipt.clone();
        let edge_receipt = receipt.clone();
        let group_receipt = receipt.clone();
        let layout_receipt = receipt.clone();
        let directions = DIRECTIONS.into_iter().map(|choice| {
            (GraphChoice::Direction { expected: graph.direction, choice }, choice.as_mermaid().to_owned(), choice == graph.direction)
        }).collect();
        let locked = locked || !self.mermaid_graph_rehost_ready(cx) || self.source.read(cx).has_active_composition();
        let selected = self.mermaid_graph.selected.as_ref();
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
        controls.child(Button::new("diagram-mermaid-add-node").label("Add node")
            .disabled(locked || graph.nodes.len() >= MAX_DIAGRAM_NODES)
            .on_click(cx.listener(move |studio, _, window, cx| studio.add_mermaid_node(&add_receipt, window, cx))))
            .child(Button::new("diagram-mermaid-add-edge").label("Add edge")
                .disabled(locked || default_edge_operation(graph).is_none())
                .on_click(cx.listener(move |studio, _, window, cx| studio.add_mermaid_edge(&edge_receipt, window, cx))))
            .child(Button::new("diagram-mermaid-add-group").label("Add group")
                .disabled(locked || graph.groups.len() >= MAX_DIAGRAM_GROUPS)
                .on_click(cx.listener(move |studio, _, window, cx| studio.add_mermaid_group(&group_receipt, window, cx))))
            .child(Button::new("diagram-mermaid-auto-layout").label("Auto-layout").disabled(locked)
                .on_click(cx.listener(move |studio, _, window, cx| studio.auto_layout_mermaid_graph(&layout_receipt, window, cx))))
            .child(self.graph_picker("diagram-mermaid-direction", format!("Direction: {}", graph.direction.as_mermaid()),
                directions, receipt.clone(), None, locked, cx))
            .child(self.graph_picker("diagram-mermaid-select-element", selected.map_or("Selection: None".into(), GraphElement::label),
                rows, receipt, None, locked, cx))
    }

    fn graph_picker(&self, id: &'static str, label: String, rows: Vec<(GraphChoice, String, bool)>,
        receipt: GraphReceipt, draft_token: Option<Rc<()>>, locked: bool, cx: &Context<Self>,
    ) -> impl IntoElement {
        let owner = cx.weak_entity();
        Button::new(id).label(label).disabled(locked).dropdown_menu(move |mut menu, _, _| {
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
                                        if studio.mermaid_graph.selected != id {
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
        })
    }

    fn current_graph_draft(&mut self, token: Option<&Rc<()>>, revision: u64) -> Option<&mut GraphDraft> {
        let token = token?;
        let selected = self.mermaid_graph.selected.as_ref();
        self.mermaid_graph.draft.as_mut().filter(|draft| {
            Rc::ptr_eq(&draft.receipt, token) && draft.revision == revision
                && selected == Some(&draft.element)
        })
    }

    pub(super) fn mermaid_graph_panel(&self, locked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        let draft = self.mermaid_graph.draft.as_ref()?;
        let current = self.native_graph();
        let stale = current.is_none_or(|(revision, _)| revision != draft.revision);
        let mut panel = div().id("diagram-mermaid-graph-properties").flex().flex_col().gap_1().max_h(px(180.)).overflow_y_scroll()
            .child(Label::new(draft.element.label()));
        let Some((revision, graph)) = current else {
            return Some(panel.child(Label::new("Resolve the current Mermaid source before editing graph properties.")));
        };
        let receipt = self.graph_receipt(revision);
        let token = draft.receipt.clone();
        let actions_locked = locked || !self.mermaid_graph_rehost_ready(cx) || self.source.read(cx).has_active_composition();
        if stale {
            return Some(panel.child(Label::new("Source changed. Reload properties before applying."))
                .child(Button::new("diagram-mermaid-graph-reload").label("Reload properties").disabled(actions_locked)
                    .on_click(cx.listener(move |studio, _, window, cx| {
                        if receipt.current(studio, window, cx) && studio.mermaid_graph.draft.as_ref().is_some_and(|draft| Rc::ptr_eq(&draft.receipt, &token)) {
                            studio.select_mermaid_element(receipt.selected.clone(), window, cx);
                            cx.notify();
                        }
                    }))));
        }
        let label = if matches!(draft.element, GraphElement::Edge(_)) { "Label (blank removes label)" } else { "Label" };
        panel = panel.child(div().flex().items_center().gap_1().child(Label::new(label)).child(Input::new(&draft.label).disabled(locked)));
        let mut controls = div().flex().flex_wrap().gap_1();
        match &draft.fields {
            DraftFields::Node { colors, shape, group } => {
                panel = panel.child(Label::new("Node colors use #RGB or #RRGGBB. Blank inherits."));
                for (label, input) in COLORS.into_iter().zip(colors) {
                    panel = panel.child(div().flex().items_center().gap_1().child(Label::new(label)).child(Input::new(input).disabled(locked)));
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
                        studio.select_mermaid_element(cancel_receipt.selected.clone(), window, cx);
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
            self.mermaid_graph = GraphPanel { selected, draft };
        }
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
        next_mermaid_node, node_placement_center,
    };
    use multi_launcher::diagram::{NodePosition, Position, ScenePoint};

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
