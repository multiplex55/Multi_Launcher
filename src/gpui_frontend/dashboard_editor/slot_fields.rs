//! Retained Dashboard slot labels and checked widget-type selection.
use super::*;
mod chooser;
pub(super) use chooser::SlotChooser;
use gpui_kit::component::{Icon, IconName};
use multi_launcher::dashboard::config::SlotConfig;
use std::cell::Cell;

pub(super) struct LabelField {
    pub(super) input: Entity<InputState>,
    pub(super) mount: utility_mount::MountReceipt,
    base: String,
    widget_menu: MenuState,
    overflow_menu: MenuState,
    // Retired with the token's label and menu triggers on removal or rehost.
    header_focus: Option<[FocusHandle; 5]>,
    _subscription: Subscription,
}

struct MenuState {
    focus: FocusHandle,
    popup: FocusHandle,
    epoch: Cell<u64>,
}

impl MenuState {
    fn new(cx: &mut Context<Editor>) -> Self {
        Self { focus: cx.focus_handle(), popup: cx.focus_handle(), epoch: Cell::new(0) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuKind { Widget, Overflow }

impl LabelField {
    pub(super) fn sync_jump_focus(&mut self, enabled: bool, cx: &mut Context<Editor>) {
        if !enabled {
            self.header_focus = None;
        } else if self.header_focus.is_none() {
            self.header_focus = Some(std::array::from_fn(|_| cx.focus_handle()));
        }
    }

    pub(super) fn action_handle(&self, control: SlotControl) -> Option<&FocusHandle> {
        let index = match control {
            SlotControl::Widget => return Some(&self.widget_menu.focus),
            SlotControl::Overflow => return Some(&self.overflow_menu.focus),
            SlotControl::Remove => 0,
            SlotControl::Select => 1,
            SlotControl::SwapSelected => 2,
            SlotControl::Swap => 3,
            SlotControl::Section => 4,
            _ => return None,
        };
        self.header_focus.as_ref()?.get(index)
    }

    pub(super) fn action_focused(&self, window: &Window) -> bool {
        self.widget_menu.focus.is_focused(window) || self.overflow_menu.focus.is_focused(window)
            || self.header_focus.as_ref().is_some_and(|handles| handles.iter().any(|h| h.is_focused(window)))
    }

    fn menu(&self, kind: MenuKind) -> &MenuState {
        match kind {
            MenuKind::Widget => &self.widget_menu,
            MenuKind::Overflow => &self.overflow_menu,
        }
    }
}

pub(super) type LabelReceipt = HashMap<SlotToken, (Entity<InputState>, SharedString)>;

#[derive(Clone, PartialEq)]
struct MenuTarget {
    revision: u64,
    expected: SlotConfig,
    label: String,
}

impl MenuTarget {
    fn read(draft: &DashboardDraft, token: SlotToken, revision: u64) -> Option<Self> {
        let (index, slot) = draft
            .slots()
            .iter()
            .enumerate()
            .find(|(_, slot)| slot.token == token)?;
        Some(Self { revision, expected: slot.slot.clone(), label: slot.editor_label(index).into_owned() })
    }
}

impl Editor {
    fn menu_target(&self, token: SlotToken) -> Option<MenuTarget> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        MenuTarget::read(&draft, token, self.revision)
    }

    pub(super) fn slot_metadata(&self, token: SlotToken) -> Option<(SlotConfig, String)> {
        self.menu_target(token).map(|target| (target.expected, target.label))
    }

    pub(super) fn sync_slot_labels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting {
            return;
        }
        let Some(labels) = self.draft.as_ref().and_then(|draft| {
            draft.try_lock().ok().map(|draft| {
                draft
                    .slots()
                    .iter()
                    .enumerate()
                    .map(|(index, slot)| (slot.token, slot.editor_label(index).into_owned()))
                    .collect::<HashMap<_, _>>()
            })
        }) else {
            return;
        };
        let mount = self.mount.clone();
        self.slot_labels
            .retain(|token, field| labels.contains_key(token) && mount.matches(&field.mount));
        for (token, label) in labels {
            if let Some(field) = self.slot_labels.get_mut(&token) {
                if field.base != label && field.input.read(cx).value().as_str() == field.base {
                    field
                        .input
                        .update(cx, |input, cx| input.set_value(label.clone(), window, cx));
                }
                field.base = label;
            } else {
                let input = cx.new(|cx| InputState::new(window, cx).default_value(label.clone()));
                self.install_slot_label(token, label, input, window, cx);
            }
        }
    }

    pub(super) fn install_slot_label(
        &mut self,
        token: SlotToken,
        base: String,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let issued = mount.clone();
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |view, origin, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change)
                    && view.mount_is_current(&issued)
                    && view
                        .slot_labels
                        .get(&token)
                        .is_some_and(|field| field.input == *origin)
                {
                    if origin.focus_handle(cx).is_focused(window)
                        && !origin.read(cx).has_active_composition()
                    {
                        view.settle_slot_label_values(Some(token), window, cx);
                    }
                    // A mouse transition or composition event may leave text to
                    // settle at the next checked command boundary.
                    cx.notify();
                }
            },
        );
        self.slot_labels.insert(
            token,
            LabelField {
                input,
                mount,
                base,
                widget_menu: MenuState::new(cx),
                overflow_menu: MenuState::new(cx),
                header_focus: self.jump.enabled().then(|| std::array::from_fn(|_| cx.focus_handle())),
                _subscription: subscription,
            },
        );
    }

    pub(super) fn slot_label_receipt(&self, cx: &App) -> LabelReceipt {
        self.slot_labels
            .iter()
            .filter(|(_, field)| self.mount_is_current(&field.mount))
            .map(|(token, field)| (*token, (field.input.clone(), field.input.read(cx).value())))
            .collect()
    }

    pub(super) fn slot_label_pending(&self, cx: &App) -> bool {
        self.slot_labels.values().any(|field| {
            self.mount_is_current(&field.mount)
                && field.input.read(cx).value().as_str() != field.base
        })
    }

    pub(super) fn slot_label_composing(&self, cx: &App) -> bool {
        self.slot_labels.values().any(|field| {
            self.mount_is_current(&field.mount) && field.input.read(cx).has_active_composition()
        })
    }

    pub(super) fn focused_slot_label(&self, window: &Window, cx: &App) -> Option<SlotToken> {
        self.slot_labels.iter().find_map(|(token, field)| {
            self.mount_is_current(&field.mount)
                .then(|| field.input.focus_handle(cx).is_focused(window))
                .filter(|focused| *focused)
                .map(|_| *token)
        })
    }

    pub(super) fn settle_slot_labels(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.slot_label_composing(cx) {
            self.status = Some("Finish composing the slot label before continuing.".into());
            cx.notify();
            return false;
        }
        self.settle_slot_label_values(None, window, cx)
    }

    fn settle_slot_label_values(
        &mut self,
        only: Option<SlotToken>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut pending = self
            .slot_labels
            .iter()
            .filter_map(|(token, field)| {
                if only.is_some_and(|only| only != *token) || !self.mount_is_current(&field.mount) {
                    return None;
                }
                let text = field.input.read(cx).value();
                (text.as_str() != field.base).then(|| (*token, field.base.clone(), text))
            })
            .peekable();
        if pending.peek().is_none() {
            return true;
        }
        let pending = pending.collect::<Vec<_>>();
        if self.busy || self.unverified || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(draft) = self.draft.clone() else {
            return false;
        };
        let outcome: anyhow::Result<bool> = (|| {
            let mut draft = draft
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Dashboard draft unavailable"))?;
            let checked = pending
                .iter()
                .map(|(token, expected, label)| {
                    let (index, slot) = draft
                        .slots()
                        .iter()
                        .enumerate()
                        .find(|(_, slot)| slot.token == *token)
                        .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
                    anyhow::ensure!(
                        slot.editor_label(index).as_ref() == expected,
                        "Dashboard slot label changed"
                    );
                    Ok((*token, slot.slot.clone(), expected, label))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let mut changed = false;
            for (token, slot, expected, label) in checked {
                changed |= draft.set_slot_label(token, &slot, expected, label.as_str())?;
            }
            Ok(changed)
        })();
        match outcome {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous_revision = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous_revision);
                    self.status = None;
                    for (token, _, text) in pending {
                        if let Some(field) = self.slot_labels.get_mut(&token) {
                            field.base = text.to_string();
                        }
                    }
                    cx.notify();
                }
                true
            }
            Err(error) => {
                self.status = Some(error.to_string());
                cx.notify();
                false
            }
        }
    }

    pub(super) fn slot_label_control(
        &self,
        token: SlotToken,
        disabled: bool,
        minimum_width: f32,
        native_fill: Option<gpui::Hsla>,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let field = self
            .slot_labels
            .get(&token)
            .filter(|field| self.mount_is_current(&field.mount))?;
        Some(
            div()
                .flex()
                .items_center()
                .min_w(px(minimum_width + 34.0))
                .max_w(px(320.))
                .flex_1()
                .gap(px(4.))
                .child(
                    Label::new("Label")
                        .id("dashboard-slot-label-caption")
                            .text_sm()
                            .flex_shrink_0(),
                )
                .child(
                    div().flex_1().min_w(px(minimum_width)).max_w(px(280.)).child(self.jump.slot({
                        let input = Input::new(&field.input)
                            .small()
                            .h(px(24.))
                            .aria_label("Slot identifier")
                            .readonly(disabled);
                        match native_fill {
                            Some(fill) => input.bg(fill),
                            None => input,
                        }
                    }, token, SlotControl::Id, cx)),
                ),
        )
    }

    pub(super) fn slot_widget_control(
        &self,
        token: SlotToken,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.slot_choice_control(token, MenuKind::Widget, disabled, cx)
    }

    pub(super) fn slot_overflow_control(
        &self, token: SlotToken, disabled: bool, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.slot_choice_control(token, MenuKind::Overflow, disabled, cx)
    }

    fn slot_choice_control(
        &self, token: SlotToken, kind: MenuKind, disabled: bool, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let field = self
            .slot_labels
            .get(&token)
            .filter(|field| self.mount_is_current(&field.mount))?;
        let target = self.menu_target(token)?;
        let expected = &target.expected;
        let (id, accessible, caption, width, control) = match kind {
            MenuKind::Widget => ("dashboard-slot-widget-type", "Widget type", expected.widget.clone(),
                160., SlotControl::Widget),
            MenuKind::Overflow => ("dashboard-slot-overflow", "Overflow policy", expected.overflow.as_str().to_owned(),
                100., SlotControl::Overflow),
        };
        let state = field.menu(kind);
        let receipt = WidgetMenuReceipt {
            editor: cx.weak_entity(),
            token,
            mount: self.mount.clone(),
            input: field.input.clone(),
            trigger: state.focus.clone(),
            kind,
            target,
        };
        let pressed_receipt = receipt.clone();
        let trigger = Button::new(id)
            .small()
            .h(px(28.))
            .w(px(width))
            .disabled(disabled)
            .track_focus(&state.focus)
            .tab_stop(true)
            .accessibility_label(accessible)
            .child(div().flex().w_full().min_w_0().items_center().justify_between().gap(px(3.))
                .child(Label::new(caption).id(format!("{id}-caption")).text_sm().truncate())
                .child(Icon::new(IconName::ChevronDown).size_3()));
        let popover = self.slot_popover(trigger, state, receipt, disabled, cx);
        Some(
            div().w(px(width))
                .capture_any_mouse_down(move |event, window, cx| {
                    if !disabled
                        && event.button == MouseButton::Left
                        && pressed_receipt.editor.upgrade().is_some_and(|editor| {
                            let view = editor.read(cx);
                            pressed_receipt.current(view) && view.current(window, cx)
                        })
                    {
                        pressed_receipt.trigger.focus(window, cx);
                    }
                })
                .child(self.jump.slot(popover, token, control, cx))
                .into_any_element(),
        )
    }
}

