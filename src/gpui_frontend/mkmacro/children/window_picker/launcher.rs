//! Read-only launcher suggestions in the action editor's existing picker host.
use super::*;
use multi_launcher::actions::Action as SavedAction;
use multi_launcher::gui::mkmacro_dialog::launcher_action_picker::{
    LauncherQuerySuggestion, launcher_query_suggestion, matching_action_indices,
};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const STALE: &str = "Launcher actions changed. Reopen Choose Launcher Command.";

pub(super) struct Source {
    actions: Arc<[SavedAction]>,
    revision: u64,
    epoch: Arc<AtomicU64>,
}

impl Source {
    fn current(&self) -> bool {
        self.epoch.load(Ordering::Acquire) == self.revision
    }

    fn query(&self, index: usize) -> Option<String> {
        if !self.current() {
            return None;
        }
        Some(match launcher_query_suggestion(self.actions.get(index)?)? {
            LauncherQuerySuggestion::Query(text) | LauncherQuerySuggestion::Application(text) => text,
        })
    }

    // The resolver owns eligibility. Even an empty suggestion is a draft edit,
    // not a request to validate, save or run the command.
    pub(super) fn deliver(
        &self,
        parent_current: bool,
        index: usize,
        payload: &mut action_draft::Payload,
    ) -> Option<String> {
        if !parent_current || !matches!(payload, action_draft::Payload::LauncherCommand(_)) {
            return None;
        }
        let query = self.query(index)?;
        payload.mark_launcher_query_edited();
        Some(query)
    }

    fn visible(&self, search: &str) -> Vec<usize> {
        if !self.current() {
            return Vec::new();
        }
        matching_action_indices(&self.actions, search)
            .into_iter()
            .filter(|&index| self.query(index).is_some())
            .collect()
    }
}

impl Pane {
    pub(in crate::gpui_frontend::mkmacro::children) fn open_launcher_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review.is_some() || self.composing_review_text(cx) {
            return;
        }
        let Some(root) = self.root.upgrade() else { return };
        let catalog = &root.read(cx).search_catalog;
        let source = Source {
            actions: catalog.canonical_saved.clone(),
            revision: catalog.canonical_revision,
            epoch: catalog.canonical_epoch.clone(),
        };
        self.open_window_picker(Slot::Launcher(source), window, cx);
    }
}

fn next_position(visible: &[usize], selected: Option<usize>, down: bool) -> Option<usize> {
    let last = visible.len().checked_sub(1)?;
    let position = selected.and_then(|index| visible.iter().position(|&row| row == index));
    Some(if down {
        position.map_or(0, |pos| (pos + 1).min(last))
    } else {
        position.map_or(last, |pos| pos.saturating_sub(1))
    })
}

