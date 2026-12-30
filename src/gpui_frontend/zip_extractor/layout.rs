use super::*;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::archive::extract::{entry_support_label, format_bytes, plan_issue_label};

const ASCII_OUTPUT_CHARACTER_WIDTH: f32 = 14.0;
const NON_ASCII_OUTPUT_CHARACTER_WIDTH: f32 = 26.0;
const OUTPUT_ROW_PADDING_WIDTH: f32 = 16.0;

fn issue_scroll_offset(key: &str, offset: Pixels, limit: Pixels) -> Option<Pixels> {
    let y = match key {
        "down" => offset - px(24.0), "up" => offset + px(24.0),
        "pagedown" => offset - px(140.0), "pageup" => offset + px(140.0),
        "home" => px(0.0), "end" => -limit,
        _ => return None,
    };
    Some(y.clamp(-limit, px(0.0)))
}

pub(super) fn planned_output_label(output: &multi_launcher::archive::PlannedOutput) -> String {
    let suffix = if output.kind() == EntryKind::Directory {
        "/"
    } else {
        ""
    };
    format!("{}{suffix}", output.path().as_str())
}

pub(super) fn preview_output_content_width(
    outputs: &[multi_launcher::archive::PlannedOutput],
) -> Pixels {
    let width = outputs
        .iter()
        .map(|output| {
            output
                .path()
                .as_str()
                .chars()
                .map(|character| {
                    if character.is_ascii() {
                        ASCII_OUTPUT_CHARACTER_WIDTH
                    } else {
                        NON_ASCII_OUTPUT_CHARACTER_WIDTH
                    }
                })
                .sum::<f32>()
                + if output.kind() == EntryKind::Directory {
                    ASCII_OUTPUT_CHARACTER_WIDTH
                } else {
                    0.0
                }
        })
        .fold(0.0_f32, f32::max);
    px((width + OUTPUT_ROW_PADDING_WIDTH).max(360.0))
}

impl ZipExtractorView {
    fn row_selection(&mut self, snapshot: &ExtractSnapshot) -> (&Arc<HashSet<ArchiveEntryId>>, &Arc<HashSet<ArchiveEntryId>>) {
        let selection = self.selected_rows.get_or_insert_with(|| selected_rows(snapshot));
        if selection.revision != snapshot.revision {
            *selection = selected_rows(snapshot);
        }
        (&selection.entries, &selection.folders)
    }

