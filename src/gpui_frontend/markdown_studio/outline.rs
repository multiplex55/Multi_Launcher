//! Retained Markdown Studio outline data and revision-bound section moves.
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use gpui::WindowId;
use gpui_kit::base::{Disableable as _, Selectable as _};
use gpui_kit::component::{ActiveTheme as _, button::Button, label::Label};
use gpui_kit::*;
use multi_launcher::notes_markdown::{
    MarkdownHeading, analyze_markdown, section_move::SectionPlacement,
};

use crate::gpui_frontend::{
    outline_moves::{self, ReviewId, SiblingOrder},
    utility_mount::MountReceipt,
};

pub(super) type MoveRequest = outline_moves::MoveRequest<Stamp>;
pub(super) type Action = outline_moves::Action<Stamp>;
pub(super) type Moves = outline_moves::Moves<Stamp>;

#[derive(Clone)]
pub(super) struct Stamp {
    pub(super) host: WindowId,
    pub(super) mount: MountReceipt,
    pub(super) document_epoch: u64,
    pub(super) revision: u64,
    pub(super) path: Option<PathBuf>,
}

impl Stamp {
    pub(super) fn matches(&self, other: &Self) -> bool {
        self.host == other.host
            && self.document_epoch == other.document_epoch
            && self.revision == other.revision
            && self.path == other.path
            && self.mount.matches(&other.mount)
    }
}

impl PartialEq for Stamp {
    fn eq(&self, other: &Self) -> bool {
        self.matches(other)
    }
}
impl Eq for Stamp {}

#[derive(Clone)]
pub(super) struct Drag {
    pub(super) stamp: Stamp,
    pub(super) selected: usize,
    pub(super) title: String,
}

fn request_at(
    row_bounds: &Arc<Mutex<Vec<Option<gpui::Bounds<gpui::Pixels>>>>>,
    position: gpui::Point<gpui::Pixels>,
    drag: &Drag,
) -> Option<MoveRequest> {
    row_bounds
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .enumerate()
        .find_map(|(index, target)| {
            target
                .as_ref()
                .filter(|target| target.contains(&position))
                .map(|target| (index, position.y < target.center().y))
        })
        .map(|(destination, before)| MoveRequest {
            stamp: drag.stamp.clone(),
            selected: drag.selected,
            destination,
            placement: if before {
                SectionPlacement::Before
            } else {
                SectionPlacement::After
            },
        })
}

pub(super) struct OutlineData {
    pub(super) headings: Vec<MarkdownHeading>,
    siblings: SiblingOrder,
}

impl OutlineData {
    fn from_source(source: &str) -> Self {
        let analysis = analyze_markdown(source);
        Self {
            headings: analysis.headings,
            siblings: SiblingOrder::new(&analysis.sections),
        }
    }

    pub(super) fn sibling_requests(
        &self,
        selected: Option<usize>,
        stamp: &Stamp,
    ) -> [Option<MoveRequest>; 2] {
        self.siblings.requests(selected, stamp)
    }
}

#[derive(Default)]
pub(super) struct IndexCache {
    cached: Option<(u64, u64, Arc<OutlineData>)>,
}

impl IndexCache {
    pub(super) fn get(
        &mut self,
        document_epoch: u64,
        revision: u64,
        source: &str,
    ) -> Arc<OutlineData> {
        if self
            .cached
            .as_ref()
            .is_none_or(|(epoch, current_revision, _)| {
                *epoch != document_epoch || *current_revision != revision
            })
        {
            self.cached = Some((
                document_epoch,
                revision,
                Arc::new(OutlineData::from_source(source)),
            ));
        }
        self.cached
            .as_ref()
            .map(|(_, _, index)| index.clone())
            .unwrap_or_else(|| Arc::new(OutlineData::from_source(source)))
    }
}

pub(super) struct ReviewSummary {
    pub(super) request: MoveRequest,
    pub(super) id: ReviewId,
    pub(super) anchor_changes: Vec<multi_launcher::notes_markdown::section_move::AnchorChange>,
}

