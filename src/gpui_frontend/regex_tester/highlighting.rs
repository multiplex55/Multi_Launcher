//! Test Text presentation belongs to the current editor mount, never the draft.
use super::*;
use gpui::Hsla;
use gpui_kit::base::input::TextDecoration;
use gpui_kit::component::ActiveTheme;
use multi_launcher::regex_tester::session::EvaluatedText;

#[derive(Clone, Copy, PartialEq)]
struct Stamp {
    revision: u64,
    selected: Option<usize>,
    fill: Hsla,
    foreground: Hsla,
    marker: Hsla,
}

#[derive(Default)]
pub(super) struct Highlights {
    stamp: Option<Stamp>,
    markers: Arc<[(usize, bool)]>,
}

fn project(
    view: &EvaluatedText<'_>,
    source: &str,
    fill: Hsla,
    foreground: Hsla,
) -> (Vec<TextDecoration>, Vec<(usize, bool)>) {
    let mut decorations = Vec::new();
    let mut markers = Vec::new();
    if view.applies_to(source) {
        for (index, matched) in view.matches.iter().enumerate() {
            let range = matched.span.as_range();
            let active = view.selected_index == Some(index);
            if range.is_empty() {
                markers.push((range.start, active));
            } else {
                decorations.push(TextDecoration::new(
                    range,
                    HighlightStyle {
                        background_color: Some(if active { fill } else { fill.opacity(0.35) }),
                        color: active.then_some(foreground),
                        ..Default::default()
                    },
                ));
            }
        }
    }
    (decorations, markers)
}

impl RegexWorkspace {
    pub(super) fn refresh_highlights(&mut self, cx: &mut Context<Self>) {
        let (source, view) = self.session.text_edit_parts();
        let text = &self.mount.text;
        let stamp = (!view.matches.is_empty()
            && view.applies_to(source)
            && text.read(cx).text() == source.as_str())
        .then(|| Stamp {
            revision: view.revision,
            selected: view.selected_index,
            fill: cx.theme().accent,
            foreground: cx.theme().accent_foreground,
            marker: cx.theme().foreground,
        });
        if self.mount.highlights.stamp == stamp
            && (stamp.is_some() || text.read(cx).decorations().is_empty())
        {
            return;
        }
        let (decorations, markers) = stamp.map_or_else(Default::default, |colors| {
            project(&view, source, colors.fill, colors.foreground)
        });
        self.mount.highlights = Highlights {
            stamp,
            markers: markers.into(),
        };
        text.update(cx, |editor, cx| editor.set_decorations(decorations, cx));
    }

    pub(super) fn reveal_selected_text(&mut self, cx: &mut Context<Self>) {
        let (source, view) = self.session.text_edit_parts();
        let Some(matched) = view
            .selected_index
            .and_then(|index| view.matches.get(index))
        else {
            return;
        };
        if view.applies_to(source) && self.mount.text.read(cx).text() == source.as_str() {
            let range = matched.span.as_range();
            self.mount
                .text
                .update(cx, |editor, cx| editor.reveal_range_centered(range, cx));
        }
    }
}

fn marker_bounds(mut caret: Bounds<Pixels>, clip: Bounds<Pixels>, active: bool) -> Bounds<Pixels> {
    let width = if active { 3. } else { 2. };
    caret.origin.x -= px(width * 0.5);
    caret.size.width = px(width);
    caret.intersect(&clip)
}

impl Highlights {
    pub(super) fn overlay(&self, text: &Entity<TextareaState>) -> Option<AnyElement> {
        let colors = self.stamp?;
        if self.markers.is_empty() {
            return None;
        }
        let markers = self.markers.clone();
        let text = text.clone();
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, app| {
                    let editor = text.read(app);
                    let clip = editor.input_bounds().intersect(&bounds);
                    for &(offset, active) in markers.iter() {
                        let Some(caret) = editor.range_to_bounds(&(offset..offset)) else {
                            continue;
                        };
                        let visible = marker_bounds(caret, clip, active);
                        if visible.size.width > px(0.) && visible.size.height > px(0.) {
                            window.paint_quad(gpui::fill(
                                visible,
                                if active { colors.marker } else { colors.fill },
                            ));
                        }
                    }
                },
            )
            // Anchor to the editor wrapper. A full-size absolute sibling with
            // auto insets can start below the textarea at its static position.
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{marker_bounds, project};
    use gpui_kit::gpui::{self, Bounds, point, px, size};
    use multi_launcher::regex_tester::RegexSession;
    use std::time::{Duration, Instant};

    fn evaluate(pattern: &str, source: &str) -> RegexSession {
        let mut session = RegexSession::default();
        session.draft.pattern = pattern.into();
        session.draft.test_text = source.into();
        let now = Instant::now();
        session.mark_changed(now);
        session.tick(now + Duration::from_secs(1));
        session
    }

    #[test]
    fn regex_highlights_right_edge_keeps_half_of_centered_marker() {
        let clip = Bounds::new(point(px(10.), px(0.)), size(px(90.), px(40.)));
        let caret = Bounds::new(point(px(100.), px(5.)), size(px(0.), px(16.)));
        for (active, remaining) in [(true, 1.5), (false, 1.)] {
            let visible = marker_bounds(caret, clip, active);
            assert_eq!(visible.origin.x, px(100. - remaining));
            assert_eq!(visible.size.width, px(remaining));
            assert_eq!(visible.size.height, px(16.));
        }
    }

    #[test]
    fn regex_highlights_follow_utf8_selection_and_retire_on_edit() {
        let mut session = evaluate("é", "éaé");
        session.select_match(1);
        let fill = gpui::blue();
        let foreground = gpui::white();
        let (source, view) = session.text_edit_parts();
        let (spans, markers) = project(&view, source, fill, foreground);
        assert!(markers.is_empty());
        assert_eq!(spans[0].range, 0..2);
        assert_eq!(spans[0].style.color, None);
        assert_eq!(spans[0].style.background_color, Some(fill.opacity(0.35)));
        assert_eq!(spans[1].range, 3..5);
        assert_eq!(spans[1].style.color, Some(foreground));
        assert_eq!(spans[1].style.background_color, Some(fill));
        assert!(project(&view, "ébé", fill, foreground).0.is_empty());
        session.mark_changed(Instant::now());
        let (source, view) = session.text_edit_parts();
        assert!(project(&view, source, fill, foreground).0.is_empty());
    }

    #[test]
    fn regex_highlights_empty_ranges_and_errors() {
        for (pattern, source, expected) in [
            ("^|$", "é", vec![(0, true), (2, false)]),
            ("", "", vec![(0, true)]),
            ("(", "é", vec![]),
        ] {
            let mut session = evaluate(pattern, source);
            let (source, view) = session.text_edit_parts();
            let (spans, markers) = project(&view, source, gpui::blue(), gpui::white());
            assert!(spans.is_empty());
            assert_eq!(markers, expected);
        }
    }
}
