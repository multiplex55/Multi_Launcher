//! Read-only Notes Graph cards share the watched note snapshot and graph engine.
use super::*;
use multi_launcher::graph::note_graph::{
    build_draw_primitives, LayoutConfig, NoteGraphEngine, NoteGraphFilter, RenderSurface,
};
use multi_launcher::dashboard::widgets::NotesGraphConfig;

struct Card {
    version: u64,
    limit: usize,
    engine: NoteGraphEngine,
    rows: Vec<Option<Arc<Note>>>,
    frames: usize,
}

#[derive(Default)]
pub(super) struct State {
    cards: HashMap<SlotIdentity, Card>,
}

fn unique_note_rows(notes: &[Note], engine: &NoteGraphEngine, limit: usize) -> Vec<Option<Arc<Note>>> {
    let mut by_slug: HashMap<&str, Option<&Note>> = HashMap::new();
    for note in notes {
        by_slug.entry(note.slug.as_str()).and_modify(|entry| *entry = None)
            .or_insert(Some(note));
    }
    engine.model.nodes.iter().take(limit).map(|node| {
        if node.id.trim().is_empty() { return None; }
        by_slug.get(node.id.as_str()).copied().flatten().map(|note| Arc::new(note.clone()))
    }).collect()
}

impl State {
    pub(super) fn clear(&mut self) { self.cards.clear(); }

    pub(super) fn sync(&mut self, layout: &Snapshot, notes: &[Note], version: u64) {
        let mut live = HashSet::new();
        for slot in &layout.slots {
            let Widget::NotesGraph { config, .. } = &slot.widget else { continue; };
            let limit = config.max_nodes.clamp(4, 64);
            live.insert(slot.identity.clone());
            let card = self.cards.entry(slot.identity.clone()).or_insert_with(|| Card {
                version, limit: 0, engine: NoteGraphEngine::default(), rows: Vec::new(), frames: 0,
            });
            // The shared engine preserves physics for surviving nodes on a
            // source rebuild. The limit only controls the displayed nodes.
            let rebuilt = card.engine.rebuild_if_needed(notes, version, &NoteGraphFilter {
                include_backlinks: true, ..Default::default()
            });
            if rebuilt || card.limit != limit {
                card.rows = unique_note_rows(notes, &card.engine, limit);
                card.version = version;
                card.limit = limit;
                card.frames = 120;
            }
        }
        self.cards.retain(|slot, _| live.contains(slot));
    }

    pub(super) fn needs_tick(&self) -> bool {
        self.cards.values().any(|card| card.frames > 0 && !card.engine.model.nodes.is_empty())
    }

    pub(super) fn step(&mut self) {
        for card in self.cards.values_mut().filter(|card| card.frames > 0) {
            card.engine.layout.step(&card.engine.model, LayoutConfig {
                iterations_per_frame: 1, ..Default::default()
            });
            card.frames -= 1;
        }
    }

    pub(super) fn matches(&self, origin: &RecentNoteOrigin) -> bool {
        self.cards.get(&origin.slot).is_some_and(|card| card.version == origin.version
            && card.rows.get(origin.index).and_then(Option::as_ref).is_some_and(|note| **note == *origin.note))
    }
}

