//! Virtualized JSON tree presentation, backed by checked shared-session receipts.
use super::json_utility::JsonWorkspace;
use super::json_jump::{Control, RowTarget, Scope};
use super::*;
use multi_launcher::json_transform::JsonSearchFields;
use multi_launcher::json_utility_session::{TreeCopyKind, TreeStamp};
use multi_launcher::json_utility_session::TreeMatch;
use gpui_kit::base::Selectable;
use gpui_kit::component::Sizable as _;

pub(super) const TREE_ROW_HEIGHT: f32 = 32.0;

fn match_description(matched: TreeMatch) -> &'static str {
    match matched {
        TreeMatch::Key => "Matched object key",
        TreeMatch::Value => "Matched scalar value",
        TreeMatch::Both => "Matched key and scalar value",
    }
}

fn tree_viewport_height(count: usize) -> f32 {
    // Keep space for the selected node's details. The virtual list scrolls
    // independently and can grow into spare space in a taller workspace.
    count.clamp(4, 6) as f32 * TREE_ROW_HEIGHT
}

fn unavailable_details<'a>(
    checking: bool,
    parse: Option<&'a str>,
    worker: Option<&'a str>,
    empty: bool,
) -> (&'a str, bool) {
    if checking {
        ("Checking clipboard JSON…", false)
    } else if let Some(message) = parse.or(worker) {
        (message, true)
    } else if empty {
        ("Enter JSON in the Text tab to browse its tree.", false)
    } else {
        ("Parsing strict JSON…", false)
    }
}

pub(super) fn apply_row(
    view: &mut JsonWorkspace,
    stamp: TreeStamp,
    id: multi_launcher::json_transform::JsonTreeNodeId,
    toggle: bool,
    cx: &mut Context<JsonWorkspace>,
) {
    if !view.open || view.rehosting || !view.tree_mode || view.admission.is_fenced() {
        return;
    }
    if view.session.tree_stamp() != Some(stamp) { return; }
    view.tree_epoch.fetch_add(1, Ordering::AcqRel);
    let changed = if toggle {
        view.session.tree_toggle(stamp, id)
    } else {
        view.session.tree_select(stamp, id)
    };
    if changed {
        cx.notify();
    }
}

