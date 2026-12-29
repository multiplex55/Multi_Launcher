use super::*;
use crate::gpui_frontend::outline_moves::SiblingOrder;
use multi_launcher::note_ui_state;
use multi_launcher::notes_markdown::{
    MarkdownSection,
    sections::{analyze_sections, collapsed_section_key, is_main_title_section},
};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

const FOLD_CONTROL_WIDTH: f32 = 30.0;

fn heading_indent(level: u8) -> f32 {
    10.0 * f32::from(level.saturating_sub(1))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Receipt {
    revision: u64,
    presentation: u64,
    parse: usize,
    enabled: bool,
}

pub(super) struct Sections {
    path: PathBuf,
    entries: Vec<MarkdownSection>,
    siblings: SiblingOrder,
    collapsed: HashSet<String>,
    revision: u64,
    preview_receipt: Option<Receipt>,
    applied_mask: Option<AppliedMask>,
    reported_persistence_error: bool,
}

struct HeadingControl {
    key: String,
    label: String,
    collapsed: bool,
    indent: Pixels,
}

struct FoldTarget {
    body: Range<usize>,
    projected_body: Range<usize>,
    projected_heading: Range<usize>,
}

struct AppliedMask {
    receipt: Receipt,
    targets: Vec<FoldTarget>,
}

impl AppliedMask {
    fn from_projection(receipt: Receipt, targets: Vec<FoldTarget>, applied: bool) -> Option<Self> {
        (applied && !targets.is_empty()).then_some(Self { receipt, targets })
    }

    fn heading_for_match(&self, current: Receipt, range: &Range<usize>) -> Option<Range<usize>> {
        if self.receipt != current || !current.enabled || range.is_empty() { return None; }
        // Section ranges are in heading order and are disjoint or nested. A
        // hidden containing heading would itself be inside an earlier fold
        // that also covers the match, so the first one is the visible ancestor.
        self.targets.iter().find(|target| {
            target.body.start <= range.start && range.end <= target.body.end
        }).map(|target| target.projected_heading.clone())
    }
}

impl Sections {
    pub(super) fn entries(&self) -> &[MarkdownSection] { &self.entries }

    pub(super) fn siblings(&self) -> &SiblingOrder { &self.siblings }

    pub(super) fn is_collapsed(&self, slug: &str, section: &MarkdownSection) -> bool {
        self.collapsed.contains(&collapsed_section_key(slug, section))
    }

    pub(super) fn new(path: PathBuf, source: &str, slug: &str, persist: bool) -> (Self, Option<String>) {
        let (collapsed, warning) = if persist {
            match note_ui_state::load(&path) {
                Ok(state) => (state.collapsed_sections_for(slug), None),
                Err(error) => (HashSet::new(), Some(format!("Could not load Note section state: {error:#}"))),
            }
        } else { (HashSet::new(), None) };
        let entries = analyze_sections(source);
        let siblings = SiblingOrder::new(&entries);
        (Self {
            path,
            entries,
            siblings,
            collapsed,
            revision: 0,
            preview_receipt: None,
            applied_mask: None,
            reported_persistence_error: warning.is_some(),
        }, warning)
    }

    pub(super) fn update_projection(&mut self, source: Option<&str>) {
        if let Some(source) = source {
            self.entries = analyze_sections(source);
            self.siblings = SiblingOrder::new(&self.entries);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn clear_when_disabled(&mut self) {
        self.collapsed.clear();
        self.applied_mask = None;
        self.update_projection(None);
    }

    fn set_all(&mut self, note: &Note, collapsed: bool) {
        self.collapsed = if collapsed {
            self.entries.iter().filter(|section| !is_main_title_section(&note.title, section))
                .map(|section| collapsed_section_key(&note.slug, section)).collect()
        } else { HashSet::new() };
    }

    pub(super) fn rekey(&mut self, previous: &str, canonical: &str) {
        if previous == canonical { return; }
        self.collapsed = self.entries.iter()
            .filter(|section| self.collapsed.contains(&collapsed_section_key(previous, section)))
            .map(|section| collapsed_section_key(canonical, section))
            .collect();
        self.update_projection(None);
    }

    fn persist(&mut self, slug: &str) -> Option<String> {
        let saved = note_ui_state::update(&self.path, |state| {
            state.set_collapsed_sections(slug, self.collapsed.iter().cloned());
        });
        match saved {
            Err(error) if !self.reported_persistence_error => {
                self.reported_persistence_error = true;
                Some(format!("Could not save Note section state: {error:#}"))
            }
            _ => None,
        }
    }

    fn preview_sections(
        &self,
        note: &Note,
        source: &str,
        map: &image_upload::PreviewSourceMap,
        snapshot: &gpui_kit::base::text::RenderedText,
    ) -> (BTreeMap<usize, HeadingControl>, Vec<FoldTarget>) {
        let headings: Vec<_> = snapshot.source_root_heading_ranges().collect();
        let mut controls = BTreeMap::new();
        let mut hidden = Vec::new();
        let cap = preview_source(source).len();
        for section in &self.entries {
            let Some(projected) = map.project_section_range(source, section.heading.byte_range.clone()) else { continue; };
            let first = headings.partition_point(|heading| heading.start < projected.start);
            let Some(heading) = headings.get(first).filter(|heading| heading.end <= projected.end) else { continue; };
            let key = collapsed_section_key(&note.slug, section);
            let is_collapsed = self.collapsed.contains(&key);
            if is_collapsed && let Some(body) = map.project_section_range(source, section.body_byte_range.clone()) {
                hidden.push(FoldTarget {
                    body: section.body_byte_range.start..section.body_byte_range.end.min(cap),
                    projected_body: body,
                    projected_heading: heading.clone(),
                });
            }
            let action = if is_collapsed { "Expand" } else { "Collapse" };
            controls.insert(heading.start, HeadingControl {
                key,
                label: format!("{action} section {}", section.heading.title),
                collapsed: is_collapsed,
                indent: px(heading_indent(section.heading.level)),
            });
        }
        (controls, hidden)
    }
}

impl NoteEditor {
    pub(super) fn attached_heading_width(&self, maximum: f32, window: &mut Window, cx: &App) -> f32 {
        if self.mode == NoteViewMode::Edit
            || !self.settings.rich_preview_enabled()
            || !self.settings.collapsible_sections_enabled
        {
            return 0.0;
        }

        use gpui_kit::base::plot::label::measure_text_width;
        // Include the space beside the rendered heading and the Split divider
        // with its two gutters when reserving two equal-width panes.
        const HEADING_TRAILING_SPACE: f32 = 13.0;
        const SPLIT_DIVIDER_SPACE: f32 = 17.0;
        let panel_width = |heading| {
            let preview_width = heading + HEADING_TRAILING_SPACE;
            if self.mode == NoteViewMode::Split {
                2.0 * preview_width + SPLIT_DIVIDER_SPACE
            } else {
                preview_width
            }
        };
        let note_font = self.note_font_size(cx);
        let cap = preview_source(&self.preview_source).len();
        let mut widest = 0.0_f32;
        let mut hidden_until = 0;
        for section in self.sections.entries() {
            let heading = &section.heading;
            if heading.byte_range.end > cap {
                break;
            }
            if heading.byte_range.start < hidden_until {
                continue;
            }
            if self.sections.is_collapsed(&self.note.slug, section) {
                hidden_until = section.body_byte_range.end;
            }

            let title = SharedString::from(heading.title.clone());
            let text_width = measure_text_width(&title, note_heading_font_size(note_font, heading.level), window);
            widest = widest.max(text_width + heading_indent(heading.level) + FOLD_CONTROL_WIDTH + 4.0);
            if panel_width(widest) >= maximum {
                return maximum;
            }
        }
        panel_width(widest).min(maximum)
    }

    pub(super) fn section_projection_revision(&self) -> u64 { self.sections.revision }

    pub(super) fn collapsed_heading_for_match(&self, range: &Range<usize>, cx: &App) -> Option<Range<usize>> {
        self.sections.applied_mask.as_ref()?.heading_for_match(self.section_preview_receipt(cx), range)
    }

    fn section_preview_receipt(&self, cx: &App) -> Receipt {
        Receipt {
            revision: self.sections.revision,
            presentation: self.presentation_epoch,
            parse: self.preview.read(cx).committed_parse_revision(),
            enabled: self.settings.collapsible_sections_enabled && self.settings.rich_preview_enabled(),
        }
    }

    pub(super) fn sync_preview_sections(&mut self, cx: &mut Context<Self>) {
        let receipt = self.section_preview_receipt(cx);
        if self.sections.preview_receipt == Some(receipt) || !self.preview_ready { return; }
        let initial = self.preview.read(cx).rendered_text();
        if initial.source() != self.preview_projection.as_ref() { return; }
        let (controls, hidden) = if receipt.enabled {
            self.sections.preview_sections(&self.note, &self.preview_source, &self.preview_source_map, &initial)
        } else { (BTreeMap::new(), Vec::new()) };
        let owner = cx.entity().downgrade();
        let mount = self.mount.clone();
        let host = self.host.window_id();
        self.sections.preview_receipt = Some(receipt);
        let (changed, applied) = self.preview.update(cx, |preview, cx| {
            let bodies = hidden.iter().map(|target| target.projected_body.clone());
            if preview.set_hidden_source_blocks(&initial, bodies, cx).is_err() {
                let _ = preview.set_hidden_source_blocks(&initial, [], cx);
                preview.clear_source_heading_controls(cx);
                return (preview.rendered_text() != initial, false);
            }
            let visible = preview.rendered_text();
            if controls.is_empty() {
                preview.clear_source_heading_controls(cx);
            } else {
                let _ = preview.set_source_heading_controls(&visible, move |heading, _, _| {
                    let control = controls.get(&heading)?;
                    let owner = owner.clone();
                    let mount = mount.clone();
                    let key = control.key.clone();
                    let button = Button::new(SharedString::from(format!("note-fold-{heading}")))
                        .label(if control.collapsed { "▶" } else { "▼" })
                        .accessibility_label(control.label.clone())
                        .small()
                        .w(px(FOLD_CONTROL_WIDTH))
                        .h(px(22.))
                        .p_0()
                        .on_click(move |_, window, app| {
                            let _ = owner.update(app, |view, cx| {
                                if mount.matches(&view.mount) && mount.is_current()
                                    && host == window.window_handle().window_id()
                                    && view.sections.preview_receipt == Some(receipt)
                                    && view.section_preview_receipt(cx) == receipt
                                    && view.body.read(cx).value() == view.preview_source
                                    && view.mode != NoteViewMode::Edit
                                    && view.section_action_current(window, cx)
                                {
                                    if !view.sections.collapsed.remove(&key) { view.sections.collapsed.insert(key.clone()); }
                                    view.publish_section_change(cx);
                                }
                            });
                        });
                    Some((control.indent, button.into_any_element()))
                }, cx);
            }
            (visible != initial, true)
        });
        self.sections.applied_mask = AppliedMask::from_projection(receipt, hidden, applied);
        if changed {
            self.link_revision.fetch_add(1, Ordering::AcqRel);
            if self.markdown_menu.as_ref().is_some_and(|menu| menu.preview_image.is_some()) {
                self.markdown_menu = None;
            }
            self.clear_find_preview(cx);
        }
    }

    fn section_action_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.settings.collapsible_sections_enabled && !self.pending && self.decision.is_none()
            && self.current(window, cx)
    }

    fn publish_section_change(&mut self, cx: &mut Context<Self>) {
        self.sections.update_projection(None);
        self.sync_preview_sections(cx);
        self.sync_find_preview(cx);
        self.persist_section_state();
        cx.notify();
    }

    pub(super) fn persist_section_state(&mut self) {
        if self.settings.collapsed_sections_persist
            && matches!(&self.identity, Identity::Existing(slug) if slug == &self.note.slug)
            && let Some(message) = self.sections.persist(&self.note.slug)
        { self.message = Some(message); }
    }

    pub(super) fn has_folded_sections(&self) -> bool { !self.sections.collapsed.is_empty() }

    pub(super) fn render_section_controls(
        &self, mut toolbar: Div, frame: &mut details::DetailsFrame, cx: &mut Context<Self>,
    ) -> Div {
        if !self.settings.collapsible_sections_enabled || self.sections.entries.is_empty() { return toolbar; }
        let revision = self.sections.revision;
        toolbar = toolbar.child(toolbar_separator(cx));
        for (id, label, collapsed) in [
            ("note-sections-expand", "Expand all", false),
            ("note-sections-collapse", "Collapse all", true),
        ] {
            let button = toolbar_button(id).label(label).on_click(cx.listener(move |view, _, window, cx| {
                if revision == view.sections.revision && view.body.read(cx).value() == view.preview_source
                    && view.section_action_current(window, cx)
                {
                    view.sections.set_all(&view.note, collapsed);
                    view.publish_section_change(cx);
                }
            }));
            toolbar = toolbar.child(frame.toolbar(button, id, label, cx));
        }
        toolbar
    }
}

#[cfg(test)]
mod tests {
    use super::{AppliedMask, FoldTarget, Note, Receipt, Sections, collapsed_section_key};
    use multi_launcher::note_ui_state;
    use std::{collections::HashSet, path::PathBuf};

    fn note(slug: &str, source: &str) -> Note {
        Note {
            slug: slug.into(), title: "Project".into(), content: source.into(),
            path: PathBuf::from("project.md"), tags: Vec::new(),
            links: Vec::new(), alias: None, aliases: Vec::new(), entity_refs: Vec::new(),
        }
    }

    #[test]
    fn section_folds_skip_matching_title_and_keep_nested_keys_on_reopen() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("note_ui_state.json");
        let source = "# Project\n\n## Topic\n\n### Detail\n\nbody\n\n## Topic\n\nother body";
        let note = note("project", source);
        let (mut sections, error) = Sections::new(path.clone(), source, &note.slug, true);
        assert!(error.is_none());
        sections.set_all(&note, true);
        assert_eq!(sections.collapsed.len(), 3);
        let title = collapsed_section_key(&note.slug, &sections.entries[0]);
        let parent = collapsed_section_key(&note.slug, &sections.entries[1]);
        let child = collapsed_section_key(&note.slug, &sections.entries[2]);
        assert!(!sections.collapsed.contains(&title));
        assert!(sections.collapsed.remove(&parent));
        assert!(sections.collapsed.contains(&child));
        assert!(sections.collapsed.insert(title.clone()));
        assert!(sections.persist(&note.slug).is_none());
        let (reopened, _) = Sections::new(path.clone(), source, &note.slug, true);
        assert_eq!(reopened.collapsed, sections.collapsed);
        let (disabled, _) = Sections::new(path, source, &note.slug, false);
        assert!(disabled.collapsed.is_empty());
    }

    #[test]
    fn disabling_note_sections_clears_the_session_without_writing_saved_folds() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("note_ui_state.json");
        let source = "# Project\n\n## Topic\n\nbody";
        let canonical = note("project", source);
        let (mut sections, _) = Sections::new(path.clone(), source, &canonical.slug, true);
        sections.set_all(&canonical, true);
        assert!(sections.persist(&canonical.slug).is_none());
        let saved = std::fs::read(&path).unwrap();
        let receipt = Receipt { revision: sections.revision, presentation: 1, parse: 2, enabled: true };
        sections.applied_mask = AppliedMask::from_projection(receipt, vec![FoldTarget {
            body: 21..25, projected_body: 21..25, projected_heading: 11..19,
        }], true);
        sections.clear_when_disabled();
        assert!(sections.collapsed.is_empty());
        assert!(sections.applied_mask.is_none());
        assert_ne!(sections.revision, receipt.revision);
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        let (next_open, _) = Sections::new(path, source, &canonical.slug, true);
        assert_eq!(next_open.collapsed.len(), 1);
    }

    #[test]
    fn section_folds_rekey_only_current_sections_at_canonical_promotion() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("note_ui_state.json");
        let source = "# Project\n\n## Topic\n\nbody";
        let draft = note("draft", source);
        let (mut sections, _) = Sections::new(path.clone(), source, &draft.slug, false);
        sections.set_all(&draft, true);
        sections.collapsed.insert("other::topic::Topic::2".into());
        sections.rekey("draft", "project");
        assert_eq!(sections.collapsed, HashSet::from(["project::topic::Topic::2".into()]));
        assert!(sections.persist("project").is_none());
        let saved = note_ui_state::load(&path).unwrap();
        assert_eq!(saved.collapsed_sections_for("project"), sections.collapsed);
        assert!(saved.collapsed_sections_for("draft").is_empty());
    }

    #[test]
    fn collapsed_find_locates_outer_visible_ancestor_and_rejects_unapplied_ranges() {
        let current = Receipt { revision: 1, presentation: 2, parse: 3, enabled: true };
        let outer = || FoldTarget {
            body: 9..40, projected_body: 10..43, projected_heading: 0..8,
        };
        let inner = || FoldTarget {
            body: 22..40, projected_body: 25..43, projected_heading: 12..23,
        };
        assert!(AppliedMask::from_projection(current, vec![outer()], false).is_none());
        assert!(AppliedMask::from_projection(current, vec![], true).is_none());
        let both = AppliedMask::from_projection(current, vec![outer(), inner()], true).unwrap();
        assert_eq!(both.heading_for_match(current, &(25..29)), Some(0..8));
        assert_eq!(both.heading_for_match(current, &(39..42)), None);
        assert_eq!(both.heading_for_match(Receipt { revision: 2, ..current }, &(25..29)), None);
        assert_eq!(both.heading_for_match(Receipt { parse: 4, ..current }, &(25..29)), None);
        assert_eq!(both.heading_for_match(Receipt { presentation: 5, ..current }, &(25..29)), None);
        let inner = AppliedMask::from_projection(current, vec![inner()], true).unwrap();
        assert_eq!(inner.heading_for_match(current, &(25..29)), Some(12..23));
        assert_eq!(inner.heading_for_match(current, &(15..20)), None);
    }
}
