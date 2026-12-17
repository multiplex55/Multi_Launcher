use gpui::{
    AnyElement, App, Bounds, Corners, Edges, Hsla, IntoElement, ListState, PaintQuad,
    ParentElement as _, Pixels, SharedString, Styled as _, Window, canvas, div, px,
};

use std::{
    cell::RefCell,
    ops::{Range, RangeInclusive},
    rc::Rc,
    sync::Arc,
};

use crate::text::{
    QuoteCardFn, SelectionFormat,
    node::{BlockNode, NodeContext, SelectionStyles, SourceRangeSelection},
};

/// The parsed document AST.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ParsedDocument {
    pub(crate) source: SharedString,
    pub(crate) blocks: Arc<Vec<BlockNode>>,
    pub(crate) visible_root_indices: Option<Arc<[usize]>>,
}

/// Why an opt-in projection of hidden Markdown blocks was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SourceBlockVisibilityError {
    /// The view does not retain classic Markdown source ranges.
    Unsupported,
    /// The snapshot belongs to another view, parse, or visibility projection.
    StaleSnapshot,
    /// A supplied range is reversed, empty, out of bounds, or splits UTF-8.
    InvalidRange,
    /// The projection would leave part of a root block on screen.
    PartialBlock,
}

impl std::fmt::Display for SourceBlockVisibilityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "only Markdown views support hidden source blocks",
            Self::StaleSnapshot => "the rendered document has changed",
            Self::InvalidRange => "a hidden range is not a nonempty UTF-8 source range",
            Self::PartialBlock => "a hidden range cuts through a parsed root block",
        })
    }
}

impl std::error::Error for SourceBlockVisibilityError {}

type BlockLocated = Box<dyn FnOnce(Bounds<Pixels>, &mut Window, &mut App)>;
pub(super) type BlockLocateCallback = Rc<RefCell<Option<BlockLocated>>>;
pub(super) type SourceHeadingControl = dyn Fn(usize, &mut Window, &mut App) -> Option<(Pixels, AnyElement)>;

#[derive(Default)]
pub(super) struct HeadingDecoration<'a> {
    pub(super) control: Option<(Pixels, AnyElement)>,
    pub(super) location: Option<&'a BlockLocateCallback>,
}

/// Decoration of one laid-out top-level block in a fit-content view.
pub(super) struct SourceBlockOverlay {
    pub(super) parse_revision: usize,
    pub(super) index: usize,
    pub(super) task_marker: Option<Range<usize>>,
    pub(super) colors: Option<(Hsla, Hsla)>,
    pub(super) on_locate: BlockLocateCallback,
}

pub(super) fn decorate_block(block: AnyElement, overlay: Option<&SourceBlockOverlay>) -> AnyElement {
    decorate_block_with_location(block, overlay, None)
}

pub(super) fn decorate_block_with_location(
    block: AnyElement,
    overlay: Option<&SourceBlockOverlay>,
    location: Option<&BlockLocateCallback>,
) -> AnyElement {
    let colors = overlay.and_then(|overlay| overlay.colors);
    let on_overlay_locate = overlay.map(|overlay| &overlay.on_locate).filter(|callback| callback.borrow().is_some());
    let location = location.filter(|callback| callback.borrow().is_some());
    if colors.is_none() && on_overlay_locate.is_none() && location.is_none() { return block; }
    let callbacks = [on_overlay_locate.cloned(), location.cloned()];
    div()
        .relative()
        .min_w_0()
        .child(block)
        .child(canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                    return;
                }
                if let Some((fill, stroke)) = colors {
                    window.paint_quad(PaintQuad {
                        bounds,
                        border_widths: Edges::all(px(2.)),
                        border_color: stroke,
                        background: fill.into(),
                        corner_radii: Corners::all(px(3.)),
                        border_style: Default::default(),
                    });
                }
                for callback in callbacks.iter().flatten() {
                    let on_locate = callback.borrow_mut().take();
                    if let Some(on_locate) = on_locate { on_locate(bounds, window, cx); }
                }
            },
        ).absolute().inset_0())
        .into_any_element()
}

