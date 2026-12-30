//! Checked authoring of the canonical workspace hotkey.
use super::*;
use multi_launcher::multi_manager::model::MmHotkey;

pub(super) struct Draft {
    index: usize,
    expected: MmWorkspace,
    revision: u64,
    key: Entity<InputState>,
    modifiers: MmHotkey,
    _subscription: Subscription,
}

impl Draft {
    fn new(
        index: usize,
        expected: MmWorkspace,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<MultiManagerView>,
    ) -> Self {
        let modifiers = expected.hotkey.clone().unwrap_or_default();
        let key = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(modifiers.key.clone(), window, cx);
            state
        });
        let subscription = cx.subscribe(
            &key,
            |_: &mut MultiManagerView, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        Self {
            index,
            expected,
            revision,
            key,
            modifiers,
            _subscription: subscription,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<MultiManagerView>) {
        self.key.focus_handle(cx).focus(window, cx);
    }

    fn candidate(&self, cx: &App) -> MmHotkey {
        MmHotkey {
            key: self.key.read(cx).value().trim().to_owned(),
            ..self.modifiers.clone()
        }
    }
}

impl MultiManagerView {
    #[inline(never)]
    pub(super) fn render_edit_hotkey(
        &self,
        index: usize,
        row: &MmWorkspace,
        cx: &mut Context<Self>,
    ) -> Button {
        let mount = self.mount.clone();
        let expected = row.clone();
        let revision = self.workspace_draft.revision();
        Button::new(SharedString::from(format!("mm-hotkey-edit-{index}")))
            .label("Edit hotkey")
            .small()
            .disabled(self.pending)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.pending
                    || view.editing()
                    || view.review.is_some()
                    || !mount.is_current()
                    || !mount.matches(&view.mount)
                    || !view.current(window, cx)
                    || !row_current(&view.workspace_draft.rows(), index, &expected, revision, view.workspace_draft.revision())
                {
                    return;
                }
                let draft = Draft::new(index, expected.clone(), revision, window, cx);
                draft.focus(window, cx);
                view.hotkey_edit_epoch = view.hotkey_edit_epoch.wrapping_add(1);
                view.hotkey_edit = Some(draft);
                cx.notify();
            }))
    }

    #[inline(never)]
    pub(super) fn render_hotkey_edit(&self, draft: &Draft, cx: &mut Context<Self>) -> Div {
        let epoch = self.hotkey_edit_epoch;
        let candidate = draft.candidate(cx);
        let validation = candidate.validate();
        let mut modifiers = div().flex().flex_wrap().gap_2();
        for (label, field) in [
            (
                "Ctrl",
                (|key: &mut MmHotkey| &mut key.ctrl) as fn(&mut MmHotkey) -> &mut bool,
            ),
            ("Shift", |key: &mut MmHotkey| &mut key.shift),
            ("Alt", |key: &mut MmHotkey| &mut key.alt),
            ("Win", |key: &mut MmHotkey| &mut key.win),
        ] {
            let checked = *field(&mut candidate.clone());
            let weak = cx.weak_entity();
            modifiers = modifiers.child(
                Checkbox::new(label)
                    .accessibility_label(label)
                    .checked(checked)
                    .on_change(move |state, _, window, app| {
                        let _ = weak.update(app, |view, cx| {
                            if view.hotkey_edit_current(epoch, window, cx)
                                && let Some(draft) = view.hotkey_edit.as_mut()
                            {
                                *field(&mut draft.modifiers) = state == CheckboxState::Checked;
                                cx.notify();
                            }
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .items_center()
                            .child(crate::gpui_frontend::appearance::checkbox_indicator(checked, cx))
                            .child(Label::new(label)),
                    ),
            );
        }
        let mut actions = div().flex().flex_wrap().gap_2();
        for (label, reset) in [("Set", false), ("Reset", true)] {
            actions = actions.child(
                Button::new(label)
                    .label(label)
                    .disabled(!reset && !candidate.is_valid())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.apply_hotkey_edit(epoch, reset, window, cx)
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Label::new(format!("Hotkey for {}", draft.expected.name)))
            .child(modifiers)
            .child(Input::new(&draft.key).aria_label("Workspace hotkey key"))
            .child(Label::new(validation.label()))
            .child(
                actions.child(Button::new("mm-hotkey-cancel").label("Cancel").on_click(
                    cx.listener(move |view, _, window, cx| {
                        if view.hotkey_edit_current(epoch, window, cx) {
                            view.finish_hotkey_edit(window, cx);
                        }
                    }),
                )),
            )
    }

    fn hotkey_edit_current(&self, epoch: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.pending
            && self.hotkey_edit_epoch == epoch
            && self.current(window, cx)
            && self.hotkey_edit.as_ref().is_some_and(|draft| {
                row_current(
                    &self.workspace_draft.rows(),
                    draft.index,
                    &draft.expected,
                    draft.revision,
                    self.workspace_draft.revision(),
                )
            })
    }

    fn apply_hotkey_edit(
        &mut self,
        epoch: u64,
        reset: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.hotkey_edit_current(epoch, window, cx) {
            return;
        }
        let Some(draft) = &self.hotkey_edit else {
            return;
        };
        if draft
            .key
            .update(cx, |key, cx| key.marked_text_range(window, cx).is_some())
        {
            return;
        }
        let candidate = draft.candidate(cx);
        if !reset && !candidate.is_valid() {
            return;
        }
        let index = draft.index;
        let hotkey = (!reset).then_some(candidate);
        if self.workspace_draft.rows()[index].hotkey != hotkey {
            self.retire_auto_reconnect();
            self.overlays.clear();
            self.workspace_draft.rows_mut()[index].hotkey = hotkey;
            self.workspace_draft.bump();
        }
        self.finish_hotkey_edit(window, cx);
    }

    pub(super) fn finish_hotkey_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hotkey_edit = None;
        self.adopt_pending_auto_after_edit(cx);
        self.settle_wait(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }
}
