//! Retained Find and Replace controls for the Calculation Pad.
use super::*;

#[derive(Clone)]
struct Receipt {
    basis: EvaluationBasis,
    mount: utility_mount::MountReceipt,
    visibility_revision: u64,
    epoch: u64,
    replace_mode: bool,
    query: String,
    case_sensitive: bool,
    selected: Option<usize>,
    replacement: String,
}

#[derive(Clone)]
struct GotoReceipt {
    basis: EvaluationBasis,
    mount: utility_mount::MountReceipt,
    visibility_revision: u64,
    epoch: u64,
}

fn mode_current(
    open: bool,
    replace_mode: bool,
    epoch: u64,
    issued_mode: bool,
    issued_epoch: u64,
    needs_replace: bool,
) -> bool {
    open && epoch == issued_epoch && replace_mode == issued_mode && (!needs_replace || replace_mode)
}

fn basis_current(session: Option<&CalculationPadSession>, basis: EvaluationBasis) -> bool {
    session.is_some_and(|session| {
        session.pending_transition().is_none() && session.evaluation_basis() == Some(basis)
    })
}

fn goto_paint_current(open: bool, goto: bool, epoch: u64, issued_epoch: u64, painted: Option<EvaluationBasis>, issued: EvaluationBasis) -> bool {
    open && goto && epoch == issued_epoch && painted == Some(issued)
}

fn goto_submit_authorized(pad_focus: bool, goto_input_focus: bool, require_input_focus: bool) -> bool {
    (pad_focus || goto_input_focus) && (!require_input_focus || goto_input_focus)
}

fn goto_enter_is_owned(open: bool, focused: bool, secondary: bool, shift: bool, composing: bool) -> bool {
    open && focused && !secondary && !shift && !composing
}

fn schedule_goto_focus_after_paint(
    pad: WeakEntity<CalculationPadView>,
    basis: EvaluationBasis,
    mount: utility_mount::MountReceipt,
    visibility_revision: u64,
    epoch: u64,
    initiating_focus: FocusHandle,
    retries_remaining: u8,
    window: &mut Window,
) {
    let retry_pad = pad.clone();
    let retry_mount = mount.clone();
    let retry_focus = initiating_focus.clone();
    window.on_next_frame(move |window, cx| {
        let retry = pad
            .update(cx, |view, cx| {
                if !view.current(window, cx)
                    || !view.mount.matches(&mount)
                    || !mount.is_current()
                    || !basis_current(view.session.as_ref(), basis)
                    || !view.find.goto_reveal_receipt_current(
                        basis,
                        &mount,
                        visibility_revision,
                        epoch,
                        false,
                    )
                    || view.visibility.request_revision.load(Ordering::Acquire)
                        != visibility_revision
                {
                    return false;
                }

                let input_focus = view.find.goto_input.focus_handle(cx).is_focused(window);
                let initiating_focus_retained = window.focused(cx).as_ref() == Some(&initiating_focus);
                if !initiating_focus_retained && !input_focus {
                    return false;
                }

                if !view.find.goto_reveal_receipt_current(
                    basis,
                    &mount,
                    visibility_revision,
                    epoch,
                    true,
                ) {
                    return true;
                }

                view.find.goto_input.focus_handle(cx).focus(window, cx);
                false
            })
            .unwrap_or(false);

        if retry && retries_remaining > 0 {
            schedule_goto_focus_after_paint(
                retry_pad,
                basis,
                retry_mount,
                visibility_revision,
                epoch,
                retry_focus,
                retries_remaining - 1,
                window,
            );
        }
    });
}

fn replacement_for(
    model: &mut calculation_pad::FindReplace,
    source: &str,
    all: bool,
) -> Option<String> {
    if !all && model.current.is_none() {
        model.navigate(true);
    }
    model.replacement(source, all)
}