impl Picker {
    fn select_launcher(&mut self, index: usize, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Slot::Launcher(source) = &self.destination.slot else { return };
        if !self.current(window, cx) || self.input[0].read(cx).has_active_composition() {
            return;
        }
        if source.visible(&self.input[0].read(cx).value()).contains(&index) {
            self.selected = Some(index);
            if accept {
                self.finish(Some(Selection::Query(index)), window, cx);
            } else {
                self.input[0].focus_handle(cx).focus(window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn launcher_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Slot::Launcher(source) = &self.destination.slot else { return false };
        let key = event.keystroke.key.as_str();
        if !matches!(key, "up" | "down" | "enter")
            || event.keystroke.modifiers != Modifiers::default()
            || !self.input[0].focus_handle(cx).is_focused(window)
            || self.input[0].read(cx).has_active_composition()
            || !self.current(window, cx)
        {
            return false;
        }
        window.prevent_default();
        cx.stop_propagation();
        if key == "enter" {
            if let Some(index) = self.selected && !event.is_held {
                self.select_launcher(index, true, window, cx);
            }
        } else {
            let visible = source.visible(&self.input[0].read(cx).value());
            if let Some(pos) = next_position(&visible, self.selected, key == "down") {
                self.selected = Some(visible[pos]);
                self.scroll.scroll_to_item(pos);
                cx.notify();
            }
        }
        true
    }

    pub(super) fn launcher_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let Slot::Launcher(source) = &self.destination.slot else { return Empty.into_any_element() };
        let search = self.input[0].read(cx).value();
        let visible = source.visible(&search);
        let selected = self.selected.filter(|index| visible.contains(index));
        let mut rows = div()
            .id("mkmacro-launcher-suggestions")
            .flex_1().min_h(px(0.)).flex().flex_col()
            .overflow_y_scroll().track_scroll(&self.scroll);
        if visible.is_empty() {
            let message = if !source.current() {
                STALE
            } else if source.visible("").is_empty() {
                "No safe Launcher command/query suggestions are available."
            } else {
                "No Launcher command/query suggestions match this search."
            };
            rows = rows.child(Label::new(message).whitespace_normal());
        }
        for index in visible {
            let mount = self.window_mount.clone();
            let action = &source.actions[index];
            let Some(query) = source.query(index) else { continue };
            let detail = format!("Query suggestion: {query}");
            rows = rows.child(
                Button::new(("mkmacro-launcher-suggestion", index as u64))
                    .accessibility_label(format!("{}, {}, {detail}", action.label, action.desc))
                    .ghost().w_full().h(px(72.)).flex_shrink_0().justify_start()
                    .selected(selected == Some(index))
                    .child(div().flex().flex_col().min_w(px(0.)).overflow_hidden()
                        .child(action.label.clone()).child(action.desc.clone()).child(detail))
                    .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                        if mount.is_current() && mount.matches(&view.window_mount) {
                            view.select_launcher(index, event.click_count() == 2, window, cx);
                        }
                    })),
            );
        }
        let mount = self.window_mount.clone();
        div().flex().flex_col().flex_1().min_h(px(0.)).gap_1()
            .child(Input::new(&self.input[0]).aria_label("Search command/query suggestions").w_full())
            .child(rows)
            .child(self.footer(cx)
                .child(self.button("use-query", "Use Query Suggestion", selected.is_some(), cx,
                    move |view, window, cx| {
                        if let Some(index) = selected && view.selected == Some(index)
                            && mount.is_current() && mount.matches(&view.window_mount)
                        {
                            view.select_launcher(index, true, window, cx);
                        }
                    }))
                .child(self.button("cancel", "Cancel", true, cx, |view, window, cx| {
                    view.finish(None, window, cx);
                })))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_filters_resolved_targets_and_rechecks_saved_revision() {
        let row = |target: &str| SavedAction {
            label: "Example".into(),
            desc: "Same description".into(),
            action: target.into(),
            args: Some(r#"{"query":"daily"}"#.into()),
        };
        let source = Source {
            actions: vec![row("system:shutdown"), row("query:note open"), row("example.exe")].into(),
            revision: 7,
            epoch: Arc::new(AtomicU64::new(7)),
        };
        assert_eq!(source.visible("DAILY"), [1, 2]);
        assert_eq!(source.visible(".exe"), [2]);
        assert_eq!(source.query(0), None);
        assert_eq!(source.query(1).as_deref(), Some("note open daily"));
        assert_eq!(source.query(2).as_deref(), Some("Example"));
        source.epoch.store(8, Ordering::Release);
        assert_eq!(source.query(1), None);
        assert!(source.visible("").is_empty());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_delivery_requires_current_parent_source_and_query_draft() {
        use action_draft::Payload;
        use multi_launcher::mkmacro::MkLauncherCommandPayload;

        let row = |target: &str| SavedAction {
            label: "Example".into(),
            desc: String::new(),
            action: target.into(),
            args: None,
        };
        let source = Source {
            actions: vec![row("query:"), row("query:  "), row("query:a\nb"), row("query:\0"),
                row("system:shutdown")].into(),
            revision: 1,
            epoch: Arc::new(AtomicU64::new(1)),
        };
        assert_eq!(source.visible(""), [0, 1, 2, 3]);
        for (index, text) in ["", "  ", "a\nb", "\0"].into_iter().enumerate() {
            assert_eq!(source.query(index).as_deref(), Some(text));
        }
        let original = MkLauncherCommandPayload {
            query: String::new(),
            legacy_resolved_action: Some(row("old.exe")),
        };
        let mut draft = Payload::LauncherCommand(original.clone());
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let phase = Child::Editor { editor: 3, step: Some(4) };
        let receipt = Receipt::Manager { macro_id: 2, origin: phase };
        let current = || receipt.admits(Some(2), phase, true, &mount);
        assert_eq!(source.deliver(current(), 4, &mut draft), None);
        let mut other = Payload::Repeat(2);
        assert_eq!(source.deliver(current(), 0, &mut other), None);
        assert!(matches!(other, Payload::Repeat(2)));
        assert_eq!(source.deliver(current(), 0, &mut draft), Some(String::new()));
        assert_eq!(draft.compose([""]), Ok(MkAction::LauncherCommand(MkLauncherCommandPayload {
            query: String::new(),
            legacy_resolved_action: None,
        })));
        let mut draft = Payload::LauncherCommand(original.clone());
        let replacement = owner.attach();
        assert_eq!(source.deliver(current(), 0, &mut draft), None);
        assert!(replacement.is_current());
        source.epoch.store(2, Ordering::Release);
        assert_eq!(source.deliver(replacement.is_current(), 0, &mut draft), None);
        assert_eq!(draft.compose([""]), Ok(MkAction::LauncherCommand(original)));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_moves_by_visible_source_index_without_wrapping() {
        let rows = [8, 2, 6];
        assert_eq!(next_position(&rows, None, false), Some(2));
        assert_eq!(next_position(&rows, Some(8), true), Some(1));
        assert_eq!(next_position(&rows, Some(6), true), Some(2));
        assert_eq!(next_position(&rows, Some(1), true), Some(0));
        assert_eq!(next_position(&[], None, false), None);
    }
}
