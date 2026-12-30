//! Date and size controls for the retained File Search filter draft.
use super::*;
use gpui_kit::component::radio::RadioGroup;
use multi_launcher::file_search::{
    model::SearchRequest,
    predicate::{DateMode, MetadataPreferences, ResolvedMetadata, SizeMode, SizeUnit},
    request::{RequestError, RequestInput, build_semantic_request},
};
use serde_json::{Map, Value};

pub(super) fn build_submitted_request(
    input: &RequestInput<'_>,
    metadata: ResolvedMetadata,
) -> Result<SearchRequest, RequestError> {
    let mut request = build_semantic_request(input)?;
    request.metadata = metadata;
    Ok(request)
}

const DATES: [(DateMode, &str); 7] = [
    (DateMode::Any, "Any"),
    (DateMode::Today, "Today (local calendar)"),
    (DateMode::Yesterday, "Yesterday (local calendar)"),
    (DateMode::Last24Hours, "Last 24 Hours (rolling)"),
    (DateMode::Last7Days, "Last 7 Days (rolling)"),
    (DateMode::Last30Days, "Last 30 Days (rolling)"),
    (DateMode::Custom, "Custom Range (inclusive local dates)"),
];
const SIZES: [(SizeMode, &str); 5] = [
    (SizeMode::Any, "Any"),
    (SizeMode::Empty, "Empty (0 bytes)"),
    (SizeMode::SmallerThan, "Smaller Than (exclusive)"),
    (SizeMode::LargerThan, "Larger Than (exclusive)"),
    (SizeMode::Between, "Between (inclusive)"),
];
const UNITS: [(SizeUnit, &str); 7] = [
    (SizeUnit::B, "B"),
    (SizeUnit::KB, "KB"),
    (SizeUnit::MB, "MB"),
    (SizeUnit::GB, "GB"),
    (SizeUnit::KiB, "KiB"),
    (SizeUnit::MiB, "MiB"),
    (SizeUnit::GiB, "GiB"),
];

#[derive(Clone, Copy)]
pub(super) enum TextField {
    DateStart,
    DateEnd,
    SizeLower,
    SizeUpper,
}

impl TextField {
    pub(super) const ALL: [Self; 4] = [
        Self::DateStart,
        Self::DateEnd,
        Self::SizeLower,
        Self::SizeUpper,
    ];

    pub(super) fn text(self, draft: &MetadataPreferences) -> &str {
        match self {
            Self::DateStart => &draft.date.start,
            Self::DateEnd => &draft.date.end,
            Self::SizeLower => &draft.size.lower,
            Self::SizeUpper => &draft.size.upper,
        }
    }

    pub(super) fn text_mut(self, draft: &mut MetadataPreferences) -> &mut String {
        match self {
            Self::DateStart => &mut draft.date.start,
            Self::DateEnd => &mut draft.date.end,
            Self::SizeLower => &mut draft.size.lower,
            Self::SizeUpper => &mut draft.size.upper,
        }
    }

    pub(super) fn character_limit(self) -> usize {
        match self {
            Self::DateStart | Self::DateEnd => 32,
            Self::SizeLower | Self::SizeUpper => 65,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::DateStart => "file-search-date-start",
            Self::DateEnd => "file-search-date-end",
            Self::SizeLower => "file-search-size-lower",
            Self::SizeUpper => "file-search-size-upper",
        }
    }
}

pub(super) fn write_record(
    metadata: &mut Map<String, Value>,
    key: &str,
    record: &impl serde::Serialize,
) -> anyhow::Result<()> {
    let record = serde_json::to_value(record)?;
    let fields = record.as_object().expect("typed metadata record");
    let current = metadata
        .entry(key.to_owned())
        .or_insert_with(|| serde_json::json!({}));
    let current = current.as_object_mut().expect("validated metadata record");
    current.extend(fields.clone());
    Ok(())
}

fn short(text: &str) -> String {
    let mut chars = text.chars().filter(|ch| !ch.is_control());
    let mut visible: String = chars.by_ref().take(24).collect();
    if chars.next().is_some() {
        visible.push('…');
    }
    visible
}