pub(super) struct FindOwner {
    model: calculation_pad::FindReplace,
    pub(super) query: Entity<InputState>,
    pub(super) replacement: Entity<InputState>,
    pub(super) goto_input: Entity<InputState>,
    _goto_subscription: Subscription,
    pub(super) goto: bool,
    goto_painted: Option<GotoReceipt>,
    goto_error: Option<String>,
    _query_subscription: Subscription,
    _replacement_subscription: Subscription,
    basis: Option<EvaluationBasis>,
    pub(super) open: bool,
    pub(super) replace: bool,
    pub(super) epoch: u64,
}

pub(super) struct PreparedInputs {
    pub query: Entity<InputState>,
    pub replacement: Entity<InputState>,
    pub goto_input: Entity<InputState>,
    pub transfer_receipts: Option<(
        InputTransferReceipt,
        InputTransferReceipt,
        InputTransferReceipt,
    )>,
    pub query_subscription: Subscription,
    pub replacement_subscription: Subscription,
    pub goto_subscription: Subscription,
}

impl FindOwner {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CalculationPadView>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx));
        let replacement = cx.new(|cx| InputState::new(window, cx));
        let goto_input = cx.new(|cx| InputState::new(window, cx));
        let goto_subscription = cx.subscribe(&goto_input, |view: &mut CalculationPadView, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { view.find.goto_error = None; cx.notify(); }
        });
        let query_subscription = cx.subscribe(
            &query,
            |_: &mut CalculationPadView, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        let replacement_subscription = cx.subscribe(
            &replacement,
            |_: &mut CalculationPadView, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        Self {
            model: Default::default(),
            query,
            replacement,
            goto_input,
            _goto_subscription: goto_subscription,
            goto: false,
            goto_painted: None,
            goto_error: None,
            _query_subscription: query_subscription,
            _replacement_subscription: replacement_subscription,
            basis: None,
            open: false,
            replace: false,
            epoch: 0,
        }
    }

    pub(super) fn prepare_inputs(
        &self,
        window: &mut Window,
        cx: &mut Context<CalculationPadView>,
        transfer_state: bool,
    ) -> Result<PreparedInputs, String> {
        let query = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(self.query.read(cx).value().to_string())
        });
        let replacement = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(self.replacement.read(cx).value().to_string())
        });
        let goto_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(self.goto_input.read(cx).value().to_string())
        });
        let transfer_receipts = if transfer_state {
            Some((
                self.query
                    .read(cx)
                    .preflight_transfer_to(&query.read(cx))
                    .map_err(super::transfer_error_feedback)?,
                self.replacement
                    .read(cx)
                    .preflight_transfer_to(&replacement.read(cx))
                    .map_err(super::transfer_error_feedback)?,
                self.goto_input
                    .read(cx)
                    .preflight_transfer_to(&goto_input.read(cx))
                    .map_err(super::transfer_error_feedback)?,
            ))
        } else {
            None
        };
        let query_subscription = cx.subscribe_in(
            &query,
            window,
            |_: &mut CalculationPadView, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        let replacement_subscription = cx.subscribe_in(
            &replacement,
            window,
            |_: &mut CalculationPadView, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        let goto_subscription = cx.subscribe(
            &goto_input,
            |view: &mut CalculationPadView, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.find.goto_error = None;
                    cx.notify();
                }
            },
        );
        Ok(PreparedInputs {
            query,
            replacement,
            goto_input,
            transfer_receipts,
            query_subscription,
            replacement_subscription,
            goto_subscription,
        })
    }

    pub(super) fn install_inputs(&mut self, inputs: PreparedInputs) {
        self.query = inputs.query;
        self.replacement = inputs.replacement;
        self.goto_input = inputs.goto_input;
        self._query_subscription = inputs.query_subscription;
        self._replacement_subscription = inputs.replacement_subscription;
        self._goto_subscription = inputs.goto_subscription;
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn is_find_or_replace(&self) -> bool {
        self.open && !self.goto
    }

    pub(super) fn goto_reveal_receipt_current(
        &self,
        basis: EvaluationBasis,
        mount: &utility_mount::MountReceipt,
        visibility_revision: u64,
        epoch: u64,
        require_painted: bool,
    ) -> bool {
        self.open
            && self.goto
            && self.epoch == epoch
            && self.basis == Some(basis)
            && (!require_painted
                || self.goto_painted.as_ref().is_some_and(|receipt| {
                    receipt.basis == basis
                        && receipt.mount.matches(mount)
                        && receipt.mount.is_current()
                        && receipt.visibility_revision == visibility_revision
                        && receipt.epoch == epoch
                }))
    }
}

