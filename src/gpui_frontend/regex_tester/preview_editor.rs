//! At most one literal editor per disclosure in the current native mount.
use super::*;
use gpui_kit::base::input;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    revision: u64,
    information_generation: u64,
    matched: MatchId,
    group: Option<usize>,
}

struct Preview {
    key: Key,
    state: Entity<TextareaState>,
    height: Pixels,
}

pub(super) struct ReplacementPreview {
    revision: u64,
    epoch: u64,
    state: Entity<TextareaState>,
}

impl RegexWorkspace {
    pub(super) fn sync_replacement_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let output = (self.showing(Section::Substitution)
            && self.is_mounted_in(window.window_handle().window_id(), self.popout)
            && self.session.substitution_enabled()
            && self.session.evaluated_revision() == Some(self.session.revision()))
        .then(|| self.session.substitution_result())
        .flatten()
        .and_then(|result| match result {
            multi_launcher::regex_tester::SubstitutionEvaluationResult::Success(result) => {
                Some(super::super::regex_substitution::preview(&result.output))
            }
            _ => None,
        });
        let value = output.map(|text| {
            (
                self.session.revision(),
                self.clipboard_epochs.replacement.load(Ordering::Acquire),
                text,
            )
        });
        sync_replacement(&mut self.mount.replacement_preview, value, window, cx);
    }

    pub(in crate::gpui_frontend) fn replacement_preview_element(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let preview = self.mount.replacement_preview.as_ref()?;
        let revision = preview.revision;
        let epoch = preview.epoch;
        let editor = preview.state.entity_id();
        let receipt = self.mount.receipt.clone();
        let focused_editor = move |view: &RegexWorkspace, window: &mut Window, cx: &mut App| {
            if !receipt.is_current()
                || !receipt.matches(&view.mount.receipt)
                || !view.showing(Section::Substitution)
                || !view.information_change_current(window, cx)
                || view.session.revision() != revision
                || view.clipboard_epochs.replacement.load(Ordering::Acquire) != epoch
            {
                return None;
            }
            let current = view.mount.replacement_preview.as_ref().filter(|p| {
                p.revision == revision
                    && p.epoch == epoch
                    && p.state.entity_id() == editor
                    && p.state.focus_handle(cx).is_focused(window)
            })?;
            Some(current.state.clone())
        };
        let copy_editor = focused_editor.clone();
        Some(
            div()
                .id("regex-substitution-result-editor")
                .w_full()
                .min_w(px(0.))
                .capture_action(cx.listener(move |view, _: &input::SelectAll, window, cx| {
                    cx.stop_propagation();
                    if let Some(state) = focused_editor(view, window, cx) {
                        select_all_and_reveal(&state, window, cx);
                    }
                }))
                .capture_action(cx.listener(move |view, _: &input::Copy, window, cx| {
                    cx.stop_propagation();
                    let Some(state) = copy_editor(view, window, cx) else {
                        return;
                    };
                    let range = state.read(cx).selected_range();
                    if !range.is_empty() {
                        view.clipboard_action(
                            super::super::regex_clipboard::Action::ReplacementSelection {
                                revision,
                                epoch,
                                start: range.start,
                                end: range.end,
                            },
                            window,
                            cx,
                        );
                    }
                }))
                .capture_action(|_: &input::Cut, _, cx| cx.stop_propagation())
                .capture_action(|_: &input::Paste, _, cx| cx.stop_propagation())
                .child(
                    Textarea::new(&preview.state)
                        .readonly(true)
                        .bordered(true)
                        .aria_label("Replacement result")
                        .font_family("Consolas")
                        .w_full()
                        .min_w(px(0.))
                        .h(px(200.)),
                )
                .into_any_element(),
        )
    }
}

fn sync_replacement(
    slot: &mut Option<ReplacementPreview>,
    value: Option<(u64, u64, &str)>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some((revision, epoch, output)) = value else {
        *slot = None;
        return;
    };
    if slot.as_ref().is_some_and(|preview| {
        preview.revision == revision
            && preview.epoch == epoch
            && preview.state.read(cx).value().as_str() == output
    }) {
        return;
    }
    let state = cx.new(|cx| {
        let mut state = TextareaState::new(window, cx)
            .default_value(output.to_owned())
            .soft_wrap(false)
            .line_numbers(false)
            .context_menu(false);
        state.set_readonly(true, cx);
        state
    });
    *slot = Some(ReplacementPreview {
        revision,
        epoch,
        state,
    });
}

#[derive(Default)]
pub(super) struct Editors {
    matched: Option<Preview>,
    capture: Option<Preview>,
}

fn height(text: &str) -> Pixels {
    // Count only enough lines to fill the bounded viewport, including a final empty line.
    let lines = text.split('\n').take(6).count();
    px((lines as f32 * 20. + 12.).clamp(60., 120.))
}

fn selected(session: &RegexSession) -> Option<&RegexMatch> {
    if session.evaluated_revision() != Some(session.revision()) {
        return None;
    }
    session.matches().get(session.selected_index()?)
}

