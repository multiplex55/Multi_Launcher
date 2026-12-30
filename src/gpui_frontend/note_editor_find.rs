//! Retained Find controls backed by the shared Notes literal model.
use super::*;
use gpui_kit::base::input::EditHistoryTag;
use multi_launcher::plugins::note::find::{NoteFindState, NoteReplacementOutcome};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum FindAction { Previous, Next, ToggleReplace, ReplaceCurrent, ReplaceAll, Reveal, Close }

#[derive(PartialEq, Eq)]
pub(super) struct JumpState {
    receipt: PreviewFindReceipt,
    replace_open: bool,
    input: SharedString,
}

#[derive(Clone, PartialEq, Eq)]
struct Receipt {
    epoch: u64,
    presentation: u64,
    content: u64,
    query: u64,
    navigation: u64,
    replacement: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct PreviewFindReceipt {
    epoch: u64,
    presentation: u64,
    revision: u64,
    parse_revision: usize,
    fold_revision: u64,
    content: u64,
    query: u64,
    navigation: u64,
}

enum PreviewMatch {
    Visible(PreviewFindReceipt),
    Collapsed(PreviewFindReceipt),
    SourceOnly(PreviewFindReceipt),
    Missing(PreviewFindReceipt),
}

impl PreviewMatch {
    fn receipt(&self) -> &PreviewFindReceipt {
        match self { Self::Visible(receipt) | Self::Collapsed(receipt) | Self::SourceOnly(receipt) | Self::Missing(receipt) => receipt }
    }

    fn reveal_in_edit_notice(&self) -> Option<&'static str> {
        match self {
            Self::Collapsed(_) => Some("Match is in a collapsed section."),
            Self::SourceOnly(_) => Some("Source match is not displayed in Preview."),
            Self::Visible(_) | Self::Missing(_) => None,
        }
    }
}
fn receipt_current(open: bool, issued: &Receipt, current: &Receipt) -> bool { open && issued == current }
fn byte_offset_for_char(text: &str, index: usize) -> usize {
    text.char_indices().nth(index).map_or(text.len(), |(offset, _)| offset)
}

fn visible_match_ranges(
    original: &str,
    source_range: Range<usize>,
    projection: &str,
    rendered: &gpui_kit::base::text::RenderedText,
    map: &super::image_upload::PreviewSourceMap,
) -> Option<(Range<usize>, Range<usize>)> {
    if rendered.source() != projection { return None; }
    let source_text = original.get(source_range.clone())?;
    let projected = map.project(source_range)?;
    let range = rendered.range_for_source(projected.clone())?;
    // Kit includes partial source overlaps. A hidden piece of a literal match
    // does not make the whole match visible in the preview.
    (rendered.as_str().get(range.clone()) == Some(source_text)).then_some((projected, range))
}

fn callout_quote_for_match(
    found: &Range<usize>,
    visible: Option<&Range<usize>>,
    map: &super::image_upload::PreviewSourceMap,
    is_visible_quote: impl FnOnce(&Range<usize>) -> bool,
) -> Option<Range<usize>> {
    let contains = |outer: &Range<usize>, inner: &Range<usize>| {
        !inner.is_empty() && outer.start <= inner.start && inner.end <= outer.end
    };
    let index = map.callouts.partition_point(|card| card.source.end <= found.start);
    let card = map.callouts.get(index)?;
    if !contains(&card.source, found) { return None; }
    let displayed = contains(&card.title_source, found)
        || card.kind_source.as_ref().is_some_and(|kind| contains(kind, found))
        || visible.is_some_and(|body| contains(&card.quote, body));
    (displayed && is_visible_quote(&card.quote)).then(|| card.quote.clone())
}

pub(super) struct FindOwner {
    pub(super) model: NoteFindState,
    pub(super) query: Entity<InputState>,
    pub(super) replacement: Entity<InputState>,
    pub(super) _query_sub: Subscription,
    pub(super) _replacement_sub: Subscription,
    pub(super) controls: [FocusHandle; 7],
    pub(super) epoch: u64,
    replace_open: bool,
    preview_match: Option<PreviewMatch>,
    pub(super) replacement_history: EditHistoryTag,
}

pub(super) struct PreparedInputs {
    pub query: Entity<InputState>,
    pub replacement: Entity<InputState>,
    pub transfer_receipts: Option<(InputTransferReceipt, InputTransferReceipt)>,
    pub query_sub: Subscription,
    pub replacement_sub: Subscription,
    pub controls: [FocusHandle; 7],
}

