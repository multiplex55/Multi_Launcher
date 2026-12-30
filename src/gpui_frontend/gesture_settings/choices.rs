//! Retain a focus handle per option so keyboard navigation and Jump can
//! inspect a choice without applying a live setting.
use super::*;
use gpui_kit::base::{
    FocusTrapElement,
    actions::{Cancel, Confirm, SelectDown, SelectUp},
};
use gpui_kit::component::{Sizable as _, Size};
use std::cell::Cell;

#[derive(Clone)]
pub(super) struct ChoiceOwner {
    pub(super) editor: WeakEntity<GestureSettingsEditor>,
    pub(super) mount: utility_mount::MountReceipt,
}

pub(super) struct Choice {
    pub(super) target: GestureTarget,
    pub(super) handles: Vec<FocusHandle>,
    pub(super) focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
    position: Point<Pixels>,
    trigger: FocusHandle,
    entries: Vec<(&'static str, bool, Edit)>,
    snapshot: MouseGestureSettings,
    _blur: Subscription,
    _activation: Subscription,
}

pub(super) fn trigger<T: Copy + Eq + 'static, const N: usize>(
    target: GestureTarget,
    owner: ChoiceOwner,
    jump: &jump::Paint,
    cx: &App,
    id: &'static str,
    focus: &FocusHandle,
    current: T,
    disabled: bool,
    options: [(T, &'static str); N],
    edit: fn(T) -> Edit,
) -> AnyElement {
    let caption = options
        .iter()
        .find_map(|(value, label)| (*value == current).then_some(*label))
        .unwrap_or_default();
    let position = Rc::new(Cell::new(None));
    let anchor = position.clone();
    let trigger = focus.clone();
    let ChoiceOwner { editor, mount } = owner;
    let control = div()
        .id(id)
        .accessibility_id(id)
        .relative()
        .child(
            Button::new(id)
                .track_focus(focus)
                .label(caption)
                .with_size(Size::Small)
                .disabled(disabled)
                .on_click(move |_, window, app| {
                    let Some(position) = position.get() else {
                        return;
                    };
                    let _ = editor.update(app, |view, cx| {
                        if !mount.matches(&view.mount) || !view.settings_host_current(window, cx) {
                            return;
                        }
                        let Some(session) = &view.session else {
                            return;
                        };
                        let mut snapshot = session.shown().clone();
                        if edit(current).apply(&mut snapshot) {
                            return;
                        }
                        let entries = options
                            .iter()
                            .map(|&(value, label)| (label, value == current, edit(value)))
                            .collect();
                        view.open_choice(
                            target,
                            trigger.clone(),
                            entries,
                            position,
                            snapshot,
                            window,
                            cx,
                        );
                    });
                }),
        )
        .child(
            canvas(
                move |bounds, _, _| {
                    anchor.set(Some(bounds.origin + point(px(0.), bounds.size.height)))
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
    jump.field(target, control, cx)
}

fn next_option(current: Option<usize>, len: usize, key: &str) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match key {
        "home" => Some(0),
        "end" => Some(len - 1),
        "down" => Some(current.map_or(0, |i| (i + 1) % len)),
        "up" => Some(current.map_or(len - 1, |i| (i + len - 1) % len)),
        _ => None,
    }
}

impl GestureSettingsEditor {
    fn open_choice(
        &mut self,
        target: GestureTarget,
        trigger: FocusHandle,
        entries: Vec<(&'static str, bool, Edit)>,
        position: Point<Pixels>,
        snapshot: MouseGestureSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.choice.is_some() || entries.is_empty() {
            return;
        }
        let focus = cx.focus_handle();
        let owner = focus.clone();
        let blur = cx.on_focus_out(&focus, window, move |_, _, window, cx| {
            let owner = owner.clone();
            let editor = cx.weak_entity();
            window.defer(cx, move |window, app| {
                let _ = editor.update(app, |view, cx| {
                    if !owner.contains_focused(window, cx) {
                        view.dismiss_choice(&owner, cx);
                    }
                });
            });
        });
        let owner = focus.clone();
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.dismiss_choice(&owner, cx);
            }
        });
        self.jump = jump::Paint::default();
        self.choice = Some(Choice {
            target,
            handles: entries
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            focus: focus.clone(),
            scroll: ScrollHandle::new(),
            position,
            trigger,
            entries,
            snapshot,
            _blur: blur,
            _activation: activation,
        });
        focus.focus(window, cx);
        cx.notify();
    }

    fn dismiss_choice(&mut self, owner: &FocusHandle, cx: &mut Context<Self>) {
        if self
            .choice
            .as_ref()
            .is_some_and(|choice| choice.focus == *owner)
        {
            self.choice = None;
            self.jump = jump::Paint::default();
            cx.notify();
        }
    }

    pub(super) fn retire_stale_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(choice) = &self.choice
            && (!self.settings_host_current(window, cx)
                || self.session.as_ref().map(Session::shown) != Some(&choice.snapshot))
        {
            self.choice = None;
            self.jump = jump::Paint::default();
        }
    }

    fn choice_current(
        &self,
        owner: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<&Choice> {
        self.choice.as_ref().filter(|choice| {
            choice.focus == *owner
                && choice.focus.contains_focused(window, cx)
                && self.settings_host_current(window, cx)
                && self.session.as_ref().map(Session::shown) == Some(&choice.snapshot)
        })
    }

    fn choose(
        &mut self,
        owner: &FocusHandle,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(choice) = self.choice_current(owner, window, cx) else {
            return;
        };
        let edit = index.and_then(|index| choice.entries.get(index).map(|entry| entry.2.clone()));
        let trigger = choice.trigger.clone();
        self.dismiss_choice(owner, cx);
        trigger.focus(window, cx);
        if let Some(edit) = edit {
            self.edit(edit, window, cx);
        }
    }

    fn choice_key(
        &mut self,
        owner: &FocusHandle,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(choice) = self.choice_current(owner, window, cx) else {
            return;
        };
        let selected = choice
            .handles
            .iter()
            .position(|handle| handle.is_focused(window));
        if let Some(index) = next_option(selected, choice.entries.len(), key) {
            choice.handles[index].focus(window, cx);
            choice.scroll.scroll_to_item(index);
            cx.notify();
        } else if key == "escape" {
            self.choose(owner, None, window, cx);
        } else if key == "enter" || key == "space" {
            if selected.is_some() {
                self.choose(owner, selected, window, cx);
            }
        } else {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    pub(super) fn render_choice(
        &self,
        publisher: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let choice = self.choice.as_ref()?;
        let palette = appearance::current(cx).palette;
        let focus = appearance::to_hsla(palette.focus);
        let selected = appearance::to_hsla(palette.selection_fill);
        let hover = appearance::to_hsla(palette.control_hover_fill);
        let mut rows = div()
            .id("gesture-choice-rows")
            .flex()
            .flex_col()
            .p_1()
            .max_h((window.viewport_size().height - px(18.)).max(px(40.)))
            .overflow_y_scroll()
            .track_scroll(&choice.scroll);
        for (index, (label, checked, _)) in choice.entries.iter().enumerate() {
            let click = choice.focus.clone();
            let hover_owner = choice.focus.clone();
            let row = div()
                .id(("gesture-choice-row", index))
                .role(gpui_kit::accesskit::Role::MenuItem)
                .aria_label(*label)
                .track_focus(&choice.handles[index])
                .flex()
                .items_center()
                .px_1()
                .min_h(gpui::rems(1.875))
                .border_1()
                .border_color(gpui::transparent_black())
                .rounded(px(3.))
                .focus(move |row| row.bg(selected).border_color(focus))
                .hover(move |row| row.bg(hover))
                .child(div().w(px(19.)).child(if *checked { "✓" } else { "" }))
                .child(div().flex_1().min_w_0().whitespace_normal().child(*label))
                .on_hover(cx.listener(move |view, hovered: &bool, window, cx| {
                    if *hovered
                        && !window.last_input_was_keyboard()
                        && let Some(choice) = view.choice_current(&hover_owner, window, cx)
                        && let Some(handle) = choice.handles.get(index)
                    {
                        handle.focus(window, cx);
                    }
                }))
                .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    view.choose(&click, Some(index), window, cx);
                }));
            rows = rows.child(
                div()
                    .flex_shrink_0()
                    .child(self.jump.option(row, label, index, cx)),
            );
        }
        let panel = div()
            .id("gesture-choice-panel")
            .key_context("GestureSettingsChoice")
            .role(gpui_kit::accesskit::Role::Menu)
            .relative()
            .occlude()
            .text_sm()
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .rounded(px(5.))
            .w(px(236.).min((window.viewport_size().width - px(16.)).max(px(40.))))
            .child(rows)
            .children(publisher)
            .focus_trap("gesture-choice-trap", &choice.focus);
        let listener = |key: &'static str| {
            let owner = choice.focus.clone();
            move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                view.choice_key(&owner, key, window, cx)
            }
        };
        let up = listener("up");
        let down = listener("down");
        let enter = listener("enter");
        let escape = listener("escape");
        let cancel = listener("escape");
        let keyboard = choice.focus.clone();
        let outside = choice.focus.clone();
        let popup = div()
            .id("gesture-choice-menu")
            .key_context("PopupMenu")
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default() {
                    if event.is_held
                        && matches!(event.keystroke.key.as_str(), "enter" | "space" | "escape")
                    {
                        cx.stop_propagation();
                        window.prevent_default();
                    } else {
                        view.choice_key(&keyboard, &event.keystroke.key, window, cx);
                    }
                }
            }))
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| up(view, window, cx)))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| down(view, window, cx)))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| enter(view, window, cx)))
            .on_action(cx.listener(move |view, _: &Cancel, window, cx| cancel(view, window, cx)))
            .capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| escape(view, window, cx),
            ))
            .on_mouse_down_out(cx.listener(move |view, _: &MouseDownEvent, window, cx| {
                let Some(choice) = view.choice.take_if(|choice| choice.focus == outside) else {
                    return;
                };
                view.jump = jump::Paint::default();
                cx.notify();
                let editor = cx.weak_entity();
                let mount = view.mount.clone();
                window.defer(cx, move |window, app| {
                    let _ = editor.update(app, |view, cx| {
                        if view.choice.is_none()
                            && mount.matches(&view.mount)
                            && view.settings_host_current(window, cx)
                            && window.focused(cx).is_none_or(|focus| {
                                focus == choice.focus || choice.handles.contains(&focus)
                            })
                        {
                            choice.trigger.focus(window, cx);
                        }
                    });
                });
            }))
            .child(panel);
        Some(
            deferred(
                anchored()
                    .position(choice.position)
                    .snap_to_window_with_margin(px(8.))
                    .anchor(Anchor::TopLeft)
                    .child(div().key_context("MouseGestureSettings").child(popup)),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn gesture_settings_jump_choice_arrows_wrap_without_committing() {
        assert_eq!(next_option(None, 2, "down"), Some(0));
        assert_eq!(next_option(None, 2, "up"), Some(1));
        assert_eq!(next_option(Some(0), 3, "up"), Some(2));
        assert_eq!(next_option(Some(2), 3, "down"), Some(0));
        assert_eq!(next_option(None, 0, "down"), None);
        assert_eq!(next_option(Some(0), 2, "enter"), None);
        assert_eq!(next_option(Some(0), 2, "escape"), None);
    }
}