fn summaries(draft: &MetadataPreferences) -> [String; 2] {
    let date = &draft.date;
    let date_text = match date.mode {
        DateMode::Any => "Any".into(),
        DateMode::Today => "Today".into(),
        DateMode::Yesterday => "Yesterday".into(),
        DateMode::Last24Hours => "Last 24 hours (rolling)".into(),
        DateMode::Last7Days => "Last 7 days (rolling)".into(),
        DateMode::Last30Days => "Last 30 days (rolling)".into(),
        DateMode::Custom => format!("{}–{}", short(&date.start), short(&date.end)),
    };
    let size = &draft.size;
    let size_text = match size.mode {
        SizeMode::Any => "Any".into(),
        SizeMode::Empty => "Empty".into(),
        SizeMode::SmallerThan => format!("< {} {:?}", short(&size.upper), size.unit),
        SizeMode::LargerThan => format!("> {} {:?}", short(&size.lower), size.unit),
        SizeMode::Between => format!(
            "{}–{} {:?}",
            short(&size.lower),
            short(&size.upper),
            size.unit
        ),
    };
    [
        format!("Date Modified: {date_text}"),
        format!("File Size: {size_text}"),
    ]
}

fn validate_size(
    draft: &MetadataPreferences,
    kind: SearchKind,
    cap: u64,
) -> Result<Option<String>, String> {
    if kind == SearchKind::Content {
        draft.size.content_warning(cap.max(1))
    } else {
        draft.size.resolve_draft().map(|_| None)
    }
}

#[derive(Clone, Copy)]
enum Clear {
    Date,
    Size,
    Both,
}
impl Clear {
    fn applies(self, field: TextField) -> bool {
        match self {
            Self::Date => matches!(field, TextField::DateStart | TextField::DateEnd),
            Self::Size => matches!(field, TextField::SizeLower | TextField::SizeUpper),
            Self::Both => true,
        }
    }
}

impl FileSearchView {
    pub(super) fn metadata_error_for(&self, kind: SearchKind) -> Option<String> {
        let draft = &self.request_filters.draft.metadata;
        draft
            .date
            .validate_draft()
            .err()
            .map(|message| format!("Date Modified: {message}"))
            .or_else(|| {
                validate_size(
                    draft,
                    kind,
                    self.settings.max_content_search_file_size_bytes,
                )
                .err()
                .map(|message| format!("File Size: {message}"))
            })
    }

    pub(super) fn metadata_allows_search(
        &mut self,
        kind: SearchKind,
        cx: &mut Context<Self>,
    ) -> bool {
        let error = self.metadata_error_for(kind);
        let allowed = error.is_none();
        self.request_filters.metadata_submission_error = error;
        if !allowed {
            cx.notify();
        }
        allowed
    }

    fn metadata_gesture(
        &mut self,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.request_filters.loaded
            && self.form_gesture_current(mount, window, cx)
            && self.settle_request_filter_inputs(cx)
    }

