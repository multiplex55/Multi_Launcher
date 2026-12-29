//! The retained information choice and its window-local selector.
use super::*;
use crate::gpui_frontend::{
    regex_cases, regex_clipboard, regex_history, regex_inspectors, regex_jump, regex_presets,
    regex_substitution, regex_syntax,
};
use gpui_kit::component::select::SelectItem;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum Section {
    #[default]
    Matches,
    SelectedMatch,
    Explanation,
    Syntax,
    Reference,
    Examples,
    History,
    Presets,
    Substitution,
    Clipboard,
    TestCases,
}

impl Section {
    pub(super) const ALL: [Self; 11] = [
        Self::Matches,
        Self::SelectedMatch,
        Self::Explanation,
        Self::Syntax,
        Self::Reference,
        Self::Examples,
        Self::History,
        Self::Presets,
        Self::Substitution,
        Self::Clipboard,
        Self::TestCases,
    ];
}

impl SelectItem for Section {
    type Value = Self;
    fn value(&self) -> &Self {
        self
    }
    fn title(&self) -> SharedString {
        match self {
            Self::Matches => "Matches",
            Self::SelectedMatch => "Selected match",
            Self::Explanation => "Explanation",
            Self::Syntax => "Syntax structure",
            Self::Reference => "Reference",
            Self::Examples => "Examples",
            Self::History => "History",
            Self::Presets => "Presets",
            Self::Substitution => "Substitution",
            Self::Clipboard => "Clipboard",
            Self::TestCases => "Test Cases",
        }
        .into()
    }
}

pub(super) fn selector(
    section: Section,
    receipt: &utility_mount::MountReceipt,
    mount_generation: u64,
    window: &mut Window,
    cx: &mut Context<RegexWorkspace>,
) -> (
    Entity<SelectState<Vec<selector_jump::Row<Section>>>>,
    Rc<RefCell<selector_jump::Popup>>,
    Subscription,
    Subscription,
) {
    let state = cx.new(|cx| {
        SelectState::new(Vec::<selector_jump::Row<Section>>::new(), None, window, cx)
    });
    let (popup, dismiss) = selector_jump::bind(
        &state,
        selector_jump::Kind::Information,
        receipt.clone(),
        mount_generation,
        cx,
    );
    state.update(cx, |selector, cx| {
        selector.set_items(selector_jump::rows(Section::ALL.to_vec(), popup.clone()), window, cx);
        selector.set_selected_value(&section, window, cx);
    });
    let receipt = receipt.clone();
    let subscription = selector_jump::subscribe_confirm(
        &state,
        window.window_handle(),
        cx,
        move |view, selector, event, window, cx| {
            if !receipt.is_current()
                || !receipt.matches(&view.mount.receipt)
                || view.mount.window.window_id() != window.window_handle().window_id()
                || selector.entity_id() != view.mount.selector.entity_id()
            {
                return;
            }
            if let SelectEvent::Confirm(Some(section)) = event
                && view.information_open
                && selector.read(cx).selected_value() == Some(section)
                && view.information_change_current(window, cx)
                && view.selector_host_active(window)
            {
                view.show_information(*section, window, cx);
            } else {
                // A queued confirmation can arrive after a modal took ownership.
                view.sync_information_selector(window, cx);
            }
        },
    );
    (state, popup, subscription, dismiss)
}

#[derive(Debug, PartialEq)]
enum Layout {
    Beside(f32),
    Stacked(f32),
    Syntax,
}

fn layout(width: f32, invalid: bool, section: Option<Section>) -> Layout {
    if section == Some(Section::Syntax) {
        // The constructor palette and indented tree need the full editor width.
        Layout::Syntax
    } else if width >= 680. {
        Layout::Beside((width * 0.3).clamp(220., 300.))
    } else {
        Layout::Stacked(if invalid { 0.3 } else { 0.5 })
    }
}

impl RegexWorkspace {
    pub(in crate::gpui_frontend) fn active_section(&self) -> Option<Section> {
        self.information_open.then_some(self.section)
    }

    pub(in crate::gpui_frontend) fn showing(&self, section: Section) -> bool {
        self.active_section() == Some(section)
    }

