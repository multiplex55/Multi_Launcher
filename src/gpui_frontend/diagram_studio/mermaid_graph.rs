use super::*;
use multi_launcher::diagram::{
    DiagramDocument, GraphOperation, GroupId, MAX_DIAGRAM_NODES, MAX_LABEL_BYTES, MermaidColor,
    MermaidNodeStyle, NodeId, NodeShape, SceneError, SceneMetrics, ScenePoint, build_scene, next_mermaid_node,
};

#[derive(Default)]
pub(super) struct GraphPanel {
    selected: Option<NodeId>,
    draft: Option<NodeDraft>,
}

struct NodeDraft {
    receipt: Rc<()>,
    revision: u64,
    id: NodeId,
    label: Entity<InputState>,
    colors: [Entity<InputState>; 3],
    shape: NodeShape,
    group: Option<GroupId>,
}

const COLORS: [&str; 3] = ["Fill", "Border", "Text"];
const SHAPES: [(NodeShape, &str); 3] = [
    (NodeShape::Rectangle, "Rectangle"), (NodeShape::Rounded, "Rounded"), (NodeShape::Diamond, "Diamond"),
];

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

impl NodeDraft {
    fn new(id: &NodeId, graph: &DiagramDocument, revision: u64, window: &mut Window, cx: &mut Context<DiagramStudio>) -> Option<Self> {
        let node = graph.nodes.iter().find(|node| &node.id == id)?;
        let style = graph.node_styles.get(id).cloned().unwrap_or_default();
        let color = |value: Option<MermaidColor>| value.map_or_else(String::new, MermaidColor::hex);
        let label = cx.new(|cx| InputState::new(window, cx).character_limit(MAX_LABEL_BYTES).default_value(node.label.clone()));
        let colors = [style.fill, style.stroke, style.color].map(|value| {
            cx.new(|cx| InputState::new(window, cx).character_limit(7).default_value(color(value)))
        });
        Some(Self { receipt: Rc::new(()), revision, id: id.clone(), label, colors, shape: node.shape, group: node.group.clone() })
    }

    fn inputs(&self) -> impl Iterator<Item = &Entity<InputState>> {
        std::iter::once(&self.label).chain(&self.colors)
    }

