//! Parent Calendar hints transfer focus without changing the selected day or opening an event.
use super::*;
use chrono::Datelike;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::collections::HashMap;

#[cfg(test)]
mod tests {
    use super::{Control, NaiveDate, scoped_jump};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, PhysicalKeydown, clipped_jump_geometry,
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[test]
    fn calendar_parent_jump_orders_month_view_dates_add_and_visible_occurrences() {
        let mut core = scoped_jump::ScopedJump::new(
            "calendar-parent",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(core.generation);
        let date = NaiveDate::from_ymd_opt(2028, 2, 29).unwrap();
        let controls = [
            Control::Presentation,
            Control::Previous,
            Control::Next,
            Control::Today,
            Control::View,
            Control::Date(date),
            Control::Add,
            Control::Occurrence(7),
            Control::Day(-1),
            Control::Day(0),
            Control::Day(1),
            Control::Close,
            Control::Occurrence(8),
        ];
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(240.), px(384.)));
        for (index, control) in controls.into_iter().enumerate().rev() {
            let (name, kind, order) = control.spec();
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 32.)),
                size(px(180.), px(28.)),
            );
            let metadata = TargetMetadata::new(core.id(name), "Calendar control", kind, order);
            if let Some(target) = clipped_jump_geometry(metadata, bounds, viewport) {
                draft.targets.push(target);
            }
        }
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert!(!frame.has_target(&core.id("occurrence/8")));
        assert!(core.controller.start(&frame));
        for (letter, control) in (b'A'..).zip(&controls[..12]) {
            let id = core.id(control.spec().0);
            assert_eq!(
                core.controller.hint_for(&id).unwrap().as_str().as_bytes(),
                &[letter]
            );
        }
        let key = PhysicalKeydown {
            hwnd: 42,
            virtual_key: b'H'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let outcome = core
            .controller
            .process_key_down(key, Some(&frame), core.generation);
        assert!(outcome.consumed && !core.controller.is_active());
        assert_eq!(outcome.selected_target, Some(core.id("occurrence/7")));
        assert!(!frame.has_target(&scoped_jump::target_id(
            "calendar-parent",
            core.generation + 1,
            "occurrence/7"
        )));
    }

    #[test]
    fn calendar_parent_jump_all_dates_precede_add_without_order_collisions() {
        for day in 1..=31 {
            let date = NaiveDate::from_ymd_opt(2027, 1, day).unwrap();
            let (name, _, order) = Control::Date(date).spec();
            assert_eq!(name, format!("date/{date}"));
            assert_eq!(order, 4 + u64::from(day));
            assert!(order < Control::Add.spec().2);
        }
        assert!(Control::Add.spec().2 < Control::Occurrence(0).spec().2);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Control {
    Presentation,
    Previous,
    Next,
    Today,
    View,
    Date(NaiveDate),
    Add,
    Occurrence(usize),
    Day(i64),
    Close,
}

impl Control {
    fn spec(self) -> (String, TargetKind, u64) {
        use TargetKind::{Button, ComboBox, Selectable};
        match self {
            Self::Presentation => ("presentation".into(), Button, 0),
            Self::Previous => ("previous-month".into(), Button, 1),
            Self::Next => ("next-month".into(), Button, 2),
            Self::Today => ("today".into(), Button, 3),
            Self::View => ("view-mode".into(), ComboBox, 4),
            Self::Date(date) => (
                format!("date/{date}"),
                Selectable,
                4 + u64::from(date.day()),
            ),
            Self::Add => ("add".into(), Button, 36),
            Self::Occurrence(index) => (format!("occurrence/{index}"), Button, 37 + index as u64),
            // Keep supplementary GPUI actions after the stock target sequence.
            Self::Day(offset) => (
                format!("day/{offset}"),
                Button,
                u64::MAX - 3 + (offset + 1) as u64,
            ),
            Self::Close => ("close".into(), Button, u64::MAX),
        }
    }
}

struct Scope {
    day: NaiveDate,
    mode: AgendaMode,
    source: OpenAuthority,
}

impl Scope {
    fn current(&self, view: &CalendarView) -> bool {
        view.transfer_ready()
            && !view.rendering_child
            && view.day == self.day
            && view.mode == self.mode
            && Arc::ptr_eq(&view.owner, &self.source.slot)
            && self.source.current()
    }
}

struct Target {
    handle: FocusHandle,
    occurrence: Option<AgendaReceipt>,
}

pub(super) struct ParentJump {
    pub(super) core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    targets: HashMap<TargetId, Target>,
    _blur: Subscription,
    _activation: Subscription,
}

impl ParentJump {
    pub(super) fn new(
        controller: JumpModeController,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<CalendarView>,
    ) -> Self {
        let core = scoped_jump::ScopedJump::new("calendar-parent", controller);
        let generation = core.generation;
        let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
            if view.jump.core.generation == generation && view.jump.core.controller.retire() {
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active()
                && view.jump.core.generation == generation
                && view.jump.core.controller.retire()
            {
                cx.notify();
            }
        });
        Self {
            core,
            scope: None,
            draft: None,
            targets: HashMap::new(),
            _blur: blur,
            _activation: activation,
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.targets.clear();
        self.draft = None;
        self.scope = None;
    }

    pub(super) fn button(
        &mut self,
        button: Button,
        control: Control,
        label: &str,
        focus: Option<FocusHandle>,
        occurrence: Option<AgendaReceipt>,
        cx: &mut Context<CalendarView>,
    ) -> AnyElement {
        if self.draft.is_none() {
            return button.into_any_element();
        }
        let (name, kind, order) = control.spec();
        let id = self.core.id(name.clone());
        let target = self.targets.entry(id).or_insert_with(|| Target {
            handle: focus.unwrap_or_else(|| cx.focus_handle()),
            occurrence,
        });
        self.core.wrap(
            button.track_focus(&target.handle),
            name,
            label,
            kind,
            order,
            self.draft.clone(),
            cx,
        )
    }

    pub(super) fn selector(
        &mut self,
        element: impl IntoElement,
        focus: FocusHandle,
        cx: &App,
    ) -> AnyElement {
        if self.draft.is_none() {
            return element.into_any_element();
        }
        let (name, kind, order) = Control::View.spec();
        self.targets.insert(
            self.core.id(name.clone()),
            Target {
                handle: focus,
                occurrence: None,
            },
        );
        self.core.wrap(
            element,
            name,
            "Calendar view",
            kind,
            order,
            self.draft.clone(),
            cx,
        )
    }

    fn selected(&self, id: &TargetId, frame: &JumpGeometryFrame) -> Option<FocusHandle> {
        let scope = self.scope.as_ref()?;
        if !frame.has_target(id) || frame.generation != self.core.generation {
            return None;
        }
        let target = self.targets.get(id)?;
        if let Some(receipt) = &target.occurrence
            && !agenda_receipt_is_current(&scope.source.snapshot, scope.day, scope.mode, receipt)
        {
            return None;
        }
        Some(target.handle.clone())
    }
}

impl CalendarView {
    pub(super) fn begin_parent_jump(
        &mut self,
        owner: Option<&Arc<CheckedCalendarOwner>>,
        snapshot: Option<&Arc<CheckedCalendarSnapshot>>,
    ) {
        if !self
            .jump
            .scope
            .as_ref()
            .is_some_and(|scope| scope.current(self))
        {
            self.jump.invalidate();
        }
        let (Some(owner), Some(snapshot)) = (owner, snapshot) else {
            self.jump.invalidate();
            return;
        };
        if !self.transfer_ready() || !snapshot.actionable || !self.jump.core.controller.enabled() {
            self.jump.invalidate();
            return;
        }
        if self
            .jump
            .scope
            .as_ref()
            .is_none_or(|scope| !scope.source.matches(owner, snapshot))
        {
            self.jump.invalidate();
            self.jump.scope = Some(Scope {
                day: self.day,
                mode: self.mode,
                source: OpenAuthority {
                    slot: self.owner.clone(),
                    owner: owner.clone(),
                    snapshot: snapshot.clone(),
                },
            });
        }
        self.jump.draft = self.jump.core.begin();
    }

    pub(super) fn publish_parent_jump(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draft = self.jump.draft.take()?;
        let slot = self.jump.core.frame.clone();
        let mount = self.mount.clone();
        Some(
            self.jump
                .core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    if !mount.is_current()
                        || !mount.matches(&view.mount)
                        || !Rc::ptr_eq(&slot, &view.jump.core.frame)
                        || view.host.window_id() != window.window_handle().window_id()
                    {
                        return;
                    }
                    if !window.is_window_active()
                        || !view.owns_focus(window, cx)
                        || !view
                            .jump
                            .scope
                            .as_ref()
                            .is_some_and(|scope| scope.current(view))
                    {
                        if view.jump.core.controller.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    let controller = &mut view.jump.core.controller;
                    if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                }),
        )
    }

    pub(in crate::gpui_frontend) fn handle_calendar_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let contexts = window.context_stack();
        if !self.owns_focus(window, cx)
            || !self.mode_change_current(window, cx)
            || !scoped_jump::host_matches(
                self.native,
                self.host.window_id() == window.window_handle().window_id(),
                self.open,
                window.is_window_active(),
                receipt,
            )
            || context_stack_has_primary(&contexts, "PopupMenu")
            || context_stack_has_primary(&contexts, "List")
            || self.mode_select.read(cx).focus_handle(cx) != self.mode_trigger
            || self.mode_select.read(cx).selected_value() != Some(&self.mode)
            || !self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.calendar_view
                    .as_ref()
                    .is_some_and(|v| v.entity_id() == cx.entity_id())
                    && (self.popout || !root.root_menu_or_dialog_open(&contexts))
            })
        {
            if self.jump.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if !self
            .jump
            .scope
            .as_ref()
            .is_some_and(|scope| scope.current(self))
        {
            self.jump.invalidate();
            return false;
        }
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && self
                .jump
                .targets
                .values()
                .any(|target| target.handle.is_focused(window))
        {
            return true;
        }
        let core = &mut self.jump.core;
        if !core.controller.should_process_key_down(receipt) {
            return false;
        }
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let selected = outcome
            .selected_target
            .as_ref()
            .and_then(|id| self.jump.selected(id, frame.as_ref()?));
        drop(frame);
        if let Some(handle) = selected {
            handle.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }
}