fn capture_text(matched: &RegexMatch, index: usize) -> Option<(usize, &str)> {
    let capture = matched.captures.get(index)?;
    let CaptureValue::Matched { text, .. } = &capture.value else {
        return None;
    };
    Some((capture.group_index, text))
}

impl RegexWorkspace {
    pub(super) fn sync_preview_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !self.showing(Section::SelectedMatch)
        {
            self.mount.previews = Editors::default();
            return;
        }
        let Some(matched) = selected(&self.session) else {
            self.mount.previews = Editors::default();
            return;
        };
        let revision = self.session.revision();
        let key = Key {
            revision,
            information_generation: self.information_generation,
            matched: matched.id,
            group: None,
        };
        let full = self
            .expanded_match_text
            .contains(&(revision, matched.id))
            .then_some((key, matched.text.as_str()));
        let capture = capture_text(matched, self.selected_capture).and_then(|(group, text)| {
            self.expanded_capture_text
                .contains(&(revision, matched.id, group))
                .then_some((
                    Key {
                        group: Some(group),
                        ..key
                    },
                    text,
                ))
        });
        sync(&mut self.mount.previews.matched, full, window, cx);
        sync(&mut self.mount.previews.capture, capture, window, cx);
    }
}

fn sync(slot: &mut Option<Preview>, value: Option<(Key, &str)>, window: &mut Window, cx: &mut App) {
    let Some((key, text)) = value else {
        *slot = None;
        return;
    };
    if slot.as_ref().is_some_and(|preview| preview.key == key) {
        return;
    }
    let state = cx.new(|cx| {
        let mut state = TextareaState::new(window, cx)
            .default_value(text.to_owned())
            .soft_wrap(false)
            .line_numbers(false)
            .context_menu(false);
        state.set_readonly(true, cx);
        state
    });
    *slot = Some(Preview {
        key,
        state,
        height: height(text),
    });
}

impl Editors {
    pub(super) fn match_text(
        &self,
        view: &RegexWorkspace,
        cx: &mut Context<RegexWorkspace>,
    ) -> Option<AnyElement> {
        self.matched
            .as_ref()
            .map(|preview| preview.render(view, cx))
    }

    pub(super) fn capture_text(
        &self,
        view: &RegexWorkspace,
        cx: &mut Context<RegexWorkspace>,
    ) -> Option<AnyElement> {
        self.capture
            .as_ref()
            .map(|preview| preview.render(view, cx))
    }
}

fn select_all_and_reveal(state: &Entity<TextareaState>, window: &mut Window, cx: &mut App) {
    state.update(cx, |input, cx| {
        input.select_all(window, cx);
        let end = input.selected_range().end;
        input.reveal_range_centered(end..end, cx);
    });
}