    pub(super) fn control<F>(&self, id: &'static str, label: &'static str, disabled: bool, cx: &mut Context<Self>, run: F) -> AnyElement
    where F: Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static {
        let mount = self.mount.clone();
        let epoch = self.mode_epoch;
        let button = Button::new(id).label(label).small().disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() && mount.matches(&view.mount) && view.mode_epoch == epoch && view.current(window, cx) {
                    run(view, window, cx);
                }
            }));
        let button = match (id, self.mode) {
            ("zip-mode-extract", Mode::Extract) | ("zip-mode-create", Mode::Create) => button.primary(),
            _ => button,
        };
        let order = match id {
            "zip-rehost" => 0, "zip-mode-extract" => 1, "zip-mode-create" => 2,
            "zip-choose" | "zip-create-files" => 3, "zip-reload" | "zip-create-folder" => 4,
            "zip-select-all" | "zip-create-output" => 5, "zip-clear-selection" | "zip-create-validate" => 6,
            "zip-destination-choose" | "zip-create-start" => 7, "zip-create-cancel" => 8,
            "zip-sort" => 10, "zip-confirm-extract" => 13, "zip-preview" => 14, "zip-cancel" => 15,
            _ => 16,
        };
        self.jump.button(button, id, label, order, !disabled, cx)
    }

    fn render_catalog(
        &mut self,
        snapshot: &ExtractSnapshot,
        catalog: Arc<ArchiveCatalog>,
        visible: Arc<Vec<usize>>,
        disabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (entries, folders) = self.row_selection(snapshot);
        let entries = entries.clone();
        let folders = folders.clone();
        let mount = self.mount.clone();
        let view = cx.weak_entity();
        let revision = snapshot.revision;
        let epoch = self.mode_epoch;
        let paint = self.jump.clone();
        gpui_kit::uniform_list("zip-catalog-rows", visible.len(), move |range, _, app| {
            range.filter_map(|index| {
                let entry = catalog.entries().get(*visible.get(index)?)?;
                let id = entry.id();
                let ordinal = id.ordinal();
                let target = if entry.kind() == EntryKind::Directory && !entries.contains(&id) {
                    SelectionTarget::FolderSubtree(id)
                } else {
                    SelectionTarget::Entry(id)
                };
                let selected = match target {
                    SelectionTarget::Entry(id) => entries.contains(&id),
                    SelectionTarget::FolderSubtree(id) => folders.contains(&id),
                };
                let name = SharedString::from(entry.name().display_lossy().into_owned());
                let weak = view.clone();
                let mount = mount.clone();
                let checkbox = Checkbox::new(("zip-entry-choice", ordinal)).checked(selected).disabled(disabled)
                    .accessibility_label(SharedString::from(format!("Select archive entry {name}")))
                    .child(div().flex().min_w(px(0.0)).gap_2().items_center()
                        .child(crate::gpui_frontend::appearance::checkbox_indicator(selected, app))
                        .child(Label::new(name).id(("zip-entry-name", ordinal)).truncate()))
                    .on_change(move |state, _, window, app| {
                        let _ = weak.update(app, |view, cx| {
                            if !mount.is_current() || !mount.matches(&view.mount) || view.mode_epoch != epoch
                                || view.mode != Mode::Extract || view.busy() || !view.current(window, cx) { return; }
                            view.message = view.session.set_selected(revision, target, state == CheckboxState::Checked)
                                .err().map(str::to_owned);
                            cx.notify();
                        });
                    });
                let checkbox = paint.checkbox(checkbox, jump::entry_name(id), "Select archive entry", 20 + index as u64, disabled, app);
                Some(div().id(("zip-entry", ordinal)).h(px(30.0)).w_full().flex().items_center().gap_2()
                    .child(div().flex().flex_1().min_w(px(0.0)).child(checkbox))
                    .child(Label::new(format!("{} bytes", entry.uncompressed_size())).flex_shrink_0())
                    .child(Label::new(entry_support_label(entry)).truncate().max_w(px(260.0)))
                    .into_any_element())
            }).collect::<Vec<_>>()
        }).track_scroll(&self.catalog_scroll).w_full().h_full().into_any_element()
    }
}

fn selected_rows(snapshot: &ExtractSnapshot) -> SelectedRows {
    let mut entries = HashSet::new();
    let mut folders = HashSet::new();
    for target in snapshot.selection.iter() {
        match *target {
            SelectionTarget::Entry(id) => { entries.insert(id); }
            SelectionTarget::FolderSubtree(id) => { folders.insert(id); }
        }
    }
    SelectedRows { revision: snapshot.revision, entries: Arc::new(entries), folders: Arc::new(folders) }
}

