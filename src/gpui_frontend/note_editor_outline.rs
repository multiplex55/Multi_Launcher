use super::*;
use crate::gpui_frontend::outline_moves::{self, ReviewId};
use gpui_kit::base::input::ValidatedInputTransfer;
use gpui_kit::component::button::ButtonCustomVariant;
use multi_launcher::notes_markdown::{
    MarkdownHeading,
    section_move::{AnchorChange, PreparedSectionMove, SectionPlacement},
};
use number_drag::{NumberDrag, Precision, number_drag_area};
use std::{collections::HashMap, ops::Range};

const FILTER: usize = 0;
const WIDTH: usize = 1;
const MIN_WIDTH: f32 = 120.;
const MAX_WIDTH: f32 = 360.;
const MOVE_UP_FOCUS: usize = 0;
const MOVE_DOWN_FOCUS: usize = 1;
const CONFIRM_FOCUS: usize = 2;
const CANCEL_FOCUS: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Stamp {
    source: u64,
    fold: u64,
    parse: usize,
    presentation: u64,
    window: WindowId,
    mode: NoteViewMode,
    controls: u64,
}

#[derive(PartialEq, Eq)]
pub(super) struct JumpState {
    stamp: Stamp,
    filter: SharedString,
    width: u32,
    depth: usize,
}

#[derive(Clone)]
struct MoveStamp {
    layout: Stamp,
    owner: Arc<MoveOwner>,
}

impl MoveStamp {
    fn layout_matches(&self, current: Stamp) -> bool {
        self.layout.source == current.source
            && self.layout.presentation == current.presentation
            && self.layout.window == current.window
            && self.layout.mode == current.mode
            && self.layout.controls == current.controls
    }
}

impl PartialEq for MoveStamp {
    fn eq(&self, other: &Self) -> bool {
        self.layout_matches(other.layout) && self.owner == other.owner
    }
}
impl Eq for MoveStamp {}

#[derive(Eq, PartialEq)]
struct MoveOwner {
    mount: (u64, u64),
    identity: Identity,
    slug: String,
    path: PathBuf,
}

type MoveRequest = outline_moves::MoveRequest<MoveStamp>;
type MoveAction = outline_moves::Action<MoveStamp>;

#[derive(Clone)]
struct HeadingDrag {
    stamp: MoveStamp,
    selected: usize,
    title: String,
}

struct MoveReview {
    request: MoveRequest,
    id: ReviewId,
    anchor_changes: Vec<AnchorChange>,
}

struct PendingMovedHeading {
    source_revision: u64,
    expected_source: String,
    start: usize,
}

impl PendingMovedHeading {
    fn resolved_range(
        &self,
        source_revision: u64,
        source: &str,
        sections: &[multi_launcher::notes_markdown::MarkdownSection],
    ) -> Option<Range<usize>> {
        if self.source_revision.wrapping_add(1) != source_revision || self.expected_source != source
        {
            return None;
        }
        sections
            .iter()
            .find(|section| section.heading.byte_range.start == self.start)
            .map(|section| section.heading.byte_range.clone())
    }
}

struct DropRow {
    full: Bounds<Pixels>,
    visible: Bounds<Pixels>,
}

impl DropRow {
    fn new(full: Bounds<Pixels>, clip: Bounds<Pixels>) -> Self {
        Self {
            full,
            visible: full.intersect(&clip),
        }
    }
}

type RowBounds = Rc<std::cell::RefCell<Vec<Option<DropRow>>>>;

fn drop_request(
    bounds: &[Option<DropRow>],
    position: Point<Pixels>,
    drag: &HeadingDrag,
) -> Option<MoveRequest> {
    let (destination, row) = bounds.iter().enumerate().find_map(|(index, row)| {
        let row = row.as_ref().filter(|row| {
            row.visible.size.width > px(0.)
                && row.visible.size.height > px(0.)
                && row.visible.contains(&position)
        })?;
        Some((index, row))
    })?;
    Some(MoveRequest {
        stamp: drag.stamp.clone(),
        selected: drag.selected,
        destination,
        placement: if position.y < row.full.center().y {
            SectionPlacement::Before
        } else {
            SectionPlacement::After
        },
    })
}

struct DragPreview(String);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .child(Label::new(self.0.clone()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Selection {
    source: u64,
    start: usize,
}

#[derive(Clone, Copy)]
struct HeadingPress {
    stamp: Stamp,
    start: usize,
    position: Point<Pixels>,
    click_count: usize,
    source_focused: bool,
}

impl HeadingPress {
    fn source_focus_for(self, stamp: Stamp, start: usize, down: &MouseDownEvent) -> bool {
        self.stamp == stamp
            && self.start == start
            && self.position == down.position
            && self.click_count == down.click_count
            && down.button == MouseButton::Left
            && self.source_focused
    }
}

struct PendingHeading {
    source: u64,
    range: Range<usize>,
    attempted: Option<Stamp>,
}

impl PendingHeading {
    fn ready(&self, stamp: Stamp) -> bool {
        self.source == stamp.source
            && stamp.mode != NoteViewMode::Edit
            && self.attempted != Some(stamp)
    }
}

struct Inputs {
    fields: [Entity<InputState>; 2],
    _subscriptions: [Subscription; 2],
}

pub(super) struct PreparedInputs {
    inputs: Inputs,
    receipts: Option<[InputTransferReceipt; 2]>,
}

pub(super) struct Outline {
    open: bool,
    width: f32,
    inputs: Inputs,
    pane_focus: FocusHandle,
    scroll: ScrollHandle,
    selected: Option<Selection>,
    navigation: u64,
    pending: Option<PendingHeading>,
    heading_press: Option<HeadingPress>,
    width_drag: Option<(Stamp, NumberDrag)>,
    moves: outline_moves::Moves<MoveStamp>,
    moved: Option<PendingMovedHeading>,
    controls_revision: u64,
    filter_reset_pending: bool,
    row_focus_revision: u64,
    row_focus: HashMap<usize, FocusHandle>,
    action_focus: [FocusHandle; 4],
}

fn heading_matches(heading: &MarkdownHeading, depth: usize, folded_filter: &str) -> bool {
    usize::from(heading.level) <= depth.clamp(1, 6)
        && (folded_filter.is_empty() || heading.title.to_lowercase().contains(folded_filter))
}

fn source_caret_for_heading(mode: NoteViewMode, pointer: bool, source_focused: bool) -> bool {
    pointer && (mode == NoteViewMode::Edit || mode == NoteViewMode::Split && source_focused)
}

fn heading_caret(source: &str, heading: &Range<usize>) -> Option<usize> {
    source
        .get(heading.clone())
        .filter(|text| !text.is_empty())
        .map(|_| heading.start)
}

fn bounded_width(text: &str) -> Option<f32> {
    let value = text.trim().parse::<f32>().ok()?;
    value
        .is_finite()
        .then(|| value.clamp(MIN_WIDTH, MAX_WIDTH).round())
}

fn navigation_current(
    issued: Stamp,
    issued_navigation: u64,
    current: Stamp,
    navigation: u64,
) -> bool {
    issued == current && issued_navigation == navigation
}

impl Inputs {
    fn new(values: [String; 2], window: &mut Window, cx: &mut Context<NoteEditor>) -> Self {
        let fields =
            values.map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)));
        let subscriptions = std::array::from_fn(|index| {
            cx.subscribe_in(
                &fields[index],
                window,
                move |view: &mut NoteEditor, input, event: &InputEvent, window, cx| {
                    if view.outline.inputs.fields[index] != *input {
                        return;
                    }
                    if index == WIDTH
                        && matches!(event, InputEvent::Change | InputEvent::PressEnter { .. })
                        && input.focus_handle(cx).is_focused(window)
                        && view.outline_action_current(window, cx)
                        && input.update(cx, |input, cx| {
                            input.marked_text_range(window, cx).is_none()
                        })
                    {
                        if let Some(width) = bounded_width(&input.read(cx).value()) {
                            view.outline.width = width;
                        }
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            let width = view.outline.width;
                            input.update(cx, |input, cx| {
                                input.set_value(format!("{width:.0}"), window, cx)
                            });
                            view.focus.focus(window, cx);
                        }
                    }
                    if matches!(event, InputEvent::Change | InputEvent::PressEnter { .. }) {
                        cx.notify();
                    }
                },
            )
        });
        Self {
            fields,
            _subscriptions: subscriptions,
        }
    }

    fn input_focus(&self, index: usize, cx: &App) -> Option<FocusHandle> {
        self.fields.get(index).map(|input| input.focus_handle(cx))
    }
}