impl FindOwner {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NoteEditor>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find in this note"));
        let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("Replace with"));
        let query_sub = cx.subscribe_in(&query, window, |view: &mut NoteEditor, input: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<NoteEditor>| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value().to_string();
                let nonempty = !query.is_empty();
                if view.find.model.set_query(query) && nonempty && view.find.model.is_open()
                    && input.focus_handle(cx).is_focused(window)
                    && view.find_available(window, cx) && !view.find_composing(window, cx)
                {
                    view.select_current_find(window, cx);
                }
                view.sync_find_preview(cx);
                cx.notify();
            }
        });
        let replacement_sub = cx.subscribe_in(&replacement, window, |_: &mut NoteEditor, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        Self { model: NoteFindState::default(), query, replacement, _query_sub: query_sub, _replacement_sub: replacement_sub, controls: std::array::from_fn(|_| cx.focus_handle()), epoch: 0, replace_open: false, preview_match: None, replacement_history: EditHistoryTag::default() }
    }

    pub(super) fn prepare_inputs(
        &self,
        window: &mut Window,
        cx: &mut Context<NoteEditor>,
        transfer_state: bool,
    ) -> Result<PreparedInputs, String> {
        let query_value = self.query.read(cx).value().to_string();
        let replacement_value = self.replacement.read(cx).value().to_string();
        let query = cx.new(|cx| InputState::new(window, cx).default_value(query_value).placeholder("Find in this note"));
        let replacement = cx.new(|cx| InputState::new(window, cx).default_value(replacement_value).placeholder("Replace with"));
        let transfer_receipts = if transfer_state {
            Some((
                self.query.read(cx)
                    .preflight_transfer_to(&query.read(cx))
                    .map_err(super::transfer_error_feedback)?,
                self.replacement.read(cx)
                    .preflight_transfer_to(&replacement.read(cx))
                    .map_err(super::transfer_error_feedback)?,
            ))
        } else {
            None
        };
        let query_sub = cx.subscribe_in(&query, window, |view: &mut NoteEditor, input: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<NoteEditor>| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value().to_string();
                let nonempty = !query.is_empty();
                if view.find.model.set_query(query) && nonempty && view.find.model.is_open()
                    && input.focus_handle(cx).is_focused(window)
                    && view.find_available(window, cx) && !view.find_composing(window, cx)
                {
                    view.select_current_find(window, cx);
                }
                view.sync_find_preview(cx);
                cx.notify();
            }
        });
        let replacement_sub = cx.subscribe_in(&replacement, window, |_: &mut NoteEditor, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        Ok(PreparedInputs {
            query,
            replacement,
            transfer_receipts,
            query_sub,
            replacement_sub,
            controls: std::array::from_fn(|_| cx.focus_handle()),
        })
    }

    pub(super) fn install_inputs(&mut self, inputs: PreparedInputs) {
        self.query = inputs.query;
        self.replacement = inputs.replacement;
        self._query_sub = inputs.query_sub;
        self._replacement_sub = inputs.replacement_sub;
        self.controls = inputs.controls;
    }
}
impl NoteEditor {
    fn preview_find_key(&self, cx: &App) -> PreviewFindReceipt {
        PreviewFindReceipt {
            epoch: self.find.epoch,
            presentation: self.presentation_epoch,
            revision: self.link_revision.load(Ordering::Acquire),
            parse_revision: self.preview.read(cx).committed_parse_revision(),
            fold_revision: self.section_projection_revision(),
            content: self.find.model.content_revision(),
            query: self.find.model.query_revision(),
            navigation: self.find.model.navigation_revision(),
        }
    }

    pub(super) fn preview_find_reveal_receipt(&self) -> Option<PreviewFindReceipt> {
        match self.find.preview_match.as_ref()? {
            PreviewMatch::Visible(receipt) => Some(receipt.clone()),
            PreviewMatch::Collapsed(_) | PreviewMatch::SourceOnly(_) | PreviewMatch::Missing(_) => None,
        }
    }

    pub(super) fn preview_find_center(
        &self, receipt: &PreviewFindReceipt, bounds: Bounds<Pixels>, window: &mut Window, cx: &App,
    ) {
        if !self.open || !self.mount.is_current() || self.transition_pending
            || self.admission.is_fenced() || self.pending || self.decision.is_some()
            || self.host.window_id() != window.window_handle().window_id()
            || !self.find.model.is_open() || !self.preview_ready || self.mode == NoteViewMode::Edit
            || !preview_reveal_current(receipt, &self.preview_find_key(cx), self.find.preview_match.as_ref())
        { return; }
        let scroll = &self.preview_scroll;
        let viewport = scroll.bounds();
        let offset = scroll.offset();
        let dy = viewport.center().y - bounds.center().y;
        let next = (offset.y + dy).clamp(-scroll.max_offset().y, px(0.));
        if next != offset.y {
            scroll.set_offset(point(offset.x, next));
            window.refresh();
        }
    }

    pub(super) fn clear_find_preview(&mut self, cx: &mut Context<Self>) {
        if matches!(self.find.preview_match.take(), Some(PreviewMatch::Visible(_) | PreviewMatch::Collapsed(_))) {
            self.preview.update(cx, |preview, cx| {
                preview.cancel_range_reveal();
                preview.clear_range_highlights(cx);
                preview.clear_source_block_overlay(cx);
            });
        }
    }

