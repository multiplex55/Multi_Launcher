//! Visible-only Notes Tags projection and checked query dispatch.
use super::*;
use multi_launcher::dashboard::widgets::NotesTagsConfig;

type Rows = HashMap<SlotIdentity, Vec<(String, usize)>>;

#[derive(Default)]
pub(super) struct UiState {
    request: u64,
    target: Option<(u64, u64)>,
    rows: Option<Result<Rows, String>>,
}

impl UiState {
    pub(super) fn clear(&mut self) {
        if self.target.is_some() || self.rows.is_some() {
            self.request = self.request.wrapping_add(1);
            self.target = None;
            self.rows = None;
        }
    }
}

fn publish_current(
    visible: bool,
    request: u64,
    current_request: u64,
    target: (u64, u64),
    current_target: Option<(u64, u64)>,
) -> bool {
    visible && request == current_request && current_target == Some(target)
}

fn exact_slot(
    snapshot: &Snapshot,
    generation: u64,
    identity: &SlotIdentity,
    config: &NotesTagsConfig,
) -> bool {
    current_slot(snapshot, generation, identity)
        && snapshot.slots.iter().any(|slot| {
            &slot.identity == identity
                && matches!(&slot.widget, Widget::NotesTags(current)
            if current.count == config.count && current.show_counts == config.show_counts)
        })
}

fn matching_tag(
    state: &UiState,
    identity: &SlotIdentity,
    request: u64,
    tag: &str,
    target: (u64, u64),
) -> bool {
    state.request == request
        && state.target == Some(target)
        && state
            .rows
            .as_ref()
            .and_then(|rows| rows.as_ref().ok())
            .and_then(|rows| rows.get(identity))
            .is_some_and(|rows| rows.iter().any(|(current, _)| current == tag))
}

fn tag_query(tag: &str) -> String {
    format!("note list #{tag}")
}

impl RootWindow {
    fn notes_tags_visible(&self, cx: &App) -> bool {
        self.dashboard_body_owned(cx)
            && self.root_visibility.visible.load(Ordering::Acquire)
            && !self.restart_admission.is_fenced()
            && self.dashboard_source.snapshot().is_some_and(|layout| {
                layout
                    .slots
                    .iter()
                    .any(|slot| matches!(slot.widget, Widget::NotesTags(_)))
            })
    }

    fn notes_tags_target_current(&self, target: (u64, u64), cx: &App) -> bool {
        self.notes_tags_visible(cx)
            && note::note_version() == target.1
            && self
                .dashboard_source
                .snapshot()
                .is_some_and(|layout| layout.generation == target.0)
    }