pub(super) fn render(view: &mut JsonWorkspace, jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>, cx: &mut Context<JsonWorkspace>) -> AnyElement {
    let scope = Scope::new(view);
    let stamp = scope.stamp;
    let count = view.session.tree_row_count();
    let owner = cx.entity().downgrade();
    let mount = view.mount_receipt();
    let row_mount = mount.clone();
    let row_draft = jump_draft.clone();
    let match_fill = appearance::to_hsla(appearance::current(cx).palette.selection_fill);
    let rows = gpui_kit::uniform_list("json-tree-rows", count, move |range, window, app| {
        let Some(entity) = owner.upgrade() else {
            return Vec::<AnyElement>::new();
        };
        let Some(stamp) = stamp else {
            return Vec::new();
        };
        let state = entity.read(app);
        if !row_mount.is_current() || Scope::new(state) != scope {
            return Vec::new();
        }
        state.mount.jump.begin_range();
        // Seven tree actions precede the painted disclosure and selection targets.
        let mut order = 7;
        let items = range
            .filter_map(|index| {
                let row = entity.read(app).session.tree_row(index)?;
                let id = row.id;
                let mut next_target = |toggle| {
                    let target = RowTarget { stamp, id, toggle, order };
                    order += 1;
                    target
                };
                let select_owner = owner.clone();
                let toggle_owner = owner.clone();
                let select_mount = row_mount.clone();
                let toggle_mount = row_mount.clone();
                let mut line = div()
                    .id(SharedString::from(format!(
                        "json-tree-row-{}-{}",
                        stamp.source_generation(),
                        id.index()
                    )))
                    .h(px(TREE_ROW_HEIGHT))
                    .w_full()
                    .flex()
                    .items_center()
                    .font_family("Consolas")
                    .when(row.matched.is_some(), |line| {
                        line.bg(if row.active_match { match_fill } else { match_fill.opacity(0.35) })
                    })
                    .gap_1()
                    .pl(px((row.depth.min(32) * 12) as f32));
                if row.expandable {
                    let button = Button::new(SharedString::from(format!(
                            "json-tree-toggle-{}-{}", stamp.source_generation(),
                            id.index()
                        )))
                        .label(if row.expanded { "▾" } else { "▸" }).small()
                        .tab_stop(true)
                        .on_click(move |_, _, app| {
                            if !toggle_mount.is_current() { return; }
                            let _ = toggle_owner
                                .update(app, |view, cx| apply_row(view, stamp, id, true, cx));
                        });
                    line = line.child(entity.read(app).mount.jump.wrap_row(
                        button, next_target(true), row_draft.clone(), app,
                    ));
                }
                let button = Button::new(SharedString::from(format!("json-tree-node-{}-{}", stamp.source_generation(), id.index())))
                    .when_some(row.matched, |button, matched| {
                        let description = match_description(matched);
                        let active = if row.active_match { " · active match" } else { "" };
                        button.accessibility_label(format!("{} · {description}{active}", row.label))
                            .tooltip(description)
                    })
                    .label(row.label).small().selected(row.selected).tab_stop(true)
                    .on_click(move |_, _, app| {
                        if !select_mount.is_current() { return; }
                        let _ = select_owner.update(app, |view, cx| apply_row(view, stamp, id, false, cx));
                    });
                let button = entity.read(app).mount.jump.wrap_row(
                    button, next_target(false), row_draft.clone(), app,
                );
                Some(line.child(button).into_any_element())
            })
            .collect();
        if let Some(focus) = entity.read(app).mount.jump.departing_row(scope, window) {
            let receipt = row_mount.clone();
            let owner = owner.clone();
            window.defer(app, move |window, app| {
                if !receipt.is_current() || !window.is_window_active() || !focus.is_focused(window)
                    || window.has_active_dialog(app) || window.has_active_prompt() { return; }
                let Some(owner) = owner.upgrade() else { return };
                let view = owner.read(app);
                if !view.is_mounted_in(window.window_handle().window_id(), view.popout)
                    || view.admission.is_fenced() || Scope::new(view) != scope
                    || view.mount.jump.departing_row(scope, window).as_ref() != Some(&focus)
                { return; }
                let tab = view.mount.jump.control_focus(Control::Tree).clone();
                tab.focus(window, app);
            });
        }
        items
    })
    .track_scroll(&view.tree_scroll)
    .size_full();
    let wrap = |button, control, app: &App| {
        view.mount.jump.wrap_control(button, control, scope, jump_draft.clone(), app)
    };
    let clear_mount = mount.clone();
    let search = view.mount.jump.wrap(
        Input::new(&view.tree_search).small().disabled(view.rehosting).aria_label("Tree search query"),
        super::json_jump::Role::Search, jump_draft.clone(), cx,
    );
    let mut fields = div().flex().items_center().flex_wrap().gap_1().w_full()
        .child(Label::new("Search"))
        .child(div().flex_basis(px(if view.mount.jump.controller.enabled() { 112. } else { 160. })).flex_grow(1.).min_w(px(0.)).child(search))
        .child(
        wrap(Button::new("json-clear-tree-search")
            .small()
            .label("Clear search")
            .on_click(cx.listener(move |view, _, window, cx| {
                if !clear_mount.is_current() { return; }
                if !view.open || view.rehosting || !view.tree_mode || view.admission.is_fenced() {
                    return;
                }
                view.tree_epoch.fetch_add(1, Ordering::AcqRel);
                view.tree_search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                let fields = view.session.tree_search_fields();
                view.session.tree_set_search(String::new(), fields);
                view.service(cx);
            })), Control::ClearSearch, cx),
    );
    for (label, field, control) in [
        ("Keys", JsonSearchFields::Keys, Control::Keys),
        ("Values", JsonSearchFields::Values, Control::Values),
        ("Both", JsonSearchFields::Both, Control::Both),
    ] {
        let field_mount = mount.clone();
        let selected = view.session.tree_search_fields() == field;
        fields = fields.child(
            wrap(Button::new(SharedString::from(format!("json-search-{label}")))
                .small()
                .label(if selected {
                    format!("✓ {label}")
                } else {
                    label.to_owned()
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !field_mount.is_current() { return; }
                    if !view.open || view.rehosting || !view.tree_mode || view.admission.is_fenced() {
                        return;
                    }
                    view.tree_epoch.fetch_add(1, Ordering::AcqRel);
                    let query = view.session.tree_search_query().to_owned();
                    view.session.tree_set_search(query, field);
                    view.service(cx);
                })), control, cx),
        );
    }
    let (count_matches, active, pending) = view.session.tree_search_status();
    let status = if pending {
        "Searching…".to_owned()
    } else if let Some(index) = active {
        format!("{} / {} matches", index + 1, count_matches)
    } else {
        format!("{count_matches} matches")
    };
    for (label, previous) in [("Previous", true), ("Next", false)] {
        let navigation_mount = mount.clone();
        fields = fields.child(
            wrap(Button::new(SharedString::from(format!("json-match-{label}")))
                .small()
                .label(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !navigation_mount.is_current() { return; }
                    if !view.open || view.rehosting || !view.tree_mode || view.admission.is_fenced() {
                        return;
                    }
                    let Some(stamp) = stamp else { return; };
                    let control = if previous { Control::Previous } else { Control::Next };
                    if !control.enabled(Scope::new(view)) || view.session.tree_stamp() != Some(stamp) { return; }
                    view.tree_epoch.fetch_add(1, Ordering::AcqRel);
                    if let Some(index) = view.session.tree_move_match(stamp, previous) {
                        view.tree_scroll
                            .scroll_to_item(index, gpui_kit::ScrollStrategy::Nearest);
                    }
                    cx.notify();
                })), if previous { Control::Previous } else { Control::Next }, cx),
        );
    }
    fields = fields.child(
        div()
            .id("json-tree-search-status")
            .role(Role::Status)
            .aria_label(status.clone())
            .text_sm()
            .child(status),
    );
    let mut controls = div().flex().items_center().flex_wrap().gap_1().w_full();
    for (label, expanded) in [("Expand Branch", true), ("Collapse Branch", false)] {
        let branch_mount = mount.clone();
        controls = controls.child(
            wrap(Button::new(SharedString::from(format!("json-branch-{label}")))
                .small()
                .label(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    let Some(stamp) = stamp else { return };
                    if !branch_mount.is_current() { return; }
                    let control = if expanded { Control::Expand } else { Control::Collapse };
                    if !control.enabled(Scope::new(view)) { return; }
                    if view.open && !view.rehosting && view.tree_mode && !view.admission.is_fenced()
                        && view.session.tree_stamp() == Some(stamp) {
                        view.tree_epoch.fetch_add(1, Ordering::AcqRel);
                        view.session.tree_expand_selected(stamp, expanded);
                        cx.notify();
                    }
                })), if expanded { Control::Expand } else { Control::Collapse }, cx),
        );
    }
    for (label, kind, control) in [
        ("Copy Value", TreeCopyKind::Value, Control::CopyValue),
        ("Copy Subtree", TreeCopyKind::Subtree, Control::CopySubtree),
        ("Copy JSON Pointer", TreeCopyKind::Pointer, Control::CopyPointer),
    ] {
        let copy_mount = mount.clone();
        controls = controls.child(
            wrap(Button::new(SharedString::from(format!("json-tree-{label}")))
                .small()
                .label(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    let Some(stamp) = stamp else { return };
                    if copy_mount.is_current() && control.enabled(Scope::new(view)) {
                        view.copy_tree(stamp, kind, cx);
                    }
                })), control, cx),
        );
    }
    let details = view.session.tree_details();
    let guidance = "Literal and case-sensitive · keys are decoded object names · values are decoded strings and scalar JSON text";
    let weak = appearance::to_hsla(appearance::current(cx).palette.primary_text).opacity(0.65);
    div()
        .flex()
        .flex_col()
        .flex_grow(1.)
        .flex_shrink_0()
        .gap_1()
        .w_full()
        .child(fields)
        .child(div().id("json-tree-search-guidance").role(Role::Label)
            .aria_label(guidance).aria_value(guidance).w_full().min_w(px(0.)).whitespace_normal()
            .text_sm().line_height(px(17.)).text_color(weak).child(guidance))
        .child(controls)
        .when(stamp.is_some(), |panel| panel.child(
            div()
                .id("json-tree-viewport")
                .w_full()
                .h(px(tree_viewport_height(count)))
                .flex_grow(1.)
                .flex_shrink_0()
                .overflow_hidden()
                .child(rows),
        ))
        .when(stamp.is_none(), |panel| {
            let (message, failed) = unavailable_details(
                scope.checking || view.session.loading_clipboard(),
                view.session.parse_error().map(|error| error.message.as_str()),
                view.session.worker_error(),
                view.session.source().is_empty(),
            );
            let color = if failed { appearance::to_hsla(appearance::current(cx).palette.error) } else { weak };
            let message = SharedString::from(message.to_owned());
            panel.child(div().id("json-tree-unavailable").role(Role::Label)
                .aria_label(message.clone()).aria_value(message.clone()).text_color(color)
                .w_full().min_w(px(0.)).whitespace_normal().child(message))
        })
        .children(details.map(|details| {
            div()
                .id("json-tree-details")
                .w_full()
                .max_h(px(100.0))
                .text_sm()
                .line_height(px(18.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .child(Label::new(format!("JSON Pointer: {}", details.path)))
                .child(Label::new(format!("Type: {}", details.kind)))
                .child(Label::new("Value:"))
                .child(div().font_family("Consolas").whitespace_normal().child(details.value))
                .children(details.truncated.then(|| {
                    Label::new("Display is capped; copy the value for its complete contents.")
                }))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    #[test]
    fn json_tree_search_describes_the_actual_match_fields() {
        use super::{TreeMatch, match_description};
        assert_eq!(match_description(TreeMatch::Key), "Matched object key");
        assert_eq!(match_description(TreeMatch::Value), "Matched scalar value");
        assert_eq!(match_description(TreeMatch::Both), "Matched key and scalar value");
    }

    #[test]
    fn json_tree_unavailable_details_follow_stock_priority_and_tone() {
        use super::unavailable_details;
        assert_eq!(unavailable_details(true, Some("parse"), Some("worker"), true), ("Checking clipboard JSON…", false));
        assert_eq!(unavailable_details(false, Some("parse"), Some("worker"), false), ("parse", true));
        assert_eq!(unavailable_details(false, None, Some("worker"), false), ("worker", true));
        assert_eq!(unavailable_details(false, None, None, true), ("Enter JSON in the Text tab to browse its tree.", false));
        assert_eq!(unavailable_details(false, None, None, false), ("Parsing strict JSON…", false));
    }
    use super::{TREE_ROW_HEIGHT, tree_viewport_height};

    #[test]
    fn json_tree_viewport_reserves_whole_rows_and_bounds_long_documents() {
        assert_eq!(tree_viewport_height(0), 4. * TREE_ROW_HEIGHT);
        assert_eq!(tree_viewport_height(5), 5. * TREE_ROW_HEIGHT);
        assert_eq!(tree_viewport_height(usize::MAX), 6. * TREE_ROW_HEIGHT);
    }
}