impl PreparedInputs {
    pub(super) fn input_focus(&self, index: usize, cx: &App) -> Option<FocusHandle> {
        self.inputs.input_focus(index, cx)
    }
}

impl Outline {
    pub(super) fn new(
        settings: &NoteSettings,
        window: &mut Window,
        cx: &mut Context<NoteEditor>,
    ) -> Self {
        Self {
            open: settings.outline_sidebar_enabled && settings.outline_sidebar_default_open,
            width: 180.,
            inputs: Inputs::new([String::new(), "180".to_owned()], window, cx),
            pane_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            selected: None,
            navigation: 0,
            pending: None,
            heading_press: None,
            width_drag: None,
            moves: outline_moves::Moves::default(),
            moved: None,
            controls_revision: 0,
            filter_reset_pending: false,
            row_focus_revision: 0,
            row_focus: HashMap::new(),
            action_focus: std::array::from_fn(|_| cx.focus_handle()),
        }
    }

    pub(super) fn input_focus(&self, index: usize, cx: &App) -> Option<FocusHandle> {
        self.inputs.input_focus(index, cx)
    }

    pub(super) fn focused_input(&self, window: &Window, cx: &App) -> Option<usize> {
        if !self.open {
            return None;
        }
        self.inputs
            .fields
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn has_active_composition(&self, cx: &App) -> bool {
        self.inputs.fields.iter().any(|input| input.read(cx).has_active_composition())
    }

    pub(super) fn composing(&self, window: &mut Window, cx: &mut Context<NoteEditor>) -> bool {
        self.inputs.fields.iter().any(|input| {
            input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
        })
    }

    pub(super) fn pane_focus(&self) -> FocusHandle {
        self.pane_focus.clone()
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && self.pane_focus.contains_focused(window, cx)
    }

    pub(super) fn prepare_inputs(
        &self,
        window: &mut Window,
        cx: &mut Context<NoteEditor>,
        transfer: bool,
    ) -> Result<PreparedInputs, String> {
        let [filter, width] = &self.inputs.fields;
        let inputs = Inputs::new(
            [
                filter.read(cx).value().to_string(),
                width.read(cx).value().to_string(),
            ],
            window,
            cx,
        );
        let receipts = if transfer {
            let [target_filter, target_width] = &inputs.fields;
            Some([
                filter
                    .read(cx)
                    .preflight_transfer_to(&target_filter.read(cx))
                    .map_err(transfer_error_feedback)?,
                width
                    .read(cx)
                    .preflight_transfer_to(&target_width.read(cx))
                    .map_err(transfer_error_feedback)?,
            ])
        } else {
            None
        };
        Ok(PreparedInputs { inputs, receipts })
    }

    pub(super) fn validate_inputs(
        &self,
        prepared: &mut PreparedInputs,
        cx: &App,
    ) -> Result<Option<[ValidatedInputTransfer; 2]>, String> {
        let Some([filter_receipt, width_receipt]) = prepared.receipts.take() else {
            return Ok(None);
        };
        let [filter, width] = &self.inputs.fields;
        let [target_filter, target_width] = &prepared.inputs.fields;
        Ok(Some([
            filter
                .read(cx)
                .validate_transfer_to(&target_filter.read(cx), filter_receipt)
                .map_err(transfer_error_feedback)?,
            width
                .read(cx)
                .validate_transfer_to(&target_width.read(cx), width_receipt)
                .map_err(transfer_error_feedback)?,
        ]))
    }

    pub(super) fn install_inputs(
        &mut self,
        prepared: PreparedInputs,
        transfers: Option<[ValidatedInputTransfer; 2]>,
        cx: &mut App,
    ) -> Result<(), String> {
        if let Some(transfers) = transfers {
            for ((source, target), transfer) in self
                .inputs
                .fields
                .iter()
                .zip(&prepared.inputs.fields)
                .zip(transfers)
            {
                source
                    .update(cx, |source, cx| {
                        target.update(cx, |target, cx| {
                            target.apply_prevalidated_transfer_from(source, transfer, cx)
                        })
                    })
                    .map_err(transfer_error_feedback)?;
            }
        }
        self.inputs = prepared.inputs;
        self.width_drag = None;
        self.heading_press = None;
        Ok(())
    }
}

impl NoteEditor {
    #[inline(never)]
    pub(super) fn apply_outline_preferences(
        &mut self,
        settings: &NoteSettings,
        cx: &mut Context<Self>,
    ) {
        let disabled = self.settings.outline_sidebar_enabled && !settings.outline_sidebar_enabled;
        let changed = self.settings.outline_sidebar_enabled != settings.outline_sidebar_enabled
            || self.settings.max_outline_depth != settings.max_outline_depth;
        self.settings.outline_sidebar_enabled = settings.outline_sidebar_enabled;
        self.settings.max_outline_depth = settings.max_outline_depth;
        if !changed {
            return;
        }
        let disappearing_focus =
            self.retiring_outline_focus(disabled, settings.max_outline_depth, cx);
        self.outline.controls_revision = self.outline.controls_revision.wrapping_add(1);
        self.outline.heading_press = None;
        self.outline.width_drag = None;
        self.outline.pending = None;
        self.outline.moves.clear();
        self.preview
            .update(cx, |preview, cx| preview.clear_source_heading_location(cx));
        if disabled {
            self.outline.open = false;
            self.outline.selected = None;
            self.outline.moved = None;
            self.outline.filter_reset_pending = true;
            self.outline.scroll.set_offset(point(px(0.), px(0.)));
        }
        if !disabled && disappearing_focus.is_empty() {
            return;
        }

        let editor = cx.weak_entity();
        let mount = self.mount.clone();
        let host = self.host;
        let revision = self.outline.controls_revision;
        cx.defer(move |app| {
            let _ = host.update(app, |_, window, app| {
                let _ = editor.update(app, |view, cx| {
                    if !mount.is_current() || !mount.matches(&view.mount) {
                        return;
                    }
                    view.flush_outline_filter_reset(window, cx);
                    if view.outline.open != disabled
                        && (disabled || view.outline.controls_revision == revision)
                        && !window.has_active_dialog(cx)
                        && disappearing_focus
                            .iter()
                            .any(|focus| focus.is_focused(window))
                        && view.view_settings_focus_host_current(cx.entity_id(), window, cx)
                    {
                        if disabled {
                            view.focus_content(window, cx);
                        } else {
                            view.outline.pane_focus.focus(window, cx);
                        }
                    }
                });
            });
        });
    }

