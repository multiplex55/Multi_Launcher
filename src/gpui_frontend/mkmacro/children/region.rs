use super::*;
use multi_launcher::gui::mkmacro_dialog::visual_capture_workflow::RegionOverlayOperation;
use multi_launcher::mkmacro::{MkClickWithinRegionPayload, ScreenRect};

pub(super) struct RegionPick {
    token: Rc<()>,
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    host: AnyWindowHandle,
    native: NativeWindow,
    draft: gpui::EntityId,
    fields: [(Entity<InputState>, String); 4],
    visual_monitor: Option<(Entity<InputState>, String)>,
    operation: RegionOverlayOperation,
    selecting: bool,
}

impl RegionPick {
    fn current(&self, pane: &Pane, window: &mut Window, cx: &mut Context<Pane>) -> bool {
        self.mount.is_current()
            && self.mount.matches(&pane.mount)
            && self.receipt == pane.receipt
            && pane.in_host(window)
            && pane.host.window_id() == self.host.window_id()
            && pane.field_host == self.host.window_id()
            && pane.native_host == Some(self.native)
            && native_window_is_valid(self.native)
            && pane.picker_parent_interactive(cx)
            && pane.window_picker.is_none()
            && pane.position_picker.is_none()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && pane.manager.upgrade().is_some_and(|manager| {
                manager
                    .read(cx)
                    .action_editor
                    .as_ref()
                    .is_some_and(|editor| editor.entity_id() == cx.entity_id())
            })
            && pane.editor.as_ref().is_some_and(|editor| {
                editor.comment.entity_id() == self.draft
                    && (matches!(editor.payload, action_draft::Payload::ClickWithinRegion(_))
                        || (matches!(editor.payload, action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_))
                            && if let Some((field, value)) = &self.visual_monitor {
                                editor.fields[4].read(cx).value().as_str() == "Monitor"
                                    && editor.fields.get(5) == Some(field)
                                    && field.read(cx).value().as_str() == value.as_str()
                            } else {
                                editor.fields[4].read(cx).value().as_str() == "Rectangle"
                            }))
                    && self
                        .fields
                        .iter()
                        .enumerate()
                        .all(|(index, (field, value))| {
                            editor.fields.get(index) == Some(field)
                                && field.read(cx).value().as_str() == value.as_str()
                                && !field.read(cx).has_active_composition()
                        })
            })
    }
}

impl Pane {
    pub(super) fn selecting_region(&self) -> bool {
        self.region_pick.as_ref().is_some_and(|pick| pick.selecting)
    }

    pub(in crate::gpui_frontend) fn region_owns_escape(&self, window: &Window, cx: &App) -> bool {
        self.selecting_region() && self.owns_focus(window, cx)
    }

    pub(super) fn region_escape(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.keystroke.key != "escape"
            || event.keystroke.modifiers != Modifiers::default()
            || !self.region_owns_escape(window, cx)
        {
            return false;
        }
        let Some(pick) = self.region_pick.as_ref().filter(|pick| pick.current(self, window, cx)) else {
            return false;
        };
        if !event.is_held {
            let token = pick.token.clone();
            self.clear_region(&token, cx);
        }
        true
    }