#[derive(Clone)]
struct WidgetMenuReceipt {
    editor: WeakEntity<Editor>,
    token: SlotToken,
    mount: utility_mount::MountReceipt,
    input: Entity<InputState>,
    trigger: FocusHandle,
    kind: MenuKind,
    target: MenuTarget,
}

#[derive(Clone)]
struct MenuOpening {
    generation: u64,
    host: HostAuthority,
}

impl WidgetMenuReceipt {
    fn current(&self, view: &Editor) -> bool {
        view.mount_is_current(&self.mount)
            && !view.presentation.exit_draining()
            && (view.popout || !view.collapsed)
            && view.revision == self.target.revision
            && !view.busy
            && !view.unverified
            && !view.rehosting
            && !view.collapsed_slots.contains(&self.token)
            && view.slot_labels.get(&self.token).is_some_and(|field| {
                field.input == self.input && field.menu(self.kind).focus == self.trigger
            })
            && view.menu_target(self.token).as_ref() == Some(&self.target)
    }

    fn settle_widget_fields(
        &self,
        view: &mut Editor,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> bool {
        if !view.settle_slot_labels(window, cx) {
            return false;
        }
        let selected = view.selected == Some(self.token);
        if selected
            && (view.recent_notes_composing(cx)
                || view.weather_composing(cx)
                || view.tempfiles_composing(cx)
                || view.pinned_results_composing(cx)
                || view.query_list_composing(cx)
                || view.calendar_composing(cx)
                || view.todo_has_composition(cx))
        {
            view.status = Some(
                "Finish composing the Properties field before changing widget type.".into(),
            );
            cx.notify();
            return false;
        }
        if selected
            && (!view.settle_todo_query(window, cx)
                || !view.settle_property_counts(window, cx))
        {
            return false;
        }
        true
    }

    // Pointer delivery runs after the popover returns focus to its trigger.
    // A keyboard edit uses the settled target captured before the popup opened.
    fn apply_widget(
        &self,
        view: &mut Editor,
        choice: &str,
        chooser: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> bool {
        if self.kind != MenuKind::Widget || choice == self.target.expected.widget {
            return false;
        }
        let selected = view.selected == Some(self.token);
        let target = if chooser.is_some() {
            self.target.clone()
        } else {
            if !self.settle_widget_fields(view, window, cx) { return false; }
            let Some(target) = view.menu_target(self.token) else { return false; };
            target
        };
        let mut changed = false;
        view.edit_checked_by(window, cx, |view, window, cx| match chooser {
            Some(opening) => view.slot_chooser_current(opening, window, cx),
            None => view.current(window, cx),
        }, |draft| {
            changed = draft.set_slot_widget(
                self.token,
                &target.expected,
                &target.label,
                choice,
                &WidgetRegistry::with_defaults(),
            )?;
            Ok(changed)
        });
        if selected && changed {
            view.calendar_fields = None;
            view.recent_notes_fields = None;
            view.scratchpad_fields = None;
            view.plugin_home_fields = None;
            view.weather_fields = None;
            view.tempfiles_fields = None;
            view.refresh_fields = None;
            view.pinned_results_fields = None;
            view.query_list_fields = None;
            view.todo_fields = None;
            view.recent_commands_fields = None;
            view.timers_fields = None;
            view.clipboard_snippets_fields = None;
            view.pinned_commands.selection_changed();
            view.schedule_recent_notes_fields(window, cx);
            view.schedule_pinned_commands_activation(window, cx);
        }
        changed
    }

    fn deliver(
        self,
        choice: String,
        opening: MenuOpening,
        menu_focus: Option<FocusHandle>,
        retries: u8,
        window: &mut Window,
        app: &mut App,
    ) {
        let waiting = self
            .editor
            .update(app, |view, cx| {
                if !self.current(view)
                    || !window.is_window_active()
                    || window.has_active_dialog(cx)
                    || !view
                        .slot_labels
                        .get(&self.token)
                        .is_some_and(|field| field.menu(self.kind).epoch.get() == opening.generation)
                    || !opening.host.owns(view, window)
                    || opening
                        .host
                        .visibility
                        .request_revision
                        .load(Ordering::Acquire)
                        != opening.host.visibility_revision
                {
                    return false;
                }
                let contexts = window.context_stack();
                if context_stack_has_primary(&contexts, "PopupMenu") {
                    return menu_focus.is_some() && window.focused(cx) == menu_focus;
                }
                if !self.trigger.is_focused(window) {
                    if window.focused(cx).is_some()
                        || !view.focus.contains(&self.trigger, window)
                        || context_stack_has_primary(&contexts, "Dialog")
                        || context_stack_has_primary(&contexts, "AlertDialog")
                        || !view.root.upgrade().is_some_and(|root| {
                            let root = root.read(cx);
                            !root.restart_admission.is_fenced()
                                && !root.file_menu_open
                                && !root.settings_menu_open
                                && !root.help_menu_open
                                && root.context_favorite_popup.is_none()
                                && root.action_sheet.is_none()
                        })
                    {
                        return false;
                    }
                    self.trigger.focus(window, cx);
                }
                if !self.trigger.is_focused(window)
                    || !view.current(window, cx)
                    // Stock's Overflow popup dismisses without editing the slot.
                    || self.kind == MenuKind::Overflow
                    || choice == self.target.expected.widget
                {
                    return false;
                }
                self.apply_widget(view, &choice, None, window, cx);
                false
            })
            .unwrap_or(false);
        if waiting && retries > 0 {
            window.on_next_frame(move |window, app| {
                self.deliver(choice, opening, menu_focus, retries - 1, window, app)
            });
        }
    }
}
