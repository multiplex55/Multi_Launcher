//! The stock Notes Recent card shares the dashboard's off-thread note projection.
use super::*;

pub(super) fn unique_slugs(notes: &[Note]) -> std::collections::HashSet<String> {
    let mut counts = HashMap::new();
    for note in notes {
        *counts.entry(note.slug.as_str()).or_insert(0usize) += 1;
    }
    counts.into_iter().filter_map(|(slug, count)| {
        (count == 1 && !slug.trim().is_empty()).then(|| slug.to_owned())
    }).collect()
}

impl RootWindow {
    pub(super) fn dashboard_notes_recent_tile(
        &self, slot: &Slot, config: &NotesRecentConfig, generation: u64,
        epoch: u64, revision: u64, cx: &mut Context<Self>,
    ) -> AnyElement {
        let heading = match &slot.identity {
            SlotIdentity::Id { id, .. } => id.as_str(),
            SlotIdentity::Position { widget, .. } => widget.as_str(),
        };
        let mut tile = div().flex().flex_col().gap_1().min_w(px(0.0))
            .child(Label::new(heading.to_owned()));
        let Some(notes) = self.dashboard_ui.recent_notes.as_ref().filter(|notes| {
            notes.layout == generation && notes.request == self.dashboard_ui.recent_notes_request
        }) else {
            return tile.child(Label::new("Loading notes…")).into_any_element();
        };
        let rows = match &notes.rows {
            Ok(rows) => rows.get(&slot.identity).map(Vec::as_slice).unwrap_or_default(),
            Err(error) => return tile.child(Label::new(format!("Could not load notes: {error}"))).into_any_element(),
        };
        if rows.is_empty() {
            return tile.child(Label::new("No notes found.")).into_any_element();
        }
        for (index, row) in rows.iter().enumerate() {
            let origin = RecentNoteOrigin {
                slot: slot.identity.clone(), layout: generation, version: notes.version,
                request: notes.request, epoch, revision, index, mode: NoteOpenMode::Panel,
                note: row.note.clone(),
            };
            let enabled = notes.unique_slugs.contains(&row.note.slug);
            let label = row.title.clone();
            tile = tile.child(div().id(SharedString::from(format!("dashboard-notes-recent-{index}")))
                .flex().flex_col().min_w(px(0.0)).items_start()
                .child(Button::new("dashboard-notes-recent-open").small().label(label.clone())
                    .accessibility_label(label).tab_stop(enabled).disabled(!enabled)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if window.has_active_dialog(cx) || window.has_active_prompt()
                            || !root.dashboard_recent_note_current(&origin, &origin.note, origin.version, window, cx)
                        { return; }
                        // Stock Note Open skips history and usage bookkeeping.
                        root.open_checked_note((*origin.note).clone(), origin.version,
                            note_editor::OpenOrigin::Dashboard { source: origin.clone() }, window, cx);
                    })))
                .children(config.show_snippet.then(|| Label::new(row.snippet.clone()).text_size(px(12.0))))
                .children((config.show_tags && !row.note.tags.is_empty()).then(|| {
                    Label::new(format!("#{}", row.note.tags.join(" #"))).text_size(px(12.0))
                })));
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(slug: &str, title: &str) -> Note {
        Note { title: title.into(), path: format!("{title}.md").into(), content: "# Header\nAlias: Alias\n Body ".into(),
            tags: vec!["tag".into()], links: Vec::new(), slug: slug.into(), alias: None,
            aliases: Vec::new(), entity_refs: Vec::new() }
    }

    #[::core::prelude::v1::test]
    fn stock_defaults_order_display_and_count_share_projection() {
        let config: NotesRecentConfig = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(config.count, 5);
        assert!(config.show_snippet && config.show_tags);
        let notes = vec![(Arc::new(note("a", "A")), 1), (Arc::new(note("b", "B")), 2),
            (Arc::new(note("c", "C")), 2)];
        let rows = project_recent_notes(&RecentNotesConfig { count: 2, ..Default::default() }, &notes);
        assert_eq!(rows.iter().map(|row| row.note.slug.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!(rows[0].snippet, "Body");
        assert_eq!(rows[0].note.tags, ["tag"]);
        assert!(project_recent_notes(&RecentNotesConfig { count: 0, ..Default::default() }, &notes).is_empty());
    }

    #[::core::prelude::v1::test]
    fn ambiguous_or_empty_slugs_cannot_open_even_when_outside_display_count() {
        let notes = vec![note("duplicate", "A"), note("duplicate", "B"), note("unique", "C"), note(" ", "D")];
        let unique = unique_slugs(&notes);
        assert_eq!(unique.len(), 1);
        assert!(unique.contains("unique"));
    }

    #[::core::prelude::v1::test]
    fn receipt_checks_exact_slot_row_stamp_and_unique_source() {
        let slot = SlotIdentity::Id { id: "recent".into(), widget: "notes_recent".into(), occurrence: 0 };
        let note = Arc::new(note("unique", "Title"));
        let snapshot = RecentNotesSnapshot {
            layout: 2, version: 3, request: 4,
            unique_slugs: std::collections::HashSet::from([note.slug.clone()]),
            rows: Ok(HashMap::from([(slot.clone(), vec![RecentNoteRow {
                note: note.clone(), title: note.title.clone(), snippet: "Body".into(),
            }])])),
        };
        let origin = RecentNoteOrigin { slot, layout: 2, version: 3, request: 4,
            epoch: 5, revision: 6, index: 0, mode: NoteOpenMode::Panel, note: note.clone() };
        assert!(matching_recent_note(&snapshot, &origin));
        for stale in [
            RecentNoteOrigin { layout: 1, ..origin.clone() },
            RecentNoteOrigin { version: 2, ..origin.clone() },
            RecentNoteOrigin { request: 3, ..origin.clone() },
            RecentNoteOrigin { index: 1, ..origin.clone() },
            RecentNoteOrigin { slot: SlotIdentity::Id { id: "recent".into(), widget: "notes_recent".into(), occurrence: 1 }, ..origin.clone() },
            RecentNoteOrigin { note: Arc::new(Note { content: "Changed".into(), ..(*note).clone() }), ..origin.clone() },
        ] {
            assert!(!matching_recent_note(&snapshot, &stale));
        }
        let ambiguous = RecentNotesSnapshot { unique_slugs: Default::default(), ..snapshot };
        assert!(!matching_recent_note(&ambiguous, &origin));
    }

    #[::core::prelude::v1::test]
    fn malformed_settings_are_detected_and_stock_flags_are_independent() {
        let config: NotesRecentConfig = serde_json::from_value(serde_json::json!({
            "count": 2, "show_snippet": false, "show_tags": true
        })).unwrap();
        assert_eq!(config.count, 2);
        assert!(!config.show_snippet && config.show_tags);
        assert!(serde_json::from_value::<NotesRecentConfig>(serde_json::json!({"count": "bad"})).is_err());
    }
}
