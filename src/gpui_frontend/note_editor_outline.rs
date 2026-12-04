use super::*;
use gpui_kit::base::input::ValidatedInputTransfer;
use multi_launcher::notes_markdown::MarkdownHeading;
use number_drag::{NumberDrag, Precision, number_drag_area};
use std::ops::Range;

const FILTER: usize = 0;
const WIDTH: usize = 1;
const MIN_WIDTH: f32 = 120.;
const MAX_WIDTH: f32 = 360.;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Stamp {
    source: u64,
    fold: u64,
    parse: usize,
    presentation: u64,
    window: WindowId,
    mode: NoteViewMode,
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
        }
    }

    pub(super) fn input_focus(&self, index: usize, cx: &App) -> Option<FocusHandle> {
        self.inputs.input_focus(index, cx)
    }

    pub(super) fn focused_input(&self, window: &Window, cx: &App) -> Option<usize> {
        self.inputs
            .fields
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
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
    fn outline_stamp(&self, cx: &App) -> Stamp {
        Stamp {
            source: self.find.model.content_revision(),
            fold: self.section_projection_revision(),
            parse: self.preview.read(cx).committed_parse_revision(),
            presentation: self.presentation_epoch,
            window: self.host.window_id(),
            mode: self.mode,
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

    pub(super) fn outline_toggle(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings.outline_sidebar_enabled {
            return None;
        }
        let stamp = self.outline_stamp(cx);
        let mount = self.mount.clone();
        Some(
            Button::new("note-outline-toggle")
                .label(if self.outline.open {
                    "Hide Outline"
                } else {
                    "Show Outline"
                })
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
                        if focus_owned {
                            view.focus_content(window, cx);
                        }
                    }
                    cx.notify();
                }))
                .into_any_element(),
        )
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

    #[inline(never)]
    pub(super) fn with_outline(&self, content: Div, cx: &mut Context<Self>) -> AnyElement {
        if !self.settings.outline_sidebar_enabled || !self.outline.open {
            return content.into_any_element();
        }
        let stamp = self.outline_stamp(cx);
        let raw_filter = self.outline.inputs.fields[FILTER].read(cx).value();
        let filter = raw_filter.trim().to_lowercase();
        let palette = super::super::appearance::current(cx).palette;
        let border = super::super::appearance::to_hsla(palette.control_border);
        let blocked = self.pending || self.transition_pending || self.decision.is_some();
        let mut rows = div().flex().flex_col();
        let mut empty = true;
        for section in self.sections.entries().iter().filter(|section| {
            heading_matches(&section.heading, self.settings.max_outline_depth, &filter)
        }) {
            empty = false;
            let heading = &section.heading;
            let range = heading.byte_range.clone();
            let start = range.start;
            let selected = self.outline.selected
                == Some(Selection {
                    source: stamp.source,
                    start: range.start,
                });
            let mount = self.mount.clone();
            let row = div()
                .flex()
                .items_start()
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
                .child(
                    Button::new(("note-outline-heading", range.start as u64))
                        .label(heading.title.clone())
                        .accessibility_label(format!("Heading {}", heading.title))
                        .small()
                        .ghost()
                        .selected(selected)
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
                );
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
        let pane = div()
            .id("note-outline")
            .track_focus(&self.outline.pane_focus)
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
                    .child(self.render_outline_width(stamp, blocked, cx)),
            )
            .child(filter)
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
        HeadingPress, PendingHeading, Stamp, bounded_width, heading_caret, heading_matches,
        navigation_current, source_caret_for_heading,
    };
    use gpui_kit::{MouseButton, MouseDownEvent, WindowId, point, px};
    use multi_launcher::{notes_markdown::sections::analyze_sections, settings::NoteViewMode};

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