    fn retiring_outline_focus(&self, disabled: bool, depth: usize, cx: &App) -> Vec<FocusHandle> {
        let mut handles = Vec::new();
        if !self.outline.open {
            return handles;
        }
        if disabled {
            handles.push(self.outline.pane_focus());
            handles.extend(
                self.outline
                    .inputs
                    .fields
                    .iter()
                    .map(|input| input.focus_handle(cx)),
            );
            handles.extend(self.outline.action_focus.iter().cloned());
            handles.extend(self.outline.row_focus.values().cloned());
            return handles;
        }
        // A mixed Settings save can change the editor mode before this review
        // is cleared. Its retained handles still identify exact local focus.
        handles.extend(
            [CONFIRM_FOCUS, CANCEL_FOCUS].map(|index| self.outline.action_focus[index].clone()),
        );
        let source = self.find.model.content_revision();
        if self.outline.row_focus_revision == source {
            for section in self
                .sections
                .entries()
                .iter()
                .filter(|section| usize::from(section.heading.level) > depth.clamp(1, 6))
            {
                let start = section.heading.byte_range.start;
                handles.extend(self.outline.row_focus.get(&start).cloned());
                if self.outline.selected == Some(Selection { source, start }) {
                    handles.extend(
                        [MOVE_UP_FOCUS, MOVE_DOWN_FOCUS]
                            .map(|index| self.outline.action_focus[index].clone()),
                    );
                }
            }
        }
        handles
    }

    pub(super) fn flush_outline_filter_reset(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.outline.filter_reset_pending
            || !self.open
            || !self.mount.is_current()
            || self.transition_pending
            || self.host.window_id() != window.window_handle().window_id()
        {
            return;
        }
        self.outline.filter_reset_pending = false;
        self.outline.inputs.fields[FILTER]
            .update(cx, |filter, cx| filter.set_value("", window, cx));
    }
    fn outline_move_stamp(&self, cx: &App) -> MoveStamp {
        MoveStamp {
            layout: self.outline_stamp(cx),
            owner: Arc::new(MoveOwner {
                mount: (self.mount.owner_identity(), self.mount.generation()),
                identity: self.identity.clone(),
                slug: self.note.slug.clone(),
                path: self.note.path.clone(),
            }),
        }
    }

    fn outline_move_context_current(
        &self,
        stamp: &MoveStamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        stamp.layout_matches(self.outline_stamp(cx))
            && stamp.owner.mount == (self.mount.owner_identity(), self.mount.generation())
            && stamp.owner.identity == self.identity
            && stamp.owner.slug == self.note.slug
            && stamp.owner.path == self.note.path
            && self.outline_action_current(window, cx)
            && self.body.read(cx).value() == self.preview_source
    }

    fn outline_move_input_current(
        &mut self,
        stamp: &MoveStamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.outline_move_context_current(stamp, window, cx)
            && !self.find_composing(window, cx)
            && !self.outline.composing(window, cx)
    }

    fn outline_drag_current(
        &mut self,
        request: &MoveRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.outline_move_input_current(&request.stamp, window, cx)
            || self.outline.moves.has_review(&request.stamp)
        {
            return false;
        }
        let filter = self.outline.inputs.fields[FILTER]
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        if ![request.selected, request.destination]
            .into_iter()
            .all(|index| {
                self.sections.entries().get(index).is_some_and(|section| {
                    heading_matches(&section.heading, self.settings.max_outline_depth, &filter)
                })
            })
        {
            return false;
        }
        self.outline.moves.can_move(request, &self.preview_source)
    }

