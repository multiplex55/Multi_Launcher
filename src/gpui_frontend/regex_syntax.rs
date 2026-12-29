//! Bounded syntax tree and checked constructor controls.
use super::regex_tester::{RegexWorkspace, Section};
use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use multi_launcher::regex_tester::{
    EvaluationResult, ExplanationResult, RegexFlags, RegexSyntaxNode, RegexSyntaxNodeId,
    RegexSyntaxNodeRef, RegexSyntaxTree, RegexSyntaxVisualizationResult,
    constructor::{self, Constructor},
    policy::MAX_PATTERN_BYTES,
};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct JumpScope {
    revision: u64,
    inspector: u64,
    information: u64,
    flags: RegexFlags,
    selection: Option<(usize, usize)>,
    tree: Option<u64>,
    selected: Option<RegexSyntaxNodeId>,
    collapse_revision: u64,
}

fn synced_selection(
    source: &str,
    pattern: &str,
    selection: std::ops::Range<usize>,
) -> Option<(usize, usize)> {
    (source.len() <= MAX_PATTERN_BYTES
        && source == pattern
        && source.get(selection.clone()).is_some())
    .then_some((selection.start, selection.end))
}

impl JumpScope {
    pub(super) fn same_editor(self, next: Self) -> bool {
        self.revision == next.revision
            && self.inspector == next.inspector
            && self.information == next.information
            && self.flags == next.flags
            && self.selection == next.selection
    }

    pub(super) fn new(view: &RegexWorkspace, cx: &App) -> Option<Self> {
        if !view.showing(Section::Syntax) {
            return None;
        }
        let editor = view.mount.pattern.read(cx);
        let pattern = &view.session.draft.pattern;
        let selection = (pattern.len() <= MAX_PATTERN_BYTES
            && editor.text().len() == pattern.len())
        .then(|| synced_selection(editor.value().as_ref(), pattern, editor.selected_range()))
        .flatten();
        let tree = view
            .session
            .visualization()
            .and_then(|v| v.tree())
            .filter(|tree| {
                selection.is_some()
                    && tree.source() == pattern
                    && tree.flags() == view.session.draft.flags
            });
        Some(Self {
            revision: view.session.revision(),
            inspector: view.inspectors.revision,
            information: view.information_generation,
            flags: view.session.draft.flags,
            selection,
            tree: tree.map(|tree| tree.generation()),
            selected: view
                .syntax
                .selected
                .as_ref()
                .map(|reference| reference.id()),
            collapse_revision: view.syntax.collapse_revision,
        })
    }
}

fn constructor_enabled(selection: Option<(usize, usize)>, constructor: Constructor) -> bool {
    selection.is_some_and(|(start, end)| constructor != Constructor::EscapeSelection || start < end)
}

fn visible(
    tree: &RegexSyntaxTree,
    node: &RegexSyntaxNode,
    collapsed: &HashSet<RegexSyntaxNodeRef>,
) -> bool {
    let mut parent = node.parent();
    while let Some(id) = parent {
        let Some(reference) = tree.node_ref(id) else {
            return false;
        };
        if collapsed.contains(&reference) {
            return false;
        }
        parent = tree.node(id).and_then(|parent| parent.parent());
    }
    true
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    Construct(Constructor),
    Toggle(RegexSyntaxNodeRef),
    Select(RegexSyntaxNodeRef),
    Explain(RegexSyntaxNodeRef),
}

impl Action {
    fn metadata(&self, index: usize) -> (String, &'static str, TargetKind, u64) {
        let tree_base = 10 + constructor::ALL.len() as u64;
        match self {
            Self::Construct(c) => (
                format!("syntax-constructor-{c:?}"),
                "Regex constructor",
                TargetKind::Button,
                10 + index as u64,
            ),
            Self::Toggle(r) => (
                format!("syntax-toggle-{}-{}", r.generation(), r.id().get()),
                "Expand or collapse syntax children",
                TargetKind::Button,
                tree_base + index as u64 * 2,
            ),
            Self::Select(r) => (
                format!("syntax-node-{}-{}", r.generation(), r.id().get()),
                "Regex syntax node",
                TargetKind::Selectable,
                tree_base + index as u64 * 2 + 1,
            ),
            Self::Explain(r) => (
                format!("syntax-explain-{}-{}", r.generation(), r.id().get()),
                "Open explanation list",
                TargetKind::Button,
                u64::MAX - 2,
            ),
        }
    }

