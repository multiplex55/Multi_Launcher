//! Retained XPath controls and virtual results for the XML workspace.
use super::xml_utility::XmlWorkspace;
use super::*;
use super::xml_jump::FormControl;
type Draft = Option<Rc<RefCell<JumpGeometryDraft>>>;
use gpui_kit::base::Selectable;
use gpui_kit::component::Sizable as _;
use multi_launcher::xml_toolkit_engine::{XmlNodeDetailKind, XmlNodeSnapshot, XmlTreeNodeKind};
use multi_launcher::xml_toolkit_session::XmlSessionSnapshot;
use multi_launcher::xml_xpath_model::{self, NavigationDirection, VisibleXPathStatus};

// Keep native layout's unoptimized stack bounded by building each XPath
// control group before combining its type-erased result with the panel.
#[inline(never)]
pub(super) fn render(
    view: &mut XmlWorkspace,
    jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    cx: &mut Context<XmlWorkspace>,
) -> AnyElement {
    let mut panel = render_header(view, jump_draft.clone(), cx);
    if view.xpath_namespaces_open {
        panel = panel.child(render_namespaces(view, jump_draft.clone(), cx));
    }
    let snapshot = view.current_snapshot();
    let namespace_error = view.xpath.namespace_error();
    if let Some(error) = &namespace_error {
        panel = panel.child(error.clone());
    }
    let can_run = namespace_error.is_none()
        && snapshot.as_ref().is_some_and(|s| {
            matches!(
                s.tree,
                multi_launcher::xml_toolkit_session::XmlTreeStatus::Ready(_)
            ) && s.parse == multi_launcher::xml_toolkit_session::XmlParseStatus::Ready
        });
    panel = panel.child(render_run(view, can_run, jump_draft.clone(), cx));
    let Some(snapshot) = snapshot else {
        return panel.child("No XML source is loaded.").into_any_element();
    };
    match view.xpath.visible_status(&snapshot) {
        VisibleXPathStatus::Empty => panel.child("No XML source is loaded.").into_any_element(),
        VisibleXPathStatus::NotRun => panel
            .child("Run the expression against the current parsed document.")
            .into_any_element(),
        VisibleXPathStatus::Pending => panel.child("Running XPath…").into_any_element(),
        VisibleXPathStatus::Failed(error) => panel
            .child(format!(
                "XPath error: {}",
                multi_launcher::xml_source::xml_error_message(error)
            ))
            .into_any_element(),
        VisibleXPathStatus::ScalarText(text) => render_scalar(panel, view, text, jump_draft, cx),
        VisibleXPathStatus::Nodes(nodes) => render_nodes(panel, view, &snapshot, nodes, jump_draft, cx),
    }
}

#[inline(never)]
fn render_header(
    view: &XmlWorkspace,
    jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    cx: &mut Context<XmlWorkspace>,
) -> Stateful<Div> {
    let scope = super::xml_jump::Scope::new(view);
    let toggle_mount = view.tree_mount();
    let mut panel = div()
        .id("xml-xpath-panel")
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(Label::new("XPath 1.0"))
        .child(
            view.host.jump.wrap(
                Input::new(&view.xpath_expression)
                    .disabled(view.rehosting)
                    .aria_label("XPath expression"),
                super::xml_jump::Role::Expression,
                jump_draft.clone(),
                cx,
            ),
        )
        .child(
            view.host.jump.form_button(Button::new("xpath-namespaces-toggle")
                .label("Namespace prefix mappings")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if toggle_mount.is_current() && scope.current_form(view) && view.xpath_live() {
                        if let Some(focus) = view.host.jump.form_focus(FormControl::Toggle) { focus.focus(window, cx); }
                        view.xpath_namespaces_open = !view.xpath_namespaces_open;
                        cx.notify();
                    }
                })), FormControl::Toggle, true, jump_draft.clone(), cx),
        );
    if view.xpath.expression_was_clipped() {
        panel = panel.child(format!(
            "XPath expressions are limited to {} bytes; extra text was clipped.",
            multi_launcher::xml_toolkit_engine::MAX_XPATH_EXPRESSION_BYTES
        ));
    }
    if view.xpath.namespaces_were_clipped() {
        panel = panel.child(format!(
            "Namespace mappings are limited to {} bytes; extra text was clipped.",
            multi_launcher::xml_toolkit_engine::MAX_XPATH_NAMESPACE_BYTES
        ));
    }
    panel
}