    fn complete_outline_move(
        &mut self,
        action: MoveAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = match &action {
            MoveAction::Prepare(request)
            | MoveAction::Confirm(request, _)
            | MoveAction::Cancel(request, _) => request,
        };
        if !self.outline_move_input_current(&request.stamp, window, cx) {
            return;
        }
        let review_action = !matches!(&action, MoveAction::Prepare(_));
        if !review_action && self.outline.moves.has_review(&request.stamp) {
            return;
        }
        if let MoveAction::Confirm(request, id) | MoveAction::Cancel(request, id) = &action
            && !self
                .outline
                .moves
                .review(&request.stamp)
                .is_some_and(|(current, token, _)| current == request && token == *id)
        {
            return;
        }
        let stamp = request.stamp.clone();
        let source = self.body.read(cx).value();
        let restore_pane_focus = match self.outline.moves.apply_action(&stamp, &source, action) {
            Ok(Some(prepared)) => {
                self.apply_outline_move(stamp, prepared, &source, window, cx) || review_action
            }
            Ok(None) => review_action || self.outline.moves.has_review(&stamp),
            Err(error) => {
                self.outline.moves.report_error(error);
                false
            }
        };
        if restore_pane_focus {
            self.outline.pane_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn apply_outline_move(
        &mut self,
        stamp: MoveStamp,
        prepared: PreparedSectionMove,
        source: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let applied = match prepared.edit.apply(source) {
            Ok(applied) if applied.source != source => applied,
            Ok(_) => return false,
            Err(error) => {
                self.outline.moves.report_error(error);
                return false;
            }
        };
        let start = prepared.moved_selection.start;
        self.outline.moved = Some(PendingMovedHeading {
            source_revision: stamp.layout.source,
            expected_source: applied.source,
            start,
        });
        let applied = self.body.update(cx, |body, cx| {
            body.replace_tagged_range_at_caret(
                prepared.edit.range(),
                prepared.edit.replacement(),
                start,
                &self.find.replacement_history,
                window,
                cx,
            )
        });
        if !applied {
            self.outline.moved = None;
        }
        applied
    }

    pub(super) fn settle_outline_move(&mut self, cx: &mut Context<Self>) {
        let Some(moved) = self.outline.moved.take() else {
            return;
        };
        let stamp = self.outline_move_stamp(cx);
        let Some(range) = moved.resolved_range(
            stamp.layout.source,
            &self.preview_source,
            self.sections.entries(),
        ) else {
            return;
        };
        self.outline.selected = Some(Selection {
            source: stamp.layout.source,
            start: moved.start,
        });
        self.outline.pending = Some(PendingHeading {
            source: stamp.layout.source,
            range,
            attempted: None,
        });
        self.outline.navigation = self.outline.navigation.wrapping_add(1);
        self.outline.moves.record_move(stamp, moved.start);
    }

    fn reveal_moved_outline_row(
        &mut self,
        stamp: &MoveStamp,
        start: usize,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.outline_move_context_current(stamp, window, cx)
            || self.outline.moves.reveal_target(stamp) != Some(start)
        {
            return;
        }
        let scroll = &self.outline.scroll;
        let viewport = scroll.bounds();
        if viewport.size.height <= px(0.) {
            return;
        }
        let _ = self.outline.moves.take_reveal(stamp);
        let dy = if bounds.top() < viewport.top() {
            viewport.top() - bounds.top()
        } else if bounds.bottom() > viewport.bottom() {
            viewport.bottom() - bounds.bottom()
        } else {
            return;
        };
        let offset = scroll.offset();
        let next = (offset.y + dy).clamp(-scroll.max_offset().y, px(0.));
        scroll.set_offset(point(offset.x, next));
        window.refresh();
    }
    fn outline_stamp(&self, cx: &App) -> Stamp {
        Stamp {
            source: self.find.model.content_revision(),
            fold: self.section_projection_revision(),
            parse: self.preview.read(cx).committed_parse_revision(),
            presentation: self.presentation_epoch,
            window: self.host.window_id(),
            mode: self.mode,
            controls: self.outline.controls_revision,
        }
    }

    fn outline_action_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.outline.open && self.outline_navigation_current(window, cx)
    }

    fn outline_navigation_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.settings.outline_sidebar_enabled
            && !self.pending
            && self.decision.is_none()
            && self.markdown_menu.is_none()
            && self.current(window, cx)
    }