    fn allowed(&self, view: &RegexWorkspace, scope: JumpScope) -> bool {
        let reference = match self {
            Self::Construct(c) => return constructor_enabled(scope.selection, *c),
            Self::Toggle(r) | Self::Select(r) | Self::Explain(r) => r,
        };
        let Some(tree) = view.session.visualization().and_then(|v| v.tree()) else {
            return false;
        };
        let Some(node) = tree.resolve(reference) else {
            return false;
        };
        scope.tree == Some(reference.generation())
            && match self {
                Self::Toggle(_) => {
                    !node.children().is_empty() && visible(tree, node, &view.syntax.collapsed)
                }
                Self::Select(_) => visible(tree, node, &view.syntax.collapsed),
                Self::Explain(_) => {
                    view.syntax.selected.as_ref() == Some(reference)
                        && !node.explanation_indices().is_empty()
                        && matches!(
                            view.session.explanation(),
                            Some(ExplanationResult::Success { .. })
                        )
                }
                Self::Construct(_) => false,
            }
    }
}

#[derive(Default)]
pub(super) struct JumpTargets(RefCell<HashMap<TargetId, (Action, FocusHandle)>>);

impl JumpTargets {
    pub(super) fn clear(&self) {
        self.0.borrow_mut().clear();
    }
    pub(super) fn retain_frame(&self, frame: &JumpGeometryFrame) {
        self.0.borrow_mut().retain(|id, _| frame.has_target(id));
    }
    pub(super) fn focused(&self, window: &Window) -> bool {
        self.0
            .borrow()
            .values()
            .any(|(_, focus)| focus.is_focused(window))
    }
    fn focus(&self, id: TargetId, action: Action, cx: &App) -> FocusHandle {
        let mut targets = self.0.borrow_mut();
        if let Some((prior, focus)) = targets.get(&id)
            && *prior == action
        {
            return focus.clone();
        }
        let focus = cx.focus_handle();
        targets.insert(id, (action, focus.clone()));
        focus
    }
    pub(super) fn focus_for(
        &self,
        id: &TargetId,
        view: &RegexWorkspace,
        cx: &App,
    ) -> Option<FocusHandle> {
        let targets = self.0.borrow();
        let (action, focus) = targets.get(id)?;
        action
            .allowed(view, JumpScope::new(view, cx)?)
            .then(|| focus.clone())
    }
}

pub(super) fn badge_symbols(controller: &JumpModeController) -> usize {
    // Ten form controls, the constructor palette, at most eight tree rows
    // (224px viewport, 32px rows), the explanation and both footer buttons.
    let maximum = 10 + constructor::ALL.len() + 2 * 8 + 3;
    let alphabet = controller.alphabet().symbols().len();
    1 + (maximum - 1).ilog(alphabet) as usize
}

fn wrap(
    view: &RegexWorkspace,
    button: Button,
    action: Action,
    index: usize,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    cx: &App,
) -> AnyElement {
    let jump = &view.mount.jump;
    if !jump.core.controller.enabled() {
        return button.into_any_element();
    }
    let metrics = appearance::current(cx).metrics;
    // Reserve space in both states so hinting doesn't rewrap the palette.
    let symbols = badge_symbols(&jump.core.controller);
    let button = button
        .pr(px(jump_mode::jump_badge_width(symbols, metrics) + 3.))
        .min_h(px(jump_mode::jump_badge_height(metrics)));
    let Some(draft) = draft else {
        return button.into_any_element();
    };
    let (name, label, kind, order) = action.metadata(index);
    let id = jump.core.id(name.clone());
    let focus = jump.syntax.focus(id, action, cx);
    jump.core.wrap(
        button.track_focus(&focus),
        name,
        label,
        kind,
        order,
        Some(draft),
        cx,
    )
}