impl Preview {
    fn render(&self, view: &RegexWorkspace, cx: &mut Context<RegexWorkspace>) -> AnyElement {
        let Key {
            revision,
            matched,
            group,
            ..
        } = self.key;
        let (id, label) = match group {
            Some(group) => (
                format!(
                    "regex-selected-capture-full-text-{revision}-{}-{group}",
                    matched.index()
                ),
                "Full capture text",
            ),
            None => (
                format!(
                    "regex-selected-match-full-text-{revision}-{}",
                    matched.index()
                ),
                "Full match text",
            ),
        };
        let receipt = view.mount.receipt.clone();
        let key = self.key;
        let editor = self.state.entity_id();
        let focused_editor = move |view: &RegexWorkspace, window: &mut Window, cx: &mut App| {
            if !selected_detail_current(
                view,
                &receipt,
                revision,
                key.information_generation,
                matched,
                window,
                cx,
            ) {
                return None;
            }
            let current = match group {
                Some(group)
                    if view
                        .expanded_capture_text
                        .contains(&(revision, matched, group)) =>
                {
                    view.mount.previews.capture.as_ref()
                }
                None if view.expanded_match_text.contains(&(revision, matched)) => {
                    view.mount.previews.matched.as_ref()
                }
                _ => None,
            };
            let current = current?;
            if current.key != key
                || current.state.entity_id() != editor
                || !current.state.focus_handle(cx).is_focused(window)
            {
                return None;
            }
            Some(current.state.clone())
        };
        let copy_editor = focused_editor.clone();
        div()
            .id(SharedString::from(id))
            .w_full()
            .min_w(px(0.))
            .h(self.height)
            .flex_shrink_0()
            .capture_action(cx.listener(move |view, _: &input::SelectAll, window, cx| {
                cx.stop_propagation();
                if let Some(state) = focused_editor(view, window, cx) {
                    select_all_and_reveal(&state, window, cx);
                }
            }))
            // Intercept Kit's raw clipboard path even for a collapsed selection.
            // The checked worker copies from the evaluated session, never the editor.
            .capture_action(cx.listener(move |view, _: &input::Copy, window, cx| {
                cx.stop_propagation();
                let Some(state) = copy_editor(view, window, cx) else {
                    return;
                };
                let range = state.read(cx).selected_range();
                if range.is_empty() {
                    return;
                }
                view.clipboard_action(
                    super::super::regex_clipboard::Action::Preview {
                        revision,
                        matched,
                        group,
                        start: range.start,
                        end: range.end,
                    },
                    window,
                    cx,
                );
            }))
            .capture_action(|_: &input::Cut, _, cx| cx.stop_propagation())
            .capture_action(|_: &input::Paste, _, cx| cx.stop_propagation())
            .child(
                Textarea::new(&self.state)
                    .readonly(true)
                    .bordered(true)
                    .aria_label(label)
                    .font_family("Consolas")
                    .w_full()
                    .min_w(px(0.))
                    .h(self.height),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{capture_text, height, px, selected};
    use multi_launcher::regex_tester::RegexSession;
    use std::time::{Duration, Instant};

    #[::core::prelude::v1::test]
    fn replacement_editor_preserves_selection_only_for_the_current_result() {
        use super::*;
        struct Fixture;
        impl Render for Fixture {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
        });
        let handle = app.open_window(size(px(320.), px(180.)), |_, _| Fixture);
        handle
            .update(&mut app, |_, window, cx| {
                let mut slot = None;
                let text = "é🦀\r\n";
                sync_replacement(&mut slot, Some((1, 2, text)), window, cx);
                let state = slot.as_ref().unwrap().state.clone();
                assert!(!state.read(cx).is_editable());
                super::select_all_and_reveal(&state, window, cx);
                assert_eq!(state.read(cx).selected_text().to_string(), text);
                sync_replacement(&mut slot, Some((1, 2, text)), window, cx);
                assert_eq!(slot.as_ref().unwrap().state.entity_id(), state.entity_id());
                for next in [(2, 2, text), (2, 3, text), (2, 3, "changed")] {
                    let previous = slot.as_ref().unwrap().state.entity_id();
                    sync_replacement(&mut slot, Some(next), window, cx);
                    assert_ne!(slot.as_ref().unwrap().state.entity_id(), previous);
                }
                sync_replacement(&mut slot, None, window, cx);
                assert!(slot.is_none());
            })
            .unwrap();
    }

    #[test]
    fn stale_and_unmatched_values_are_absent_but_empty_captures_are_literal() {
        let mut session = RegexSession::default();
        session.draft.pattern = "(a)?(?P<empty>b*)".into();
        session.draft.test_text.clear();
        let now = Instant::now();
        session.mark_changed(now);
        assert!(session.tick(now + Duration::from_millis(200)));
        session.select_match(0);
        let matched = selected(&session).unwrap();
        assert_eq!(capture_text(matched, 0), None);
        assert_eq!(capture_text(matched, 1), Some((2, "")));
        assert_eq!(capture_text(matched, 2), None);
        session.draft.test_text.push('b');
        session.mark_changed(now);
        assert!(selected(&session).is_none());
        assert_eq!(height(""), px(60.));
        assert_eq!(height("a\nb\nc\n"), px(92.));
        assert_eq!(height(&"x\n".repeat(100)), px(120.));
    }

    #[test]
    fn literal_readonly_editor_is_retained_only_for_the_same_disclosure() {
        use super::*;
        struct Fixture;
        impl Render for Fixture {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
        });
        let handle = app.open_window(size(px(320.), px(180.)), |_, _| Fixture);
        handle
            .update(&mut app, |_, window, cx| {
                let mut slot = None;
                let text = "é🦀\r\n**literal** [link](path)\n";
                let key = Key {
                    revision: 1,
                    information_generation: 2,
                    matched: MatchId::new(0),
                    group: None,
                };
                sync(&mut slot, Some((key, text)), window, cx);
                let state = slot.as_ref().unwrap().state.clone();
                assert!(!state.read(cx).is_editable());
                select_all_and_reveal(&state, window, cx);
                assert_eq!(state.read(cx).selected_range(), 0..text.len());
                assert_eq!(state.read(cx).selected_text().to_string(), text);
                assert_eq!(state.read(cx).value().as_ref(), text);
                sync(&mut slot, Some((key, text)), window, cx);
                assert_eq!(slot.as_ref().unwrap().state.entity_id(), state.entity_id());
                for next in [
                    Key { revision: 2, ..key },
                    Key {
                        information_generation: 3,
                        ..key
                    },
                    Key {
                        matched: MatchId::new(1),
                        ..key
                    },
                    Key {
                        group: Some(1),
                        ..key
                    },
                ] {
                    let previous = slot.as_ref().unwrap().state.entity_id();
                    sync(&mut slot, Some((next, text)), window, cx);
                    assert_ne!(slot.as_ref().unwrap().state.entity_id(), previous);
                    sync(&mut slot, Some((key, text)), window, cx);
                }
                sync(&mut slot, None, window, cx);
                assert!(slot.is_none());
            })
            .unwrap();
    }
}