    fn values(&self, cx: &App) -> NodeValues {
        NodeValues {
            label: self.label.read(cx).value().to_string(),
            colors: self.colors.each_ref().map(|input| input.read(cx).value().to_string()),
            shape: self.shape, group: self.group.clone(),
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
    selected: Option<NodeId>,
}

impl GraphReceipt {
    fn current(&self, studio: &DiagramStudio, window: &mut Window, cx: &mut Context<DiagramStudio>) -> bool {
        self.mount.is_current() && studio.mount.matches(&self.mount) && studio.host.window_id() == self.host
            && window.window_handle().window_id() == self.host && studio.native == self.native
            && studio.identity == self.identity && studio.source == self.editor
            && studio.mermaid_graph.selected == self.selected && !studio.busy() && !studio.pending()
            && !window.has_active_prompt() && studio.input_owner_current(window, cx)
            && studio.mermaid_node_rehost_ready(cx) && studio.mermaid_colors_rehost_ready(cx)
            && !studio.source.read(cx).has_active_composition()
            && studio.document.as_ref().and_then(DiagramDocumentController::session).is_some_and(|session| {
                session.revision() == self.revision && session.draft() == studio.source.read(cx).value().as_str()
                    && session.current_graph().is_some()
            })
    }
}

#[derive(Clone)]
enum GraphChoice {
    Select(Option<NodeId>),
    Shape(NodeShape),
    Group(Option<GroupId>),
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

    pub(super) fn mermaid_node_rehost_ready(&self, cx: &App) -> bool {
        self.mermaid_graph.draft.as_ref().is_none_or(|draft| {
            draft.inputs().all(|input| !input.read(cx).has_active_composition())
        })
    }

    pub(super) fn mermaid_node_focused(&self, window: &Window, cx: &App) -> bool {
        self.mermaid_graph.draft.as_ref().is_some_and(|draft| {
            draft.inputs().any(|input| input.focus_handle(cx).is_focused(window))
        })
    }

    pub(super) fn rebind_mermaid_node(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mermaid_node_rehost_ready(cx) { return; }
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
        draft.colors = draft.colors.each_ref().map(|input| rebind(input, 7));
        draft.receipt = Rc::new(());
    }

    pub(super) fn reconcile_mermaid_node(&mut self) {
        if let Some(id) = &self.mermaid_graph.selected
            && !self.document.as_ref().and_then(DiagramDocumentController::session)
                .and_then(|session| session.preview_graph()).is_some_and(|graph| graph.nodes.iter().any(|node| &node.id == id))
            && !self.busy()
        {
            self.mermaid_graph = GraphPanel::default();
        }
    }

    pub(super) fn mermaid_graph_controls(&self, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let controls = div().flex().flex_wrap().gap_1();
        let Some((revision, graph)) = self.native_graph() else {
            return controls.child(Button::new("diagram-mermaid-add-node").label("Add node").disabled(true));
        };
        let receipt = self.graph_receipt(revision);
        let add_receipt = receipt.clone();
        let locked = locked || !self.mermaid_node_rehost_ready(cx) || self.source.read(cx).has_active_composition();
        let selected = self.mermaid_graph.selected.as_ref();
        let mut rows = vec![(GraphChoice::Select(None), "None".to_owned(), selected.is_none())];
        rows.extend(graph.nodes.iter().map(|node| {
            (GraphChoice::Select(Some(node.id.clone())), node.id.as_str().to_owned(), selected == Some(&node.id))
        }));
        controls.child(Button::new("diagram-mermaid-add-node").label("Add node")
            .disabled(locked || graph.nodes.len() >= MAX_DIAGRAM_NODES)
            .on_click(cx.listener(move |studio, _, window, cx| studio.add_mermaid_node(&add_receipt, window, cx))))
            .child(self.graph_picker("diagram-mermaid-select-node", selected.map_or("Node: None".into(), |id| format!("Node: {}", id.as_str())),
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
                                            studio.select_mermaid_node(id, window, cx);
                                        }
                                    }
                                    GraphChoice::Shape(shape) => {
                                        if let Some(draft) = studio.current_node_draft(draft_token.as_ref(), receipt.revision) { draft.shape = shape; }
                                    }
                                    GraphChoice::Group(group) => {
                                        if let Some(draft) = studio.current_node_draft(draft_token.as_ref(), receipt.revision) { draft.group = group; }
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

    fn current_node_draft(&mut self, token: Option<&Rc<()>>, revision: u64) -> Option<&mut NodeDraft> {
        let token = token?;
        let selected = self.mermaid_graph.selected.as_ref();
        self.mermaid_graph.draft.as_mut().filter(|draft| {
            Rc::ptr_eq(&draft.receipt, token) && draft.revision == revision
                && selected == Some(&draft.id)
        })
    }

    pub(super) fn mermaid_node_panel(&self, locked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        let draft = self.mermaid_graph.draft.as_ref()?;
        let current = self.native_graph();
        let stale = current.is_none_or(|(revision, _)| revision != draft.revision);
        let mut panel = div().id("diagram-mermaid-node-properties").flex().flex_col().gap_1().max_h(px(180.)).overflow_y_scroll()
            .child(Label::new(format!("Node {}", draft.id.as_str())));
        let Some((revision, graph)) = current else {
            return Some(panel.child(Label::new("Resolve the current Mermaid source before editing node properties.")));
        };
        let receipt = self.graph_receipt(revision);
        let token = draft.receipt.clone();
        let actions_locked = locked || !self.mermaid_node_rehost_ready(cx) || self.source.read(cx).has_active_composition();
        if stale {
            return Some(panel.child(Label::new("Source changed. Reload node properties before applying."))
                .child(Button::new("diagram-mermaid-node-reload").label("Reload properties").disabled(actions_locked)
                    .on_click(cx.listener(move |studio, _, window, cx| {
                        if receipt.current(studio, window, cx) && studio.mermaid_graph.draft.as_ref().is_some_and(|draft| Rc::ptr_eq(&draft.receipt, &token)) {
                            studio.select_mermaid_node(receipt.selected.clone(), window, cx);
                            cx.notify();
                        }
                    }))));
        }
        panel = panel.child(div().flex().items_center().gap_1().child(Label::new("Label")).child(Input::new(&draft.label).disabled(locked)));
        panel = panel.child(Label::new("Node colors use #RGB or #RRGGBB. Blank inherits."));
        for (label, input) in COLORS.into_iter().zip(&draft.colors) {
            panel = panel.child(div().flex().items_center().gap_1().child(Label::new(label)).child(Input::new(input).disabled(locked)));
        }
        let shape = SHAPES.iter().find(|(shape, _)| *shape == draft.shape).map_or("Rectangle", |(_, label)| *label);
        let shapes = SHAPES.into_iter().map(|(shape, label)| (GraphChoice::Shape(shape), label.to_owned(), shape == draft.shape)).collect();
        let mut groups = vec![(GraphChoice::Group(None), "None".into(), draft.group.is_none())];
        groups.extend(graph.groups.iter().map(|group| {
            (GraphChoice::Group(Some(group.id.clone())), group.id.as_str().to_owned(), draft.group.as_ref() == Some(&group.id))
        }));
        let cancel_receipt = receipt.clone();
        let cancel_token = token.clone();
        panel = panel.child(div().flex().flex_wrap().gap_1()
            .child(self.graph_picker("diagram-mermaid-node-shape", format!("Shape: {shape}"), shapes, receipt.clone(), Some(token.clone()), actions_locked, cx))
            .child(self.graph_picker("diagram-mermaid-node-group", format!("Group: {}", draft.group.as_ref().map_or("None", GroupId::as_str)),
                groups, receipt.clone(), Some(token.clone()), actions_locked, cx))
            .child(Button::new("diagram-mermaid-node-apply").label("Apply properties").disabled(actions_locked)
                .on_click(cx.listener(move |studio, _, window, cx| studio.apply_mermaid_node(&receipt, &token, window, cx))))
            .child(Button::new("diagram-mermaid-node-cancel").label("Cancel").disabled(actions_locked)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if cancel_receipt.current(studio, window, cx)
                        && studio.current_node_draft(Some(&cancel_token), cancel_receipt.revision).is_some()
                    {
                        studio.select_mermaid_node(cancel_receipt.selected.clone(), window, cx);
                        cx.notify();
                    }
                }))));
        Some(panel)
    }

    fn select_mermaid_node(&mut self, selected: Option<NodeId>, window: &mut Window, cx: &mut Context<Self>) {
        let draft = selected.as_ref().and_then(|id| {
            let (revision, graph) = self.native_graph()?;
            NodeDraft::new(id, graph, revision, window, cx)
        });
        if selected.is_none() || draft.is_some() {
            self.mermaid_graph = GraphPanel { selected, draft };
        }
    }

    fn add_mermaid_node(&mut self, receipt: &GraphReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx) { return; }
        let Some((revision, graph)) = self.native_graph() else { return; };
        if graph.nodes.len() >= MAX_DIAGRAM_NODES { return; }
        let accepted = self.mermaid_preview_key(revision).and_then(|key| self.preview.structural_center(&key));
        let placement = node_placement_center(graph, accepted).map_err(|error| error.to_string())
            .and_then(|center| next_mermaid_node(graph, center));
        match placement {
            Ok((id, position)) => {
                let operation = GraphOperation::AddNode { id: id.clone(), label: "New node".into(), shape: NodeShape::Rectangle, position, group: None };
                self.apply_mermaid_graph_transaction(&[operation], Some(id), window, cx);
            }
            Err(error) => { self.message = Some(error); cx.notify(); }
        }
    }

