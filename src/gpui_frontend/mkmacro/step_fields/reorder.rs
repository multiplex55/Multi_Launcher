//! The drag owns no document writes. Resolve the measured boundary again at release.
use super::*;
use multi_launcher::mkmacro::editor_mutation::{InsertionAnchor, move_to, normalize_selection};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
struct Payload {
    source: RowReceipt,
    revision: Arc<()>,
    selection: Arc<()>,
    token: Arc<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Boundary {
    row: u64,
    below: bool,
    anchor: InsertionAnchor,
}

pub(in crate::gpui_frontend::mkmacro) struct Session {
    token: Arc<()>,
    ghost: WeakEntity<Feedback>,
    _release: Subscription,
    selection: Arc<()>,
    ids: BTreeSet<u64>,
    primary: Option<u64>,
    preview: Option<(Boundary, bool)>,
}

fn boundary(rows: &[(u64, u64)], bounds: &[Bounds<Pixels>], y: Pixels) -> Option<Boundary> {
    if rows.len() != bounds.len() { return None; }
    for (&(id, after), rect) in rows.iter().zip(bounds) {
        if y <= rect.bottom() {
            let below = y >= rect.center().y;
            return Some(Boundary { row: id, below, anchor: if below {
                InsertionAnchor::After(after)
            } else { InsertionAnchor::Before(id) } });
        }
    }
    let &(row, after) = rows.last()?;
    Some(Boundary { row, below: true, anchor: InsertionAnchor::After(after) })
}

// The drag view follows the pointer without changing the table layout.
struct Feedback(Option<String>);

impl Render for Feedback {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(reason) = self.0.clone() else { return gpui::Empty.into_any_element(); };
        let palette = appearance::current(cx).palette;
        div().mt(px(22.)).ml(px(12.)).max_w(px(320.)).p_1()
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.error))
            .child(reason).into_any_element()
    }
}

fn candidate(steps: &[MkStep], ids: &BTreeSet<u64>, primary: Option<u64>, anchor: InsertionAnchor)
    -> Result<(Vec<MkStep>, Selection), MutationError>
{
    let mut next = steps.to_vec();
    let moved = move_to(&mut next, ids, anchor)?;
    let mut selection = Selection::default();
    selection.replace(moved);
    if primary.is_some_and(|id| next.iter().any(|step| step.id == id)) {
        selection.primary = primary;
        selection.anchor = primary;
    }
    Ok((next, selection))
}

impl Payload {
    fn same_gesture(&self, token: &Arc<()>, selection: &Arc<()>, current: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.token, token) && Arc::ptr_eq(selection, current)
    }

    fn matches_draft(&self, selected: Option<u64>, epoch: &Arc<()>, mount: &utility_mount::MountReceipt,
        revision: &Arc<()>) -> bool {
        self.source.matches(selected, epoch, mount) && Arc::ptr_eq(&self.revision, revision)
    }

    fn current(&self, view: &Manager, window: &mut Window, cx: &mut Context<Manager>) -> bool {
        window.is_window_active() && !window.has_active_prompt()
            && self.matches_draft(view.selected, &view.step_table_epoch, &view.mount, view.draft.revision())
            && view.live(&self.source.mount, window) && view.authoring_unblocked(cx) && !window.has_active_dialog(cx)
            && !view.preserves_numeric_text(cx)
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
    }
}

