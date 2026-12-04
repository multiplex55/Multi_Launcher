use super::*;
use fuzzy_matcher::FuzzyMatcher;
use std::cell::{Cell, RefCell};

pub(super) enum ReferenceCatalog {
    Tags,
    Images,
    Notes(String),
}

enum ReferenceRows {
    Tags(Vec<String>),
    Images(Vec<String>),
    Notes {
        source_slug: String,
        targets: Vec<note::LinkMenuResult>,
        ranked: Vec<note::LinkMenuResult>,
    },
}

struct ReferencePicker {
    search: Entity<InputState>,
    rows: ReferenceRows,
    matcher: SkimMatcherV2,
    root: WeakEntity<PopupMenu>,
    action: Rc<Cell<Option<MarkdownInsertion>>>,
    return_focus: FocusHandle,
    query: Rc<RefCell<SharedString>>,
    _search_subscription: Subscription,
}

pub(super) fn add_reference_picker(
    menu: PopupMenu,
    root: WeakEntity<PopupMenu>,
    action: Rc<Cell<Option<MarkdownInsertion>>>,
    return_focus: FocusHandle,
    query: Rc<RefCell<SharedString>>,
    catalog: ReferenceCatalog,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let picker = cx.new(|cx| {
        let search = cx.new(|cx| InputState::new(window, cx).default_value(query.borrow().clone()));
        let subscription = cx.subscribe(
            &search,
            |picker: &mut ReferencePicker, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value();
                    if let ReferenceRows::Notes {
                        source_slug,
                        targets,
                        ranked,
                    } = &mut picker.rows
                    {
                        *ranked = note::rank_note_link_targets(targets, source_slug, &value)
                            .into_iter()
                            .cloned()
                            .collect();
                    }
                    *picker.query.borrow_mut() = value;
                    cx.notify();
                }
            },
        );
        let rows = match catalog {
            ReferenceCatalog::Tags => ReferenceRows::Tags(note::available_tags()),
            ReferenceCatalog::Images => ReferenceRows::Images(note::image_files()),
            ReferenceCatalog::Notes(source_slug) => {
                let targets: Vec<_> = note::note_link_menu_targets_snapshot()
                    .into_iter()
                    .map(note::LinkMenuResult::from)
                    .collect();
                let ranked = note::rank_note_link_targets(&targets, &source_slug, &query.borrow())
                    .into_iter()
                    .cloned()
                    .collect();
                ReferenceRows::Notes {
                    source_slug,
                    targets,
                    ranked,
                }
            }
        };
        ReferencePicker {
            search,
            rows,
            matcher: SkimMatcherV2::default(),
            root,
            action,
            return_focus,
            query,
            _search_subscription: subscription,
        }
    });
    // The embedded input and buttons own activation instead of the wrapping menu row.
    menu.item(PopupMenuItem::element(move |_, _| picker.clone()).disabled(true))
}

impl ReferencePicker {
    fn dismiss(
        &self,
        action: Option<MarkdownInsertion>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.root.upgrade() else {
            return;
        };
        *self.query.borrow_mut() = if action.as_ref().is_some_and(|action| {
            !matches!(
                action,
                MarkdownInsertion::UploadImage | MarkdownInsertion::CaptureImage
            )
        }) {
            SharedString::default()
        } else {
            self.search.read(cx).value()
        };
        self.return_focus.focus(window, cx);
        self.action.set(action);
        menu.update(cx, |_, cx| cx.emit(DismissEvent));
    }
}

impl Render for ReferencePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value();
        let row = |key: SharedString, label: SharedString, action: MarkdownInsertion| {
            Button::new(key)
                .label(label)
                .on_click(cx.listener(move |picker, _, window, cx| {
                    picker.dismiss(Some(action.clone()), window, cx);
                }))
        };
        let mut results = div()
            .id("note-reference-results")
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .max_h(px(200.))
            .overflow_y_scroll();
        let upload = matches!(self.rows, ReferenceRows::Images(_));
        let (label, search_label, new_note) = match &self.rows {
            ReferenceRows::Tags(names) | ReferenceRows::Images(names) => {
                let images = matches!(self.rows, ReferenceRows::Images(_));
                let query = query.to_lowercase();
                results = results.children(
                    names
                        .iter()
                        .filter(|name| {
                            query.is_empty()
                                || self
                                    .matcher
                                    .fuzzy_match(&name.to_lowercase(), &query)
                                    .is_some()
                        })
                        .map(|name| {
                            let (label, action) = if images {
                                (name.clone(), MarkdownInsertion::InsertImage(name.clone()))
                            } else {
                                let label = format!("#{name}");
                                (label.clone(), MarkdownInsertion::InsertTag(label))
                            };
                            row(label.clone().into(), label.into(), action)
                        }),
                );
                if images {
                    ("Insert image:", "Find images", false)
                } else {
                    ("Insert tag:", "Find tags", false)
                }
            }
            ReferenceRows::Notes { ranked, .. } => {
                if ranked.is_empty() {
                    results = results.child(Label::new("No matching notes"));
                }
                let count = ranked.len();
                results = results.children(ranked.iter().map(|target| {
                    row(
                        target.slug.clone().into(),
                        target.display_title.clone().into(),
                        MarkdownInsertion::InsertNoteLink(target.clone()),
                    )
                }));
                if count == note::NOTE_LINK_CONTEXT_MENU_RESULT_LIMIT {
                    results = results.child(Label::new(
                        "Showing first 50 matches. Type to narrow results.",
                    ));
                }
                ("Insert link:", "Find notes to link", true)
            }
        };
        div()
            .id("note-reference-picker")
            .capture_action(
                cx.listener(|picker, _: &gpui_kit::base::input::Escape, window, cx| {
                    cx.stop_propagation();
                    picker.dismiss(None, window, cx);
                }),
            )
            .w(px(200.))
            .flex()
            .flex_col()
            .gap_1()
            .when(upload, |picker| {
                picker.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_1()
                        .child(row(
                            "note-image-upload".into(),
                            "Upload...".into(),
                            MarkdownInsertion::UploadImage,
                        ))
                        .child(row(
                            "note-image-screenshot".into(),
                            "Screenshot...".into(),
                            MarkdownInsertion::CaptureImage,
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new(label))
                    .when(new_note, |header| {
                        header.child(row(
                            "note-link-new".into(),
                            "Link new".into(),
                            MarkdownInsertion::LinkNewNote,
                        ))
                    }),
            )
            .child(Input::new(&self.search).aria_label(search_label))
            .child(results)
    }
}