    pub(super) fn sync_find_preview(&mut self, cx: &mut Context<Self>) {
        if !self.open || !self.mount.is_current() || !self.find.model.is_open()
            || !self.preview_ready || self.mode == NoteViewMode::Edit
            || !self.settings.rich_preview_enabled() || self.transition_pending
        {
            self.clear_find_preview(cx);
            return;
        }
        let key = self.preview_find_key(cx);
        if self.find.preview_match.as_ref().is_some_and(|status| status.receipt() == &key) { return; }
        let source = self.body.read(cx).value();
        if source != self.preview_source {
            self.clear_find_preview(cx);
            return;
        }
        let found = self.find.model.current_match(&source).map(|m| m.byte_range.clone());
        self.clear_find_preview(cx);
        let Some(found) = found else {
            self.find.preview_match = Some(PreviewMatch::Missing(key));
            return;
        };
        let rendered = self.preview.read(cx).rendered_text();
        if rendered.source() != self.preview_projection.as_ref() { return; }
        let owner = cx.entity().downgrade();
        let receipt = key.clone();
        let mount = self.mount.clone();
        let on_locate = move |bounds, window: &mut Window, app: &mut App| {
            let owner = owner.clone();
            let receipt = receipt.clone();
            let mount = mount.clone();
            window.defer(app, move |window, app| {
                let _ = owner.update(app, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount) {
                        view.preview_find_center(&receipt, bounds, window, cx);
                    }
                });
            });
        };
        if let Some(heading) = self.collapsed_heading_for_match(&found, cx) {
            self.preview.update(cx, |preview, cx| {
                let _ = preview.locate_source_block(heading, on_locate, cx);
            });
            self.find.preview_match = Some(PreviewMatch::Collapsed(key));
        } else {
            let visible = visible_match_ranges(&source, found.clone(), &self.preview_projection, &rendered, &self.preview_source_map);
            let quote = callout_quote_for_match(&found, visible.as_ref().map(|(projected, _)| projected),
                &self.preview_source_map, |quote| rendered.has_source_root_quote(quote));
            let palette = super::super::appearance::current(cx).palette;
            let background = super::super::appearance::to_hsla(palette.selection_fill);
            let mut fill = background;
            fill.a *= 0.15;
            let stroke = super::super::appearance::to_hsla(palette.selection_border);
            let card_located = quote.is_some_and(|quote| self.preview.update(cx, |preview, cx| {
                preview.set_source_block_overlay(quote, fill, stroke, on_locate.clone(), cx)
            }));
            self.find.preview_match = Some(if card_located {
                PreviewMatch::Visible(key)
            } else if let Some((projected, range)) = visible {
                let parsed_marker = if self.settings.task_lists_enabled {
                    rendered.task_marker_for_source(projected.clone())
                } else { None };
                let task_marker = self.preview_tasks.marker_for_visible_match(
                    &found,
                    &projected,
                    parsed_marker,
                );
                self.preview.update(cx, |preview, cx| {
                    if task_marker.is_some_and(|marker| {
                        preview.set_source_task_row_overlay(marker, fill, stroke, on_locate.clone(), cx)
                    }) { return; }
                    // A root block can contain several paragraphs or list items.
                    // Use the rendered range to paint and locate the actual hit.
                    let _ = preview.set_range_highlights([gpui_kit::base::text::RangeHighlight::new(range.clone(), background)], cx);
                    let _ = preview.reveal_range(range, cx);
                });
                PreviewMatch::Visible(key)
            } else {
                PreviewMatch::SourceOnly(key)
            });
        }
        cx.notify();
    }

    pub(super) fn suspend_find(&mut self, cx: &mut Context<Self>) {
        self.find.epoch = self.find.epoch.wrapping_add(1);
        self.find.model.close();
        self.body.update(cx, |body, cx| body.set_selection_focus(None, cx));
        self.clear_find_preview(cx);
    }
    fn find_available(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.pending && self.decision.is_none()
            && self.focus.contains_focused(window, cx) && self.current(window, cx)
    }
    pub(super) fn find_composing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.body.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.find.query.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.find.replacement.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }
    fn select_find_source_range(
        &self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.body.update(cx, |body, cx| body.set_selected_range(range.clone(), cx));
        let weak = cx.entity().downgrade();
        let mount = self.mount.clone();
        let receipt = self.find_receipt(cx);
        window.on_next_frame(move |window, cx| {
            let _ = weak.update(cx, |view, cx| {
                if view.host.window_id() == window.window_handle().window_id()
                    && mount.is_current() && mount.matches(&view.mount)
                    && view.mode != NoteViewMode::Preview
                    && receipt_current(view.find.model.is_open(), &receipt, &view.find_receipt(cx))
                {
                    view.body.update(cx, |body, cx| {
                        if body.selected_range() == range {
                            body.reveal_range_centered(range, cx);
                        }
                    });
                }
            });
        });
    }
    fn select_current_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == NoteViewMode::Preview { return; }
        let content = self.body.read(cx).value();
        if let Some(found) = self.find.model.current_match(content.as_str()).cloned() {
            self.select_find_source_range(found.byte_range, window, cx);
        }
    }
    pub(super) fn sync_find_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.model.is_open() { return; }
        self.refresh_find_presentation(cx);
        self.select_current_find(window, cx);
    }
    pub(super) fn refresh_find_presentation(&mut self, cx: &mut Context<Self>) {
        if !self.find.model.is_open() { return; }
        let focus = (self.mode != NoteViewMode::Preview).then(|| self.focus.clone());
        self.body.update(cx, |body, cx| body.set_selection_focus(focus, cx));
        self.sync_find_preview(cx);
    }
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.find_available(window, cx) || self.find_composing(window, cx) { return false; }
        let was_open = self.find.model.is_open();
        self.find.epoch = self.find.epoch.wrapping_add(1);
        self.find.model.open();
        if !was_open { self.sync_find_mode(window, cx); } else { self.sync_find_preview(cx); }
        self.find.query.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify(); true
    }
    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.suspend_find(cx);
        self.focus_content(window, cx);
        cx.notify();
    }
    pub(super) fn find_enter(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if event.is_held || event.keystroke.key != "enter" || !self.find.query.focus_handle(cx).is_focused(window)
            || event.keystroke.modifiers.control || event.keystroke.modifiers.alt || event.keystroke.modifiers.platform
            || !self.find.model.is_open() || !self.find_available(window, cx) || self.find_composing(window, cx)
            || self.find.query.read(cx).value().as_str() != self.find.model.query() { return false; }
        self.navigate_find(!event.keystroke.modifiers.shift, window, cx); true
    }
    pub(super) fn preview_source_history(
        &mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        if self.mode != NoteViewMode::Preview
            || !modifiers.control || modifiers.platform || modifiers.alt
            || self.find.query.focus_handle(cx).is_focused(window)
            || self.find.replacement.focus_handle(cx).is_focused(window)
            || self.outline.focused_input(window, cx).is_some()
            || self.aliases.focused_input(window, cx).is_some()
        { return false; }
        let undo = match (event.keystroke.key.as_str(), modifiers.shift) {
            ("z", false) => true,
            ("z", true) | ("y", false) => false,
            _ => return false,
        };
        if !self.find_available(window, cx) || self.find_composing(window, cx) { return false; }
        self.body.update(cx, |body, cx| body.replay_tagged_edit(undo, &self.find.replacement_history, window, cx))
    }
    fn navigate_find(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let content = self.body.read(cx).value();
        let matched = if forward { self.find.model.next(content.as_str()) } else { self.find.model.previous(content.as_str()) }.cloned();
        if let Some(matched) = matched && self.mode != NoteViewMode::Preview {
            self.select_find_source_range(matched.byte_range, window, cx);
        }
        self.sync_find_preview(cx);
        self.find.query.focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    fn find_receipt(&self, cx: &App) -> Receipt {
        Receipt { epoch: self.find.epoch, presentation: self.presentation_epoch, content: self.find.model.content_revision(), query: self.find.model.query_revision(), navigation: self.find.model.navigation_revision(), replacement: self.find.replacement.read(cx).value().to_string() }
    }
    fn settle_find_replacement(&mut self, outcome: &mut NoteReplacementOutcome, cx: &mut Context<Self>) {
        let content = self.body.read(cx).value().to_string();
        if self.find.model.commit_replacement_navigation(&content, outcome).is_ok() {
            let selection = outcome.next_match.as_ref().map(|matched| matched.byte_range.clone()).unwrap_or_else(|| {
                let offset = byte_offset_for_char(&content, outcome.caret_char); offset..offset
            });
            self.body.update(cx, |body, cx| body.set_selected_range(selection, cx));
        }
        self.sync_find_preview(cx);
        cx.notify();
    }
    fn find_action(&mut self, receipt: &Receipt, action: FindAction, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt_current(self.find.model.is_open(), receipt, &self.find_receipt(cx)) || !self.find_available(window, cx)
            || self.find_composing(window, cx) || self.find.query.read(cx).value().as_str() != self.find.model.query() { return; }
        match action {
            FindAction::Close => { self.close_find(window, cx); return; }
            FindAction::Previous | FindAction::Next => { self.navigate_find(action == FindAction::Next, window, cx); return; }
            FindAction::ToggleReplace => { self.find.replace_open = !self.find.replace_open; cx.notify(); return; }
            FindAction::Reveal => {
                if self.mode != NoteViewMode::Edit {
                    self.presentation_epoch = self.presentation_epoch.wrapping_add(1).max(1);
                    self.mode = NoteViewMode::Edit;
                    self.sync_find_mode(window, cx);
                    self.find.query.focus_handle(cx).focus(window, cx);
                    cx.notify();
                }
                return;
            }
            _ => {}
        }
        let source = self.body.read(cx).value().to_string();
        let replacement = self.find.replacement.read(cx).value().to_string();
        let range = if action == FindAction::ReplaceCurrent { self.find.model.current_match(&source).map(|found| found.byte_range.clone()) } else { None };
        let prepared = if action == FindAction::ReplaceCurrent { self.find.model.prepare_replace_current(&source, &replacement) } else { self.find.model.prepare_replace_all(&source, &replacement) };
        let Some(prepared) = prepared else { return; };
        let Ok(mut outcome) = self.find.model.apply_prepared_replacement(&source, prepared) else { return; };
        self.find.query.focus_handle(cx).focus(window, cx);
        if !outcome.changed { self.settle_find_replacement(&mut outcome, cx); return; }
        self.body.update(cx, |body, cx| {
            body.set_selected_range(range.unwrap_or(0..source.len()), cx);
            body.replace_tagged(
                if action == FindAction::ReplaceCurrent { replacement } else { outcome.content.clone() },
                &self.find.replacement_history, window, cx,
            );
        });
        let weak = cx.entity().downgrade(); let mount = self.mount.clone(); let receipt = receipt.clone();
        window.defer(cx, move |_, app| {
            let _ = weak.update(app, |view, cx| {
                if mount.is_current() && mount.matches(&view.mount) && view.presentation_epoch == receipt.presentation && view.find.epoch == receipt.epoch {
                    view.settle_find_replacement(&mut outcome, cx);
                }
            });
        });
    }
    pub(super) fn find_jump_state(&self, cx: &App) -> Option<JumpState> {
        self.find.model.is_open().then(|| JumpState {
            receipt: self.preview_find_key(cx),
            replace_open: self.find.replace_open,
            input: self.find.query.read(cx).value(),
        })
    }

    pub(super) fn find_panel(&mut self, frame: &mut details::DetailsFrame, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.find.model.is_open() { return None; }
        self.sync_find_preview(cx);
        let source = self.body.read(cx).value();
        let count = self.find.model.results(source.as_str()).len();
        let current = self.find.model.current_index(source.as_str()).map_or(0, |index| index + 1);
        let receipt = self.find_receipt(cx);
        let blocked = self.pending || self.transition_pending || self.decision.is_some();
        let mut first = div().flex().flex_wrap().gap_1().items_center()
            .child(Label::new("Find"))
            .child(div().w(px(220.)).flex_shrink_0().child(frame.navigation(
                Input::new(&self.find.query).small().readonly(blocked).aria_label("Find note text"),
                jump::Control::Query, "Find query", self.find.query.focus_handle(cx), cx,
            )))
            .child(Label::new(format!("{current}/{count}")));
        let mut second = div().flex().flex_wrap().gap_1().items_center();
        let mut notice = None;
        let reveal_notice = self.find.preview_match.as_ref().and_then(PreviewMatch::reveal_in_edit_notice);
        for (index, action, label) in [(0, FindAction::Previous, "Prev"), (1, FindAction::Next, "Next"), (4, FindAction::Close, "Close"), (5, FindAction::ToggleReplace, "Replace"), (2, FindAction::ReplaceCurrent, "Replace"), (3, FindAction::ReplaceAll, "Replace All"), (6, FindAction::Reveal, "Reveal in Edit")] {
            if !self.find.replace_open && matches!(action, FindAction::ReplaceCurrent | FindAction::ReplaceAll)
                || action == FindAction::Reveal && reveal_notice.is_none() {
                continue;
            }
            if action == FindAction::ReplaceCurrent {
                second = second.child(div().w(px(180.)).flex_shrink_0().child(frame.navigation(
                    Input::new(&self.find.replacement).small().readonly(blocked).aria_label("Replace note text"),
                    jump::Control::Replacement, "Replacement text", self.find.replacement.focus_handle(cx), cx,
                )));
            }
            let disabled = blocked
                || (matches!(action, FindAction::Previous | FindAction::Next | FindAction::ReplaceAll) && count == 0)
                || (action == FindAction::ReplaceCurrent && current == 0);
            let captured = receipt.clone();
            let reveal = if action == FindAction::Reveal {
                self.find.preview_match.as_ref().map(|status| status.receipt().clone())
            } else { None };
            let button = Button::new(SharedString::from(format!("note-find-{index}-{}-{}-{}-{}-{}", receipt.epoch, receipt.presentation, receipt.content, receipt.query, receipt.navigation)))
                .label(if action == FindAction::ToggleReplace {
                    if self.find.replace_open { "\u{25be} Replace" } else { "\u{25b8} Replace" }
                } else { label })
                .small()
                .when(action == FindAction::ToggleReplace, |button| button.ghost().accessibility_label("Replace"))
                .track_focus(&self.find.controls[index]).tab_stop(true).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if action != FindAction::Reveal || reveal.as_ref().is_some_and(|issued| {
                        *issued == view.preview_find_key(cx) && view.find.preview_match.as_ref().is_some_and(|status| {
                            status.receipt() == issued && status.reveal_in_edit_notice().is_some()
                        })
                    }) {
                        view.find_action(&captured, action, window, cx);
                    }
                }));
            let button = if disabled {
                button.into_any_element()
            } else {
                frame.navigation(button, jump::Control::Find(action), action.jump_label(), self.find.controls[index].clone(), cx)
            };
            match action {
                FindAction::ReplaceCurrent | FindAction::ReplaceAll => second = second.child(button),
                FindAction::Reveal => if let Some(message) = reveal_notice {
                    notice = Some(div().flex().items_center().gap_2().child(Label::new(message)).child(button));
                },
                _ => first = first.child(button),
            }
        }
        Some(div().id("note-find").flex().flex_col().gap_2().child(first)
            .when(self.find.replace_open, |panel| panel.child(second)).children(notice).into_any_element())
    }
}

