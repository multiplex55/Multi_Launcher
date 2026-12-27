//! All categories is a selected value, distinct from a cleared Kit selector.
use super::*;
use multi_launcher::regex_tester::ReferenceCategory;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Category {
    pub(super) category: Option<ReferenceCategory>,
    pub(super) revision: u64,
}
impl Category {
    pub(super) const COUNT: usize = ReferenceCategory::ALL.len() + 1;

    pub(super) fn at(index: usize, revision: u64) -> Option<Self> {
        let category = match index {
            0 => None,
            _ => Some(*ReferenceCategory::ALL.get(index - 1)?),
        };
        Some(Self { category, revision })
    }
}

impl SelectItem for Category {
    type Value = Self;
    fn value(&self) -> &Self {
        self
    }
    fn title(&self) -> SharedString {
        self.category
            .map_or("All categories", ReferenceCategory::title)
            .into()
    }
}

pub(super) fn selector(
    receipt: &utility_mount::MountReceipt,
    generation: u64,
    window: &mut Window,
    cx: &mut Context<RegexWorkspace>,
) -> (
    Entity<SelectState<Vec<selector_jump::Row<Category>>>>,
    Rc<RefCell<selector_jump::Popup>>,
    Subscription,
    Subscription,
) {
    let state =
        cx.new(|cx| SelectState::new(Vec::<selector_jump::Row<Category>>::new(), None, window, cx));
    let (popup, dismiss) = selector_jump::bind(
        &state,
        selector_jump::Kind::Category,
        receipt.clone(),
        generation,
        cx,
    );
    let receipt = receipt.clone();
    let confirm = selector_jump::subscribe_confirm(
        &state,
        window.window_handle(),
        cx,
        move |view, selector, event, window, cx| {
            if !receipt.is_current()
                || !receipt.matches(&view.mount.receipt)
                || view.mount.window.window_id() != window.window_handle().window_id()
                || selector.entity_id() != view.mount.category_selector.entity_id()
            {
                return;
            }
            if let SelectEvent::Confirm(Some(value)) = event
                && view.showing(Section::Reference)
                && value.revision == view.inspectors.revision
                && selector.read(cx).selected_value() == Some(value)
                && view.information_change_current(window, cx)
                && view.selector_host_active(window)
            {
                if value.category != view.inspectors.category {
                    view.inspectors.revoke(&view.clipboard_epochs);
                    view.inspectors.category = value.category;
                    cx.notify();
                }
            } else {
                view.sync_reference_category(window, cx);
            }
        },
    );
    (state, popup, confirm, dismiss)
}

impl RegexWorkspace {
    pub(super) fn current_category(&self) -> Category {
        Category {
            category: self.inspectors.category,
            revision: self.inspectors.revision,
        }
    }

    pub(super) fn sync_reference_category(&self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.current_category();
        if self.mount.category_selector.read(cx).selected_value() == Some(&selected) {
            return;
        }
        let popup = self.mount.category_popup.clone();
        popup.borrow_mut().dismiss();
        let choices = (0..Category::COUNT)
            .filter_map(|index| Category::at(index, selected.revision))
            .collect();
        self.mount.category_selector.update(cx, |selector, cx| {
            selector.set_items(selector_jump::rows(choices, popup), window, cx);
            selector.set_selected_value(&selected, window, cx);
        });
    }

    pub(in crate::gpui_frontend) fn reference_category_control(&self, enabled: bool) -> AnyElement {
        Select::new(&self.mount.category_selector)
            .id("regex-reference-category")
            .accessibility_label("Reference category")
            .menu_max_h(px(210.))
            .disabled(!enabled)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Category, ReferenceCategory, SelectItem};

    #[test]
    fn all_categories_is_an_explicit_first_choice_and_filter_revisions_retire_rows() {
        let all = Category::at(0, 3).unwrap();
        assert_eq!(all.title().as_ref(), "All categories");
        assert_eq!(all.category, None);
        for (index, category) in ReferenceCategory::ALL.into_iter().enumerate() {
            let choice = Category::at(index + 1, 3).unwrap();
            assert_eq!(choice.category, Some(category));
            assert_eq!(choice.title().as_ref(), category.title());
            assert_ne!(Some(choice), Category::at(index + 1, 4));
        }
        assert!(Category::at(Category::COUNT, 3).is_none());
    }
}