    fn clear_metadata(&mut self, clear: Clear, window: &mut Window, cx: &mut Context<Self>) {
        let mut desired = self.request_filters.draft.clone();
        match clear {
            Clear::Date => desired.metadata.date = Default::default(),
            Clear::Size => desired.metadata.size = Default::default(),
            Clear::Both => desired.metadata = Default::default(),
        }
        self.author_request_filters(desired, cx);
        for field in TextField::ALL
            .into_iter()
            .filter(|field| clear.applies(*field))
        {
            if let Some(input) = self.metadata_input(field).cloned() {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
    }

    #[inline(never)]
    fn clear_metadata_button(
        &self,
        id: &'static str,
        label: &'static str,
        clear: Clear,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount_receipt.clone();
        let painted = self.request_filters.draft.metadata.clone();
        self.jump_button(Button::new(id)
            .label(label)
            .small()
            .tab_stop(true)
            .disabled(!self.request_filters.loaded || self.rehosting || self.form.picker_pending)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.metadata_gesture(&mount, window, cx)
                    && view.request_filters.draft.metadata == painted
                {
                    view.clear_metadata(clear, window, cx);
                }
            })), id, label, self.request_filters.loaded, cx)
            .into_any_element()
    }

    #[inline(never)]
    pub(super) fn render_metadata_summary(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = &self.request_filters.draft.metadata;
        let [date, size] = summaries(draft);
        let mut summary = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0))
            .child(Label::new(date).id("file-search-date-summary").text_sm());
        if draft.date != Default::default() {
            summary = summary.child(self.clear_metadata_button(
                "file-search-clear-date",
                "Clear date",
                Clear::Date,
                cx,
            ));
        }
        summary = summary.child(Label::new(size).id("file-search-size-summary").text_sm());
        if draft.size != Default::default() {
            summary = summary.child(self.clear_metadata_button(
                "file-search-clear-size",
                "Clear size",
                Clear::Size,
                cx,
            ));
        }
        if *draft != MetadataPreferences::default() {
            summary = summary.child(self.clear_metadata_button(
                "file-search-clear-metadata",
                "Clear date and size",
                Clear::Both,
                cx,
            ));
        }
        let palette = appearance::current(cx).palette;
        let active = draft.date.mode != DateMode::Any || draft.size.mode != SizeMode::Any;
        let date_error = draft.date.validate_draft().err();
        let size = validate_size(
            draft,
            self.kind,
            self.settings.max_content_search_file_size_bytes,
        );
        let other_mode_error = self
            .request_filters
            .metadata_submission_error
            .clone()
            .filter(|error| self.metadata_error_for(self.kind).as_ref() != Some(error));
        div().flex().flex_col().gap(px(4.0)).child(summary)
            .when_some(date_error, |panel, message| panel.child(
                Label::new(format!("Date Modified: {message}")).id("file-search-date-error")
                    .text_sm().text_color(appearance::to_hsla(palette.error))))
            .when_some(size.as_ref().err(), |panel, message| panel.child(
                Label::new(format!("File Size: {message}")).id("file-search-size-error")
                    .text_sm().text_color(appearance::to_hsla(palette.error))))
            .when_some(other_mode_error, |panel, error| panel.child(
                Label::new(error).id("file-search-metadata-submit-error").text_sm().text_color(appearance::to_hsla(palette.error))))
            .when_some(size.ok().flatten(), |panel, warning| panel.child(
                Label::new(warning).id("file-search-size-warning").text_sm().text_color(appearance::to_hsla(palette.warning))))
            .when(active && self.kind == SearchKind::Filename, |panel| panel.child(
                Label::new("When Everything would otherwise be used, metadata filters switch to filesystem-backed WalkDir; this may be slower.")
                    .id("file-search-metadata-backend-hint").text_sm()))
            .into_any_element()
    }

    #[inline(never)]
    pub(super) fn render_metadata_sections(&self, cx: &mut Context<Self>) -> AnyElement {
        div().flex().flex_col().gap(px(4.0))
            .child(self.form_section(self.render_date_section(cx), cx))
            .child(self.form_section(self.render_size_section(cx), cx))
            .child(Label::new("When Everything would otherwise be used, date or size filters use filesystem-backed WalkDir instead; this may be slower. Content reads retain their independent size limit.")
                .id("file-search-metadata-expanded-hint").text_sm())
            .into_any_element()
    }

    fn metadata_disclosure(&self, date: bool, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount_receipt.clone();
        let (id, name, expanded) = if date {
            (
                "file-search-date-disclosure",
                "Date Modified",
                self.request_filters.date_open,
            )
        } else {
            (
                "file-search-size-disclosure",
                "File Size",
                self.request_filters.size_open,
            )
        };
        let label = format!("{} {name}", if expanded { "▾" } else { "▸" });
        self.jump_button(Button::new(id)
            .label(label)
            .accessibility_label(name)
            .small()
            .ghost()
            .self_start()
            .tab_stop(true)
            .disabled(self.rehosting || self.form.picker_pending)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.mode_preferences.filters_expanded()
                    && view.metadata_gesture(&mount, window, cx)
                {
                    let open = if date {
                        &mut view.request_filters.date_open
                    } else {
                        &mut view.request_filters.size_open
                    };
                    if *open == expanded {
                        *open = !expanded;
                        cx.notify();
                    }
                }
            })), id, name, true, cx)
            .into_any_element()
    }

    #[inline(never)]
    fn render_date_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let header = self.metadata_disclosure(true, cx);
        if !self.request_filters.date_open {
            return header;
        }
        let date = self.request_filters.draft.metadata.date.mode;
        let mount = self.mount_receipt.clone();
        let controls = RadioGroup::vertical("file-search-date-options")
            .selected_index(DATES.iter().position(|(value, _)| *value == date))
            .children(DATES.iter().map(|(_, label)| *label))
            .disabled(self.rehosting || self.form.picker_pending)
            .on_change(cx.listener(move |view, index, window, cx| {
                if view.mode_preferences.filters_expanded()
                    && view.request_filters.date_open
                    && view.request_filters.draft.metadata.date.mode == date
                    && let Some((value, _)) = DATES.get(*index)
                    && view.metadata_gesture(&mount, window, cx)
                {
                    let mut desired = view.request_filters.draft.clone();
                    desired.metadata.date.mode = *value;
                    view.author_request_filters(desired, cx);
                }
            }));
        div().flex().flex_col().gap(px(4.0)).child(header).child(
            div().flex().flex_col().gap(px(4.0)).pl(px(14.0)).child(controls)
                .when(date == DateMode::Custom, |fields| fields.child(
                    div().flex().flex_wrap().items_center().gap(px(6.0))
                        .children(self.metadata_text(TextField::DateStart, "Start (YYYY-MM-DD)", 110.0, cx))
                        .children(self.metadata_text(TextField::DateEnd, "End (YYYY-MM-DD)", 110.0, cx))))
                .child(Label::new("Calendar dates use the local timezone. Rolling windows end at the instant Search is pressed.").text_sm())
        ).into_any_element()
    }

    #[inline(never)]
    fn render_size_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let header = self.metadata_disclosure(false, cx);
        if !self.request_filters.size_open {
            return header;
        }
        let size = &self.request_filters.draft.metadata.size;
        let mode = size.mode;
        let mount = self.mount_receipt.clone();
        let controls = RadioGroup::vertical("file-search-size-options")
            .selected_index(SIZES.iter().position(|(value, _)| *value == mode))
            .children(SIZES.iter().map(|(_, label)| *label))
            .disabled(self.rehosting || self.form.picker_pending)
            .on_change(cx.listener(move |view, index, window, cx| {
                if view.mode_preferences.filters_expanded()
                    && view.request_filters.size_open
                    && view.request_filters.draft.metadata.size.mode == mode
                    && let Some((value, _)) = SIZES.get(*index)
                    && view.metadata_gesture(&mount, window, cx)
                {
                    let mut desired = view.request_filters.draft.clone();
                    desired.metadata.size.mode = *value;
                    view.author_request_filters(desired, cx);
                }
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .pl(px(14.0))
                    .child(controls)
                    .when(
                        matches!(
                            mode,
                            SizeMode::SmallerThan | SizeMode::LargerThan | SizeMode::Between
                        ),
                        |group| group.child(self.render_size_bounds(mode, size.unit, cx)),
                    ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn render_size_bounds(
        &self,
        mode: SizeMode,
        unit: SizeUnit,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount_receipt.clone();
        let units = RadioGroup::horizontal("file-search-size-unit")
            .selected_index(UNITS.iter().position(|(value, _)| *value == unit))
            .children(UNITS.iter().map(|(_, label)| *label))
            .disabled(self.rehosting || self.form.picker_pending)
            .on_change(cx.listener(move |view, index, window, cx| {
                let current = &view.request_filters.draft.metadata.size;
                if view.mode_preferences.filters_expanded()
                    && view.request_filters.size_open
                    && current.mode == mode
                    && current.unit == unit
                    && let Some((value, _)) = UNITS.get(*index)
                    && view.metadata_gesture(&mount, window, cx)
                {
                    let mut desired = view.request_filters.draft.clone();
                    desired.metadata.size.unit = *value;
                    view.author_request_filters(desired, cx);
                }
            }));
        let mut fields = div().flex().flex_wrap().items_center().gap(px(6.0));
        if matches!(mode, SizeMode::LargerThan | SizeMode::Between) {
            let label = if mode == SizeMode::Between {
                "Minimum"
            } else {
                "Larger than"
            };
            fields = fields.children(self.metadata_text(TextField::SizeLower, label, 90.0, cx));
        }
        if matches!(mode, SizeMode::SmallerThan | SizeMode::Between) {
            let label = if mode == SizeMode::Between {
                "Maximum"
            } else {
                "Smaller than"
            };
            fields = fields.children(self.metadata_text(TextField::SizeUpper, label, 90.0, cx));
        }
        div().flex().flex_col().gap(px(4.0)).child(fields)
            .child(div().flex().flex_wrap().items_center().gap(px(6.0)).child(Label::new("Unit")).child(units))
            .child(Label::new("KB/MB/GB use powers of 1000; KiB/MiB/GiB use powers of 1024. Fractional bytes are not accepted.").text_sm())
            .into_any_element()
    }

    fn metadata_text(
        &self,
        field: TextField,
        label: &'static str,
        width: f32,
        cx: &App,
    ) -> Option<AnyElement> {
        let input = self.metadata_input(field)?;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(Label::new(label).id(field.id()))
                .child(
                    self.jump_input(Input::new(input)
                        .aria_label(label)
                        .small()
                        .h(px(24.0))
                        .w(px(width))
                        .readonly(self.rehosting || self.form.picker_pending), field.id(), label, input, true, cx),
                )
                .into_any_element(),
        )
    }
}