    pub(super) fn can_change_information(&self) -> bool {
        self.open
            && !self.rehosting
            && !self.admission.is_fenced()
            && !self.presets.has_confirmation()
            && self.mount.receipt.is_current()
    }

    pub(super) fn information_change_current(&self, window: &mut Window, cx: &mut App) -> bool {
        self.can_change_information()
            && self.mount.window.window_id() == window.window_handle().window_id()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
    }

    fn sync_information_selector(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selector.read(cx).selected_value() != Some(&self.section) {
            self.selector.update(cx, |state, cx| {
                state.set_selected_value(&self.section, window, cx);
                cx.notify();
            });
        }
    }

    pub(in crate::gpui_frontend) fn show_information(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.information_change_current(window, cx) {
            return;
        }
        if section == Section::Syntax {
            // Repeated Visualize also returns to the tree after selecting a source span.
            self.mount.outer_scroll.scroll_to_bottom();
            cx.notify();
        }
        if !self.showing(section) {
            self.retire_jump(cx);
            self.inspectors.revoke(&self.clipboard_epochs);
            self.information_generation = self.information_generation.wrapping_add(1);
            if self.section != section {
                self.mount.information_scroll.set_offset(Point::default());
            }
            self.section = section;
            self.information_open = true;
            self.sync_information_selector(window, cx);
            match section {
                Section::History => self.inspect_history(false, cx),
                Section::Presets => self.inspect_presets(cx),
                Section::Syntax => regex_syntax::reconcile(self, cx),
                _ => {}
            }
            cx.notify();
        }
    }

    pub(super) fn toggle_information(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.information_change_current(window, cx) {
            return;
        }
        if self.information_open {
            self.retire_jump(cx);
            self.inspectors.revoke(&self.clipboard_epochs);
            self.information_open = false;
            self.information_generation = self.information_generation.wrapping_add(1);
            cx.notify();
        } else {
            self.show_information(self.section, window, cx);
        }
    }