    pub(super) fn outline_toggle(&self, frame: &mut details::DetailsFrame, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings.outline_sidebar_enabled {
            return None;
        }
        let stamp = self.outline_stamp(cx);
        let mount = self.mount.clone();
        let label = if self.outline.open { "Hide Outline" } else { "Show Outline" };
        Some(frame.toolbar(
            toolbar_button("note-outline-toggle")
                .label(label)
                .disabled(self.pending || self.transition_pending || self.decision.is_some())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !mount.matches(&view.mount)
                        || stamp != view.outline_stamp(cx)
                        || !view.settings.outline_sidebar_enabled
                        || view.pending
                        || view.decision.is_some()
                        || !view.current(window, cx)
                    {
                        return;
                    }
                    let focus_owned = view.outline.owns_focus(window, cx);
                    view.outline.open = !view.outline.open;
                    if !view.outline.open {
                        view.outline.width_drag = None;
                        view.outline.moves.clear();
                        if focus_owned {
                            view.focus_content(window, cx);
                        }
                    }
                    cx.notify();
                })),
            "outline/toggle", label, cx,
        ))
    }

    fn activate_outline_heading(
        &mut self,
        stamp: Stamp,
        heading_range: Range<usize>,
        pointer: bool,
        source_focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if stamp != self.outline_stamp(cx)
            || !self.outline_action_current(window, cx)
            || self.find_composing(window, cx)
        {
            return;
        }
        let source = self.body.read(cx).value();
        let filter = self.outline.inputs.fields[FILTER]
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        if source != self.preview_source
            || !self.sections.entries().iter().any(|section| {
                section.heading.byte_range == heading_range
                    && heading_matches(&section.heading, self.settings.max_outline_depth, &filter)
            })
        {
            return;
        }
        let Some(start) = heading_caret(&source, &heading_range) else {
            return;
        };
        self.outline.selected = Some(Selection {
            source: stamp.source,
            start,
        });
        self.outline.navigation = self.outline.navigation.wrapping_add(1);
        self.outline.pending = Some(PendingHeading {
            source: stamp.source,
            range: heading_range,
            attempted: None,
        });
        self.preview
            .update(cx, |preview, cx| preview.clear_source_heading_location(cx));

        if source_caret_for_heading(self.mode, pointer, source_focused) {
            self.body
                .update(cx, |body, cx| body.set_selected_range(start..start, cx));
            self.body.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn sync_outline_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = &self.outline.pending else {
            return;
        };
        let stamp = self.outline_stamp(cx);
        if pending.source != stamp.source {
            self.outline.pending = None;
            self.preview
                .update(cx, |preview, cx| preview.clear_source_heading_location(cx));
            return;
        }

        if stamp.mode == NoteViewMode::Edit
            || !self.preview_ready
            || !self.outline_navigation_current(window, cx)
        {
            if self
                .outline
                .pending
                .as_mut()
                .and_then(|pending| pending.attempted.take())
                .is_some()
            {
                self.preview
                    .update(cx, |preview, cx| preview.clear_source_heading_location(cx));
            }
            return;
        }
        if !pending.ready(stamp) {
            return;
        }
        let heading = pending.range.clone();
        if let Some(pending) = &mut self.outline.pending {
            pending.attempted = Some(stamp);
        }
        self.outline.navigation = self.outline.navigation.wrapping_add(1);
        self.preview
            .update(cx, |preview, cx| preview.clear_source_heading_location(cx));
        self.locate_outline_heading(stamp, heading, cx);
    }

    fn locate_outline_heading(
        &mut self,
        stamp: Stamp,
        heading_range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.preview.read(cx).rendered_text();
        if snapshot.source() != self.preview_projection.as_ref() {
            return;
        }
        let Some(projected) = self
            .preview_source_map
            .project_section_range(&self.preview_source, heading_range)
        else {
            return;
        };
        let mut headings = snapshot
            .source_root_heading_ranges()
            .filter(|heading| projected.start <= heading.start && heading.end <= projected.end);
        let Some(heading) = headings.next() else {
            return;
        };
        if headings.next().is_some() {
            return;
        }
        let navigation = self.outline.navigation;
        let mount = self.mount.clone();
        let owner = cx.weak_entity();
        self.preview.update(cx, |preview, cx| {
            preview.locate_source_heading(
                &snapshot,
                heading,
                move |bounds, window, app| {
                    window.defer(app, move |window, app| {
                        let _ = owner.update(app, |view, cx| {
                            if !mount.matches(&view.mount)
                                || !navigation_current(
                                    stamp,
                                    navigation,
                                    view.outline_stamp(cx),
                                    view.outline.navigation,
                                )
                            {
                                return;
                            }
                            let Some(pending) = view.outline.pending.as_ref() else {
                                return;
                            };
                            if pending.attempted != Some(stamp) {
                                return;
                            }
                            if !view.outline_navigation_current(window, cx)
                                || !view.preview_ready
                                || view.body.read(cx).value() != view.preview_source
                                || view.preview_scroll.bounds().size.height <= px(0.)
                            {
                                if let Some(pending) = &mut view.outline.pending {
                                    pending.attempted = None;
                                }
                                return;
                            }
                            view.outline.pending = None;
                            let scroll = &view.preview_scroll;
                            let offset = scroll.offset();
                            let next = (offset.y + scroll.bounds().center().y - bounds.center().y)
                                .clamp(-scroll.max_offset().y, px(0.));
                            if next != offset.y {
                                scroll.set_offset(point(offset.x, next));
                                window.refresh();
                            }
                        });
                    });
                },
                cx,
            );
        });
    }

    pub(super) fn outline_jump_state(&self, cx: &App) -> Option<JumpState> {
        (self.settings.outline_sidebar_enabled && self.outline.open).then(|| JumpState {
            stamp: self.outline_stamp(cx),
            filter: self.outline.inputs.fields[FILTER].read(cx).value(),
            width: self.outline.width.to_bits(),
            depth: self.settings.max_outline_depth,
        })
    }

    #[inline(never)]
    pub(super) fn with_outline(
        &mut self,
        content: Div,
        frame: &mut details::DetailsFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.settings.outline_sidebar_enabled || !self.outline.open {
            return content.into_any_element();
        }
        let stamp = self.outline_stamp(cx);
        let move_stamp = self.outline_move_stamp(cx);
        self.outline.moves.retire_stale(&move_stamp);
        let raw_filter = self.outline.inputs.fields[FILTER].read(cx).value();
        let filter = raw_filter.trim().to_lowercase();
        let palette = super::super::appearance::current(cx).palette;
        let border = super::super::appearance::to_hsla(palette.control_border);
        let row_style = ButtonCustomVariant::new(cx)
            .foreground(super::super::appearance::to_hsla(palette.primary_text))
            .hover(super::super::appearance::to_hsla(palette.control_hover_fill))
            .active(super::super::appearance::to_hsla(palette.selection_fill));
        let blocked = self.pending || self.transition_pending || self.decision.is_some();
        let moves_enabled = self.outline_move_input_current(&move_stamp, window, cx);
        let review = self
            .outline
            .moves
            .review(&move_stamp)
            .map(|(request, id, prepared)| MoveReview {
                request: request.clone(),
                id,
                anchor_changes: prepared.anchor_changes.clone(),
            });
        let allow_moves = moves_enabled && review.is_none();
        let hover = cx
            .has_active_drag()
            .then(|| self.outline.moves.drag_hover(&move_stamp))
            .flatten();
        let selected = self.sections.entries().iter().position(|section| {
            self.outline.selected
                == Some(Selection {
                    source: stamp.source,
                    start: section.heading.byte_range.start,
                })
                && heading_matches(&section.heading, self.settings.max_outline_depth, &filter)
        });
        if self.outline.row_focus_revision != stamp.source {
            self.outline.row_focus_revision = stamp.source;
            self.outline.row_focus.clear();
        }
        let mut rows = div().id("note-outline-rows").flex().flex_col();
        let bounds: RowBounds = Rc::new(std::cell::RefCell::new(
            (0..self.sections.entries().len()).map(|_| None).collect(),
        ));
        let mut empty = true;
        for (index, section) in self
            .sections
            .entries()
            .iter()
            .enumerate()
            .filter(|(_, section)| {
                heading_matches(&section.heading, self.settings.max_outline_depth, &filter)
            })
        {
            empty = false;
            let heading = &section.heading;
            let range = heading.byte_range.clone();
            let start = range.start;
            let focus = self
                .outline
                .row_focus
                .entry(start)
                .or_insert_with(|| cx.focus_handle())
                .clone();
            let mount = self.mount.clone();
            let mut row = div()
                .id(("note-outline-row", start))
                .relative()
                .flex()
                .items_center()
                .gap_1()
                .pl(px(12. * f32::from(heading.level.saturating_sub(1))))
                .when(self.settings.collapsible_sections_enabled, |row| {
                    row.child(Label::new(
                        if self.sections.is_collapsed(&self.note.slug, section) {
                            "▶"
                        } else {
                            "▼"
                        },
                    ))
                })
                .child(frame.navigation(
                    Button::new(("note-outline-heading", range.start as u64))
                        .label(heading.title.clone())
                        .accessibility_label(format!("Heading {}", heading.title))
                        .custom(row_style)
                        .selected(selected == Some(index))
                        .track_focus(&focus)
                        .tab_stop(true)
                        .disabled(blocked)
                        .capture_any_mouse_down(cx.listener(
                            move |view, event: &MouseDownEvent, window, cx| {
                                if event.button == MouseButton::Left
                                    && stamp == view.outline_stamp(cx)
                                    && view.outline_action_current(window, cx)
                                {
                                    view.outline.heading_press = Some(HeadingPress {
                                        stamp,
                                        start,
                                        position: event.position,
                                        click_count: event.click_count,
                                        source_focused: view
                                            .body
                                            .focus_handle(cx)
                                            .is_focused(window),
                                    });
                                }
                            },
                        ))
                        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                            if mount.matches(&view.mount) {
                                let (pointer, source_focused) = match event {
                                    ClickEvent::Mouse(click)
                                        if click.up.button == MouseButton::Left =>
                                    {
                                        let source_focused = view
                                            .outline
                                            .heading_press
                                            .take()
                                            .is_some_and(|press| {
                                                press.source_focus_for(stamp, start, &click.down)
                                            });
                                        (true, source_focused)
                                    }
                                    ClickEvent::Touch(click) if !click.long_press => (true, false),
                                    ClickEvent::Keyboard(_) => (false, false),
                                    _ => return,
                                };
                                view.activate_outline_heading(
                                    stamp,
                                    range.clone(),
                                    pointer,
                                    source_focused,
                                    window,
                                    cx,
                                );
                            }
                        })),
                    jump::Control::Heading(start),
                    &format!("Heading {}", heading.title),
                    focus,
                    cx,
                ));
            if allow_moves {
                row = row.on_drag(
                    HeadingDrag {
                        stamp: move_stamp.clone(),
                        selected: index,
                        title: heading.title.clone(),
                    },
                    |drag, _, _, cx| cx.new(|_| DragPreview(drag.title.clone())),
                );
            }
            let row_bounds = bounds.clone();
            let reveal = (self.outline.moves.reveal_target(&move_stamp) == Some(start))
                .then(|| (cx.weak_entity(), move_stamp.clone()));
            row = row.child(
                canvas(
                    move |bounds, window, cx| {
                        row_bounds.borrow_mut()[index] =
                            Some(DropRow::new(bounds, window.content_mask().bounds));
                        if let Some((owner, stamp)) = reveal.as_ref() {
                            let owner = owner.clone();
                            let stamp = stamp.clone();
                            window.defer(cx, move |window, app| {
                                let _ = owner.update(app, |view, cx| {
                                    view.reveal_moved_outline_row(&stamp, start, bounds, window, cx)
                                });
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
            if let Some(target) = hover.as_ref().filter(|hover| hover.destination == index) {
                let insertion = div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(super::super::appearance::to_hsla(palette.selection_border));
                row = row.child(match target.placement {
                    SectionPlacement::Before => insertion.top_0(),
                    SectionPlacement::After => insertion.bottom_0(),
                });
            }
            rows = rows.child(row);
        }
        if empty {
            rows = rows.child(Label::new(if raw_filter.is_empty() {
                "No headings in this note."
            } else {
                "No headings match the filter."
            }));
        }

        let filter = Input::new(&self.outline.inputs.fields[FILTER])
            .small()
            .disabled(blocked)
            .aria_label("Filter outline");
        let moves =
            self.render_outline_move_controls(&move_stamp, selected, review, moves_enabled, cx);
        rows = self.bind_outline_drop(rows, bounds, cx);
        let pane = div()
            .id("note-outline")
            .role(gpui_kit::accesskit::Role::Group)
            .aria_label("Outline")
            .track_focus(&self.outline.pane_focus)
            .tab_index(0)
            .tab_stop(false)
            .w(px(self.outline.width))
            .max_w_full()
            .min_h(px(0.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1()
            .pr_2()
            .border_r_1()
            .border_color(border)
            .overflow_y_scroll()
            .track_scroll(&self.outline.scroll)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(Label::new("Outline"))
                    .child(frame.navigation(
                        self.render_outline_width(stamp, blocked, cx),
                        jump::Control::Width,
                        "Outline width",
                        self.outline.inputs.fields[WIDTH].focus_handle(cx),
                        cx,
                    )),
            )
            .child(frame.navigation(
                filter,
                jump::Control::Filter,
                "Filter outline",
                self.outline.inputs.fields[FILTER].focus_handle(cx),
                cx,
            ))
            .child(moves)
            .child(rows);
        div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .w_full()
            .gap_2()
            .overflow_hidden()
            .child(pane)
            .child(content)
            .into_any_element()
    }

    fn bind_outline_drop(
        &self,
        rows: Stateful<Div>,
        bounds: RowBounds,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let owner = cx.weak_entity();
        let drop_owner = owner.clone();
        let move_owner = owner.clone();
        let check_bounds = bounds.clone();
        let move_bounds = bounds.clone();
        rows.can_drop(move |payload, window, app| {
            let Some(drag) = payload.downcast_ref::<HeadingDrag>() else {
                return false;
            };
            let request = drop_request(&check_bounds.borrow(), window.mouse_position(), drag);
            request.is_some_and(|request| {
                owner
                    .update(app, |view, cx| {
                        view.outline_drag_current(&request, window, cx)
                    })
                    .unwrap_or(false)
            })
        })
        .on_drag_move(move |event: &DragMoveEvent<HeadingDrag>, window, app| {
            let drag = event.drag(app);
            let request = drop_request(&move_bounds.borrow(), event.event.position, drag);
            let _ = move_owner.update(app, |view, cx| {
                let request =
                    request.filter(|request| view.outline_drag_current(request, window, cx));
                if view.outline.moves.set_drag_hover(request) {
                    cx.notify();
                }
            });
        })
        .on_drop(move |drag: &HeadingDrag, window, app| {
            let request = drop_request(&bounds.borrow(), window.mouse_position(), drag);
            let _ = drop_owner.update(app, |view, cx| {
                view.outline.moves.set_drag_hover(None);
                if let Some(request) =
                    request.filter(|request| view.outline_drag_current(request, window, cx))
                {
                    view.complete_outline_move(MoveAction::Prepare(request), window, cx);
                } else {
                    cx.notify();
                }
            });
        })
    }

    #[inline(never)]
    fn render_outline_move_controls(
        &mut self,
        stamp: &MoveStamp,
        selected: Option<usize>,
        review: Option<MoveReview>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut controls = div().flex().flex_col().gap_1();
        if let Some(message) = self.outline.moves.message() {
            controls = controls.child(Label::new(message.to_owned()));
        }
        let requests = if enabled && review.is_none() {
            self.sections
                .siblings()
                .requests(selected, stamp)
                .map(|request| {
                    request.filter(|request| {
                        self.outline.moves.can_move(request, &self.preview_source)
                    })
                })
        } else {
            [None, None]
        };
        if let Some(review) = review {
            controls = controls.child(self.render_outline_move_review(review, enabled, cx));
        }
        let mut buttons = div().flex().flex_wrap().gap_1();
        for ((id, label, focus), request) in [
            ("note-outline-up", "Move up", MOVE_UP_FOCUS),
            ("note-outline-down", "Move down", MOVE_DOWN_FOCUS),
        ]
        .into_iter()
        .zip(requests)
        {
            buttons = buttons.child(
                Button::new(id)
                    .label(label)
                    .small()
                    .track_focus(&self.outline.action_focus[focus])
                    .disabled(request.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let Some(request) = request.as_ref() else {
                            return;
                        };
                        let Some(section) = view.sections.entries().get(request.selected) else {
                            return;
                        };
                        let filter = view.outline.inputs.fields[FILTER]
                            .read(cx)
                            .value()
                            .trim()
                            .to_lowercase();
                        if view.outline.selected
                            != Some(Selection {
                                source: request.stamp.layout.source,
                                start: section.heading.byte_range.start,
                            })
                            || !heading_matches(
                                &section.heading,
                                view.settings.max_outline_depth,
                                &filter,
                            )
                        {
                            return;
                        }
                        view.complete_outline_move(
                            MoveAction::Prepare(request.clone()),
                            window,
                            cx,
                        );
                    })),
            );
        }
        controls.child(buttons).into_any_element()
    }

    #[inline(never)]
    fn render_outline_move_review(
        &self,
        review: MoveReview,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let request = &review.request;
        let headings = self.sections.entries();
        let instruction = headings
            .get(request.selected)
            .zip(headings.get(request.destination))
            .map(|(selected, destination)| {
                let placement = match request.placement {
                    SectionPlacement::Before => "before",
                    SectionPlacement::After => "after",
                };
                format!(
                    "Move “{}” on line {} {placement} “{}” on line {}.",
                    selected.heading.title,
                    selected.heading.line_index + 1,
                    destination.heading.title,
                    destination.heading.line_index + 1
                )
            });
        let confirm = MoveAction::Confirm(request.clone(), review.id);
        let cancel = MoveAction::Cancel(request.clone(), review.id);
        let border = super::super::appearance::to_hsla(
            super::super::appearance::current(cx).palette.control_border,
        );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .border_1()
            .border_color(border)
            .p_2()
            .child(Label::new("Review the section move"))
            .children(instruction.map(Label::new))
            .child(
                div()
                    .id("note-outline-review-changes")
                    .max_h(px(100.))
                    .overflow_y_scroll()
                    .children(
                        review
                            .anchor_changes
                            .iter()
                            .enumerate()
                            .map(|(index, change)| {
                                Label::new(if change.before == change.after {
                                    format!("#{} will open a different section.", change.after)
                                } else {
                                    format!("#{} → #{}", change.before, change.after)
                                })
                                .id(("note-outline-review-change", index))
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        Button::new("note-outline-confirm-move")
                            .label("Confirm section move")
                            .small()
                            .track_focus(&self.outline.action_focus[CONFIRM_FOCUS])
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.complete_outline_move(confirm.clone(), window, cx)
                            })),
                    )
                    .child(
                        Button::new("note-outline-cancel-move")
                            .label("Cancel move")
                            .small()
                            .track_focus(&self.outline.action_focus[CANCEL_FOCUS])
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.complete_outline_move(cancel.clone(), window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_outline_width(
        &self,
        stamp: Stamp,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = &self.outline.inputs.fields[WIDTH];
        let press = cx.weak_entity();
        let motion = press.clone();
        let release = press.clone();
        let capture = number_drag_area(
            move |event, window, app| {
                let _ = press.update(app, |view, cx| {
                    if stamp != view.outline_stamp(cx)
                        || !view.outline_action_current(window, cx)
                        || view.outline.inputs.fields[WIDTH]
                            .focus_handle(cx)
                            .is_focused(window)
                    {
                        return;
                    }
                    view.outline.width_drag = Some((
                        stamp,
                        NumberDrag::new(
                            event.position,
                            f64::from(view.outline.width),
                            4.,
                            Precision::Whole,
                            f64::from(MIN_WIDTH)..=f64::from(MAX_WIDTH),
                        ),
                    ));
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
            move |event, inside, window, app| {
                let _ = motion.update(app, |view, cx| {
                    if view.outline.width_drag.is_none() {
                        return;
                    }
                    if event.pressed_button != Some(MouseButton::Left)
                        || stamp != view.outline_stamp(cx)
                        || !view.outline_action_current(window, cx)
                    {
                        view.outline.width_drag = None;
                        return;
                    }
                    let Some((issued, drag)) = view.outline.width_drag.as_mut() else {
                        return;
                    };
                    if *issued != stamp {
                        return;
                    }
                    if let Some(width) = drag.update(
                        event.position,
                        inside,
                        event.modifiers.shift,
                        window.scale_factor(),
                    ) {
                        view.outline.width = width as f32;
                        view.outline.inputs.fields[WIDTH].update(cx, |input, cx| {
                            input.set_value(format!("{width:.0}"), window, cx)
                        });
                        cx.notify();
                    }
                });
            },
            move |event, inside, window, app| {
                let _ = release.update(app, |view, cx| {
                    let Some((issued, drag)) = view.outline.width_drag.take() else {
                        return;
                    };
                    if issued != stamp
                        || stamp != view.outline_stamp(cx)
                        || !view.outline_action_current(window, cx)
                    {
                        return;
                    }
                    if drag.is_click(event.position, inside) {
                        let input = &view.outline.inputs.fields[WIDTH];
                        input.focus_handle(cx).focus(window, cx);
                        input.update(cx, |input, cx| input.select_all(window, cx));
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
        );
        div()
            .relative()
            .w(px(78.))
            .child(
                Input::new(input)
                    .small()
                    .disabled(blocked)
                    .prefix(Label::new("width"))
                    .aria_label("Outline width"),
            )
            .child(capture)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DropRow, HeadingDrag, HeadingPress, MoveOwner, MoveStamp, PendingHeading,
        PendingMovedHeading, Stamp, bounded_width, drop_request, heading_caret, heading_matches,
        navigation_current, source_caret_for_heading,
    };
    use crate::gpui_frontend::outline_moves::{Action, Moves};
    use gpui_kit::{Bounds, MouseButton, MouseDownEvent, WindowId, point, px, size};
    use multi_launcher::{
        notes_markdown::{section_move::SectionPlacement, sections::analyze_sections},
        settings::NoteViewMode,
    };
    use std::sync::Arc;

    #[test]
    fn outline_move_drop_uses_visible_geometry_and_full_canonical_indices() {
        let source = "# Café\n\n## Nested\n\n# 日本\n";
        let stamp = MoveStamp {
            layout: Stamp {
                source: 5,
                fold: 2,
                parse: 3,
                presentation: 4,
                window: WindowId::from(6),
                mode: NoteViewMode::Split,
                controls: 0,
            },
            owner: Arc::new(MoveOwner {
                mount: (7, 8),
                identity: super::super::Identity::Existing("note".into()),
                slug: "note".into(),
                path: "note.md".into(),
            }),
        };
        let target = Bounds::new(point(px(2.), px(5.)), size(px(50.), px(12.)));
        let clipped = Bounds::new(point(px(2.), px(50.)), size(px(50.), px(0.)));
        let rows = [
            Some(DropRow::new(target, target)),
            None,
            Some(DropRow::new(target, clipped)),
        ];
        let drag = HeadingDrag {
            stamp: stamp.clone(),
            selected: 2,
            title: "日本".into(),
        };
        assert!(drop_request(&rows, point(px(10.), px(30.)), &drag).is_none());
        assert!(drop_request(&rows, point(px(10.), px(50.)), &drag).is_none());
        let before = drop_request(&rows, point(px(10.), px(7.)), &drag).unwrap();
        let after = drop_request(&rows, point(px(10.), px(15.)), &drag).unwrap();
        assert_eq!(
            (before.selected, before.destination, before.placement),
            (2, 0, SectionPlacement::Before)
        );
        assert_eq!(after.placement, SectionPlacement::After);

        let full = Bounds::new(point(px(2.), px(0.)), size(px(50.), px(20.)));
        let lower = Bounds::new(point(px(2.), px(12.)), size(px(50.), px(8.)));
        let lower_rows = [Some(DropRow::new(full, lower))];
        assert!(drop_request(&lower_rows, point(px(10.), px(9.)), &drag).is_none());
        assert_eq!(
            drop_request(&lower_rows, point(px(10.), px(13.)), &drag)
                .unwrap()
                .placement,
            SectionPlacement::After
        );

        let mut moves = Moves::default();
        assert!(moves.can_move(&before, source));
        assert!(!moves.can_move(&after, source));
        let stale = MoveStamp {
            layout: Stamp {
                source: 6,
                ..stamp.layout
            },
            ..stamp.clone()
        };
        assert!(
            moves
                .apply_action(&stale, source, Action::Prepare(before.clone()))
                .unwrap()
                .is_none()
        );
        let prepared = moves
            .apply_action(&stamp, source, Action::Prepare(before))
            .unwrap()
            .unwrap();
        let applied = prepared.edit.apply(source).unwrap();
        let sections = analyze_sections(&applied.source);
        let pending = PendingMovedHeading {
            source_revision: 5,
            expected_source: applied.source.clone(),
            start: prepared.moved_selection.start,
        };
        let selected = pending
            .resolved_range(6, &applied.source, &sections)
            .unwrap();
        assert!(applied.source[selected].starts_with("# 日本"));
        assert!(
            pending
                .resolved_range(7, &applied.source, &sections)
                .is_none()
        );
        assert!(pending.resolved_range(6, source, &sections).is_none());
    }

    #[test]
    fn outline_filter_and_depth_preserve_exact_duplicate_unicode_heading_ranges() {
        let source = "始まり\r\n\r\n# Écho\r\n\r\n## 文\r\n\r\n### Écho\r\n";
        let sections = analyze_sections(source);
        let matching = |depth| {
            sections
                .iter()
                .filter(|section| heading_matches(&section.heading, depth, "écho"))
                .map(|section| heading_caret(source, &section.heading.byte_range).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(matching(2), [source.find("# Écho").unwrap()]);
        assert_eq!(
            matching(6),
            [
                source.find("# Écho").unwrap(),
                source.find("### Écho").unwrap()
            ]
        );
        assert!(heading_matches(&sections[0].heading, 0, ""));
        assert_eq!(heading_caret(source, &(1..3)), None);
        assert_eq!(bounded_width(" 119 "), Some(120.));
        assert_eq!(bounded_width("365"), Some(360.));
        assert_eq!(bounded_width("NaN"), None);
    }

    #[test]
    fn outline_jump_retires_after_filter_depth_or_width_changes() {
        let state = |filter: &'static str, width: f32, depth| super::JumpState {
            stamp: Stamp {
                source: 1, fold: 2, parse: 3, presentation: 4,
                window: WindowId::from(5), mode: NoteViewMode::Split, controls: 0,
            },
            filter: filter.into(),
            width: width.to_bits(),
            depth,
        };
        let issued = state("a", 220., 4);
        assert!(issued == state("a", 220., 4));
        assert!(issued != state("ab", 220., 4));
        assert!(issued != state("a", 220., 2));
        assert!(issued != state("a", 180., 4));
    }

    #[test]
    fn outline_pointer_only_moves_edit_or_focused_split_and_rejects_stale_navigation() {
        use NoteViewMode::*;
        assert!(source_caret_for_heading(Edit, true, false));
        assert!(source_caret_for_heading(Split, true, true));
        assert!(!source_caret_for_heading(Split, true, false));
        assert!(!source_caret_for_heading(Preview, true, true));
        for mode in [Edit, Preview, Split] {
            assert!(!source_caret_for_heading(mode, false, true));
        }
        let issued = Stamp {
            source: 1,
            fold: 2,
            parse: 3,
            presentation: 4,
            window: WindowId::from(5),
            mode: Split,
            controls: 0,
        };
        assert!(navigation_current(issued, 6, issued, 6));
        assert!(!navigation_current(issued, 6, issued, 7));
        for stale in [
            Stamp {
                source: 7,
                ..issued
            },
            Stamp { fold: 8, ..issued },
            Stamp { parse: 9, ..issued },
            Stamp {
                controls: 9,
                ..issued
            },
            Stamp {
                presentation: 10,
                ..issued
            },
            Stamp {
                window: WindowId::from(11),
                ..issued
            },
            Stamp {
                mode: Edit,
                ..issued
            },
        ] {
            assert!(!navigation_current(issued, 6, stale, 6));
        }
    }

    #[test]
    fn outline_mouse_press_focus_is_bound_to_the_exact_row_and_gesture() {
        let stamp = Stamp {
            source: 1,
            fold: 2,
            parse: 3,
            presentation: 4,
            window: WindowId::from(5),
            mode: NoteViewMode::Split,
            controls: 0,
        };
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(30.), px(40.)),
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        };
        let press = HeadingPress {
            stamp,
            start: 10,
            position: down.position,
            click_count: down.click_count,
            source_focused: true,
        };
        assert!(press.source_focus_for(stamp, 10, &down));
        assert!(!press.source_focus_for(stamp, 20, &down));
        assert!(!press.source_focus_for(
            Stamp {
                presentation: 11,
                ..stamp
            },
            10,
            &down
        ));
        let next = MouseDownEvent {
            click_count: 2,
            ..down
        };
        assert!(!press.source_focus_for(stamp, 10, &next));
        assert!(
            !HeadingPress {
                source_focused: false,
                ..press
            }
            .source_focus_for(stamp, 10, &next)
        );
    }

    #[test]
    fn outline_pending_heading_survives_edit_and_waits_for_new_fold_or_parse() {
        let edit = Stamp {
            source: 1,
            fold: 2,
            parse: 3,
            presentation: 4,
            window: WindowId::from(5),
            mode: NoteViewMode::Edit,
            controls: 0,
        };
        let mut pending = PendingHeading {
            source: edit.source,
            range: 10..20,
            attempted: None,
        };
        assert!(!pending.ready(edit));
        let render = Stamp {
            mode: NoteViewMode::Preview,
            ..edit
        };
        assert!(pending.ready(render));
        pending.attempted = Some(render);
        assert!(!pending.ready(render));
        assert!(pending.ready(Stamp { fold: 3, ..render }));
        assert!(pending.ready(Stamp { parse: 4, ..render }));
        assert!(pending.ready(Stamp {
            window: WindowId::from(6),
            ..render
        }));
        assert!(!pending.ready(Stamp {
            source: 2,
            ..render
        }));
        assert_eq!(pending.range, 10..20);
    }
}