#[derive(gpui::IntoElement)]
pub(super) struct View {
    pub(super) jump: super::jump::Paint,
    pub(super) studio: gpui::WeakEntity<super::Studio>,
    pub(super) stamp: Stamp,
    pub(super) data: Arc<OutlineData>,
    pub(super) selected: Option<usize>,
    pub(super) up: Option<MoveRequest>,
    pub(super) down: Option<MoveRequest>,
    pub(super) review: Option<ReviewSummary>,
    pub(super) message: Option<String>,
    pub(super) expanded: bool,
    pub(super) owns_input: bool,
    pub(super) drag_hover: Option<MoveRequest>,
    pub(super) scroll: gpui::ScrollHandle,
}

struct DragPreview(String);

impl gpui::Render for DragPreview {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
            .px(gpui::px(8.0))
            .py(gpui::px(4.0))
            .rounded_md()
            .border_1()
            .child(gpui_kit::component::label::Label::new(self.0.clone()))
    }
}

impl gpui::RenderOnce for View {
    fn render(self, _window: &mut gpui::Window, cx: &mut gpui::App) -> impl gpui::IntoElement {
        use gpui::prelude::*;

        let studio = self.studio.clone();
        let toggle = self.studio.clone();
        let stamp = self.stamp.clone();
        let toggle_stamp = stamp.clone();
        let mut panel = gpui::div()
            .id("studio-outline")
            .flex()
            .flex_col()
            .min_h_0()
            .gap_1()
            .child(
                gpui::div().flex().items_center().child(
                    self.jump.button(Button::new("studio-outline-toggle")
                        .label(if self.expanded {
                            "▾ Outline"
                        } else {
                            "▸ Outline"
                        })
                        .disabled(!self.owns_input)
                        .on_click(move |_, window, app| {
                            let _ = toggle.update(app, |studio, cx| {
                                if studio.outline_owner_current(&toggle_stamp, window, cx) {
                                    studio.outline_expanded = !studio.outline_expanded;
                                    cx.notify();
                                }
                            });
                        }), "studio-outline-toggle", "Outline", self.owns_input, cx),
                ),
            );

        if self.expanded {
            if let Some(message) = self.message {
                panel = panel.child(Label::new(message));
            }

            if let Some(review) = self.review.as_ref() {
                let request = review.request.clone();
                let review_id = review.id;
                let selected = self.data.headings.get(request.selected);
                let destination = self.data.headings.get(request.destination);
                let instruction = match (selected, destination) {
                    (Some(selected), Some(destination)) => {
                        let placement = match request.placement {
                            SectionPlacement::Before => "before",
                            SectionPlacement::After => "after",
                        };
                        format!(
                            "Move “{}” on line {} {placement} “{}” on line {}.",
                            selected.title,
                            selected.line_index + 1,
                            destination.title,
                            destination.line_index + 1
                        )
                    }
                    _ => "Review the section move.".to_owned(),
                };
                panel = panel.child(
                    gpui::div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().background)
                        .p_2()
                        .child(Label::new("Review the section move"))
                        .child(Label::new(instruction))
                        .child(
                            gpui::div()
                                .id("studio-outline-review-anchor-changes")
                                .max_h(gpui::px(100.0))
                                .overflow_y_scroll()
                                .children(review.anchor_changes.iter().map(|change| {
                                    if change.before == change.after {
                                        Label::new(format!(
                                            "#{} will open a different section.",
                                            change.after
                                        ))
                                    } else {
                                        Label::new(format!(
                                            "#{} → #{}",
                                            change.before, change.after
                                        ))
                                    }
                                })),
                        )
                        .child(
                            gpui::div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1()
                                .child({
                                    let studio = studio.clone();
                                    let request = request.clone();
                                    self.jump.button(Button::new("studio-outline-confirm")
                                        .label("Confirm section move")
                                        .disabled(!self.owns_input)
                                        .on_click(move |_, window, app| {
                                            let _ = studio.update(app, |studio, cx| {
                                                studio.complete_outline_move(
                                                    window,
                                                    Action::Confirm(request.clone(), review_id),
                                                    cx,
                                                );
                                            });
                                        }), "studio-outline-confirm", "Confirm section move", self.owns_input, cx)
                                })
                                .child({
                                    let studio = studio.clone();
                                    self.jump.button(Button::new("studio-outline-cancel")
                                        .label("Cancel move")
                                        .disabled(!self.owns_input)
                                        .on_click(move |_, window, app| {
                                            let _ = studio.update(app, |studio, cx| {
                                                studio.complete_outline_move(
                                                    window,
                                                    Action::Cancel(request.clone(), review_id),
                                                    cx,
                                                );
                                            });
                                        }), "studio-outline-cancel", "Cancel move", self.owns_input, cx)
                                }),
                        ),
                );
            }
        }

