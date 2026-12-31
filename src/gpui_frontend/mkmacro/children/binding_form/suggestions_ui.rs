use super::*;
use gpui::{FocusHandle, ScrollHandle};
use gpui_kit::component::popover::Popover;

type Select = std::rc::Rc<dyn Fn(&str, &mut Window, &mut App)>;
type Choices = std::rc::Rc<Vec<(String, String, String)>>;

struct SuggestionState {
    highlighted: usize,
    focus: FocusHandle,
    trigger: FocusHandle,
    scroll: ScrollHandle,
}

fn next_highlight(current: usize, count: usize, down: bool) -> usize {
    if count == 0 {
        return 0;
    }
    if down {
        current.saturating_add(1).min(count - 1)
    } else {
        current.saturating_sub(1).min(count - 1)
    }
}

pub(super) fn menu(
    id: (&'static str, u64),
    field: EntityId,
    choices: Vec<(String, String, String)>,
    select: Select,
    enabled: bool,
) -> AnyElement {
    if !enabled {
        return Button::new(id)
            .small()
            .label("Suggestions ▾")
            .accessibility_label("Suggestions")
            .disabled(true)
            .tab_stop(false)
            .into_any_element();
    }
    Suggestions {
        id,
        field,
        choices: std::rc::Rc::new(choices),
        select,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct Suggestions {
    id: (&'static str, u64),
    field: EntityId,
    choices: Choices,
    select: Select,
}

impl RenderOnce for Suggestions {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            format!("{}-{}-{:?}-state", self.id.0, self.id.1, self.field),
            app,
            |_, cx| SuggestionState {
                highlighted: 0,
                focus: cx.focus_handle(),
                trigger: cx.focus_handle(),
                scroll: ScrollHandle::new(),
            },
        );
        let focus = state.read(app).focus.clone();
        let trigger = state.read(app).trigger.clone();
        let opening_state = state.clone();
        let content_state = state.clone();
        let choices = self.choices;
        let select = self.select;
        let pointer_state = state.downgrade();
        let pointer_focus = trigger.clone();
        let popover = Popover::new(format!(
            "{}-{}-{:?}-popover",
            self.id.0, self.id.1, self.field
        ))
        .trigger(
            Button::new(self.id)
                .small()
                .label("Suggestions ▾")
                .accessibility_label("Suggestions")
                .track_focus(&trigger)
                .tab_stop(true),
        )
        .track_focus(&focus)
        .on_open_change(move |open, _, app| {
            if *open {
                opening_state.update(app, |state, cx| {
                    state.highlighted = 0;
                    state.scroll.scroll_to_item(0);
                    cx.notify();
                });
            }
        })
        .content(move |_, _, cx| {
            let popup = cx.entity().downgrade();
            let highlighted = content_state.read(cx).highlighted;
            let focus = content_state.read(cx).focus.clone();
            let scroll = content_state.read(cx).scroll.clone();
            let keys = content_state.clone();
            let key_choices = choices.clone();
            let key_select = select.clone();
            let key_popup = popup.clone();
            let mut list = div()
                .id("binding-suggestion-list")
                .key_context("MkMacroSuggestions")
                .track_focus(&focus)
                .capture_key_down(move |event: &KeyDownEvent, window, app| {
                    if event.keystroke.modifiers != Modifiers::default()
                        || !focus.contains_focused(window, app)
                    {
                        return;
                    }
                    match event.keystroke.key.as_str() {
                        "up" | "down" => {
                            keys.update(app, |state, cx| {
                                state.highlighted = next_highlight(
                                    state.highlighted,
                                    key_choices.len(),
                                    event.keystroke.key == "down",
                                );
                                if !key_choices.is_empty() {
                                    state.scroll.scroll_to_item(state.highlighted);
                                }
                                cx.notify();
                            });
                        }
                        "enter" => {
                            if !event.is_held
                                && let Some((name, _, _)) =
                                    key_choices.get(keys.read(app).highlighted)
                            {
                                key_select(name, window, app);
                                let _ =
                                    key_popup.update(app, |popup, cx| popup.dismiss(window, cx));
                            }
                        }
                        "escape" => {
                            if !event.is_held {
                                let _ =
                                    key_popup.update(app, |popup, cx| popup.dismiss(window, cx));
                            }
                        }
                        _ => return,
                    }
                    window.prevent_default();
                    app.stop_propagation();
                })
                .flex()
                .flex_col()
                .gap_1()
                .max_h(px(260.))
                .overflow_y_scroll()
                .track_scroll(&scroll);
            if choices.is_empty() {
                list = list.child(
                    Label::new("No compatible variables are available before this step.")
                        .id("binding-suggestions-empty")
                        .whitespace_normal(),
                );
            }
            for (index, (name, label, detail)) in choices.iter().enumerate() {
                let name = name.clone();
                let detail = detail.clone();
                let select = select.clone();
                let popup = popup.clone();
                let hover = content_state.clone();
                list = list.child(
                    div()
                        .id(("binding-suggestion-row", index as u64))
                        .tooltip(move |_, cx| {
                            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(detail.clone()))
                                .into()
                        })
                        .on_hover(move |entered, _, app| {
                            if *entered {
                                hover.update(app, |state, cx| {
                                    if state.highlighted != index {
                                        state.highlighted = index;
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .child(
                            Button::new(("binding-suggestion-option", index as u64))
                                .small()
                                .label(label.clone())
                                .accessibility_label(label.clone())
                                .selected(index == highlighted)
                                .tab_stop(false)
                                .on_click(move |_, window, app| {
                                    select(&name, window, app);
                                    let _ =
                                        popup.update(app, |popup, cx| popup.dismiss(window, cx));
                                }),
                        ),
                );
            }
            list
        });
        div()
            .capture_any_mouse_down(move |event, window, app| {
                if event.button == MouseButton::Left && pointer_state.is_upgradable() {
                    pointer_focus.focus(window, app);
                }
            })
            .child(popover)
    }
}

#[cfg(test)]
mod tests {
    use super::next_highlight;

    #[::core::prelude::v1::test]
    fn suggestion_navigation_starts_at_first_and_clamps() {
        assert_eq!(next_highlight(0, 3, false), 0);
        assert_eq!(next_highlight(0, 3, true), 1);
        assert_eq!(next_highlight(2, 3, true), 2);
        assert_eq!(next_highlight(2, 3, false), 1);
        assert_eq!(next_highlight(0, 0, true), 0);
    }
}