#[inline(never)]
fn render_namespaces(view: &XmlWorkspace, jump_draft: Draft, cx: &mut Context<XmlWorkspace>) -> AnyElement {
    let scope = super::xml_jump::Scope::new(view);
    let mount = view.tree_mount();
    let add_mount = mount.clone();
    let mut mappings = div()
        .id("xpath-namespaces")
        .max_h(px(150.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_1();
    for (index, binding) in view.xpath_bindings.iter().enumerate() {
        let id = binding.id;
        let receipt = mount.clone();
        mappings = mappings.child(
            div()
                .id(SharedString::from(format!("xpath-namespace-{id}")))
                .flex()
                .gap_1()
                .child(
                    div().flex_1().min_w(px(0.)).child(view.host.jump.form_input(Input::new(&binding.prefix)
                        .disabled(view.rehosting)
                        .aria_label("Namespace prefix"), binding.prefix.focus_handle(cx), FormControl::Prefix(id, index), jump_draft.clone(), cx)),
                )
                .child(
                    div().flex_1().min_w(px(0.)).child(view.host.jump.form_input(Input::new(&binding.uri)
                        .disabled(view.rehosting)
                        .aria_label("Namespace URI"), binding.uri.focus_handle(cx), FormControl::Uri(id, index), jump_draft.clone(), cx)),
                )
                .child(
                    view.host.jump.form_button(Button::new(SharedString::from(format!("xpath-remove-{id}")))
                        .label("Remove")
                        .small()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if receipt.is_current() && scope.current_form(view) && view.xpath_live() && view.xpath_namespaces_open && view.xpath_bindings.iter().any(|row| row.id == id) {
                                view.xpath_remove_namespace(id, cx);
                                if let Some(focus) = view.host.jump.form_focus(FormControl::Add).or_else(|| view.host.jump.form_focus(FormControl::Toggle)) { focus.focus(window, cx); }
                            }
                        })), FormControl::Remove(id, index), true, jump_draft.clone(), cx),
                ),
        );
    }
    let can_add = view.xpath_bindings.len() < xml_xpath_model::MAX_NAMESPACE_ROWS;
    mappings = mappings.child(
        view.host.jump.form_button(Button::new("xpath-add-namespace")
            .label("Add prefix mapping")
            .disabled(!can_add)
            .tab_stop(can_add)
            .on_click(cx.listener(move |view, _, window, cx| {
                if add_mount.is_current() && scope.current_form(view) && view.xpath_live() && view.xpath_namespaces_open && view.xpath_bindings.len() < xml_xpath_model::MAX_NAMESPACE_ROWS {
                    view.xpath_add_namespace(window, cx);
                    if let Some(binding) = view.xpath_bindings.last() { binding.prefix.focus_handle(cx).focus(window, cx); }
                }
            })), FormControl::Add, can_add, jump_draft.clone(), cx),
    );
    mappings.into_any_element()
}

#[inline(never)]
fn render_run(
    view: &XmlWorkspace,
    can_run: bool,
    jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    cx: &mut Context<XmlWorkspace>,
) -> AnyElement {
    let scope = super::xml_jump::Scope::new(view);
    let run_mount = view.tree_mount();
    let generation = view.xpath.generation();
    view.host.jump.wrap_button(
        Button::new("xpath-run")
            .label("Run XPath")
            .track_focus(&view.host.jump.run_focus)
            .disabled(!can_run)
            .tab_stop(can_run)
            .on_click(cx.listener(move |view, _, _, cx| {
                if run_mount.is_current() && scope.current_form(view) && view.xpath.generation() == generation {
                    view.xpath_run(cx);
                }
            })),
        super::xml_jump::Role::Run,
        if can_run { jump_draft } else { None },
        cx,
    )
}