    fn apply_mermaid_node(&mut self, receipt: &GraphReceipt, token: &Rc<()>, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx) { return; }
        let Some(draft) = self.current_node_draft(Some(token), receipt.revision) else { return; };
        let id = draft.id.clone();
        match draft.values(cx).operations(&id) {
            Ok(operations) => self.apply_mermaid_graph_transaction(&operations, Some(id), window, cx),
            Err(error) => { self.message = Some(error); cx.notify(); }
        }
    }

    fn apply_mermaid_graph_transaction(&mut self, operations: &[GraphOperation], select: Option<NodeId>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document.as_mut() else { return; };
        match document.apply_transaction(operations) {
            Ok(true) => {
                let Some(session) = document.session() else { return; };
                let source = session.draft().to_owned();
                let editor = self.source.read(cx);
                let range = editor.selected_range();
                let reversed = editor.is_selection_reversed();
                self.source.update(cx, |editor, cx| {
                    editor.set_value(source, window, cx);
                    editor.set_selected_range_with_direction(range, reversed, cx);
                });
                self.select_mermaid_node(select, window, cx);
                self.message = None;
                self.refresh_preview(cx);
                self.publish_viewer(cx);
            }
            Ok(false) => {}
            Err(error) => self.message = Some(error.to_string()),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{DiagramDocumentController, GraphOperation, MermaidColor, NodeShape, NodeValues, next_mermaid_node, node_placement_center};
    use multi_launcher::diagram::{NodePosition, Position, ScenePoint};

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
}
