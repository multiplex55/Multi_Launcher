//! Searchable reference rows shared by the source menu's current measured level.
use super::menu_jump::{Branch, Row};
use super::*;
use fuzzy_matcher::FuzzyMatcher;

enum ReferenceRows {
    Tags(Vec<String>),
    Images(Vec<String>),
    Notes {
        source_slug: String,
        targets: Vec<note::LinkMenuResult>,
    },
}

pub(super) struct ReferencePicker {
    pub search: Entity<InputState>,
    rows: ReferenceRows,
    query: Rc<RefCell<SharedString>>,
    _subscription: Subscription,
}

impl ReferencePicker {
    pub(super) fn new(
        view: &NoteEditor,
        branch: Branch,
        window: &mut Window,
        cx: &mut Context<NoteEditor>,
    ) -> Option<Self> {
        let (query, rows) = match branch {
            Branch::Tags => (
                view.tag_query.clone(),
                ReferenceRows::Tags(note::available_tags()),
            ),
            Branch::Images => (
                view.image_query.clone(),
                ReferenceRows::Images(note::image_files()),
            ),
            Branch::Notes => (
                view.note_link_query.clone(),
                ReferenceRows::Notes {
                    source_slug: view.note.slug.clone(),
                    targets: note::note_link_menu_targets_snapshot()
                        .into_iter()
                        .map(note::LinkMenuResult::from)
                        .collect(),
                },
            ),
            _ => return None,
        };
        let search = cx.new(|cx| InputState::new(window, cx).default_value(query.borrow().clone()));
        let subscription = cx.subscribe(&search, |view, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.refresh_reference_menu(input, cx);
            }
        });
        Some(Self {
            search,
            rows,
            query,
            _subscription: subscription,
        })
    }

    pub(super) fn clear_query(&self) {
        *self.query.borrow_mut() = SharedString::default();
    }

    pub(super) fn current(&self, cx: &App) -> bool {
        !self.search.read(cx).has_active_composition()
            && *self.query.borrow() == self.search.read(cx).value()
    }

    pub(super) fn rows(&self, cx: &App) -> Vec<Row> {
        let query = self.search.read(cx).value();
        *self.query.borrow_mut() = query.clone();
        match &self.rows {
            ReferenceRows::Tags(names) | ReferenceRows::Images(names) => {
                let images = matches!(self.rows, ReferenceRows::Images(_));
                let query = query.to_lowercase();
                let matcher = SkimMatcherV2::default();
                let mut rows = if images {
                    vec![
                        Row::command("Upload...", MarkdownInsertion::UploadImage),
                        Row::command("Screenshot...", MarkdownInsertion::CaptureImage),
                        Row::heading("Insert image:"),
                        Row::search("Find images", &self.search),
                    ]
                } else {
                    vec![
                        Row::heading("Insert tag:"),
                        Row::search("Find tags", &self.search),
                    ]
                };
                rows.extend(
                    names
                        .iter()
                        .filter(|name| {
                            query.is_empty()
                                || matcher.fuzzy_match(&name.to_lowercase(), &query).is_some()
                        })
                        .map(|name| {
                            if images {
                                Row::command(
                                    name.clone(),
                                    MarkdownInsertion::InsertImage(name.clone()),
                                )
                            } else {
                                let label = format!("#{name}");
                                Row::command(label.clone(), MarkdownInsertion::InsertTag(label))
                            }
                        }),
                );
                rows
            }
            ReferenceRows::Notes {
                source_slug,
                targets,
            } => {
                let mut rows = vec![
                    Row::heading("Insert link:"),
                    Row::command("Link new", MarkdownInsertion::LinkNewNote),
                    Row::search("Find notes to link", &self.search),
                ];
                let ranked = note::rank_note_link_targets(targets, source_slug, &query);
                if ranked.is_empty() {
                    rows.push(Row::heading("No matching notes"));
                }
                let count = ranked.len();
                rows.extend(ranked.into_iter().map(|target| {
                    Row::command(
                        target.display_title.clone(),
                        MarkdownInsertion::InsertNoteLink(target.clone()),
                    )
                }));
                if count == note::NOTE_LINK_CONTEXT_MENU_RESULT_LIMIT {
                    rows.push(Row::heading(
                        "Showing first 50 matches. Type to narrow results.",
                    ));
                }
                rows
            }
        }
    }
}
