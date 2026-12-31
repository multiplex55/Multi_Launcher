//! Individually focusable filter radios with focus-only Jump targets.
use super::*;
use gpui_kit::{
    Axis,
    base::{Radio, RadioGroup},
};
use multi_launcher::launcher::jump_mode::TargetKind;
use std::rc::Rc;

fn option_id(group: &str, index: usize) -> String {
    format!("{group}/{index}")
}

fn neighbor(index: usize, count: usize, key: &str) -> Option<usize> {
    if index >= count || count < 2 {
        return None;
    }
    match key {
        "left" | "up" => Some((index + count - 1) % count),
        "right" | "down" => Some((index + 1) % count),
        _ => None,
    }
}

fn radio_contents(
    caption: &str,
    checked: bool,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0()
        .child(
            div()
                .size(px(15.0))
                .flex_shrink_0()
                .rounded_full()
                .border_1()
                .border_color(appearance::to_hsla(palette.control_border))
                .flex()
                .items_center()
                .justify_center()
                .when(checked, |ring| {
                    ring.child(
                        div()
                            .size(px(9.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(appearance::to_hsla(palette.accent)),
                    )
                }),
        )
        .child(Label::new(caption.to_owned()).whitespace_nowrap().flex_shrink_0())
}

fn reserve_radio_hint(radio: Radio, hint_space: Option<(f32, f32)>) -> Radio {
    radio.when_some(hint_space, |radio, (width, height)| {
        radio.pr(px(width + 3.0)).min_h(px(height.max(24.0)))
    })
}

impl FileSearchView {
    /// Focus changes, including Jump and arrow navigation, leave the draft intact.
    /// Selection is requested only by the radio's explicit activation.
    pub(super) fn radio_options<T: Copy + PartialEq + 'static>(
        &self,
        group: &'static str,
        label: &'static str,
        axis: Axis,
        options: &[(T, &'static str)],
        selected: T,
        disabled: bool,
        widths: Option<&[f32]>,
        cx: &Context<Self>,
        select: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let palette = appearance::current(cx).palette;
        let handles: Vec<_> = options
            .iter()
            .enumerate()
            .map(|(index, _)| {
                self.radio_focus
                    .borrow_mut()
                    .entry(option_id(group, index))
                    .or_insert_with(|| cx.focus_handle())
                    .clone()
            })
            .collect();
        let navigation = handles.clone();
        let owner = cx.weak_entity();
        let select = Rc::new(select);
        RadioGroup::new(group)
            .axis(axis)
            .aria_label(label)
            .flex()
            .gap(px(6.0))
            .max_w_full()
            .when(axis == Axis::Vertical, |group| {
                group.flex_col().items_start()
            })
            .when(axis == Axis::Horizontal, |group| {
                group.flex_row().flex_wrap().items_center()
            })
            .on_key_down(move |event, window, app| {
                if disabled || event.keystroke.modifiers != Modifiers::default() {
                    return;
                }
                let Some(index) = navigation.iter().position(|focus| focus.is_focused(window))
                else {
                    return;
                };
                if let Some(next) = neighbor(index, navigation.len(), event.keystroke.key.as_str())
                {
                    window.prevent_default();
                    app.stop_propagation();
                    navigation[next].focus(window, app);
                }
            })
            .children(
                options
                    .iter()
                    .enumerate()
                    .map(|(index, &(value, caption))| {
                        let name = option_id(group, index);
                        let focus = handles[index].clone();
                        let checked = value == selected;
                        let owner = owner.clone();
                        let select = select.clone();
                        let hint_space = (!disabled).then(|| self.radio_hint_space(cx)).flatten();
                        let radio = Radio::new(name.clone())
                            .checked(checked)
                            .disabled(disabled)
                            .track_focus(&focus)
                            .set_position(index + 1, options.len())
                            .accessibility_label(caption)
                            .flex()
                            .items_center()
                            .min_h(px(24.0))
                            .flex_shrink_0()
                            .border_1()
                            .rounded_sm()
                            .border_color(gpui::transparent_black())
                            .focus_visible(move |style| {
                                style.border_color(appearance::to_hsla(palette.focus))
                            })
                            .when(disabled, |radio| radio.opacity(0.55))
                            .when_some(
                                widths.and_then(|widths| widths.get(index)).copied(),
                                |radio, width| radio.min_w(px(width)),
                            )
                            .child(radio_contents(caption, checked, palette))
                            .on_change(move |_, _, window, app| {
                                let _ =
                                    owner.update(app, |view, cx| select(view, value, window, cx));
                            });
                        let radio = reserve_radio_hint(radio, hint_space);
                        self.form_section(
                            if disabled {
                                radio.into_any_element()
                            } else {
                                self.jump_wrap(
                                    radio,
                                    &name,
                                    caption,
                                    TargetKind::Selectable,
                                    &focus,
                                    None,
                                    cx,
                                )
                            },
                            cx,
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{neighbor, option_id};

    #[::core::prelude::v1::test]
    fn radio_navigation_wraps_without_selecting() {
        assert_eq!(neighbor(0, 3, "left"), Some(2));
        assert_eq!(neighbor(2, 3, "right"), Some(0));
        assert_eq!(neighbor(1, 3, "up"), Some(0));
        assert_eq!(neighbor(1, 3, "down"), Some(2));
        assert_eq!(neighbor(1, 3, "enter"), None);
        assert_eq!(neighbor(3, 3, "right"), None);
        assert_eq!(neighbor(0, 0, "down"), None);
        assert_eq!(neighbor(0, 1, "down"), None);
    }

    #[::core::prelude::v1::test]
    fn radio_targets_have_distinct_stable_ids() {
        assert_eq!(
            option_id("file-search-date-options", 2),
            "file-search-date-options/2"
        );
        assert_ne!(
            option_id("file-search-date-options", 0),
            option_id("file-search-size-options", 0)
        );
        assert_ne!(
            option_id("file-search-date-options", 0),
            option_id("file-search-date-options", 1)
        );
    }
}

#[cfg(all(test, debug_assertions))]
mod rendered_tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct RadioLayoutHost {
        contents: Rc<RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>,
        radio: Rc<RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>,
        hint_space: Option<(f32, f32)>,
    }

    impl Render for RadioLayoutHost {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let contents_bounds = self.contents.clone();
            let radio_bounds = self.radio.clone();
            let contents = radio_contents("Files", true, appearance::current(cx).palette)
                .on_children_prepainted(move |bounds, _, _| *contents_bounds.borrow_mut() = bounds);
            let radio = reserve_radio_hint(
                Radio::new("layout-radio")
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .min_w(px(48.0))
                    .min_h(px(24.0))
                    .border_1()
                    .child(contents),
                self.hint_space,
            );
            div().flex().w(px(48.0))
                .on_children_prepainted(move |bounds, _, _| *radio_bounds.borrow_mut() = bounds)
                .child(radio)
        }
    }

    #[::core::prelude::v1::test]
    fn narrow_radio_keeps_round_indicator_label_and_jump_space() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            )
        });
        for hint_space in [None, Some((28.0, 22.0))] {
            let contents = Rc::new(RefCell::new(Vec::new()));
            let radio = Rc::new(RefCell::new(Vec::new()));
            let handle = app.open_window(size(px(120.0), px(80.0)), |_, _| RadioLayoutHost {
                contents: contents.clone(),
                radio: radio.clone(),
                hint_space,
            });
            let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let contents = contents.borrow();
            let radio = radio.borrow();
            assert_eq!(contents.len(), 2);
            assert_eq!(radio.len(), 1);
            let (ring, label) = (contents[0], contents[1]);
            assert_eq!(ring.size.width, px(15.0));
            assert_eq!(ring.size.height, px(15.0));
            assert!(label.size.width > px(0.0));
            assert!(ring.right() <= label.left());
            let reserved = hint_space.map_or(0.0, |(width, _)| width + 3.0);
            assert!(radio[0].right() - label.right() >= px(reserved));
        }
    }

    struct RadioHost {
        view: Entity<FileSearchView>,
        changes: Rc<Cell<usize>>,
    }

    impl Render for RadioHost {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let changes = self.changes.clone();
            self.view.update(cx, |view, cx| {
                view.radio_options(
                    "test-filter",
                    "Test filter",
                    Axis::Horizontal,
                    &[(0usize, "First"), (1, "Second"), (2, "Third")],
                    0,
                    false,
                    None,
                    cx,
                    move |_, value, _, _| changes.set(value),
                )
            })
        }
    }

    #[::core::prelude::v1::test]
    fn focus_and_arrows_leave_draft_unchanged_until_explicit_activation() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            )
        });
        let changes = Rc::new(Cell::new(0));
        let handle = app.open_window(size(px(600.0), px(300.0)), |window, cx| RadioHost {
            view: cx.new(|cx| {
                FileSearchView::new(
                    window,
                    cx,
                    WeakEntity::new_invalid(),
                    Arc::new(RestartAdmission::default()),
                    multi_launcher::activity::ActivityCenter::new(),
                    FileSearchSettings::default(),
                    None,
                )
            }),
            changes: changes.clone(),
        });
        let view = handle
            .update(&mut app, |host, _, _| host.view.clone())
            .unwrap();
        let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.update(|window, cx| {
            let focus = view.read(cx)
                .radio_focus
                .borrow()
                .get("test-filter/0")
                .unwrap()
                .clone();
            focus.focus(window, cx);
        });
        assert_eq!(changes.get(), 0);
        visual.simulate_keystrokes("right");
        assert_eq!(changes.get(), 0);
        visual.update(|window, cx| {
            assert!(
                view.read(cx)
                    .radio_focus
                    .borrow()
                    .get("test-filter/1")
                    .unwrap()
                    .is_focused(window)
            );
        });
        // Base Radio completes its keyboard click on release.
        let activate = |visual: &mut gpui_test::VisualTestContext, key: &'static str| {
            let keystroke = Keystroke::parse(key).unwrap();
            visual.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            visual.simulate_event(KeyUpEvent { keystroke });
        };
        activate(&mut visual, "space");
        assert_eq!(changes.get(), 1);
        visual.simulate_keystrokes("left left");
        assert_eq!(changes.get(), 1);
        activate(&mut visual, "enter");
        assert_eq!(changes.get(), 2);
    }
}