        if self.expanded {
            let [up, down] = [self.up.clone(), self.down.clone()];
            panel = panel.child(
                gpui::div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child({
                        let studio = studio.clone();
                        let available = up.is_some();
                        self.jump.button(Button::new("studio-outline-up")
                            .label("Move up")
                            .disabled(!self.owns_input || up.is_none() || self.review.is_some())
                            .on_click(move |_, window, app| {
                                if let Some(request) = up.clone() {
                                    let _ = studio.update(app, |studio, cx| {
                                        studio.complete_outline_move(
                                            window,
                                            Action::Prepare(request),
                                            cx,
                                        );
                                    });
                                }
                            }), "studio-outline-up", "Move up", self.owns_input && available && self.review.is_none(), cx)
                    })
                    .child({
                        let studio = studio.clone();
                        let available = down.is_some();
                        self.jump.button(Button::new("studio-outline-down")
                            .label("Move down")
                            .disabled(!self.owns_input || down.is_none() || self.review.is_some())
                            .on_click(move |_, window, app| {
                                if let Some(request) = down.clone() {
                                    let _ = studio.update(app, |studio, cx| {
                                        studio.complete_outline_move(
                                            window,
                                            Action::Prepare(request),
                                            cx,
                                        );
                                    });
                                }
                            }), "studio-outline-down", "Move down", self.owns_input && available && self.review.is_none(), cx)
                    }),
            );

            let row_bounds = Arc::new(std::sync::Mutex::new(vec![
                None::<gpui::Bounds<gpui::Pixels>>;
                self.data.headings.len()
            ]));
            let drag_hover = self.drag_hover.clone();
            let rows = self
                .data
                .headings
                .iter()
                .enumerate()
                .map(|(index, heading)| {
                    let heading_start = heading.byte_range.start;
                    let selected = self.selected == Some(index);
                    let indent = gpui::px(f32::from(heading.level.saturating_sub(1)) * 12.0);
                    let studio = studio.clone();
                    let navigation_stamp = stamp.clone();
                    let navigation_range = heading.byte_range.clone();
                    let mut row = gpui::div()
                        .id(format!("studio-outline-row-{heading_start}"))
                        .relative()
                        .flex()
                        .items_center()
                        .pl(indent)
                        .child(
                            self.jump.button(Button::new(format!("studio-outline-heading-{heading_start}"))
                                .label(heading.title.clone())
                                .selected(selected)
                                .disabled(!self.owns_input)
                                .on_click(move |_, window, app| {
                                    let _ = studio.update(app, |studio, cx| {
                                        studio.navigate_outline_heading(
                                            &navigation_stamp,
                                            navigation_range.clone(),
                                            window,
                                            cx,
                                        );
                                    });
                                }), &format!("studio-outline-heading-{heading_start}"), "Outline heading", self.owns_input, cx),
                        );

                    if self.owns_input && self.review.is_none() {
                        let payload = Drag {
                            stamp: stamp.clone(),
                            selected: index,
                            title: heading.title.clone(),
                        };
                        row = row.on_drag(payload, |drag, _, _, cx| {
                            cx.new(|_| DragPreview(drag.title.clone()))
                        });
                    }

                    let layout_bounds = row_bounds.clone();
                    row = row.child(
                        gpui::canvas(
                            move |bounds, _, _| {
                                if let Some(slot) = layout_bounds
                                    .lock()
                                    .unwrap_or_else(|error| error.into_inner())
                                    .get_mut(index)
                                {
                                    *slot = Some(bounds);
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    );

                    if drag_hover.as_ref().is_some_and(|request| {
                        request.destination == index
                            && request.placement == SectionPlacement::Before
                    }) {
                        row = row.child(
                            gpui::div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(gpui::px(2.0))
                                .bg(cx.theme().border),
                        );
                    }
                    if drag_hover.as_ref().is_some_and(|request| {
                        request.destination == index && request.placement == SectionPlacement::After
                    }) {
                        row = row.child(
                            gpui::div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(gpui::px(2.0))
                                .bg(cx.theme().border),
                        );
                    }
                    row
                });
            let panel_stamp = stamp.clone();
            let panel_studio = self.studio.clone();
            let panel_studio_drop = panel_studio.clone();
            let panel_studio_drag = panel_studio.clone();
            let panel_bounds = row_bounds.clone();
            let panel_drop_bounds = panel_bounds.clone();
            let panel_move_bounds = panel_bounds.clone();
            let drag_stamp = stamp.clone();
            panel = panel.child(
                gpui::div()
                    .id("studio-outline-rows")
                    .flex()
                    .flex_col()
                    .max_h(gpui::px(200.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows)
                    .can_drop(move |payload, window, app| {
                        let Some(drag) = payload.downcast_ref::<Drag>() else {
                            return false;
                        };
                        let Some(request) =
                            request_at(&panel_drop_bounds, window.mouse_position(), drag)
                        else {
                            return false;
                        };
                        let Ok(accepted) = panel_studio.update(app, |studio, cx| {
                            drag.stamp.matches(&panel_stamp)
                                && request.stamp.matches(&panel_stamp)
                                && studio.outline_drag_request_current(drag, &request, window, cx)
                        }) else {
                            return false;
                        };
                        accepted
                    })
                    .on_drag_move(move |event: &gpui::DragMoveEvent<Drag>, window, app| {
                        let drag = event.drag(app).clone();
                        let request = if drag.stamp.matches(&drag_stamp) {
                            request_at(&panel_move_bounds, event.event.position, &drag)
                        } else {
                            None
                        };
                        let _ = panel_studio_drag.update(app, |studio, cx| {
                            let request = request.filter(|request| {
                                studio.outline_drag_request_current(&drag, request, window, cx)
                            });
                            if studio.outline_moves.set_drag_hover(request) {
                                cx.notify();
                            }
                        });
                    })
                    .on_drop(move |drag: &Drag, window, app| {
                        let request = request_at(&panel_bounds, window.mouse_position(), drag);
                        let Some(request) = request else {
                            return;
                        };
                        let _ = panel_studio_drop.update(app, |studio, cx| {
                            studio.complete_outline_drag(drag, request, window, cx);
                        });
                    }),
            );
        }

        panel
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::gpui::WindowId;
    use multi_launcher::markdown_studio::{MarkdownDocument, MarkdownTransitionOutcome};

    use super::{Action, MoveRequest, Moves, OutlineData, Stamp};

    // Cache identity is covered by the UI receipt; unit tests exercise the pure move
    // state using a mounted receipt supplied by the owning Studio.
    fn clean_document(source: &str) -> (tempfile::TempDir, MarkdownDocument) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("outline.md");
        std::fs::write(&path, source).unwrap();
        let mut document = MarkdownDocument::new();
        assert!(matches!(
            document.request_open(&path).unwrap(),
            MarkdownTransitionOutcome::Applied
        ));
        (directory, document)
    }

    fn test_stamp(epoch: u64, revision: u64, path: Option<&str>) -> Stamp {
        let owner = crate::gpui_frontend::utility_mount::MountOwner::default();
        let mount = owner.attach();
        Stamp {
            host: WindowId::from(1),
            mount,
            document_epoch: epoch,
            revision,
            path: path.map(PathBuf::from),
        }
    }

    fn sibling(data: &OutlineData, index: usize, stamp: &Stamp, direction: usize) -> MoveRequest {
        data.sibling_requests(Some(index), stamp)[direction]
            .clone()
            .expect("fixture heading has a sibling in this direction")
    }

    #[test]
    fn outline_no_anchor_move_is_one_undoable_document_edit() {
        let source = "# First\nfirst body\n# Second\nsecond body\n";
        let data = OutlineData::from_source(source);
        let (_directory, mut document) = clean_document(source);
        let stamp = test_stamp(1, document.revision().unwrap(), None);
        let request = sibling(&data, 1, &stamp, 0);
        let mut moves = Moves::default();
        let prepared = moves
            .apply_action(&stamp, source, Action::Prepare(request))
            .unwrap()
            .expect("unique heading anchors need no review");
        document.apply_prepared_edit(&prepared.edit).unwrap();
        assert_eq!(
            document.source(),
            Some("# Second\nsecond body\n# First\nfirst body\n")
        );
        assert!(document.undo().unwrap());
        assert_eq!(document.source(), Some(source));
        assert!(!document.undo().unwrap());
    }

    #[test]
    fn duplicate_anchor_move_waits_for_confirmation_and_cancel_keeps_document() {
        let source = "# Same\nfirst\n# Same\nsecond\n";
        let data = OutlineData::from_source(source);
        let (_directory, mut document) = clean_document(source);
        let stamp = test_stamp(1, document.revision().unwrap(), None);
        let request = sibling(&data, 1, &stamp, 0);
        let mut moves = Moves::default();
        assert!(
            moves
                .apply_action(&stamp, source, Action::Prepare(request.clone()))
                .unwrap()
                .is_none()
        );
        let (_, id, review) = moves.review(&stamp).expect("anchor changes need review");
        assert!(!review.anchor_changes.is_empty());
        assert_eq!(document.source(), Some(source));
        assert!(!document.undo().unwrap());
        assert!(
            moves
                .apply_action(&stamp, source, Action::Cancel(request, id))
                .unwrap()
                .is_none()
        );
        assert!(moves.review(&stamp).is_none());
        assert_eq!(document.source(), Some(source));
    }

    #[test]
    fn outline_confirmed_anchor_move_is_one_undoable_edit() {
        let source = "# Same\nfirst\n# Same\nsecond\n";
        let data = OutlineData::from_source(source);
        let (_directory, mut document) = clean_document(source);
        let stamp = test_stamp(1, document.revision().unwrap(), Some("draft.md"));
        let request = sibling(&data, 1, &stamp, 0);
        let mut moves = Moves::default();
        assert!(
            moves
                .apply_action(&stamp, source, Action::Prepare(request.clone()))
                .unwrap()
                .is_none()
        );
        let (_, id, _) = moves.review(&stamp).unwrap();
        let prepared = moves
            .apply_action(&stamp, source, Action::Confirm(request, id))
            .unwrap()
            .expect("the exact reviewed move is confirmed");
        document.apply_prepared_edit(&prepared.edit).unwrap();
        assert_eq!(document.source(), Some("# Same\nsecond\n# Same\nfirst\n"));
        assert!(document.undo().unwrap());
        assert_eq!(document.source(), Some(source));
        assert!(!document.undo().unwrap());
    }

    #[test]
    fn outline_review_is_refused_after_the_owner_and_revision_change() {
        let source = "# Same\nfirst\n# Same\nsecond\n";
        let data = OutlineData::from_source(source);
        let (_directory, mut document) = clean_document(source);
        let stamp = test_stamp(1, document.revision().unwrap(), Some("draft.md"));
        let request = sibling(&data, 1, &stamp, 0);
        let mut moves = Moves::default();
        assert!(
            moves
                .apply_action(&stamp, source, Action::Prepare(request.clone()))
                .unwrap()
                .is_none()
        );

        let (_, id, _) = moves.review(&stamp).unwrap();
        let stale = test_stamp(2, stamp.revision.wrapping_add(1), Some("draft.md"));
        assert!(
            moves
                .apply_action(&stale, source, Action::Confirm(request.clone(), id))
                .unwrap()
                .is_none()
        );
        assert!(moves.review(&stamp).is_none());
        assert_eq!(document.source(), Some(source));
        assert!(!document.undo().unwrap());
    }
}