fn preview_reveal_current(
    issued: &PreviewFindReceipt, current: &PreviewFindReceipt, shown: Option<&PreviewMatch>,
) -> bool {
    issued == current && matches!(shown, Some(PreviewMatch::Visible(active) | PreviewMatch::Collapsed(active)) if active == issued)
}

#[cfg(test)]
mod tests {
    use super::{byte_offset_for_char, preview_reveal_current, receipt_current, PreviewFindReceipt, PreviewMatch, Receipt};
    use super::visible_match_ranges;
    use super::super::{NoteViewMode, image_upload, tasks::TaskMarkers};
    use super::gpui::{Bounds, Context, Entity, IntoElement, Pixels, Render, Window, div, px, size, transparent_black};
    use gpui_kit::base::text::{TaskRowStyle, TextView, TextViewState};
    use gpui_kit::{AppContext as _, InteractiveElement as _, ParentElement as _, Styled as _};
    use std::{cell::{Cell, RefCell}, ops::Range, rc::Rc};

    struct HostedTaskFindPreview {
        preview: Entity<TextViewState>,
        mode: NoteViewMode,
        locations: Rc<RefCell<Vec<(bool, Bounds<Pixels>)>>>,
    }

    impl Render for HostedTaskFindPreview {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let locations = self.locations.clone();
            let preview = TextView::new(&self.preview).on_locate_reveal(move |bounds, _, _| {
                locations.borrow_mut().push((false, bounds));
            }).task_row_style(|_| {
                Some(TaskRowStyle { indent: px(0.), checkbox_size: px(14.), checkbox_gap: px(4.) })
            });
            match self.mode {
                NoteViewMode::Preview => div().id("find-render-host").w(px(700.)).child(preview),
                NoteViewMode::Split => div().id("find-split-host").flex().w(px(960.))
                    .child(div().w(px(320.)).child("Source pane"))
                    .child(div().flex_1().child(preview)),
                NoteViewMode::Edit => div().id("find-edit-host").child(preview),
            }
        }
    }

    fn install_find_overlay(
        state: &Entity<TextViewState>,
        cx: &mut gpui_test::VisualTestContext,
        task_marker: Option<Range<usize>>,
        projected_match: Range<usize>,
        locations: &Rc<RefCell<Vec<(bool, Bounds<Pixels>)>>>,
    ) -> bool {
        let task_row = Rc::new(Cell::new(false));
        let accepted = task_row.clone();
        let row_locations = locations.clone();
        let before = locations.borrow().len();
        state.update(cx, |state, cx| {
            state.clear_source_block_overlay(cx);
            state.clear_range_highlights(cx);
            state.cancel_range_reveal();
            if task_marker.is_some_and(|marker| {
                state.set_source_task_row_overlay(
                    marker,
                    transparent_black(),
                    transparent_black(),
                    move |bounds, _, _| row_locations.borrow_mut().push((true, bounds)),
                    cx,
                )
            }) {
                accepted.set(true);
                return;
            }
            let range = state.rendered_text().range_for_source(projected_match).unwrap();
            state.set_range_highlights([
                gpui_kit::base::text::RangeHighlight::new(range.clone(), transparent_black())
            ], cx).unwrap();
            state.reveal_range(range, cx).unwrap();
        });
        for _ in 0..2 {
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
        assert_eq!(locations.borrow().len(), before + 1, "the requested Find overlay should be located once");
        task_row.get()
    }

    fn overlay_location(
        locations: &Rc<RefCell<Vec<(bool, Bounds<Pixels>)>>>,
    ) -> (bool, Bounds<Pixels>) {
        locations.borrow().last().cloned().expect("the accepted overlay should be located")
    }

    fn same_bounds(left: &Bounds<Pixels>, right: &Bounds<Pixels>) -> bool {
        left.origin == right.origin && left.size == right.size
    }

    #[test]
    fn callout_find_distinguishes_literal_headers_body_and_neighbor_matches() {
        use super::callout_quote_for_match;
        use super::super::image_upload;
        let source = "  > [! tIp ] **題**\r\n> repeated\r\nrepeated\r\n\r\n> [!CUSTOM] Later 題";
        let (_, map) = image_upload::project_rich_note_preview(source, "note", false, true, true);
        let first = map.callouts[0].quote.clone();
        let second = map.callouts[1].quote.clone();
        let reach = |word: &str, nth| {
            let (start, _) = source.match_indices(word).nth(nth).unwrap();
            start..start + word.len()
        };
        for (word, nth, expected) in [("tIp", 0, &first), ("**題**", 0, &first), ("題", 1, &second)] {
            let found = reach(word, nth);
            assert_eq!(callout_quote_for_match(&found, None, &map, |quote| quote == expected), Some(expected.clone()));
            assert_eq!(callout_quote_for_match(&found, None, &map, |_| false), None);
        }
        for (word, nth) in [("CUSTOM", 0), ("! tIp", 0), ("repeated", 1)] {
            let found = reach(word, nth);
            assert_eq!(callout_quote_for_match(&found, map.project(found.clone()).as_ref(), &map, |_| true), None);
        }
        let body = reach("repeated", 0);
        assert_eq!(callout_quote_for_match(&body, None, &map, |_| true), None);
        assert_eq!(callout_quote_for_match(&body, map.project(body.clone()).as_ref(), &map, |_| true), Some(first));
    }

    #[test]
    fn find_jump_retires_when_replace_visibility_or_query_changes() {
        let state = |replace_open, input: &'static str| super::JumpState {
            receipt: PreviewFindReceipt { epoch: 1, presentation: 2, revision: 3, parse_revision: 4, fold_revision: 5, content: 6, query: 7, navigation: 8 },
            replace_open,
            input: input.into(),
        };
        assert!(state(false, "one") == state(false, "one"));
        assert!(state(false, "one") != state(true, "one"));
        assert!(state(true, "one") != state(true, "two"));
    }

    #[test]
    fn preview_find_reveal_rejects_stale_navigation_rehost_and_hidden_match() {
        let issued = PreviewFindReceipt { epoch: 1, presentation: 2, revision: 3, parse_revision: 4, fold_revision: 5, content: 6, query: 7, navigation: 8 };
        let visible = PreviewMatch::Visible(issued.clone());
        assert!(preview_reveal_current(&issued, &issued, Some(&visible)));
        let collapsed = PreviewMatch::Collapsed(issued.clone());
        assert!(preview_reveal_current(&issued, &issued, Some(&collapsed)));
        assert_eq!(collapsed.reveal_in_edit_notice(), Some("Match is in a collapsed section."));
        let missing = PreviewMatch::SourceOnly(issued.clone());
        assert!(!preview_reveal_current(&issued, &issued, Some(&missing)));
        assert!(!preview_reveal_current(&issued, &issued, None));
        let mut stale = issued.clone();
        stale.navigation += 1;
        assert!(!preview_reveal_current(&issued, &stale, Some(&visible)));
        stale = issued.clone();
        stale.presentation += 1;
        assert!(!preview_reveal_current(&issued, &stale, Some(&visible)));
        stale = issued.clone();
        stale.parse_revision += 1;
        assert!(!preview_reveal_current(&issued, &stale, Some(&visible)));
        stale = issued.clone();
        stale.revision += 1;
        assert!(!preview_reveal_current(&issued, &stale, Some(&visible)));
        stale = issued.clone();
        stale.fold_revision += 1;
        assert!(!preview_reveal_current(&issued, &stale, Some(&collapsed)));
    }
    #[test]
    fn incremental_query_reselects_current_exact_match() {
        let mut model = super::NoteFindState::default();
        model.set_query("n");
        assert_eq!(model.current_match("noise needle").unwrap().byte_range, 0..1);
        model.set_query("needle");
        assert_eq!(model.current_match("noise needle").unwrap().byte_range, 6..12);
    }

    #[test]
    fn note_find_receipts_and_unicode_crlf_caret_are_exact() {
        let receipt = Receipt { epoch: 1, presentation: 2, content: 3, query: 4, navigation: 5, replacement: "x".into() };
        assert!(receipt_current(true, &receipt, &receipt));
        let mut stale = receipt.clone(); stale.presentation += 1;
        assert!(!receipt_current(true, &receipt, &stale));
        stale = receipt.clone(); stale.navigation += 1;
        assert!(!receipt_current(true, &receipt, &stale));
        assert_eq!(byte_offset_for_char("é\r\n文", 3), 4);
        assert_eq!(byte_offset_for_char("é\r\n文", 99), 7);
    }

    #[test]
    fn task_continuation_find_targets_exact_rows_in_hosted_render_and_split() {
        let source = format!(
            "- [ ] First row\n\n  continuation α\n- [x] Second row\n\n  continuation β\n- [ ] Soft row\n  continuation γ {}\n\noutside\n\nrepeated 文\n\nrepeated 文",
            "wrap ".repeat(180),
        ).replace('\n', "\r\n");
        let (projected, map) = image_upload::project_note_preview_with_source_map(&source, "current", false);
        let tasks = TaskMarkers::new(&source, &projected, &map);
        let first_marker_start = projected.find("[ ]").unwrap();
        let first_marker = first_marker_start..first_marker_start + 3;
        let second_marker_start = projected.find("[x]").unwrap();
        let second_marker = second_marker_start..second_marker_start + 3;
        let soft_marker_start = projected.find("- [ ] Soft row").unwrap() + 2;
        let soft_marker = soft_marker_start..soft_marker_start + 3;

        for mode in [NoteViewMode::Preview, NoteViewMode::Split] {
            let mut app = gpui_test::TestAppContext::single();
            app.update(gpui_kit::init);
            let source_projection = projected.clone();
            let locations = Rc::new(RefCell::new(Vec::new()));
            let host_locations = locations.clone();
            let handle = app.open_window(size(px(960.), px(620.)), move |_, cx| HostedTaskFindPreview {
                preview: cx.new(|cx| TextViewState::markdown(&source_projection, cx)),
                mode,
                locations: host_locations,
            });
            let mut cx = gpui_test::VisualTestContext::from_window(handle.into(), &app);
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let state = handle.update(&mut app, |root, _, _| root.preview.clone()).unwrap();

            let targets = state.read_with(&cx, |state, _| {
                let rendered = state.rendered_text();
                assert_eq!(rendered.source(), projected);
                let repeats = source.match_indices("repeated 文").map(|(start, text)| {
                    visible_match_ranges(&source, start..start + text.len(), &projected, &rendered, &map)
                        .expect("each Unicode occurrence maps independently")
                }).collect::<Vec<_>>();
                assert_eq!(repeats.len(), 2);
                assert!(repeats[0].0.end < repeats[1].0.start);
                assert!(repeats[0].1.end < repeats[1].1.start);
                [
                    "First row",
                    "continuation α",
                    "Second row",
                    "continuation β",
                    "Soft row",
                    "continuation γ",
                    "outside",
                ]
                .map(|needle| {
                    let start = source.find(needle).unwrap();
                    let found = start..start + needle.len();
                    let (visible_source, visible_text) = visible_match_ranges(
                        &source,
                        found.clone(),
                        &projected,
                        &rendered,
                        &map,
                    )
                    .expect("fixture Find hits should map to the preview");
                    assert_eq!(rendered.as_str().get(visible_text), Some(needle));
                    let parsed_marker = rendered.task_marker_for_source(visible_source.clone());
                    let marker = tasks.marker_for_visible_match(&found, &visible_source, parsed_marker);
                    (needle, visible_source, marker)
                })
            });
            assert_eq!(
                targets.iter().map(|(_, _, marker)| marker.clone()).collect::<Vec<_>>(),
                vec![
                    Some(first_marker.clone()),
                    None,
                    Some(second_marker.clone()),
                    None,
                    Some(soft_marker.clone()),
                    Some(soft_marker.clone()),
                    None,
                ],
            );

            let render_match = |needle: &str, cx: &mut gpui_test::VisualTestContext| {
                let (_, visible, marker) = targets.iter().find(|(target, _, _)| *target == needle).unwrap();
                let installed_as_row = install_find_overlay(
                    &state,
                    cx,
                    marker.clone(),
                    visible.clone(),
                    &locations,
                );
                let (located_as_row, bounds) = overlay_location(&locations);
                assert_eq!(installed_as_row, located_as_row);
                (installed_as_row, bounds)
            };

            let (first_label_row, first_label) = render_match("First row", &mut cx);
            let (first_later_paragraph_row, first_later_paragraph) = render_match("continuation α", &mut cx);
            assert!(first_label_row);
            assert!(!first_later_paragraph_row, "later task paragraphs use the exact rendered range");
            assert!(first_later_paragraph.origin.y > first_label.origin.y);

            let (second_label_row, second_label) = render_match("Second row", &mut cx);
            let (second_later_paragraph_row, second_later_paragraph) = render_match("continuation β", &mut cx);
            assert!(second_label_row);
            assert!(!second_later_paragraph_row, "later task paragraphs use the exact rendered range");
            assert!(second_later_paragraph.origin.y > second_label.origin.y);
            assert_ne!(first_label.origin.y, second_label.origin.y, "adjacent tasks keep distinct rows");

            let (soft_label_row, soft_label) = render_match("Soft row", &mut cx);
            let (soft_continuation_row, soft_continuation) = render_match("continuation γ", &mut cx);
            assert!(soft_label_row && soft_continuation_row);
            assert!(same_bounds(&soft_label, &soft_continuation));
            let (outside_task_row, _) = render_match("outside", &mut cx);
            assert!(!outside_task_row, "ordinary text must not be attributed to the preceding task");

            let snapshot = state.read_with(&cx, |state, _| state.rendered_text());
            let hidden_list = 0..projected.find("outside").unwrap();
            state.update(&mut cx, |state, cx| {
                state.set_hidden_source_blocks(&snapshot, [hidden_list], cx).unwrap();
            });
            state.read_with(&cx, |state, _| {
                let rendered = state.rendered_text();
                let start = source.find("continuation α").unwrap();
                let found = start..start + "continuation α".len();
                assert_eq!(
                    visible_match_ranges(&source, found.clone(), &projected, &rendered, &map),
                    None,
                    "a folded continuation stays source-only",
                );
                let projected_match = map.project(found).unwrap();
                assert_eq!(rendered.task_marker_for_source(projected_match), None);
            });
        }
    }
}