    #[inline(never)]
    pub(super) fn render_editor(
        &mut self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = if self.popout {
            window.viewport_size().width.as_f32()
        } else {
            self.root
                .upgrade()
                .and_then(|root| {
                    let root = root.read(cx);
                    let available = root
                        .root_body_viewport
                        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
                    root.floating_workspace
                        .fitted_rect(floating::KEY, floating::DEFAULT_SIZE, available)
                        .map(|rect| rect.fitted.width)
                })
                .unwrap_or(floating::DEFAULT_SIZE.width)
        };
        let layout = layout(
            width - 16.,
            matches!(
                self.session.result(),
                Some(EvaluationResult::InvalidPattern(_))
            ),
            self.active_section(),
        );
        let stacked = self.information_open && !matches!(layout, Layout::Beside(_));
        let sample = self.render_test_editor(jump_draft.clone(), cx);
        let compact_sample = layout == Layout::Syntax
            && self.session.draft.test_text.len() <= self.session.policy().text_bytes;
        let sample_height = (appearance::current(cx).metrics.body_text_size * 6.).max(84.);
        let sample = if compact_sample {
            div()
                .flex()
                .flex_col()
                .w_full()
                .h(px(sample_height))
                .flex_shrink_0()
                .child(sample)
                .into_any_element()
        } else {
            sample
        };
        let minimum = match (&layout, self.active_section()) {
            (Layout::Syntax, _) => sample_height + 200.,
            (Layout::Stacked(_), Some(Section::TestCases)) => 248.,
            (_, Some(Section::TestCases)) => 176.,
            (Layout::Stacked(_), Some(_)) => 180.,
            _ => 100.,
        };
        let mut area = div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(minimum))
            .gap_2()
            .when(stacked, |area| area.flex_col())
            .child(sample);
        if self.information_open {
            let selector = self.mount.jump.wrap(
                Select::new(&self.selector)
                    .id("regex-information-section")
                    .accessibility_label("Information section")
                    .menu_max_h(px(210.))
                    .disabled(!self.can_change_information()),
                regex_jump::Role::Information,
                jump_draft.clone(),
                cx,
            );
            let contents = self.render_section(jump_draft, window, cx);
            let panel = div()
                .id("regex-information")
                .flex()
                .flex_col()
                .flex_shrink_0()
                .min_h(px(0.))
                .min_w(px(0.))
                .gap_1()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(220.))
                        .max_w_full()
                        .child(selector),
                )
                .when(self.section == Section::Matches, |panel| {
                    // Keep the virtualized match list as the sole scrolling region.
                    panel.children(self.clipboard_feedback.as_ref().map(|message| {
                        Label::new(message.clone())
                            .id("regex-clipboard-feedback")
                            .truncate()
                    }))
                })
                .child(contents);
            area = area.child(match layout {
                Layout::Syntax => panel.w_full().flex_1(),
                Layout::Beside(width) => panel.w(px(width)),
                Layout::Stacked(fraction) => {
                    let minimum =
                        if self.section == Section::TestCases {
                            // Keep a usable body below the selector and two wrapped toolbar rows.
                            148.
                        } else if self.section == Section::Matches && self.clipboard_feedback.is_some() {
                            104.
                        } else {
                            80.
                        };
                    panel
                        .w_full()
                        .h(gpui::relative(fraction))
                        .min_h(px(minimum))
                        .max_h(px(160.))
                }
            });
        }
        area.into_any_element()
    }

    #[inline(never)]
    fn render_section(
        &mut self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let contents = match self.section {
            Section::Matches => return self.render_matches(jump_draft, cx),
            Section::SelectedMatch => self.render_selected_match(jump_draft, window, cx),
            Section::Syntax => regex_syntax::render(self, jump_draft, cx),
            Section::Explanation | Section::Reference | Section::Examples => {
                if self.section == Section::Reference {
                    self.sync_reference_category(window, cx);
                }
                regex_inspectors::render(self, jump_draft, cx)
            }
            Section::History => regex_history::render(self, jump_draft, cx),
            Section::Presets => regex_presets::render(self, jump_draft, cx),
            Section::Substitution => regex_substitution::render(self, jump_draft, cx),
            Section::Clipboard => regex_clipboard::render(self, jump_draft, cx),
            Section::TestCases => return regex_cases::render(self, jump_draft, &self.mount.information_scroll, cx),
        };
        if self.presets.has_confirmation() && self.showing(Section::Presets) {
            // Review starts at its own origin, independently of the scrolled editor.
            return div().id("regex-preset-review-scroll").flex_1().min_h(px(0.))
                .overflow_y_scroll().child(contents).into_any_element();
        }
        div()
            .id("regex-information-scroll")
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.mount.information_scroll)
            .children(
                self.clipboard_feedback
                    .as_ref()
                    .map(|message| Label::new(message.clone()).id("regex-clipboard-feedback")),
            )
            .child(contents)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Layout, Section, layout};
    use gpui_kit::component::select::SelectItem;

    #[test]
    fn information_choices_follow_stock_order() {
        assert_eq!(Section::default(), Section::Matches);
        assert_eq!(
            Section::ALL.map(|section| section.title().to_string()),
            [
                "Matches",
                "Selected match",
                "Explanation",
                "Syntax structure",
                "Reference",
                "Examples",
                "History",
                "Presets",
                "Substitution",
                "Clipboard",
                "Test Cases",
            ]
        );
    }

    #[test]
    fn information_layout_tracks_available_width_and_validation() {
        let matches = Some(Section::Matches);
        assert_eq!(layout(650., false, matches), Layout::Stacked(0.5));
        assert_eq!(layout(650., true, matches), Layout::Stacked(0.3));
        assert_eq!(layout(680., false, matches), Layout::Beside(220.));
        assert_eq!(layout(940., false, matches), Layout::Beside(282.));
        assert_eq!(layout(1500., false, matches), Layout::Beside(300.));
    }

    #[test]
    fn syntax_uses_full_width_only_while_visible() {
        for width in [360., 680., 960., 1500.] {
            for invalid in [false, true] {
                assert_eq!(layout(width, invalid, Some(Section::Syntax)), Layout::Syntax);
                assert_ne!(layout(width, invalid, None), Layout::Syntax);
                for section in Section::ALL {
                    if section != Section::Syntax {
                        assert_ne!(layout(width, invalid, Some(section)), Layout::Syntax);
                    }
                }
            }
        }
    }
}