pub(super) fn reveal_delta(top: f32, bottom: f32, viewport_top: f32, viewport_bottom: f32) -> f32 {
    if top < viewport_top {
        viewport_top - top
    } else if bottom > viewport_bottom {
        viewport_bottom - bottom
    } else {
        0.
    }
}

#[derive(Default)]
pub(super) struct SyntaxState {
    pub selected: Option<RegexSyntaxNodeRef>,
    pub editor_selection: Option<std::ops::Range<usize>>,
    collapsed: HashSet<RegexSyntaxNodeRef>,
    collapse_revision: u64,
}
pub(super) fn reconcile(view: &mut RegexWorkspace, cx: &mut Context<RegexWorkspace>) {
    let Some(tree) = view
        .session
        .visualization()
        .and_then(|result| result.tree())
    else {
        view.syntax.selected = None;
        view.syntax.collapsed.clear();
        return;
    };
    view.syntax
        .collapsed
        .retain(|reference| tree.resolve(reference).is_some());
    let editor = view.mount.pattern.read(cx);
    view.syntax.selected = if editor.value().as_ref() == tree.source()
        && view.session.draft.pattern == tree.source()
        && view.session.draft.flags == tree.flags()
    {
        tree.best_node_for_selection(editor.selected_range())
    } else {
        None
    };
}
fn tree_current(view: &RegexWorkspace, cx: &App) -> bool {
    view.session
        .visualization()
        .and_then(|result| result.tree())
        .is_some_and(|tree| {
            tree.source() == view.session.draft.pattern
                && tree.flags() == view.session.draft.flags
                && view.mount.pattern.read(cx).value().as_ref() == tree.source()
        })
}
fn current(
    view: &RegexWorkspace,
    receipt: &utility_mount::MountReceipt,
    scope: JumpScope,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    receipt.is_current()
        && receipt.matches(&view.mount.receipt)
        && view.mount.window.window_id() == window.window_handle().window_id()
        && window.is_window_active()
        && !window.has_active_dialog(cx)
        && !window.has_active_prompt()
        && view.open
        && !view.rehosting
        && !view.admission.is_fenced()
        && !view.presets.has_confirmation()
        && view.showing(Section::Syntax)
        && JumpScope::new(view, cx) == Some(scope)
}
pub(super) fn render(
    view: &mut RegexWorkspace,
    jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    cx: &mut Context<RegexWorkspace>,
) -> AnyElement {
    let receipt = view.mount.receipt.clone();
    let Some(scope) = JumpScope::new(view, cx) else {
        return div().into_any_element();
    };
    let editor = view.mount.pattern.read(cx);
    let selection = editor.selected_range();
    let source = editor.value();
    let flags = view.session.draft.flags;
    let valid = scope.selection.is_some();
    let snapshot: Option<Arc<str>> = valid.then(|| Arc::from(source.as_ref()));
    let mut panel = div()
        .id("regex-syntax")
        .flex()
        .flex_col()
        .gap_2()
        .child(Label::new("Construct"));
    let mut palette = div().flex().flex_wrap().gap_1();
    for (index, (constructor, label)) in constructor::ALL.into_iter().enumerate() {
        let mount = receipt.clone();
        let expected_source = snapshot.clone();
        let expected_selection = selection.clone();
        let enabled = constructor_enabled(scope.selection, constructor);
        let button = Button::new(SharedString::from(format!(
            "regex-constructor-{constructor:?}"
        )))
        .label(label)
        .disabled(!enabled)
        .on_click(cx.listener(move |view, _, window, cx| {
            let Some(expected_source) = expected_source.as_deref() else {
                return;
            };
            if !current(view, &mount, scope, window, cx)
                || !constructor_enabled(scope.selection, constructor)
                || view.session.draft.pattern != expected_source
                || view.session.draft.flags != flags
            {
                return;
            }
            let editor = view.mount.pattern.read(cx);
            if editor.value().as_ref() != expected_source
                || editor.selected_range() != expected_selection
            {
                return;
            }
            let Some((replacement, caret)) =
                constructor::replacement(expected_source, expected_selection.clone(), constructor)
            else {
                return;
            };
            if replacement.len() > MAX_PATTERN_BYTES || replacement == expected_source {
                return;
            }
            let end_suffix = expected_source.len() - expected_selection.end;
            let Some(inserted) = replacement
                .get(expected_selection.start..replacement.len() - end_suffix)
                .map(str::to_owned)
            else {
                return;
            };
            view.clipboard_epochs.pattern.fetch_add(1, Ordering::AcqRel);
            view.clipboard_epochs.main_changed(true);
            view.clipboard_feedback = None;
            view.session.draft.pattern = replacement;
            view.mount.pattern.update(cx, |input, cx| {
                input.set_selected_range(expected_selection.clone(), cx);
                input.replace(inserted, window, cx);
                input.set_selected_range(caret, cx);
            });
            view.mount.pattern.focus_handle(cx).focus(window, cx);
            view.reveal_pattern(window, cx);
            view.finish_prepared_change(cx);
        }));
        palette = palette.child(wrap(
            view,
            button,
            Action::Construct(constructor),
            index,
            jump_draft.clone().filter(|_| enabled),
            cx,
        ));
    }
    panel = panel.child(palette);
    let tree = match view.session.visualization() {
        Some(RegexSyntaxVisualizationResult::Available(tree)) => tree,
        Some(RegexSyntaxVisualizationResult::Unavailable(reason)) => {
            return panel
                .child(Label::new(format!("Syntax unavailable: {reason:?}")))
                .into_any_element();
        }
        None => {
            let message = match view.session.result() {
                Some(EvaluationResult::InvalidPattern(error)) => {
                    format!("Current pattern is invalid: {}", error.message)
                }
                Some(EvaluationResult::Suspended(reason)) => {
                    format!("Syntax unavailable while evaluation is paused: {}", super::regex_tester::suspension(reason))
                }
                _ => "Syntax appears after the current pattern and flags finish evaluation.".into(),
            };
            return panel.child(Label::new(message)).into_any_element();
        }
    };
    let rows: Vec<_> = tree
        .nodes()
        .iter()
        .filter(|node| visible(tree, node, &view.syntax.collapsed))
        .filter_map(|node| {
            tree.node_ref(node.id()).map(|reference| {
                (
                    reference,
                    node.display_label().to_owned(),
                    node.depth(),
                    !node.children().is_empty(),
                )
            })
        })
        .collect();
    let rows = Arc::new(rows);
    let count = rows.len();
    let owner = cx.entity().downgrade();
    let row_receipt = receipt.clone();
    let row_draft = jump_draft.clone();
    let list = gpui_kit::uniform_list("regex-syntax-tree", count, move |range, window, app| {
        let Some(entity) = owner.upgrade() else {
            return Vec::<AnyElement>::new();
        };
        let view = entity.read(app);
        if !row_receipt.is_current()
            || !row_receipt.matches(&view.mount.receipt)
            || view.mount.window.window_id() != window.window_handle().window_id()
            || !view.open
            || view.rehosting
            || view.admission.is_fenced()
            || view.presets.has_confirmation()
            || JumpScope::new(view, app) != Some(scope)
            || !tree_current(view, app)
        {
            return Vec::new();
        }
        range
            .filter_map(|index| {
                let (reference, label, depth, has_children) = rows.get(index)?;
                let tree = view.session.visualization()?.tree()?;
                tree.resolve(reference)?;
                let is_collapsed = view.syntax.collapsed.contains(reference);
                let selected = view.syntax.selected.as_ref() == Some(reference);
                let target = owner.clone();
                let select_receipt = row_receipt.clone();
                let selected_ref = reference.clone();
                let toggle_target = owner.clone();
                let toggle_receipt = row_receipt.clone();
                let toggle_ref = reference.clone();
                let id = reference.id().get();
                let mut row = div()
                    .id(SharedString::from(format!(
                        "regex-syntax-node-{}-{id}",
                        reference.generation()
                    )))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .pl(px((*depth as f32 * 12.).min(160.)));
                if *has_children {
                    let button =
                        Button::new(SharedString::from(format!("regex-syntax-expand-{id}")))
                            .small()
                            .label(if is_collapsed { "▸" } else { "▾" })
                            .on_click(move |_, window, app| {
                                let _ = toggle_target.update(app, |view, cx| {
                                    if current(view, &toggle_receipt, scope, window, cx)
                                        && tree_current(view, cx)
                                        && view
                                            .session
                                            .visualization()
                                            .and_then(|r| r.tree())
                                            .and_then(|t| t.resolve(&toggle_ref))
                                            .is_some_and(|node| !node.children().is_empty())
                                    {
                                        if !view.syntax.collapsed.remove(&toggle_ref) {
                                            view.syntax.collapsed.insert(toggle_ref.clone());
                                        }
                                        view.syntax.collapse_revision =
                                            view.syntax.collapse_revision.wrapping_add(1);
                                        cx.notify();
                                    }
                                });
                            });
                    row = row.child(wrap(
                        view,
                        button,
                        Action::Toggle(reference.clone()),
                        index,
                        row_draft.clone(),
                        app,
                    ));
                }
                let button = Button::new(SharedString::from(format!("regex-syntax-select-{id}")))
                    .small()
                    .selected(selected)
                    .label(label.clone())
                    .on_click(move |_, window, app| {
                        let _ = target.update(app, |view, cx| {
                            if !current(view, &select_receipt, scope, window, cx)
                                || !tree_current(view, cx)
                            {
                                return;
                            }
                            let Some(span) = view
                                .session
                                .visualization()
                                .and_then(|r| r.tree())
                                .and_then(|t| t.resolve(&selected_ref))
                                .map(|n| n.focus_span().as_range())
                            else {
                                return;
                            };
                            view.syntax.selected = Some(selected_ref.clone());
                            view.mount
                                .pattern
                                .update(cx, |input, cx| input.set_selected_range(span, cx));
                            view.mount.pattern.focus_handle(cx).focus(window, cx);
                            view.reveal_pattern(window, cx);
                            cx.notify();
                        });
                    });
                row = row.child(wrap(
                    view,
                    button,
                    Action::Select(reference.clone()),
                    index,
                    row_draft.clone(),
                    app,
                ));
                Some(row.into_any_element())
            })
            .collect()
    })
    .h(px(224.));
    panel = panel.child(list);
    if let Some(reference) = view.syntax.selected.as_ref() {
        if let Some(ExplanationResult::Success { explanations }) = view.session.explanation() {
            if let Some(node) = tree.resolve(reference) {
                for index in node.explanation_indices() {
                    if let Some(explanation) = explanations.get(*index) {
                        panel = panel.child(
                            Label::new(format!(
                                "{}: {}",
                                explanation.label, explanation.description
                            ))
                            .id(SharedString::from(format!(
                                "regex-syntax-explanation-{}-{}-{index}",
                                reference.generation(),
                                reference.id().get()
                            ))),
                        );
                    }
                }
                if !node.explanation_indices().is_empty() {
                    let expected = reference.clone();
                    let mount = receipt.clone();
                    let button = Button::new("regex-syntax-open-explanation")
                        .label("Open explanation list")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if current(view, &mount, scope, window, cx)
                                && tree_current(view, cx)
                                && view.syntax.selected.as_ref() == Some(&expected)
                                && view
                                    .session
                                    .visualization()
                                    .and_then(|r| r.tree())
                                    .and_then(|tree| tree.resolve(&expected))
                                    .is_some()
                            {
                                view.show_information(Section::Explanation, window, cx);
                                // The invoking button leaves the focus tree with Syntax.
                                if view.showing(Section::Explanation)
                                    && view.selector_popup_open(cx).is_none()
                                {
                                    view.information_trigger().focus(window, cx);
                                }
                            }
                        }));
                    panel = panel.child(wrap(
                        view,
                        button,
                        Action::Explain(reference.clone()),
                        0,
                        jump_draft.filter(|_| scope.tree.is_some()),
                        cx,
                    ));
                }
            }
        }
    }
    panel.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        Action, Constructor, JumpTargets, constructor, constructor_enabled, reveal_delta,
        synced_selection, visible,
    };
    use multi_launcher::regex_tester::{RegexFlags, visualize};
    use std::collections::HashSet;

    #[test]
    fn constructors_use_current_utf8_selection_even_for_an_invalid_pattern() {
        let invalid = "é(";
        let selected = synced_selection(invalid, invalid, 0..2);
        assert!(constructor_enabled(selected, Constructor::EscapeSelection));
        assert!(!constructor_enabled(
            synced_selection(invalid, invalid, 2..2),
            Constructor::EscapeSelection
        ));
        assert!(constructor_enabled(
            synced_selection(invalid, invalid, 2..2),
            Constructor::Group
        ));
        assert!(!constructor_enabled(
            synced_selection(invalid, invalid, 0..1),
            Constructor::Group
        ));
        assert!(!constructor_enabled(
            synced_selection(invalid, "é)", 0..2),
            Constructor::Group
        ));
        assert_eq!(
            constructor::replacement(invalid, 0..2, Constructor::Group),
            Some(("(?:é)(".into(), 6..6))
        );
    }

    #[test]
    fn syntax_jump_orders_branches_before_nodes_and_rejects_collapsed_or_foreign_descendants() {
        let projection = visualize("(?:é)+", &RegexFlags::default());
        let tree = projection.tree().unwrap();
        let root = tree.node_ref(tree.roots()[0]).unwrap();
        let leaf = tree.best_node_for_selection(3..5).unwrap();
        assert_eq!(tree.focus_source_for(&leaf), Some("é"));
        let node = tree.resolve(&leaf).unwrap();
        assert!(visible(tree, node, &HashSet::new()));
        let collapsed = HashSet::from([root.clone()]);
        assert!(!visible(tree, node, &collapsed));
        assert!(visible(tree, tree.resolve(&root).unwrap(), &collapsed));
        let other = visualize("(?:é)+", &RegexFlags::default());
        assert!(other.tree().unwrap().resolve(&leaf).is_none());
        let mut names = HashSet::new();
        for (index, (constructor, _)) in constructor::ALL.into_iter().enumerate() {
            let (name, _, _, order) = Action::Construct(constructor).metadata(index);
            assert!(names.insert(name));
            assert_eq!(order, 10 + index as u64);
        }
        let toggle = Action::Toggle(root.clone()).metadata(0);
        let select = Action::Select(root.clone()).metadata(0);
        assert_eq!(toggle.3, 10 + constructor::ALL.len() as u64);
        assert_ne!(toggle.0, select.0);
        assert_eq!(toggle.3 + 1, select.3);
        assert!(select.3 < Action::Toggle(leaf.clone()).metadata(1).3);
        assert!(Action::Select(leaf).metadata(2).3 < Action::Explain(root).metadata(0).3);
    }

    #[test]
    fn syntax_focus_handles_are_stable_for_visible_targets_and_retired_with_the_frame() {
        use super::{JumpGeometryDraft, scoped_jump};
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::settings::HintAlphabet;
        let app = gpui_test::TestAppContext::single();
        app.update(|cx| {
            let targets = JumpTargets::default();
            let id = scoped_jump::target_id("regex-tester", 1, "syntax-constructor-Group");
            let action = Action::Construct(Constructor::Group);
            let focus = targets.focus(id.clone(), action.clone(), cx);
            assert!(focus == targets.focus(id.clone(), action.clone(), cx));
            let frame = JumpGeometryDraft::new(1).finish(
                None,
                &[],
                &HintAlphabet::default(),
                resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
            );
            targets.retain_frame(&frame);
            assert!(targets.0.borrow().is_empty());
            assert!(focus != targets.focus(id, action, cx));
        });
    }
    #[test]
    fn reveal_moves_only_as_needed_to_show_pattern() {
        assert_eq!(reveal_delta(25., 45., 0., 100.), 0.);
        assert_eq!(reveal_delta(-15., 5., 0., 100.), 15.);
        assert_eq!(reveal_delta(95., 115., 0., 100.), -15.);
    }
}