#[derive(Default, Clone, Copy)]
pub(crate) struct NodeRenderOptions {
    pub(crate) ix: usize,
    pub(crate) in_list: bool,
    pub(crate) todo: bool,
    pub(crate) ordered: bool,
    pub(crate) list_start: Option<u32>,
    pub(crate) depth: usize,
    pub(crate) nested_list_indent: Pixels,
    pub(crate) is_last: bool,
    /// Whether this block opens its flow -- the document or a blockquote --
    /// and so takes no gap above it. An HTML block container passes it on to
    /// its own first child.
    pub(crate) is_first: bool,
    /// The previous sibling block, whose own bottom gap counts toward the
    /// gap above a heading or a rule.
    pub(crate) prev: PrevBlock,
}

/// The kind of block before the one being rendered, as far as the gaps of
/// headings and rules care.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PrevBlock {
    #[default]
    Other,
    /// A heading of the given level.
    Heading(u8),
    Rule,
}

/// Where the block at `ix` stands in its flow: whether it is the first block
/// that shows anything, and the visible block before it. Link definitions
/// and other blocks that render nothing are skipped, so a document opening
/// with `[ref]: url` still starts flush.
pub(crate) fn flow_position<B: std::borrow::Borrow<BlockNode>>(
    blocks: &[B],
    ix: usize,
) -> (bool, PrevBlock) {
    flow_after(blocks[..ix].iter().rev().map(B::borrow))
}

fn flow_after<'a>(mut preceding: impl Iterator<Item = &'a BlockNode>) -> (bool, PrevBlock) {
    let prev = preceding.find(|block| {
        !matches!(
            block,
            BlockNode::Definition { .. } | BlockNode::Break { .. } | BlockNode::Unknown
        )
    });
    match prev {
        None => (true, PrevBlock::Other),
        Some(BlockNode::Heading { level, .. }) => (false, PrevBlock::Heading(*level)),
        Some(BlockNode::HorizontalRule { .. }) => (false, PrevBlock::Rule),
        Some(_) => (false, PrevBlock::Other),
    }
}

impl NodeRenderOptions {
    pub(crate) fn is_last(mut self, is_last: bool) -> Self {
        self.is_last = is_last;
        self
    }
}

impl ParsedDocument {
    pub(super) fn visible_block_count(&self) -> usize {
        self.visible_root_indices.as_ref().map_or(self.blocks.len(), |indices| indices.len())
    }

    fn visible_block(&self, index: usize) -> &BlockNode {
        let root_index = self.visible_root_indices.as_ref().map_or(index, |indices| indices[index]);
        &self.blocks[root_index]
    }

    pub(super) fn visible_blocks(&self) -> impl ExactSizeIterator<Item = &BlockNode> + DoubleEndedIterator {
        (0..self.visible_block_count()).map(|ix| self.visible_block(ix))
    }

    fn visible_flow_position(&self, ix: usize) -> (bool, PrevBlock) {
        if self.visible_root_indices.is_none() {
            return flow_position(&self.blocks, ix);
        }
        flow_after(self.visible_blocks().take(ix).rev())
    }

