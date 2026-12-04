use super::*;
use fuzzy_matcher::FuzzyMatcher;
use std::cell::{Cell, RefCell};

struct TagPicker {
    search: Entity<InputState>,
    tags: Vec<String>,
    matcher: SkimMatcherV2,
    root: WeakEntity<PopupMenu>,
    action: Rc<Cell<Option<MarkdownInsertion>>>,
    return_focus: FocusHandle,
    query: Rc<RefCell<SharedString>>,
    _search_subscription: Subscription,
}

pub(super) fn add_tag_picker(
    menu: PopupMenu,
    root: WeakEntity<PopupMenu>,
    action: Rc<Cell<Option<MarkdownInsertion>>>,
    return_focus: FocusHandle,
    query: Rc<RefCell<SharedString>>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let picker = cx.new(|cx| {
        let search = cx.new(|cx| InputState::new(window, cx).default_value(query.borrow().clone()));
        let subscription = cx.subscribe(
            &search,
            |picker: &mut TagPicker, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    *picker.query.borrow_mut() = input.read(cx).value();
                    cx.notify();
                }
            },
        );
        let tags = note::available_tags();
        TagPicker {
            search,
            tags,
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

impl TagPicker {
    fn dismiss(&self, tag: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.root.upgrade() else {
            return;
        };
        if let Some(tag) = tag {
            *self.query.borrow_mut() = SharedString::default();
            self.action.set(Some(MarkdownInsertion::InsertTag(tag)));
        }
        self.return_focus.focus(window, cx);
        menu.update(cx, |_, cx| cx.emit(DismissEvent));
    }
}

impl Render for TagPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_lowercase();
        let rows = self
            .tags
            .iter()
            .filter(|tag| {
                query.is_empty()
                    || self
                        .matcher
                        .fuzzy_match(&tag.to_lowercase(), &query)
                        .is_some()
            })
            .map(|tag| {
                let label: SharedString = format!("#{tag}").into();
                let inserted = label.clone();
                Button::new(label.clone())
                    .label(label)
                    .on_click(cx.listener(move |picker, _, window, cx| {
                        picker.dismiss(Some(inserted.to_string()), window, cx);
                    }))
            });
        div()
            .id("note-tag-picker")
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
            .child(Label::new("Insert tag:"))
            .child(Input::new(&self.search).aria_label("Find tags"))
            .child(
                div()
                    .id("note-insert-tag-results")
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_1()
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .children(rows),
            )
    }
}