#[inline(never)]
fn render_scalar(
    panel: Stateful<Div>,
    view: &XmlWorkspace,
    text: &str,
    jump_draft: Draft,
    cx: &mut Context<XmlWorkspace>,
) -> AnyElement {
    let scope = super::xml_jump::Scope::new(view);
    let generation = view.xpath.generation();
    let (preview, clipped) =
        xml_xpath_model::bounded_prefix(text, xml_xpath_model::MAX_RESULT_VALUE_CHARS);
    let receipt = view.tree_mount();
    let can_copy = view.clipboard_available();
    panel
        .child("Scalar result (text)")
        .child(preview.to_owned())
        .when(clipped, |panel| {
            panel.child("Scalar display is clipped; explicit copy keeps the complete result.")
        })
        .child(
            view.host.jump.form_button(Button::new("xpath-copy-scalar")
                .label("Copy scalar text")
                .disabled(!can_copy)
                .tab_stop(can_copy)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if receipt.is_current() && scope.current_form(view) {
                        view.xpath_copy_scalar(generation, cx);
                    }
                })), FormControl::Scalar, can_copy, jump_draft.clone(), cx),
        )
        .into_any_element()
}

#[inline(never)]
fn render_nodes(
    mut panel: Stateful<Div>,
    view: &XmlWorkspace,
    snapshot: &XmlSessionSnapshot,
    nodes: &[XmlNodeSnapshot],
    jump_draft: Draft,
    cx: &mut Context<XmlWorkspace>,
) -> AnyElement {
    let mount = view.tree_mount();
    let generation = view.xpath.generation();
    let count = nodes.len();
    let selected = view.xpath.selected_result();
    panel = panel
        .child(format!("{count} matches"))
        .child(render_navigation(view, count, selected, jump_draft, cx));
    let owner = cx.entity().downgrade();
    let row_mount = mount.clone();
    let rows = gpui_kit::uniform_list("xpath-results", count, move |range, _, app| {
        let Some(entity) = owner.upgrade() else {
            return Vec::<AnyElement>::new();
        };
        let state = entity.read(app);
        if !state.xpath_live() || state.xpath.generation() != generation {
            return Vec::new();
        }
        let Some(snapshot) = state.current_snapshot() else {
            return Vec::new();
        };
        let VisibleXPathStatus::Nodes(nodes) = state.xpath.visible_status(&snapshot) else {
            return Vec::new();
        };
        range
            .filter_map(|index| {
                let node = nodes.get(index)?;
                let target = owner.clone();
                let receipt = row_mount.clone();
                Some(
                    div()
                        .id(SharedString::from(format!(
                            "xpath-row-{generation}-{index}-{:?}",
                            node.id
                        )))
                        .h(px(32.0))
                        .w_full()
                        .child(
                            Button::new(SharedString::from(format!(
                                "xpath-result-{generation}-{index}-{:?}",
                                node.id
                            )))
                            .label(xml_xpath_model::result_label(index, node))
                            .small()
                            .tab_stop(true)
                            .selected(state.xpath.selected_result() == Some(index))
                            .on_click(move |_, _, app| {
                                if receipt.is_current() {
                                    let _ = target.update(app, |view, cx| {
                                        view.xpath_navigate(index, generation, cx)
                                    });
                                }
                            }),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    })
    .track_scroll(&view.xpath_scroll)
    .h(px(220.0))
    .w_full();
    panel = panel.child(rows);
    if let Some(status) = view.xpath_copy_status(snapshot) {
        panel = panel.child(status);
    }
    if let Some((index, node)) =
        selected.and_then(|index| nodes.get(index).map(|node| (index, node)))
    {
        panel = render_selected_node(panel, view, snapshot, index, node, cx);
    }
    panel.into_any_element()
}

#[inline(never)]
fn render_navigation(
    view: &XmlWorkspace,
    count: usize,
    selected: Option<usize>,
    jump_draft: Draft,
    cx: &mut Context<XmlWorkspace>,
) -> AnyElement {
    let scope = super::xml_jump::Scope::new(view);
    let mount = view.tree_mount();
    let generation = view.xpath.generation();
    let prev = xml_xpath_model::navigation_target(count, selected, NavigationDirection::Previous);
    let next = xml_xpath_model::navigation_target(count, selected, NavigationDirection::Next);
    let a = mount.clone();
    let b = mount.clone();
    div()
        .flex()
        .gap_2()
        .child(
            view.host.jump.form_button(Button::new("xpath-previous")
                .label("Previous")
                .disabled(prev.is_none())
                .tab_stop(prev.is_some())
                .on_click(cx.listener(move |view, _, _, cx| {
                    if a.is_current() && scope.current_form(view) {
                        if let Some(index) = prev {
                            view.xpath_navigate(index, generation, cx);
                        }
                    }
                })), FormControl::Previous, prev.is_some(), jump_draft.clone(), cx),
        )
        .child(
            view.host.jump.form_button(Button::new("xpath-next")
                .label("Next")
                .disabled(next.is_none())
                .tab_stop(next.is_some())
                .on_click(cx.listener(move |view, _, _, cx| {
                    if b.is_current() && scope.current_form(view) {
                        if let Some(index) = next {
                            view.xpath_navigate(index, generation, cx);
                        }
                    }
                })), FormControl::Next, next.is_some(), jump_draft.clone(), cx),
        )
        .into_any_element()
}

#[inline(never)]
fn render_selected_node(
    mut panel: Stateful<Div>,
    view: &XmlWorkspace,
    snapshot: &XmlSessionSnapshot,
    index: usize,
    node: &XmlNodeSnapshot,
    cx: &mut Context<XmlWorkspace>,
) -> Stateful<Div> {
    let mount = view.tree_mount();
    let generation = view.xpath.generation();
    let projected = view
        .tree
        .projection()
        .is_some_and(|tree| tree.node(node.id).is_some());
    panel = panel.child(format!(
        "Selected result {}: {}",
        index + 1,
        xml_xpath_model::result_label(index, node)
    ));
    let (value, clipped) =
        xml_xpath_model::bounded_prefix(&node.value, xml_xpath_model::MAX_RESULT_VALUE_CHARS);
    if !value.is_empty() || clipped {
        panel = panel.child(value.to_owned());
    }
    if clipped {
        panel = panel.child("Value preview is clipped.");
    }
    if !projected {
        panel = panel.child("This result is outside the bounded tree projection; navigation and tree-routed copy are unavailable.");
    } else {
        let receipt = mount.clone();
        let node_id = node.id;
        let multi_launcher::xml_toolkit_session::XmlXPathStatus::Nodes { request, .. } =
            &snapshot.xpath
        else {
            return panel;
        };
        let request = request.clone();
        panel = panel.child(
            Button::new("xpath-reveal")
                .label("Reveal in Tree")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if receipt.is_current() {
                        view.xpath_reveal(generation, index, node_id, &request, window, cx);
                    }
                })),
        );
        let kinds: Vec<(&str, XmlNodeDetailKind)> = match node.kind {
            XmlTreeNodeKind::Element => vec![
                ("Copy text content", XmlNodeDetailKind::ElementText),
                ("Copy XML fragment", XmlNodeDetailKind::XmlFragment),
            ],
            XmlTreeNodeKind::Attribute => {
                vec![("Copy attribute value", XmlNodeDetailKind::AttributeValue)]
            }
            XmlTreeNodeKind::Text
            | XmlTreeNodeKind::CData
            | XmlTreeNodeKind::Comment
            | XmlTreeNodeKind::ProcessingInstruction => {
                vec![("Copy node value", XmlNodeDetailKind::TextValue)]
            }
            _ => Vec::new(),
        };
        for (label, kind) in kinds {
            let receipt = mount.clone();
            panel = panel.child(
                Button::new(SharedString::from(format!("xpath-copy-{kind:?}")))
                    .label(label)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if receipt.is_current() {
                            view.xpath_copy_node(index, kind, generation, cx);
                        }
                    })),
            );
        }
    }
    panel
}