    pub(super) fn visible_root_indices_for(
        &self,
        mut hidden: Vec<Range<usize>>,
    ) -> Result<Option<Arc<[usize]>>, SourceBlockVisibilityError> {
        if hidden.iter().any(|range| self.source.get(range.clone()).is_none_or(str::is_empty)) {
            return Err(SourceBlockVisibilityError::InvalidRange);
        }
        if hidden.is_empty() { return Ok(None); }
        hidden.sort_unstable_by_key(|range| range.start);
        let mut merged = Vec::<Range<usize>>::new();
        for range in hidden {
            if let Some(last) = merged.last_mut() && range.start <= last.end {
                last.end = last.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        let mut indices = Vec::with_capacity(self.blocks.len());
        for (ix, block) in self.blocks.iter().enumerate() {
            if let Some(span) = block.span() {
                let next = merged.partition_point(|range| range.end <= span.start);
                if let Some(range) = merged.get(next) && range.start < span.end {
                    if range.start > span.start || range.end < span.end {
                        return Err(SourceBlockVisibilityError::PartialBlock);
                    }
                    continue;
                }
            }
            indices.push(ix);
        }
        Ok((indices.len() != self.blocks.len()).then(|| indices.into()))
    }

    pub(super) fn source_block(&self, range: Range<usize>) -> Option<usize> {
        if self.source.get(range.clone())?.is_empty() { return None; }
        let mut matches = self.visible_blocks().enumerate().filter_map(|(ix, block)| {
            if !matches!(block, BlockNode::Paragraph(_) | BlockNode::Heading { .. }
                | BlockNode::Blockquote { .. } | BlockNode::List { .. } | BlockNode::Table(_)
                | BlockNode::CodeBlock(_)) {
                return None;
            }
            let span = block.span()?;
            (span.start <= range.start && range.end <= span.end).then_some(ix)
        });
        let index = matches.next()?;
        matches.next().is_none().then_some(index)
    }

    pub(super) fn source_heading(&self, range: &Range<usize>) -> Option<usize> {
        self.visible_blocks().position(|block| {
            matches!(block, BlockNode::Heading { span: Some(span), .. }
                if span.start == range.start && span.end == range.end)
        })
    }

    pub(super) fn source_task_root(&self, marker: &Range<usize>) -> Option<usize> {
        fn has_task(block: &BlockNode, marker: &Range<usize>) -> bool {
            match block {
                BlockNode::List { children, .. } => children.iter().any(|child| has_task(child, marker)),
                BlockNode::ListItem { checked, task_marker, children, .. } => {
                    // The first parsed paragraph is the checkbox row. Soft
                    // and hard breaks remain in this same laid-out row; later
                    // paragraphs and nested lists stay outside its bounds.
                    let has_label_paragraph = children.first()
                        .is_some_and(|child| matches!(child, BlockNode::Paragraph(_)));
                    (checked.is_some()
                        && task_marker.is_some_and(|span| span.start == marker.start && span.end == marker.end)
                        && has_label_paragraph)
                        || children.iter().any(|child| has_task(child, marker))
                }
                _ => false,
            }
        }
        let mut indices = self.visible_blocks().enumerate()
            .filter_map(|(index, block)| has_task(block, marker).then_some(index));
        let index = indices.next()?;
        indices.next().is_none().then_some(index)
    }

    pub(super) fn source_task_marker_for_range(&self, range: &Range<usize>) -> Option<Range<usize>> {
        if self.source.get(range.clone())?.is_empty() { return None; }

        fn first_paragraph_contains(children: &[BlockNode], range: &Range<usize>) -> bool {
            children.first().is_some_and(|child| {
                matches!(child, BlockNode::Paragraph(_))
                    && child.span().is_some_and(|span| span.start <= range.start && range.end <= span.end)
            })
        }

        fn find_in_block(
            block: &BlockNode,
            range: &Range<usize>,
            marker: &mut Option<Range<usize>>,
            ambiguous: &mut bool,
        ) {
            let children = match block {
                BlockNode::Root { children, .. }
                | BlockNode::Blockquote { children, .. }
                | BlockNode::Surface { children, .. }
                | BlockNode::List { children, .. } => children,
                BlockNode::ListItem { checked, task_marker, children, .. } => {
                    if checked.is_some()
                        && let Some(candidate) = task_marker
                        && first_paragraph_contains(children, range)
                    {
                        if marker.replace(candidate.start..candidate.end).is_some() {
                            *ambiguous = true;
                        }
                    }
                    children
                }
                _ => return,
            };
            for child in children {
                find_in_block(child, range, marker, ambiguous);
            }
        }

        let mut marker = None;
        let mut ambiguous = false;
        for block in self.visible_blocks() {
            find_in_block(block, range, &mut marker, &mut ambiguous);
        }
        if ambiguous { None } else { marker }
    }

    pub(super) fn text(&self) -> String {
        let mut text = String::new();
        for block in self.visible_blocks() {
            text.push_str(&block.text());
        }
        text
    }

    /// The selected text across all blocks, in `format`.
    ///
    /// In [`SelectionFormat::Source`] each block reconstructs its own Markdown
    /// source (inline markup, and block prefixes for headings and lists), and
    /// top-level blocks are joined with a blank line so the result re-renders
    /// with the same block structure.
    ///
    /// Paint and synchronous Copy project the current gesture onto retained
    /// native layouts. In a scrollable (virtualized) view some covered blocks
    /// have never been laid out and report nothing. The selection is continuous,
    /// so its interior blocks are emitted whole rather than dropped. `blocks`
    /// bounds that span; it comes from the selection endpoints, which hold on
    /// to their block index even after scrolling out of view. Without it, fall
    /// back to the blocks with projected selections.
    ///
    /// A standalone image (a paragraph that is only an image) has no selectable
    /// text run, so it never carries a selection of its own. It is therefore
    /// included when it is *enclosed* by the selection — some block before and
    /// some block after it are selected — mirroring how an inline image is
    /// emitted when the selection runs into it. (Select-all returns the source
    /// verbatim, so a leading or trailing image is still copied there.)
    pub(super) fn selected_text(
        &self,
        format: SelectionFormat,
        blocks: Option<RangeInclusive<usize>>,
    ) -> String {
        let requested_blocks = blocks.clone();
        let painted = self
            .visible_blocks()
            .map(|block| block.has_selection())
            .collect::<Vec<_>>();
        let (Some(painted_first), Some(painted_last)) = (
            painted.iter().position(|painted| *painted),
            painted.iter().rposition(|painted| *painted),
        ) else {
            return String::new();
        };

        let last_ix = self.visible_block_count().saturating_sub(1);
        let (first, last) = match blocks {
            Some(blocks) => (*blocks.start().min(&last_ix), *blocks.end().min(&last_ix)),
            None => (painted_first, painted_last),
        };

        // A selection within one style copies as the text it renders; one
        // that is only partly painted cannot tell, and keeps its source.
        let format = match format {
            SelectionFormat::SourceAcrossStyles
                if first == last
                    && painted[first]
                    && self.visible_block(first).selection_styles() != SelectionStyles::Mixed =>
            {
                SelectionFormat::Plain
            }
            SelectionFormat::SourceAcrossStyles => SelectionFormat::Source,
            format => format,
        };

        if format == SelectionFormat::Plain {
            let mut text = String::new();
            for (ix, block) in self.visible_blocks().enumerate().take(last + 1).skip(first) {
                let selected = block.selected_text(format);
                let is_virtual_endpoint = requested_blocks
                    .as_ref()
                    .is_some_and(|blocks| ix == *blocks.start() || ix == *blocks.end());
                if requested_blocks.is_some() && !is_virtual_endpoint {
                    text.push_str(&block.text());
                } else if !selected.is_empty() {
                    text.push_str(&selected);
                } else if !painted[ix] {
                    // Never painted, so it cannot report a selection of its own
                    // even though the span covers it. A painted block that came
                    // up empty really has nothing selected, and stays empty.
                    text.push_str(&block.text());
                }
            }
            return text;
        }

        let mut out: Vec<String> = Vec::new();
        for (ix, block) in self.visible_blocks().enumerate().take(last + 1).skip(first) {
            // The selection is one continuous range, so only the block it
            // starts in and the block it ends in can be partly selected.
            // Everything between them is covered whole, and so is any block
            // that reports nothing — it either scrolled past without painting,
            // or renders no selectable text run at all (a rule, a break, a
            // custom node, a standalone image).
            let source = if (ix == first || ix == last) && painted[ix] {
                block.selected_text(format)
            } else {
                self.whole_source(block)
            };

            let trimmed = source.trim_end_matches('\n');
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        }
        out.join("\n\n")
    }

    /// The whole source of a block the selection covers.
    ///
    /// Copied straight out of the original text, which the Markdown parser
    /// locates per block. That keeps whatever the author wrote — `_italic_`
    /// stays `_italic_`, a reference link keeps its `[ref]` form, a table keeps
    /// its column padding — and it needs no rule of its own per block type.
    /// Blocks the parser could not locate fall back to reconstruction.
    fn whole_source(&self, block: &BlockNode) -> String {
        if let Some(span) = block.span()
            && let Some(source) = self.source.get(span.start..span.end)
        {
            return source.to_string();
        }

        block.selected_text(SelectionFormat::Source)
    }

    pub(super) fn selected_source_range(&self) -> Option<Range<usize>> {
        let mut selected = SourceRangeSelection::Unselected;
        for block in self.visible_blocks() {
            selected.merge(block.selected_source_range());
        }
        let range = selected.into_range()?;
        if let Some(indices) = &self.visible_root_indices
            && self.blocks.iter().enumerate().any(|(ix, block)| {
                indices.binary_search(&ix).is_err()
                    && block.span().is_some_and(|span| span.start < range.end && range.start < span.end)
            })
        { return None; }
        Some(range)
    }

    pub(super) fn visible_source(&self) -> String {
        self.visible_blocks().map(|block| self.whole_source(block))
            .map(|mut source| {
                source.truncate(source.trim_end_matches('\n').len());
                source
            })
            .filter(|source| !source.is_empty())
            .collect::<Vec<_>>().join("\n\n")
    }

    /// Synchronously clear the selection stored in every inline state.
    ///
    /// This mirrors the [`selected_text`](Self::selected_text) traversal so the
    /// stored selection can be cleared without relying on a repaint. Offscreen
    /// (virtualized) views do not repaint, so their `InlineState.selection`
    /// would otherwise retain stale values from the last painted frame.
    pub(super) fn clear_selection(&self) {
        for block in self.blocks.iter() {
            block.clear_selection();
        }
    }

    /// Converts the node to markdown format.
    ///
    /// This is used to generate markdown for test.
    #[allow(dead_code)]
    pub(crate) fn to_markdown(&self) -> String {
        self.blocks
            .iter()
            .map(|child| child.to_markdown())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub(super) fn render_root(
        &self,
        list_state: Option<ListState>,
        node_cx: &NodeContext,
        overlay: Option<&SourceBlockOverlay>,
        heading_control: Option<&SourceHeadingControl>,
        heading_location: Option<(usize, &BlockLocateCallback)>,
        quote_cards: Option<&QuoteCardFn>,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let Some(list_state) = list_state else {
            let blocks_len = self.visible_block_count();
            return div().children(self.visible_blocks().enumerate().map(move |(ix, node)| {
                let is_last = ix + 1 == blocks_len;
                let (is_first, prev) = self.visible_flow_position(ix);
                let heading = if let Some(control) = heading_control
                    && let BlockNode::Heading { span: Some(span), .. } = node
                { control(span.start, window, cx) } else { None };
                let quote_card = if let Some(cards) = quote_cards
                    && let BlockNode::Blockquote { span: Some(span), .. } = node
                { cards(span.start..span.end) } else { None };
                node.render_block_with_overlay(
                    NodeRenderOptions {
                        ix,
                        is_last,
                        is_first,
                        prev,
                        ..Default::default()
                    },
                    node_cx,
                    overlay.filter(|overlay| overlay.index == ix),
                    HeadingDecoration {
                        control: heading,
                        location: heading_location.filter(|(index, _)| *index == ix).map(|(_, location)| location),
                    },
                    quote_card,
                    window,
                    cx,
                )
            }));
        };

        let options = NodeRenderOptions {
            is_last: true,
            ..Default::default()
        };

        let blocks_len = self.visible_block_count();
        if list_state.item_count() != blocks_len {
            list_state.reset(blocks_len);
        }

        div().size_full().child(
            gpui::list(list_state, {
                let node_cx = node_cx.clone();
                let document = self.clone();
                move |ix, window, cx| {
                    let is_last = ix + 1 == blocks_len;
                    let (is_first, prev) = document.visible_flow_position(ix);
                    document.visible_block(ix)
                        .render_block(
                            NodeRenderOptions {
                                ix,
                                is_last,
                                is_first,
                                prev,
                                ..options
                            },
                            &node_cx,
                            window,
                            cx,
                        )
                        .into_any_element()
                }
            })
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{PrevBlock, flow_position};
    use crate::text::{format::markdown, node::NodeContext};

    #[test]
    fn source_block_chooses_the_top_level_list_by_source_position() {
        let source = "repeat\n\n- first\n- repeat\n\n> repeat\n> second\n";
        let document = markdown::parse(source, &mut NodeContext::default()).unwrap();
        let ranges: Vec<_> = source.match_indices("repeat")
            .map(|(start, value)| start..start + value.len()).collect();
        assert_eq!(document.source_block(ranges[0].clone()), Some(0));
        assert_eq!(document.source_block(ranges[1].clone()), Some(1));
        assert_eq!(document.source_block(ranges[2].clone()), Some(2));
        assert_eq!(document.source_block(ranges[0].start..ranges[1].end), None);
        assert_eq!(document.source_block(0..0), None);
    }

    fn positions(source: &str) -> Vec<(bool, PrevBlock)> {
        let document = markdown::parse(source, &mut NodeContext::default()).unwrap();
        (0..document.blocks.len())
            .map(|ix| flow_position(&document.blocks, ix))
            .collect()
    }

    #[test]
    fn flow_position_skips_blocks_that_render_nothing() {
        // The definition renders nothing, so the heading still opens the flow.
        let flow = positions("[ref]: https://example.com\n\n# Title\n\ntext");
        assert_eq!(flow[1], (true, PrevBlock::Other));
        assert_eq!(flow[2], (false, PrevBlock::Heading(1)));
    }

    #[test]
    fn flow_position_reports_the_previous_heading_or_rule() {
        let flow = positions("text\n\n## A\n\n---\n\n### B");
        assert_eq!(
            flow,
            [
                (true, PrevBlock::Other),
                (false, PrevBlock::Other),
                (false, PrevBlock::Heading(2)),
                (false, PrevBlock::Rule),
            ]
        );
    }
}