impl ZipExtractorView {
    #[inline(never)]
    fn render_extract(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.session.snapshot();
        self.output_viewport.sync(snapshot.preview.as_ref());
        let busy = self.session.busy();
        let locked = self.rehosting || self.picker.is_some();
        let idle_controls_locked = locked || busy;
        let writing = snapshot.progress.is_some();
        if self.acknowledged.is_some_and(|acknowledged| {
            !snapshot.preview.as_ref().is_some_and(|preview| acknowledged.matches(preview.id))
        }) {
            self.acknowledged = None;
        }
        let inputs_here = window.window_handle().window_id() == self.input_host;
        let border = cx.theme().border;
        let revision = snapshot.revision;
        let mut body = div().id("zip-content").flex().flex_col().flex_1().min_h(px(0.0))
            .gap_1().overflow_y_scroll().track_scroll(&self.body_scroll)
            .child(Label::new("Choose a ZIP archive, select entries, and review the destination before extraction."))
            .child(div().flex().items_center().flex_wrap().gap_1()
                .child(self.control("zip-choose", "Choose ZIP…", idle_controls_locked, cx, |view, window, cx| view.choose(Picker::Archive, window, cx)))
                .when_some(self.source.as_ref(), |row, source| row.child(Label::new(source.display().to_string()).truncate().max_w(px(460.0))))
                .child(self.control("zip-reload", "Load / Reload selected ZIP", idle_controls_locked || self.source.is_none(), cx, |view, window, cx| {
                    if !view.busy() && let Some(path) = view.source.clone() { view.begin_open(path, window, cx); }
                })))
            .child(div().flex().gap_1()
                .child(self.control("zip-select-all", "Select All", idle_controls_locked || snapshot.catalog.is_none(), cx, move |view, _, cx| {
                    if view.busy() { return; }
                    view.message = view.session.select_all(revision).err().map(str::to_owned);
                    cx.notify();
                }))
                .child(self.control("zip-clear-selection", "Clear Selection", idle_controls_locked || snapshot.selection.is_empty(), cx, move |view, _, cx| {
                    if view.busy() { return; }
                    view.message = view.session.clear_selection(revision).err().map(str::to_owned);
                    cx.notify();
                })))
            .child(div().flex().items_center().flex_wrap().gap_1()
                .child(self.control("zip-destination-choose", "Choose destination…", idle_controls_locked, cx, |view, window, cx| view.choose(Picker::Destination, window, cx)))
                .when(inputs_here, |row| row.child(div().w(px(360.0)).max_w_full()
                    .child(self.jump.field(Input::new(&self.inputs.destination).aria_label("Destination folder").disabled(locked || writing),
                        "input/destination".into(), "Destination folder", 8, self.inputs.destination.focus_handle(cx), locked || writing, cx)))))
            .child(div().border_t_1().border_color(border))
            .when(inputs_here, |body| body.child(div().w(px(280.0)).max_w_full()
                .child(self.jump.field(Input::new(&self.inputs.filter).aria_label("Filter catalog names").disabled(locked),
                        "input/filter".into(), "Filter catalog names", 9, self.inputs.filter.focus_handle(cx), locked, cx))));
        let catalog_rows = snapshot.catalog.as_ref().map(|catalog| {
            let input = self.inputs.filter.read(cx).value();
            let budget = input.as_str().floor_char_boundary(MAX_FILTER_BYTES.min(input.len()));
            self.rows.update(catalog, &input.as_str()[..budget], self.sort_by_name)
        });
        let sort_label = if self.sort_by_name { "Sort: name" } else { "Sort: archive order" };
        if let (Some(catalog), Some(rows)) = (&snapshot.catalog, &catalog_rows) {
            body = body.child(div().flex().items_center().flex_wrap().gap_2()
                .child(Label::new(format!("{} catalog entries · {} visible · {} selected", catalog.entries().len(), rows.len(), snapshot.selection.len())))
                .child(self.control("zip-sort", sort_label, locked, cx, |view, _, cx| {
                    view.sort_by_name = !view.sort_by_name;
                    view.catalog_scroll.scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
                    cx.notify();
                })));
        }
        body = body.child(Label::new(snapshot.phase));
        for message in [&self.message, &self.presentation_error, &self.geometry_error].into_iter().flatten() {
            body = body.child(Label::new(message.clone()));
        }
        if let Some(failure) = snapshot.failure { body = body.child(Label::new(failure)); }
        if let Some(progress) = &snapshot.progress {
            let entry = progress.current_entry.map_or_else(String::new, |entry| format!(" · entry {}", entry.ordinal()));
            body = body.child(Label::new(format!("{}{entry} · {} files published · {} written",
                progress.phase, progress.published_count, format_bytes(progress.actual_bytes_written)))
                .id("zip-extract-progress"));
        }
        if let Some(issues) = &snapshot.plan_issues {
            let label = format!("Preview found {} issues", issues.issues().len().saturating_add(issues.omitted_issues()));
            let title = format!("{} {label}", if self.issue_viewport.expanded { "▾" } else { "▸" });
            let mount = self.mount.clone();
            let report = issues.clone();
            let generation = self.issue_viewport.generation;
            let epoch = self.mode_epoch;
            let toggle = Button::new("zip-preview-issue-toggle").label(title).small()
                .track_focus(&self.issue_viewport.toggle_focus).tab_stop(true).disabled(locked)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !mount.is_current() || !mount.matches(&view.mount) || view.mode != Mode::Extract
                        || view.mode_epoch != epoch || view.issue_viewport.generation != generation
                        || !view.issue_viewport.matches(view.session.snapshot().plan_issues.as_ref())
                        || !view.issue_viewport.report.as_ref().is_some_and(|current| Arc::ptr_eq(&report, current))
                        || !view.current(window, cx)
                    { return; }
                    if view.issue_viewport.expanded && view.issue_viewport.focus.is_focused(window) {
                        view.issue_viewport.toggle_focus.focus(window, cx);
                    }
                    view.issue_viewport.expanded = !view.issue_viewport.expanded;
                    view.issue_viewport.scroll.set_offset(point(px(0.0), px(0.0)));
                    cx.notify();
                }));
            let mut details = div().id("zip-preview-issues").flex().flex_col().flex_shrink_0()
                .child(self.jump.field(toggle, "issues-toggle".into(), &label, 17,
                    self.issue_viewport.toggle_focus.clone(), locked, cx));
            if self.issue_viewport.expanded {
                let pointer_mount = self.mount.clone();
                let keyboard_mount = self.mount.clone();
                let focus = self.issue_viewport.focus.clone();
                let scroll = self.issue_viewport.scroll.clone();
                let pointer_report = issues.clone();
                let keyboard_report = issues.clone();
                let mut rows = div().id("zip-preview-issue-list").key_context("ZipPreviewIssues")
                    .aria_label("ZIP preview issues").tab_stop(true).track_focus(&self.issue_viewport.focus)
                    .flex().flex_col().w_full().min_h(px(20.0)).max_h(px(160.0)).overflow_y_scroll()
                    .track_scroll(&self.issue_viewport.scroll)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |view, _, window, cx| {
                        if pointer_mount.is_current() && pointer_mount.matches(&view.mount)
                            && view.issue_viewport.generation == generation && view.issue_viewport.expanded
                            && view.issue_viewport.matches(view.session.snapshot().plan_issues.as_ref())
                            && view.issue_viewport.report.as_ref().is_some_and(|report| Arc::ptr_eq(report, &pointer_report))
                            && view.current(window, cx)
                        { view.issue_viewport.focus.focus(window, cx); }
                    }))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        if window.default_prevented() || !keyboard_mount.is_current() || !keyboard_mount.matches(&view.mount)
                            || view.mode != Mode::Extract || view.mode_epoch != epoch
                            || view.issue_viewport.generation != generation || !view.issue_viewport.expanded
                            || !view.issue_viewport.matches(view.session.snapshot().plan_issues.as_ref())
                            || !view.issue_viewport.report.as_ref().is_some_and(|report| Arc::ptr_eq(report, &keyboard_report))
                            || !focus.is_focused(window) || !view.current(window, cx)
                            || event.keystroke.modifiers != Modifiers::default()
                        { return; }
                        let offset = scroll.offset();
                        let limit = scroll.max_offset();
                        let Some(y) = issue_scroll_offset(event.keystroke.key.as_str(), offset.y, limit.y) else { return; };
                        scroll.set_offset(point(offset.x, y));
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }));
                for (index, issue) in issues.issues().iter().enumerate() {
                    let target = issue.entry.map_or_else(|| "Selection".to_owned(), |entry| format!("Entry {}", entry.ordinal()));
                    rows = rows.child(Label::new(format!("{target}: {}", plan_issue_label(issue.reason))).id(("zip-preview-issue", index)));
                }
                if issues.is_truncated() {
                    rows = rows.child(Label::new(format!("{} additional issues omitted", issues.omitted_issues())));
                }
                details = details.child(self.jump.field(rows, "issues".into(), "ZIP preview issues", 18,
                    self.issue_viewport.focus.clone(), false, cx));
            }
            body = body.child(details);
        }
        if let Some(preview) = &snapshot.preview {
            let preview_id = preview.id;
            let reviewed = self.acknowledged.is_some_and(|acknowledged| acknowledged.matches(preview_id));
            let mount = self.mount.clone();
            let epoch = self.mode_epoch;
            let weak = cx.weak_entity();
            let acknowledgement_label = "I reviewed this preview and destination";
            let acknowledge = Checkbox::new("zip-review-preview").accessibility_label(acknowledgement_label)
                .checked(reviewed).disabled(idle_controls_locked)
                .child(div().flex().items_center().gap_2().child(crate::gpui_frontend::appearance::checkbox_indicator(reviewed, cx))
                    .child(Label::new(acknowledgement_label)))
                .on_change(move |state, _, window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if mount.is_current() && mount.matches(&view.mount) && view.mode_epoch == epoch
                            && view.mode == Mode::Extract && view.current(window, cx) {
                            view.set_reviewed(preview_id, state == CheckboxState::Checked, cx);
                        }
                    });
                });
            let outputs = preview.outputs.clone();
            let output_width = self.output_viewport.content_width;
            let path_rows = gpui_kit::uniform_list("zip-preview-output-rows", outputs.len(), move |range, _, _| {
                range.filter_map(|index| {
                    let output = outputs.get(index)?;
                    Some(div().id(("zip-output", index)).h(px(20.0)).w_full().flex().items_center()
                        .child(Label::new(planned_output_label(output)).whitespace_nowrap().flex_shrink_0())
                        .into_any_element())
                }).collect::<Vec<_>>()
            }).track_scroll(&self.output_viewport.rows).w_full().min_w(output_width).h(px(140.0));
            let pointer_mount = self.mount.clone();
            let keyboard_mount = self.mount.clone();
            let output_focus = self.output_focus.clone();
            let output_scroll = self.output_viewport.horizontal.clone();
            let output_rows = self.output_viewport.rows.clone();
            let output_viewport = div().id("zip-preview-output").key_context("ZipPreviewOutput")
                .aria_label("Planned ZIP output paths").tab_stop(true).track_focus(&self.output_focus)
                .w_full().min_w(px(0.0)).h(px(140.0)).overflow_x_scroll()
                .track_scroll(&self.output_viewport.horizontal)
                .on_mouse_down(MouseButton::Left, cx.listener(move |view, _, window, cx| {
                    if pointer_mount.is_current() && pointer_mount.matches(&view.mount)
                        && view.output_viewport.preview_id == Some(preview_id)
                        && view.current(window, cx)
                    {
                        output_focus.focus(window, cx);
                    }
                }))
                .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    if window.default_prevented() || !keyboard_mount.is_current() || !keyboard_mount.matches(&view.mount)
                        || view.mode != Mode::Extract || view.mode_epoch != epoch
                        || view.output_viewport.preview_id != Some(preview_id)
                        || !view.output_focus.is_focused(window) || !view.current(window, cx)
                        || event.keystroke.modifiers != Modifiers::default()
                    {
                        return;
                    }
                    let delta = match event.keystroke.key.as_str() {
                        "down" => Some((px(0.0), px(-30.0))),
                        "up" => Some((px(0.0), px(30.0))),
                        "right" => Some((px(-40.0), px(0.0))),
                        "left" => Some((px(40.0), px(0.0))),
                        _ => None,
                    };
                    let Some((horizontal_delta, vertical_delta)) = delta else { return; };
                    let vertical = output_rows.0.borrow().base_handle.clone();
                    let vertical_offset = vertical.offset();
                    let vertical_limit = vertical.max_offset();
                    let next_vertical = point(
                        vertical_offset.x,
                        (vertical_offset.y + vertical_delta).clamp(-vertical_limit.y, px(0.0)),
                    );
                    let horizontal_offset = output_scroll.offset();
                    let horizontal_limit = output_scroll.max_offset();
                    let next_horizontal = point(
                        (horizontal_offset.x + horizontal_delta).clamp(-horizontal_limit.x, px(0.0)),
                        horizontal_offset.y,
                    );
                    let moved = next_vertical != vertical_offset || next_horizontal != horizontal_offset;
                    if moved {
                        vertical.set_offset(next_vertical);
                        output_scroll.set_offset(next_horizontal);
                        cx.notify();
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .child(path_rows);
            body = body.child(div().flex().flex_col().flex_shrink_0().border_t_1().border_color(border).pt_1()
                .child(Label::new("Preview").font_semibold())
                .child(Label::new(format!("{} outputs: {} files, {} folders", preview.outputs.len(), preview.file_count, preview.directory_count)))
                .child(Label::new(format!("Destination: {}", preview.destination_path.display())))
                .child(self.jump.field(output_viewport, "output".into(), "Planned ZIP output paths", 11, self.output_focus.clone(), false, cx))
                .child(Label::new(format!("Declared output: {} · actual limits: {} per file, {} total",
                    format_bytes(preview.declared_output_bytes), format_bytes(preview.captured_policy.max_actual_entry_output_bytes),
                    format_bytes(preview.captured_policy.max_actual_total_output_bytes))))
                .when(preview.captured_policy.no_overwrite, |preview| preview.child(Label::new("Existing files are left unchanged.")))
                .when(preview.requires_destination_confirmation, |preview| preview.child(Label::new("This destination requires explicit confirmation.")))
                .child(self.jump.checkbox(acknowledge, "review".into(), acknowledgement_label, 12, idle_controls_locked, cx))
                .child(div().flex().child(self.control("zip-confirm-extract", "Confirm and extract", idle_controls_locked || !reviewed,
                    cx, move |view, _, cx| view.begin_extract(preview_id, cx)))));
        }
        body = body.child(div().flex().flex_shrink_0().flex_wrap().gap_1().border_t_1().border_color(border).pt_1()
            .child(self.control("zip-preview", "Preview selection", idle_controls_locked || !snapshot.has_destination || snapshot.selection.is_empty(), cx, move |view, _, cx| {
                if !view.busy() { view.begin_preview(revision, cx); }
            }))
            .child(self.control("zip-cancel", "Cancel operation", locked || !busy, cx, |view, _, cx| {
                if view.session.busy() {
                    view.acknowledged = None;
                    view.session.cancel();
                    cx.notify();
                }
            }))
            .child(self.control("zip-close", "Close", locked, cx, |view, window, cx| view.close(window, cx))));
        if let Some(report) = &snapshot.report {
            body = body.child(div().id("zip-extract-report").flex().flex_col().flex_shrink_0().border_t_1().border_color(border).pt_1()
                .child(Label::new(report.status).font_semibold())
                .child(Label::new(format!("{} files published · {} not started · {} actual bytes written",
                    report.published_count, report.unstarted_count, format_bytes(report.actual_bytes_written))))
                .when(report.created_destination_root, |report| report.child(Label::new("The selected destination folder was created.")))
                .when_some(report.failure, |report, failure| report.child(Label::new(failure)))
                .when(report.provenance_warning, |report| report.child(Label::new("Extraction completed, but its history could not be recorded.")))
                .when(report.cleanup_failed, |report| report.child(Label::new("An incomplete staging file could not be cleaned up."))));
        }
        if let (Some(catalog), Some(visible)) = (snapshot.catalog.clone(), catalog_rows) {
            body = body.child(div().flex_grow(1.).flex_shrink_0().h(px(30.)).w_full()
                .child(self.render_catalog(&snapshot, catalog, visible, idle_controls_locked, cx)));
        }
        body.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn zip_issue_scroll_reaches_both_ends_and_ignores_other_keys() {
        assert_eq!(issue_scroll_offset("end", px(-10.0), px(1000.0)), Some(px(-1000.0)));
        assert_eq!(issue_scroll_offset("home", px(-10.0), px(1000.0)), Some(px(0.0)));
        assert_eq!(issue_scroll_offset("pagedown", px(-950.0), px(1000.0)), Some(px(-1000.0)));
        assert_eq!(issue_scroll_offset("up", px(-5.0), px(1000.0)), Some(px(0.0)));
        assert_eq!(issue_scroll_offset("down", px(0.0), px(1000.0)), Some(px(-24.0)));
        assert_eq!(issue_scroll_offset("enter", px(0.0), px(1000.0)), None);
    }
}