    pub(in super::super) fn refresh_dashboard_notes_tags(
        &mut self,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.notes_tags_visible(cx) {
            self.dashboard_ui.notes_tags.clear();
            return;
        }
        self.ensure_notes_owner(cx);
        let Some(layout) = self.dashboard_source.snapshot() else {
            return;
        };
        let target = (layout.generation, note::note_version());
        if !force && self.dashboard_ui.notes_tags.target == Some(target) {
            return;
        }
        let configs: Vec<_> = layout
            .slots
            .iter()
            .filter_map(|slot| match &slot.widget {
                Widget::NotesTags(config) => Some((slot.identity.clone(), config.count)),
                _ => None,
            })
            .collect();
        let state = &mut self.dashboard_ui.notes_tags;
        state.request = state.request.wrapping_add(1);
        let request = state.request;
        state.target = Some(target);
        state.rows = None;
        let task = cx.background_executor().spawn(async move {
            let (version, notes) =
                note::note_cache_snapshot_with_version().map_err(|error| error.to_string())?;
            if version != target.1 {
                return Ok(None);
            }
            let rows = configs
                .into_iter()
                .map(|(identity, count)| {
                    let rows = multi_launcher::dashboard::widgets::project_notes_tags(
                        notes.iter().map(|note| note.tags.as_slice()),
                        count,
                    );
                    (identity, rows)
                })
                .collect::<Rows>();
            Ok(Some(rows))
        });
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let state = &root.dashboard_ui.notes_tags;
                if state.request != request || state.target != Some(target) {
                    return;
                }
                if !publish_current(
                    root.notes_tags_target_current(target, cx),
                    request,
                    state.request,
                    target,
                    state.target,
                ) {
                    root.dashboard_ui.notes_tags.clear();
                    return;
                }
                root.dashboard_ui.notes_tags.rows = match result {
                    Ok(Some(rows)) => Some(Ok(rows)),
                    Ok(None) => {
                        root.dashboard_ui.notes_tags.clear();
                        None
                    }
                    Err(error) => Some(Err(error)),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn dashboard_notes_tags_tile(
        &self,
        slot: &Slot,
        config: &NotesTagsConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut tile = div().flex().flex_col().gap_1()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)));
        let state = &self.dashboard_ui.notes_tags;
        let target = (generation, note::note_version());
        if state.target != Some(target) || !self.notes_tags_target_current(target, cx) {
            return tile.child(Label::new("Loading tags…")).into_any_element();
        }
        let rows = match &state.rows {
            Some(Ok(rows)) => rows
                .get(&slot.identity)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            Some(Err(error)) => {
                return tile
                    .child(Label::new(format!("Could not load Notes: {error}")))
                    .into_any_element();
            }
            None => return tile.child(Label::new("Loading tags…")).into_any_element(),
        };
        if rows.is_empty() {
            return tile.child(Label::new("No tags found.")).into_any_element();
        }
        for (index, (tag, count)) in rows.iter().enumerate() {
            let label = if config.show_counts {
                format!("#{tag} ({count})")
            } else {
                format!("#{tag}")
            };
            let identity = slot.identity.clone();
            let config = config.clone();
            let tag = tag.clone();
            let request = state.request;
            tile = tile.child(
                div()
                    .id(SharedString::from(format!("notes-tags-row-{index}")))
                    .child(
                        Button::new("notes-tags-query")
                            .label(label)
                            .small()
                            .tab_stop(true)
                            .on_click(cx.listener(move |root, _, window, cx| {
                                if window.has_active_dialog(cx)
                                    || !root.dashboard_action_current(
                                        generation, &identity, epoch, revision, window, cx,
                                    )
                                    || !root.notes_tags_target_current(target, cx)
                                    || !matching_tag(
                                        &root.dashboard_ui.notes_tags,
                                        &identity,
                                        request,
                                        &tag,
                                        target,
                                    )
                                    || !root.dashboard_source.claim(|snapshot| {
                                        exact_slot(snapshot, generation, &identity, &config)
                                    })
                                {
                                    return;
                                }
                                let Some(permit) = root.restart_admission.admit() else {
                                    return;
                                };
                                if let Err(error) = root.apply_query_set_outcome(
                                    CommandOutcome::query(tag_query(&tag)),
                                    permit,
                                    window,
                                    cx,
                                ) {
                                    root.launcher_search_error = Some(error);
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn duplicate_slots_require_exact_identity_and_generation() {
        let id = |occurrence| SlotIdentity::Id {
            id: "tags".into(),
            widget: "notes_tags".into(),
            occurrence,
        };
        let slot = |occurrence| Slot {
            identity: id(occurrence),
            widget: Widget::NotesTags(NotesTagsConfig::default()),
            overflow: OverflowMode::Clip,
            row: 0,
            col: 0,
            col_span: 1,
            row_span: 1,
        };
        let snapshot = Snapshot {
            generation: 4,
            layout: {
                let config = multi_launcher::dashboard::config::DashboardConfig::default();
                let (slots, warnings) = multi_launcher::dashboard::layout::normalize_slots(
                    &config,
                    &WidgetRegistry::with_defaults(),
                );
                DashboardLayout {
                    config,
                    slots,
                    warnings,
                }
            },
            slots: vec![slot(0), slot(1)],
            pinned_favorites: None,
            pinned_favorites_stamp: None,
        };
        let config = NotesTagsConfig::default();
        assert!(exact_slot(&snapshot, 4, &id(1), &config));
        assert!(!exact_slot(&snapshot, 3, &id(1), &config));
        assert!(!exact_slot(&snapshot, 4, &id(2), &config));
    }

    #[::core::prelude::v1::test]
    fn hidden_stale_or_retired_work_cannot_publish_or_select() {
        let target = (4, 2);
        assert!(publish_current(true, 3, 3, target, Some(target)));
        assert!(!publish_current(false, 3, 3, target, Some(target)));
        assert!(!publish_current(true, 3, 4, target, Some(target)));
        assert!(!publish_current(true, 3, 3, target, Some((4, 3))));
        let id = SlotIdentity::Id {
            id: "tags".into(),
            widget: "notes_tags".into(),
            occurrence: 0,
        };
        let other = SlotIdentity::Id {
            id: "tags".into(),
            widget: "notes_tags".into(),
            occurrence: 1,
        };
        let mut state = UiState {
            request: 3,
            target: Some(target),
            rows: Some(Ok(HashMap::from([(id.clone(), vec![("A B".into(), 1)])]))),
        };
        assert!(matching_tag(&state, &id, 3, "A B", target));
        assert!(!matching_tag(&state, &other, 3, "A B", target));
        assert!(!matching_tag(&state, &id, 3, "a b", target));
        state.clear();
        assert!(!matching_tag(&state, &id, 3, "A B", target));
        assert_eq!(tag_query("A B"), "note list #A B");
    }
}