impl Manager {
    pub(super) fn step_drag_handle(&self, receipt: &RowReceipt, number: usize, selection: CellSelection,
        enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let cell = StepColumn::Number.size_cell(div().id("step-index"))
            .flex().items_center().gap_1().role(Role::Group).aria_label(format!("Step {number} drag handle"))
            .child(div().flex().flex_col().gap(px(2.)).children((0..3).map(|_| {
                div().w(px(9.)).h(px(1.)).bg(appearance::to_hsla(appearance::current(cx).palette.primary_text))
            })))
            .child(Label::new(number.to_string()).id("value"));
        if !enabled { return cell.into_any_element(); }
        let click = receipt.clone();
        let right = receipt.clone();
        let owner = cx.weak_entity();
        let payload = Payload { source: receipt.clone(), revision: self.draft.revision().clone(),
            selection: self.step_selection_epoch.clone(), token: Arc::new(()) };
        cell.cursor(CursorStyle::OpenHand)
            .tooltip(|_, cx| cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(
                "Select or drag this step; selected steps move together")).into())
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                match selection {
                    CellSelection::Flat => { view.select_step_row(&click, RowSelectionInput::Click(event.modifiers()), window, cx); }
                    CellSelection::ElseBody => view.select_else_body_row(&click, window, cx),
                    CellSelection::Disabled => {}
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |view, _, window, cx| {
                if matches!(selection, CellSelection::Flat) {
                    view.select_step_row(&right, RowSelectionInput::Context, window, cx);
                }
            }))
            .on_drag(payload, move |drag, _, window, app| {
                let ghost = app.new(|_| Feedback(None));
                let _ = owner.update(app, |view, cx| {
                    if !drag.current(view, window, cx) || !Arc::ptr_eq(&drag.selection, &view.step_selection_epoch) { return; }
                    let id = drag.source.key.1;
                    let selected = view.step_selection.ids.contains(&id);
                    let ids = if selected { view.step_selection.ids.clone() } else { BTreeSet::from([id]) };
                    let Some(item) = view.selected() else { return; };
                    let normalized = match normalize_selection(&item.steps, &ids) {
                        Ok(value) => value,
                        Err(error) => { view.status = Some(error.to_string()); cx.notify(); return; }
                    };
                    if !selected {
                        view.step_selection.replace([id]);
                        view.step_selection_epoch = Arc::new(());
                    }
                    let issued = drag.clone();
                    // A handled drop or Escape takes the session before GPUI
                    // releases its drag view. Only an abandoned gesture remains.
                    let release = cx.observe_release_in(&ghost, window, move |view, _, window, cx| {
                        let Some(session) = view.step_drag.as_ref() else { return; };
                        if !Arc::ptr_eq(&issued.token, &session.token) { return; }
                        let current = issued.current(view, window, cx)
                            && view.step_table_focus.is_focused(window)
                            && Arc::ptr_eq(&session.selection, &view.step_selection_epoch);
                        view.step_drag = None;
                        if current {
                            view.status = Some("Drop cancelled: choose a step insertion boundary".into());
                        }
                        cx.notify();
                    });
                    view.step_drag = Some(Session { token: drag.token.clone(), ghost: ghost.downgrade(), _release: release,
                        selection: view.step_selection_epoch.clone(), ids: normalized.ids.into_iter().collect(),
                        primary: view.step_selection.primary, preview: None });
                    view.step_table_focus.focus(window, cx);
                    cx.notify();
                });
                ghost
            }).into_any_element()
    }

    pub(in crate::gpui_frontend::mkmacro) fn cancel_step_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.step_drag.as_ref().is_some_and(|drag| drag.ghost.upgrade().is_some())
            || !self.live(&self.mount, window) || !cx.has_active_drag() { return false; }
        self.step_drag = None;
        cx.stop_active_drag(window);
        cx.notify();
        true
    }

    pub(super) fn step_drop_indicator(&self, row: Stateful<Div>, id: u64, cx: &App) -> Stateful<Div> {
        let Some((edge, valid)) = self.step_drag.as_ref()
            .filter(|drag| cx.has_active_drag() && drag.ghost.upgrade().is_some())
            .and_then(|drag| drag.preview).filter(|(edge, _)| edge.row == id) else { return row; };
        let palette = appearance::current(cx).palette;
        row.relative().child(div().absolute().left_0().right_0().h(px(2.))
            .when(edge.below, |line| line.bottom_0()).when(!edge.below, |line| line.top_0())
            .bg(appearance::to_hsla(if valid { palette.accent } else { palette.error })))
    }

    pub(in crate::gpui_frontend::mkmacro) fn step_drop_body(&self, body: Stateful<Div>, rows: Div,
        edges: Vec<(u64, u64)>, cx: &mut Context<Self>) -> Stateful<Div> {
        let measured = Rc::new(RefCell::new(Vec::new()));
        let capture = measured.clone();
        let rows = rows.on_children_prepainted(move |bounds, _, _| *capture.borrow_mut() = bounds);
        let edges = Rc::new(edges);
        let hover_edges = edges.clone();
        let hover_bounds = measured.clone();
        body.child(rows)
            .on_drag_move(cx.listener(move |view, event: &DragMoveEvent<Payload>, window, cx| {
                let point = event.event.position;
                let edge = event.bounds.contains(&point).then(|| boundary(&hover_edges, &hover_bounds.borrow(), point.y)).flatten();
                let drag = event.drag(cx).clone();
                view.update_step_drop(&drag, edge, false, window, cx);
            }))
            .on_drop(cx.listener(move |view, drag: &Payload, window, cx| {
                let edge = boundary(&edges, &measured.borrow(), window.mouse_position().y);
                view.update_step_drop(drag, edge, true, window, cx);
            }))
    }

    fn update_step_drop(&mut self, drag: &Payload, edge: Option<Boundary>, release: bool,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.step_drag.as_ref() else { return; };
        if session.ghost.upgrade().is_none() || !Arc::ptr_eq(&session.token, &drag.token) { return; }
        if !drag.current(self, window, cx) || !self.step_table_focus.is_focused(window)
            || !drag.same_gesture(&session.token, &session.selection, &self.step_selection_epoch) {
            self.step_drag = None;
            cx.notify();
            return;
        }
        if !release && session.preview.map(|(prev, _)| prev) == edge { return; }
        let result = edge.zip(self.selected()).map(|(edge, item)| {
            candidate(&item.steps, &session.ids, session.primary, edge.anchor)
        });
        if !release {
            if let Some(session) = &mut self.step_drag {
                let reason = result.as_ref().and_then(|r| r.as_ref().err()).map(ToString::to_string);
                let _ = session.ghost.update(cx, |feedback, cx| {
                    feedback.0 = reason;
                    cx.notify();
                });
                session.preview = edge.zip(result.map(|result| result.is_ok()));
            }
        } else {
            self.step_drag = None;
            match result {
                Some(Ok((steps, selection))) => {
                    let Some(item) = self.selected_mut() else { return; };
                    item.steps = steps;
                    self.draft.reconcile_step_instances();
                    self.step_selection = selection;
                    self.step_selection_epoch = Arc::new(());
                    self.step_table_epoch = Arc::new(());
                    self.step_folds.reconcile(&self.draft, &self.step_table_epoch);
                    self.step_reveal = self.step_selection.primary.map(|id| RowReveal {
                        row: self.step_row_receipt((drag.source.key.0, id)),
                        selection_epoch: self.step_selection_epoch.clone(), search: None,
                    });
                    self.status = None;
                    self.sync_step_rows(window, cx);
                }
                Some(Err(error)) => self.status = Some(error.to_string()),
                None => {}
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, BTreeSet, Bounds, InsertionAnchor, MkAction, MkDelayPayload, MkStep,
        Payload, RowReceipt, boundary, candidate, point, px, size, utility_mount::MountOwner};

    fn step(id: u64) -> MkStep {
        MkStep { id, enabled: true, breakpoint: id == 8, repeat: 1, delay_after_ms: 0,
            metadata: Default::default(), on_error: Default::default(), action: MkAction::Delay(MkDelayPayload::default()) }
    }

    #[test]
    fn step_drag_preview_keeps_original_and_moves_in_source_order_with_primary() {
        let steps = vec![step(8), step(1), step(5), step(4)];
        let original = steps.clone();
        let ids = BTreeSet::from([5, 8]);
        let (moved, selection) = candidate(&steps, &ids, Some(5), InsertionAnchor::End).unwrap();
        assert_eq!(steps, original);
        assert_eq!(moved, [step(1), step(4), step(8), step(5)]);
        assert_eq!(selection.ids, ids);
        assert_eq!((selection.primary, selection.anchor), (Some(5), Some(5)));
        assert!(candidate(&steps, &ids, Some(5), InsertionAnchor::Before(8)).is_err());
        assert!(candidate(&steps, &ids, Some(5), InsertionAnchor::After(99)).is_err());
    }

    #[test]
    fn step_drag_rejects_changing_a_nested_blocks_parent() {
        let start = |id| MkStep { action: MkAction::RepeatStart { count: 2 }, ..step(id) };
        let end = |id| MkStep { action: MkAction::RepeatEnd, ..step(id) };
        let steps = vec![start(1), start(2), step(3), end(4), end(5), step(6)];
        assert!(candidate(&steps, &BTreeSet::from([2]), Some(2), InsertionAnchor::End).is_err());
        let (moved, selection) = candidate(&steps, &BTreeSet::from([1]), Some(1), InsertionAnchor::End).unwrap();
        assert_eq!(moved[0].id, 6);
        assert_eq!(selection.ids, BTreeSet::from([1, 2, 3, 4, 5]));
    }

    #[test]
    fn step_drag_uses_half_rows_and_last_visible_boundary_even_below_folded_rows() {
        let bounds = [Bounds::new(point(px(0.), px(10.)), size(px(80.), px(20.)))];
        let at = |y| boundary(&[(2, 7)], &bounds, px(y)).unwrap().anchor;
        assert_eq!(at(19.), InsertionAnchor::Before(2));
        assert_eq!(at(20.), InsertionAnchor::After(7));
        assert_eq!(at(31.), InsertionAnchor::After(7));
        let below_last = boundary(&[(3, 3)], &bounds, px(80.)).unwrap().anchor;
        assert_eq!(below_last, InsertionAnchor::After(3));
        assert!(candidate(&[step(1), step(2), step(3)], &BTreeSet::from([1, 3]), Some(1), below_last).is_err());
        assert!(boundary(&[], &bounds, px(15.)).is_none());
    }

    #[test]
    fn step_drag_rejects_foreign_gesture_draft_selection_and_remount() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let epoch = Arc::new(());
        let drag = Payload { source: RowReceipt { key: (1, 2), epoch: epoch.clone(), mount: mount.clone() },
            revision: Arc::new(()), selection: Arc::new(()), token: Arc::new(()) };
        assert!(drag.matches_draft(Some(1), &epoch, &mount, &drag.revision));
        assert!(!drag.matches_draft(Some(1), &epoch, &mount, &Arc::new(())));
        assert!(!drag.matches_draft(Some(2), &epoch, &mount, &drag.revision));
        assert!(!drag.same_gesture(&Arc::new(()), &drag.selection, &drag.selection));
        assert!(!drag.same_gesture(&drag.token, &drag.selection, &Arc::new(())));
        assert!(!drag.matches_draft(Some(1), &epoch, &owner.attach(), &drag.revision));
    }
}