    pub(super) fn begin_region(&mut self, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx)
            || !self.in_host(window)
            || !self.mount.is_current()
            || self.field_host != self.host.window_id()
            || !window.is_window_active()
            || self.position_picker.is_some()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return;
        }
        let Some(native) = checked_native_window(window)
            .ok()
            .flatten()
            .filter(|native| {
                self.native_host == Some(*native)
                    && current_foreground_identity() == Some(native.identity)
                    && native_window_is_valid(*native)
            })
        else {
            return;
        };
        if !self.manager.upgrade().is_some_and(|manager| {
            manager
                .read(cx)
                .action_editor
                .as_ref()
                .is_some_and(|editor| editor.entity_id() == cx.entity_id())
        }) {
            return;
        }
        let Some(editor) = self
            .editor
            .as_ref()
            .filter(|editor| matches!(editor.payload, action_draft::Payload::ClickWithinRegion(_))
                || (matches!(editor.payload, action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_))
                    && (editor.fields[4].read(cx).value().as_str() == "Rectangle"
                        || (!select && editor.fields[4].read(cx).value().as_str() == "Monitor"))))
        else {
            return;
        };
        let fields = std::array::from_fn(|index| {
            let field = editor.fields[index].clone();
            let value = field.read(cx).value().to_string();
            (field, value)
        });
        if fields
            .iter()
            .any(|(field, _)| field.read(cx).has_active_composition())
        {
            return;
        }
        self.region_capture_error = None;
        let visual_monitor = if matches!(editor.payload, action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_))
            && editor.fields[4].read(cx).value().as_str() == "Monitor"
        {
            let field = editor.fields[5].clone();
            let value = field.read(cx).value().to_string();
            Some((field, value))
        } else { None };
        let rect = if let Some((_, index)) = &visual_monitor {
            let index = index.parse::<usize>().ok();
            match multi_launcher::mkmacro::monitor_descriptors() {
                Ok(monitors) => match monitors.into_iter().find(|monitor| Some(monitor.index) == index) {
                    Some(monitor) => Some(monitor.bounds),
                    None => { self.region_error("Selected monitor is unavailable.".into(), cx); return; }
                },
                Err(_) => { self.region_error("Monitor information is unavailable.".into(), cx); return; }
            }
        } else if select {
            None
        } else {
            match action_draft::compose_region_rect(std::array::from_fn(|index| {
                fields[index].1.as_str()
            })) {
                Ok(rect) => Some(rect),
                Err(error) => {
                    self.region_error(error.to_owned(), cx);
                    return;
                }
            }
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        if select && let Err(error) = root.read(cx).recording.admit_capture() {
            self.region_error(error, cx);
            return;
        }
        if root.read(cx).ocr_session.is_some() {
            self.region_error(crate::gpui_frontend::ocr_selection::WAIT.to_owned(), cx);
            return;
        }
        let draft = editor.comment.entity_id();
        self.region_pick = None;
        let overlay = root
            .read(cx)
            .mkmacro_region_overlay
            .get_or_init(Default::default);
        let operation = match rect {
            Some(rect) => overlay.preview(rect),
            None => match overlay.select() {
                Ok(operation) => operation,
                Err(error) => {
                    self.region_error(error, cx);
                    return;
                }
            },
        };
        let token = Rc::new(());
        let host = self.host;
        let pick = RegionPick {
            token: token.clone(),
            mount: self.mount.clone(),
            receipt: self.receipt,
            host,
            native,
            draft,
            fields,
            visual_monitor,
            operation,
            selecting: select,
        };
        if !pick.current(self, window, cx) {
            return;
        }
        self.region_pick = Some(pick);
        if select {
            self.focus.focus(window, cx);
        }
        cx.notify();
        cx.spawn(async move |pane, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let Some(view) = pane.upgrade() else {
                    return;
                };
                match update_kit_window_content(host, &view, cx, |pane, window, cx| {
                    pane.poll_region(&token, window, cx)
                }) {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(_) => {
                        let _ = pane.update(cx, |pane, cx| pane.clear_region(&token, cx));
                        return;
                    }
                }
            }
        })
        .detach();
    }

    fn clear_region(&mut self, token: &Rc<()>, cx: &mut Context<Self>) {
        if self
            .region_pick
            .as_ref()
            .is_some_and(|pick| Rc::ptr_eq(token, &pick.token))
        {
            self.region_pick = None;
            cx.notify();
        }
    }

    fn poll_region(&mut self, token: &Rc<()>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pick) = self
            .region_pick
            .as_ref()
            .filter(|pick| Rc::ptr_eq(token, &pick.token))
        else {
            return false;
        };
        if !pick.current(self, window, cx) {
            self.clear_region(token, cx);
            return false;
        }
        let Some(result) = pick.operation.poll_selection() else {
            return true;
        };
        let Some(pick) = self.region_pick.take() else {
            return false;
        };
        match result {
            Ok(Some(rect)) if pick.selecting => {
                self.region_capture_error = None;
                self.set_region(&pick, rect, window, cx);
            }
            Err(error) => self.region_error(error, cx),
            _ => {}
        }
        cx.notify();
        false
    }

    fn set_region(
        &mut self,
        pick: &RegionPick,
        rect: ScreenRect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let values = [
            rect.x.to_string(),
            rect.y.to_string(),
            rect.width.to_string(),
            rect.height.to_string(),
        ];
        for ((field, _), value) in pick.fields.iter().zip(values) {
            field.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    fn region_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.region_capture_error = Some(error);
        cx.notify();
    }

    pub(super) fn region_fields(
        &self,
        payload: &MkClickWithinRegionPayload,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(editor) = self.editor.as_ref() else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let values: [_; 6] = std::array::from_fn(|index| editor.fields[index].read(cx).value());
        let validation = editor
            .payload
            .compose(values.each_ref().map(|value| value.as_str()))
            .err();
        let field = |index: usize, label: &'static str| {
            let characters = values[index].as_str().chars().take(11).count();
            let width = 40. + 8. * characters.saturating_sub(3) as f32;
            div()
                .id(("mkmacro-region-field", index as u64))
                .flex()
                .items_center()
                .gap_1()
                .child(Label::new(label).id("label").text_sm())
                .child(
                    div().w(px(width)).child(
                        Input::new(&editor.fields[index])
                            .small()
                            .h(px(28.))
                            .text_size(px(13.))
                            .aria_label(label)
                            .disabled(!enabled),
                    ),
                )
        };
        div()
            .id("mkmacro-region-fields")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Label::new("Screen rectangle")
                    .id("mkmacro-region-title")
                    .text_sm(),
            )
            .child(
                div().flex().flex_wrap().gap_1().children(
                    ["X", "Y", "Width", "Height"]
                        .into_iter()
                        .enumerate()
                        .map(|(index, label)| field(index, label)),
                ),
            )
            .child(
                div().flex().gap_2().children(
                    [
                        ("mkmacro-select-region", "Select Region", true),
                        ("mkmacro-preview-region", "Preview Region", false),
                    ]
                    .map(|(id, label, select)| {
                        Button::new(id)
                            .label(label)
                            .small()
                            .h(px(28.))
                            .disabled(!enabled)
                            .tab_stop(enabled)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                pane.begin_region(select, window, cx)
                            }))
                    }),
                ),
            )
            .children(self.region_capture_error.as_deref().map(|error| {
                Label::new(error.to_owned())
                    .id("mkmacro-region-capture-error")
                    .text_sm()
                    .text_color(appearance::to_hsla(appearance::current(cx).palette.error))
            }))
            .children(validation.map(|error| {
                Label::new(error)
                    .id("mkmacro-region-validation")
                    .text_sm()
                    .text_color(appearance::to_hsla(appearance::current(cx).palette.error))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.mouse_button_choice(&payload.button, enabled, cx))
                    .child(
                        Label::new("Button")
                            .id("mkmacro-region-button-label")
                            .text_sm(),
                    ),
            )
            .child(field(4, "Click count"))
            .child(field(5, "Edge padding (px)"))
            .into_any_element()
    }
}