// Build the active mode after the outer window has finished constructing its controls.
#[derive(IntoElement)]
struct ModeBody {
    owner: WeakEntity<ZipExtractorView>,
}

impl RenderOnce for ModeBody {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.owner.update(app, |view, cx| {
            if !view.is_mounted_in(window.window_handle().window_id(), view.popout) {
                return Empty.into_any_element();
            }
            match view.mode {
                Mode::Extract => view.render_extract(window, cx),
                Mode::Create => view.render_create(cx),
            }
        }).unwrap_or_else(|_| Empty.into_any_element())
    }
}

impl Render for ZipExtractorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = self.rehosting || self.picker.is_some();
        self.issue_viewport.sync(self.session.snapshot().plan_issues.as_ref(), cx);
        let publisher = self.prepare_jump(cx);
        let mode_locked = locked || self.operation_busy();
        let extract_tab = self.control("zip-mode-extract", "Extract", mode_locked, cx, |view, _, cx| view.set_mode(Mode::Extract, cx));
        let create_tab = self.control("zip-mode-create", "Create", mode_locked, cx, |view, _, cx| view.set_mode(Mode::Create, cx));
        let mount = self.mount.clone();
        div().id("zip-extractor-pane").role(Role::Group).aria_label("ZIP Extractor").key_context("ZipExtractorPane")
            .track_focus(&self.focus).size_full().flex().flex_col().min_h(px(0.0)).min_w(px(0.0)).gap_2().p_2()
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if !window.default_prevented() && mount.is_current() && mount.matches(&view.mount)
                    && event.keystroke.key == "w" && event.keystroke.modifiers == (Modifiers { control: true, ..Modifiers::default() })
                    && view.owns_focus(window, cx) && view.current(window, cx)
                {
                    if !event.is_held { view.close(window, cx); }
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                if !view.owns_focus(window, cx) { return; }
                let latched = view.root.update(cx, |root, _| {
                    let was = root.pane_escape_latched;
                    root.pane_escape_latched = true;
                    was
                }).unwrap_or(true);
                if !latched { view.handle_escape(window, cx, false); }
                cx.stop_propagation();
            }))
            .child(div().flex().flex_shrink_0().child(self.control("zip-rehost", if self.popout { "Dock" } else { "Pop Out" },
                locked, cx, |view, window, cx| view.request_rehost(window, cx))))
            .child(div().flex().gap_1().flex_shrink_0().child(extract_tab).child(create_tab))
            .child(ModeBody { owner: cx.weak_entity() })
            .children(publisher)
    }
}
