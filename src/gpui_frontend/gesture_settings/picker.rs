use super::*;
use multi_launcher::plugins::mouse_gestures::{
    add_ignore_window_title, collect_visible_window_titles,
};

pub(super) struct Picker {
    pub(super) epoch: u64,
    mount: utility_mount::MountReceipt,
    pub(super) ignore_basis: Vec<String>,
    result: Option<Result<Vec<String>, String>>,
}

impl Picker {
    fn offers(&self, epoch: u64, ignore_basis: &[String], title: &str) -> bool {
        self.epoch == epoch
            && self.ignore_basis == ignore_basis
            && self.result.as_ref().is_some_and(|result| {
                result
                    .as_ref()
                    .is_ok_and(|titles| titles.iter().any(|offered| offered == title))
            })
    }
}

impl GestureSettingsEditor {
    fn picker_current(&self, epoch: u64, window: &Window) -> bool {
        self.current_window(window)
            && self
                .picker
                .as_ref()
                .is_some_and(|picker| picker.epoch == epoch && picker.mount.matches(&self.mount))
    }

    pub(super) fn open_window_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cfg!(windows)
            || self.busy()
            || !self.current_window(window)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || self.picker.is_some()
        {
            return;
        }
        let Some(session) = &self.session else { return };
        self.picker_epoch = self.picker_epoch.wrapping_add(1);
        let epoch = self.picker_epoch;
        let mount = self.mount.clone();
        self.picker = Some(Picker {
            epoch,
            mount: mount.clone(),
            ignore_basis: session.shown().ignore_window_titles.clone(),
            result: None,
        });
        let owner = cx.weak_entity();
        let task = cx
            .background_executor()
            .spawn(async { collect_visible_window_titles().map_err(|error| error.to_string()) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if mount.is_current()
                    && mount.matches(&view.mount)
                    && let Some(picker) =
                        view.picker.as_mut().filter(|picker| picker.epoch == epoch)
                {
                    picker.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        window.open_dialog(cx, move |dialog, _, app| {
            let body = owner
                .upgrade()
                .map(|view| view.read(app).render_window_picker(epoch, owner.clone()));
            dialog
                .title("Select window to ignore")
                .width(px(480.0))
                .keyboard(false)
                .close_button(false)
                .overlay_closable(false)
                .children(body)
        });
        cx.notify();
    }

    fn add_picked_title(
        &mut self,
        epoch: u64,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.picker_current(epoch, window) {
            return;
        }
        let (Some(picker), Some(session)) = (&self.picker, &self.session) else {
            return;
        };
        if !picker.offers(epoch, &session.shown().ignore_window_titles, title) {
            return;
        }
        let Some(edit) = session.stage_live_edit(|settings| {
            add_ignore_window_title(&mut settings.ignore_window_titles, title);
        }) else {
            return;
        };
        self.run_with_picker(Work::Live(Box::new(edit), None), Some(epoch), window, cx);
    }

    fn dismiss_window_picker(&mut self, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy() && self.picker_current(epoch, window) && window.has_active_dialog(cx) {
            self.picker = None;
            window.close_dialog(cx);
            cx.notify();
        }
    }

    #[inline(never)]
    fn render_window_picker(&self, epoch: u64, owner: WeakEntity<Self>) -> AnyElement {
        let Some(picker) = self.picker.as_ref().filter(|picker| picker.epoch == epoch) else {
            return Empty.into_any_element();
        };
        let busy = self.busy();
        let escape = owner.clone();

        let close = owner.clone();
        let mut list = div()
            .id("gesture-window-picker-list")
            .max_h(px(280.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        match picker.result.as_ref() {
            None => list = list.child(Label::new("Loading windows…")),
            Some(Err(error)) => {
                list = list.child(Label::new(format!("Failed to enumerate windows: {error}")))
            }
            Some(Ok(titles)) if titles.is_empty() => {
                list = list.child(Label::new("No visible windows found."))
            }
            Some(Ok(titles)) => {
                for (index, title) in titles.iter().enumerate() {
                    let owner = owner.clone();
                    let title = title.clone();
                    let already_ignored = picker
                        .ignore_basis
                        .iter()
                        .any(|ignored| ignored.trim().eq_ignore_ascii_case(&title));
                    let label =
                        Label::new(title.clone()).id(("gesture-window-picker-title", index));
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new(("gesture-window-picker-add", index))
                                    .label("Add")
                                    .small()
                                    .accessibility_label(format!("Ignore {title}"))
                                    .disabled(busy || already_ignored)
                                    .on_click(move |_, window, app| {
                                        let owner = owner.clone();
                                        let title = title.clone();
                                        window.defer(app, move |window, app| {
                                            let _ = owner.update(app, |view, cx| {
                                                view.add_picked_title(epoch, &title, window, cx);
                                            });
                                        });
                                    }),
                            )
                            .child(label),
                    );
                }
            }
        }
        div()
            .id("gesture-window-picker")
            .flex()
            .flex_col()
            .gap_2()
            .capture_key_down(move |event, window, app| {
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                {
                    window.prevent_default();
                    app.stop_propagation();
                    if !event.is_held {
                        let _ = escape.update(app, |view, cx| {
                            view.dismiss_window_picker(epoch, window, cx)
                        });
                    }
                }
            })
            .child(list)
            .children(self.error.clone().map(Label::new))
            .child(
                div().flex().gap_2().child(
                    Button::new("gesture-window-picker-close")
                        .label("Close")
                        .disabled(busy)
                        .on_click(move |_, window, app| {
                            let _ = close.update(app, |view, cx| {
                                view.dismiss_window_picker(epoch, window, cx)
                            });
                        }),
                ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Picker, utility_mount};

    #[test]
    fn gesture_window_picker_rejects_stale_epoch_basis_and_unoffered_title() {
        let mount = utility_mount::MountOwner::default().attach();
        let picker = Picker {
            epoch: 2,
            mount,
            ignore_basis: vec!["Example".into()],
            result: Some(Ok(vec!["Synthetic Editor".into()])),
        };
        assert!(picker.offers(2, &["Example".into()], "Synthetic Editor"));
        assert!(!picker.offers(1, &["Example".into()], "Synthetic Editor"));
        assert!(!picker.offers(2, &[], "Synthetic Editor"));
        assert!(!picker.offers(2, &["Example".into()], "synthetic editor"));
    }
}