impl CalculationPadView {
    pub(super) fn open_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.focus.contains_focused(window, cx) || !self.current(window, cx)
            || self.session.as_ref().is_none_or(|session| session.pending_transition().is_some()) {
            return false;
        }
        let Some(initiating_focus) = window.focused(cx) else { return false; };
        let Some(basis) = self.session.as_ref().and_then(|session| session.evaluation_basis()) else { return false; };
        if self.editor.update(cx, |editor, cx| editor.marked_text_range(window, cx).is_some()) { return false; }
        self.result_context = None;
        self.find.epoch = self.find.epoch.wrapping_add(1);
        self.find.open = true;
        self.find.goto = true;
        self.find.goto_painted = None;
        self.find.goto_error = None;
        self.find.replace = false;
        self.find.basis = Some(basis);
        let mount = self.mount.clone();
        let visibility_revision = self.visibility.request_revision.load(Ordering::Acquire);
        let epoch = self.find.epoch;
        let pad = cx.entity().downgrade();
        schedule_goto_focus_after_paint(
            pad,
            basis,
            mount.clone(),
            visibility_revision,
            epoch,
            initiating_focus,
            1,
            window,
        );
        self.reveal_goto_source(
            basis,
            self.mount.clone(),
            visibility_revision,
            epoch,
            false,
            window,
            cx,
        );
        cx.notify();
        true
    }

    pub(super) fn handle_goto_enter(
        &mut self,
        action: &gpui_kit::base::input::Enter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let focused = self.find.goto_input.focus_handle(cx).is_focused(window);
        let composing = focused && self.find.goto_input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        });
        if !goto_enter_is_owned(self.find.open && self.find.goto, focused, action.secondary, action.shift, composing) {
            return false;
        }
        if let Some(receipt) = self.find.goto_painted.clone() {
            self.submit_goto(&receipt, true, window, cx);
        }
        true
    }

    fn submit_goto(&mut self, receipt: &GotoReceipt, require_input_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !goto_paint_current(self.find.open, self.find.goto, self.find.epoch, receipt.epoch, self.find.basis, receipt.basis)
            || !self.current(window, cx)
            || !receipt.mount.is_current() || !receipt.mount.matches(&self.mount)
            || self.visibility.request_revision.load(Ordering::Acquire) != receipt.visibility_revision
            || !goto_submit_authorized(
                self.focus.contains_focused(window, cx),
                self.find.goto_input.focus_handle(cx).is_focused(window),
                require_input_focus,
            )
            || self.find.goto_input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) {
            return;
        }
        if !self.navigation_current(receipt.basis, window, cx) { return; }
        let text = self.find.goto_input.read(cx).value().to_string();
        let range = self.session.as_ref().and_then(|session| session.source())
            .and_then(|source| goto_range(source, &text));
        if let Some(range) = range {
            self.find.goto_error = None;
            self.select_navigation_source(receipt.basis, range.start..range.start, window, cx);
            self.reveal_goto_source(
                receipt.basis,
                receipt.mount.clone(),
                receipt.visibility_revision,
                receipt.epoch,
                true,
                window,
                cx,
            );
        } else {
            self.find.goto_error = Some("Enter an existing physical line number.".into());
        }
        cx.notify();
    }

    pub(super) fn reset_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owned_focus = self.find.query.focus_handle(cx).is_focused(window)
            || self.find.replacement.focus_handle(cx).is_focused(window)
            || self.find.goto_input.focus_handle(cx).is_focused(window);
        self.find.open = false;
        self.find.goto = false;
        self.find.goto_painted = None;
        self.find.goto_error = None;
        self.find.replace = false;
        self.find.epoch = self.find.epoch.wrapping_add(1);
        self.find.basis = None;
        self.find.model = calculation_pad::FindReplace::default();
        self.find
            .query
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.find
            .replacement
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.editor
            .update(cx, |editor, cx| editor.set_selection_focus(None, cx));
        if owned_focus && self.open && window.is_window_active() {
            self.editor.focus_handle(cx).focus(window, cx);
        }
    }

    pub(super) fn reset_find_if_document_changed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .session
            .as_ref()
            .and_then(|session| session.evaluation_basis());
        if self.find.basis.is_some_and(|old| {
            current.is_none_or(|new| {
                old.document != new.document || old.incarnation != new.incarnation
            })
        }) {
            self.reset_find(window, cx);
        }
    }

    pub(super) fn open_find(
        &mut self,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.focus.contains_focused(window, cx)
            || !self.current(window, cx)
            || self
                .session
                .as_ref()
                .is_none_or(|session| session.pending_transition().is_some())
        {
            return false;
        }
        self.find.epoch = self.find.epoch.wrapping_add(1);
        self.find.open = true;
        self.find.goto = false;
        self.find.goto_painted = None;
        self.find.goto_error = None;
        self.result_context = None;
        self.find.replace = replace;
        let focus = self.focus.clone();
        self.editor
            .update(cx, |editor, cx| editor.set_selection_focus(Some(focus), cx));
        self.find.query.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let goto_input_focused = self.find.goto
            && self.find.goto_input.focus_handle(cx).is_focused(window);
        if !self.find.open
            || (!self.focus.contains_focused(window, cx)
                && !goto_input_focused
                && !self.resize_focus.is_focused(window))
            || !self.current(window, cx)
            || self
                .session
                .as_ref()
                .is_none_or(|session| session.pending_transition().is_some())
        {
            return false;
        }
        self.find.open = false;
        self.find.goto = false;
        self.find.goto_painted = None;
        self.find.goto_error = None;
        self.find.epoch = self.find.epoch.wrapping_add(1);
        self.editor
            .update(cx, |editor, cx| editor.set_selection_focus(None, cx));
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    fn find_receipt_current(
        &self,
        receipt: &Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        mode_current(
            self.find.open,
            self.find.replace,
            self.find.epoch,
            receipt.replace_mode,
            receipt.epoch,
            false,
        ) && receipt.mount.is_current()
            && receipt.mount.matches(&self.mount)
            && self.visibility.request_revision.load(Ordering::Acquire)
                == receipt.visibility_revision
            && self.focus.contains_focused(window, cx)
            && self.current(window, cx)
            && basis_current(self.session.as_ref(), receipt.basis)
            && self.find.basis == Some(receipt.basis)
            && self.find.query.read(cx).value().as_ref() == receipt.query.as_str()
            && self.find.model.case_sensitive == receipt.case_sensitive
            && self.find.model.current == receipt.selected
            && self.find.replacement.read(cx).value().as_ref() == receipt.replacement.as_str()
    }

    fn find_action(
        &mut self,
        receipt: &Receipt,
        action: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.find_receipt_current(receipt, window, cx)
            || !mode_current(
                self.find.open,
                self.find.replace,
                self.find.epoch,
                receipt.replace_mode,
                receipt.epoch,
                action >= 2,
            )
        {
            return;
        }
        if !self.navigation_current(receipt.basis, window, cx) {
            return;
        }
        if action < 2 {
            if let Some(range) = self.find.model.navigate(action == 1) {
                self.set_source_selection(range, cx);
            }
        } else {
            self.find.model.replacement = self.find.replacement.read(cx).value().to_string();
            let replacement = self
                .session
                .as_ref()
                .and_then(|session| session.source())
                .and_then(|source| replacement_for(&mut self.find.model, source, action == 3));
            if let Some(source) = replacement {
                self.revoke_copy();
                if let Some(session) = self.session.as_mut() {
                    match session.replace_source(source) {
                        Ok(_) => {
                            self.message = None;
                            self.set_editor_from_session(window, cx);
                        }
                        Err(error) => {
                            self.message = Some(format!("Could not replace text: {error}"))
                        }
                    }
                }
            } else {
                self.message = Some("No replacement could be applied.".into());
            }
        }
        cx.notify();
    }

    pub(super) fn find_panel(&mut self, draft: &jump::Draft, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.find.open {
            return None;
        }
        let session = self.session.as_ref()?;
        let basis = session.evaluation_basis()?;
        let pending = session.pending_transition().is_some() || self.transition_pending;
        if self.find.goto {
            if self.find.basis.is_some_and(|old| old.document != basis.document || old.incarnation != basis.incarnation) {
                self.find.open = false;
                self.find.goto = false;
                self.find.goto_painted = None;
                self.find.epoch = self.find.epoch.wrapping_add(1);
                return None;
            }
            self.find.basis = Some(basis);
            let receipt = GotoReceipt { basis, mount: self.mount.clone(),
                visibility_revision: self.visibility.request_revision.load(Ordering::Acquire), epoch: self.find.epoch };
            self.find.goto_painted = Some(receipt.clone());
            return Some(
                div()
                    .id("calculation-pad-goto")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Label::new("Go to line"))
                            .child(self.jump.wrap(JumpRole::Goto,
                                div()
                                    .w(px(70.))
                                    .child(
                                        Input::new(&self.find.goto_input)
                                            .aria_label("Go to line")
                                            .small()
                                            .readonly(pending),
                                    ),
                                draft, cx,
                            ))
                            .child(self.jump.wrap(JumpRole::Go,
                                Button::new("calculation-pad-goto-submit")
                                    .track_focus(self.jump.button(JumpRole::Go))
                                    .label("Go")
                                    .h(px(28.0))
                                    .disabled(pending)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.submit_goto(&receipt, false, window, cx);
                                    })),
                                draft, cx,
                            ))
                            .child(self.jump.wrap(JumpRole::Close,
                                Button::new("calculation-pad-goto-close")
                                    .track_focus(self.jump.button(JumpRole::Close))
                                    .label("Close")
                                    .h(px(28.0))
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.close_find(window, cx);
                                    })),
                                draft, cx,
                            )),
                    )
                    .children(self.find.goto_error.clone().map(Label::new))
                    .into_any_element(),
            );
        }
        if self.find.basis.is_none_or(|old| {
            old.document != basis.document || old.incarnation != basis.incarnation
        }) {
            let case_sensitive = self.find.model.case_sensitive;
            self.find.model = calculation_pad::FindReplace::default();
            self.find.model.case_sensitive = case_sensitive;
        }
        self.find.basis = Some(basis);
        self.find.model.query = self.find.query.read(cx).value().to_string();
        self.find.model.refresh(session.source()?, basis.revision);
        let palette = appearance::current(cx).palette;
        let receipt = Receipt {
            basis,
            mount: self.mount.clone(),
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            epoch: self.find.epoch,
            replace_mode: self.find.replace,
            query: self.find.model.query.clone(),
            case_sensitive: self.find.model.case_sensitive,
            selected: self.find.model.current,
            replacement: self.find.replacement.read(cx).value().to_string(),
        };
        let metrics = appearance::current(cx).metrics;
        let row = || div().flex().flex_wrap().items_center()
            .gap_x(px(6.0)).gap_y(px(4.0));
        let button = |label, action, height, role| {
            let receipt = receipt.clone();
            self.jump.wrap(role, Button::new(SharedString::from(format!("pad-find-{action}")))
                .track_focus(self.jump.button(role))
                .label(label)
                .small()
                .h(px(height))
                .disabled(pending)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.find_action(&receipt, action, window, cx)
                })), draft, cx)
        };
        let close_receipt = receipt.clone();
        let query_row = row()
            .child(Label::new("Find").text_size(px(metrics.small_text_size)))
            .child(self.jump.wrap(JumpRole::Query,
                div().w(px(150.0)).max_w_full().child(
                    Input::new(&self.find.query).small().h(px(24.0))
                        .aria_label("Find").readonly(pending)
                ),
                draft, cx,
            ))
            .child(self.jump.wrap(JumpRole::Case,
                Checkbox::new("calculation-pad-find-case")
                    .track_focus(self.jump.button(JumpRole::Case))
                    .accessibility_label("Match case")
                    .checked(self.find.model.case_sensitive)
                    .disabled(pending)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(px(4.0))
                    .focus_visible(|style| style.border_color(appearance::to_hsla(palette.focus)))
                    .on_change({
                        let receipt = receipt.clone();
                        let weak = cx.entity().downgrade();
                        move |state, _, window, app| {
                            let _ = weak.update(app, |view, cx| {
                                if view.find_receipt_current(&receipt, window, cx) {
                                    view.find.model.case_sensitive = state == CheckboxState::Checked;
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .child(
                        div().flex().items_center().gap_x(px(5.0))
                            .child(
                                CheckboxIndicator::new()
                                    .checked(self.find.model.case_sensitive)
                                    .size(px(16.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(appearance::to_hsla(palette.control_border))
                                    .bg(cx.theme().input)
                                    .items_center()
                                    .justify_center()
                                    .child(if self.find.model.case_sensitive { "✓" } else { "" }),
                            )
                            .child(Label::new("Match case").text_size(px(metrics.small_text_size))),
                    ),
                draft, cx,
            ))
            .child(button("Previous", 0, 22.0, JumpRole::Previous))
            .child(button("Next", 1, 22.0, JumpRole::Next))
            .child(
                Label::new(format!(
                    "{}/{}",
                    self.find.model.current.map_or(0, |index| index + 1),
                    self.find.model.matches.len()
                ))
                .text_size(px(metrics.small_text_size)),
            )
            .child(self.jump.wrap(JumpRole::Close,
                Button::new("pad-find-close")
                    .track_focus(self.jump.button(JumpRole::Close))
                    .label("Close").small().h(px(22.0)).disabled(pending)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.find_receipt_current(&close_receipt, window, cx) {
                            view.close_find(window, cx);
                        }
                    })),
                draft, cx,
            ));
        let mut panel = layout::inline_card(cx)
            .id("calculation-pad-find")
            .mt(px(3.0))
            .self_start()
            .max_w_full()
            .px(px(6.0))
            .py(px(8.0))
            .gap_y(px(4.0))
            .child(query_row);
        if self.find.replace {
            panel = panel.child(
                row()
                    .child(Label::new("Replace").text_size(px(metrics.small_text_size)))
                    .child(self.jump.wrap(JumpRole::Replacement,
                        div().w(px(150.0)).max_w_full().child(
                            Input::new(&self.find.replacement).small().h(px(24.0))
                                .aria_label("Replace").readonly(pending)
                        ),
                        draft, cx,
                    ))
                    .child(button("Replace", 2, 28.0, JumpRole::Replace))
                    .child(button("Replace all", 3, 28.0, JumpRole::All)),
            );
        }
        Some(panel.into_any_element())
    }
}

fn goto_range(source: &str, input: &str) -> Option<std::ops::Range<usize>> {
    let line = input.trim().parse::<usize>().ok()?.checked_sub(1)?;
    calculation_pad::line_content_range(source, line)
}

#[cfg(test)]
mod tests {
    use super::{basis_current, goto_enter_is_owned, goto_submit_authorized, mode_current, replacement_for};
    use multi_launcher::{
        calculation_pad::{CalculationPadSession, FindReplace},
        platform::app_data::AppDataRoot,
    };

    #[test]
    fn goto_enter_only_owns_focused_unmodified_non_composing_input() {
        assert!(goto_enter_is_owned(true, true, false, false, false));
        assert!(!goto_enter_is_owned(false, true, false, false, false));
        assert!(!goto_enter_is_owned(true, false, false, false, false));
        assert!(!goto_enter_is_owned(true, true, true, false, false));
        assert!(!goto_enter_is_owned(true, true, false, true, false));
        assert!(!goto_enter_is_owned(true, true, false, false, true));
    }

    #[test]
    fn goto_accepts_trimmed_one_based_physical_lines_only() {
        let source = "雪a\r\nβ\r\n";
        assert_eq!(super::goto_range(source, " 1 "), Some(0..4));
        assert_eq!(super::goto_range(source, "2"), Some(6..8));
        assert_eq!(super::goto_range(source, "3"), Some(10..10));
        for input in ["0", "4", "-1", "1.5", "", "99999999999999999999999999"] {
            assert_eq!(super::goto_range(source, input), None);
        }
    }

    #[test]
    fn goto_receipt_refreshes_same_document_and_rejects_old_paint() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        let old = session.evaluation_basis().unwrap();
        session.replace_source("updated").unwrap();
        let fresh = session.evaluation_basis().unwrap();
        assert_eq!(old.document, fresh.document);
        assert!(super::goto_paint_current(true, true, 3, 3, Some(fresh), fresh));
        assert!(!super::goto_paint_current(true, true, 3, 3, Some(fresh), old));
        assert!(!super::goto_paint_current(true, true, 4, 3, Some(fresh), fresh));
        assert!(!super::goto_paint_current(true, false, 3, 3, Some(fresh), fresh));
    }

    #[test]
    fn goto_submission_accepts_its_input_focus_without_admitting_unrelated_focus() {
        assert!(goto_submit_authorized(false, true, true));
        assert!(goto_submit_authorized(true, false, false));
        assert!(!goto_submit_authorized(false, false, false));
        assert!(!goto_submit_authorized(true, false, true));
    }

    #[test]
    fn stale_find_mode_and_reopened_receipts_are_denied() {
        assert!(mode_current(true, true, 7, true, 7, true));
        assert!(!mode_current(true, false, 8, true, 7, true));
        assert!(!mode_current(false, true, 8, true, 7, true));
        assert!(!mode_current(true, true, 9, true, 7, true));
        assert!(!mode_current(true, false, 7, false, 7, true));
    }

    #[test]
    fn reopened_document_rejects_same_revision_receipt_and_replace_is_one_undo() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("雪A\r\n雪a\r\n").unwrap();
        session.save_as("find test").unwrap();
        let id = session.current_id().unwrap();
        session.request_open(id).unwrap();
        let old = session.evaluation_basis().unwrap();
        session.request_open(id).unwrap();
        let current = session.evaluation_basis().unwrap();
        assert_eq!(old.document, current.document);
        assert_eq!(old.revision, current.revision);
        assert_ne!(old.incarnation, current.incarnation);
        assert!(!basis_current(Some(&session), old));
        assert!(basis_current(Some(&session), current));
        let mut find = FindReplace::default();
        find.query = "雪a".into();
        find.replacement = "λ".into();
        find.refresh(session.source().unwrap(), current.revision);
        let replaced = replacement_for(&mut find, session.source().unwrap(), true).unwrap();
        assert_eq!(replaced, "λ\r\nλ\r\n");
        session.replace_source(replaced).unwrap();
        assert!(session.undo());
        assert_eq!(session.source(), Some("雪A\r\n雪a\r\n"));
    }
}