impl RootWindow {
    pub(super) fn dashboard_notes_graph_tile(
        &self, slot: &Slot, generation: u64, epoch: u64, revision: u64, cx: &mut Context<Self>,
    ) -> AnyElement {
        let tile = div().flex().flex_col().gap_1().min_w(px(0.0))
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)));
        let Some(snapshot) = self.dashboard_ui.recent_notes.as_ref().filter(|snapshot| {
            snapshot.layout == generation && snapshot.request == self.dashboard_ui.recent_notes_request
        }) else { return tile.child(Label::new("Loading notes…")).into_any_element(); };
        if let Err(error) = &snapshot.rows {
            return tile.child(Label::new(format!("Could not load notes: {error}"))).into_any_element();
        }
        let Some(card) = self.dashboard_ui.notes_graph.cards.get(&slot.identity)
            .filter(|card| card.version == snapshot.version) else {
            return tile.into_any_element();
        };
        if card.engine.model.nodes.is_empty() {
            return tile.child(Label::new("No note links yet.")).into_any_element();
        }
        let primitives = build_draw_primitives(&card.engine.model, &card.engine.layout,
            RenderSurface::default(), card.limit);
        let canvas = gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
            let mut draw = primitives.clone();
            let offset = [bounds.size.width.as_f32() / 2., bounds.size.height.as_f32() / 2.];
            for node in &mut draw.nodes {
                node.screen[0] += offset[0]; node.screen[1] += offset[1];
            }
            for edge in &mut draw.edges {
                edge.from[0] += offset[0]; edge.from[1] += offset[1];
                edge.to[0] += offset[0]; edge.to[1] += offset[1];
            }
            super::super::note_graph::paint_graph(&draw, None, false, bounds, window, app);
        }).w_full().h(px(180.));
        let mut tile = tile.child(canvas);
        for (index, note) in card.rows.iter().enumerate() {
            let Some(note) = note else { continue; };
            let origin = RecentNoteOrigin {
                slot: slot.identity.clone(), layout: generation, version: snapshot.version,
                request: snapshot.request, epoch, revision, index, mode: NoteOpenMode::Panel,
                note: note.clone(),
            };
            let label = note.slug.clone();
            tile = tile.child(Button::new(SharedString::from(format!("dashboard-graph-note-{index}")))
                .small().label(label.clone()).accessibility_label(label)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if window.has_active_dialog(cx) || window.has_active_prompt()
                        || !root.dashboard_recent_note_current(&origin, &origin.note, origin.version, window, cx)
                    { return; }
                    root.open_checked_note((*origin.note).clone(), origin.version,
                        note_editor::OpenOrigin::Dashboard { source: origin.clone() }, window, cx);
                })));
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(slug: &str, title: &str, links: &[&str]) -> Note {
        Note {
            title: title.into(), path: format!("{title}.md").into(), content: String::new(),
            tags: Vec::new(), links: links.iter().map(|link| (*link).into()).collect(),
            slug: slug.into(), alias: None, aliases: Vec::new(), entity_refs: Vec::new(),
        }
    }

    fn layout(limit: usize) -> Snapshot {
        let identity = SlotIdentity::Id { id: "graph".into(), widget: "notes_graph".into(), occurrence: 0 };
        Snapshot {
            generation: 1,
            layout: DashboardLayout { config: Default::default(), slots: Vec::new(), warnings: Vec::new() },
            pinned_favorites: None,
            pinned_favorites_stamp: None,
            slots: vec![Slot {
                identity, widget: Widget::NotesGraph { config: NotesGraphConfig { max_nodes: limit }, valid: true },
                overflow: OverflowMode::Clip, row: 0, col: 0, col_span: 1, row_span: 1,
            }],
        }
    }

    #[::core::prelude::v1::test]
    fn graph_defaults_limits_backlinks_and_unique_rows() {
        let config: NotesGraphConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(config.max_nodes, 16);
        let notes = vec![note("a", "A", &["b"]), note("b", "B", &[]),
            note("duplicate", "First", &[]), note("duplicate", "Second", &[]), note(" ", "Empty", &[])];
        let before = notes.clone();
        let mut state = State::default();
        state.sync(&layout(1), &notes, 7);
        let card = state.cards.values().next().unwrap();
        assert_eq!(card.limit, 4);
        assert!(card.engine.model.edges.iter().any(|edge| edge.from == "b" && edge.to == "a"));
        assert!(card.rows.iter().any(Option::is_none));
        assert_eq!(notes, before);
        state.sync(&layout(100), &notes, 7);
        assert_eq!(state.cards.values().next().unwrap().limit, 64);
    }

    #[::core::prelude::v1::test]
    fn graph_retains_layout_until_version_or_config_changes_and_rejects_stale_rows() {
        let notes = vec![note("a", "A", &["b"]), note("b", "B", &[])];
        let layout = layout(16);
        let slot = layout.slots[0].identity.clone();
        let mut state = State::default();
        state.sync(&layout, &notes, 3);
        state.step();
        let saved_layout = state.cards[&slot].engine.layout.clone();
        state.sync(&layout, &notes, 3);
        assert_eq!(state.cards[&slot].engine.layout, saved_layout);
        assert_eq!(state.cards[&slot].frames, 119);
        let origin = RecentNoteOrigin {
            slot: slot.clone(), layout: 1, version: 3, request: 2, epoch: 4, revision: 5,
            index: 0, mode: NoteOpenMode::Panel, note: Arc::new(notes[0].clone()),
        };
        assert!(state.matches(&origin));
        assert!(!state.matches(&RecentNoteOrigin { version: 2, ..origin.clone() }));
        assert!(!state.matches(&RecentNoteOrigin { index: 1, ..origin.clone() }));
        state.sync(&layout, &notes, 4);
        assert!(!state.matches(&origin));
        assert_eq!(state.cards[&slot].frames, 120);
        state.sync(&super::tests::layout(8), &notes, 4);
        assert_eq!(state.cards[&slot].limit, 8);
        state.clear();
        assert!(!state.needs_tick());
    }

    #[::core::prelude::v1::test]
    fn graph_preserves_surviving_physics_across_limits_and_source_rebuilds() {
        let notes = vec![note("a", "A", &["b"]), note("b", "B", &[])];
        let layout = layout(16);
        let slot = layout.slots[0].identity.clone();
        let mut state = State::default();
        state.sync(&layout, &notes, 1);
        let physics = {
            let node = state.cards.get_mut(&slot).unwrap().engine.layout.nodes.get_mut("a").unwrap();
            node.position = [123.0, -45.0];
            node.velocity = [2.0, 3.0];
            node.pinned = true;
            *node
        };
        state.sync(&self::layout(4), &notes, 1);
        assert_eq!(state.cards[&slot].engine.layout.nodes["a"], physics);
        let changed = vec![note("a", "A changed", &["c"]), note("c", "C", &[])];
        state.sync(&self::layout(4), &changed, 2);
        let nodes = &state.cards[&slot].engine.layout.nodes;
        assert_eq!(nodes["a"], physics);
        assert!(!nodes.contains_key("b"));
        assert!(nodes.contains_key("c"));
    }
}
