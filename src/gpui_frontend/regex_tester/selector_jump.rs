//! Selector hints use the same Jump controller as the Regex workspace.
//! The Select owns the cursor and is the only source of confirmation events.
use super::super::{
    hash_jump_select::{CursorMove, cursor_move},
    jump_mode::{JumpTargetGeometry, jump_badge_height, jump_badge_width},
};
use super::*;
use super::reference_category::Category;
use multi_launcher::launcher::jump_mode::{
    SemanticTargetId, SurfaceId, TargetGeneration, TargetId, TargetKind, TargetMetadata,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Information,
    Capture,
    Category,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gpui_frontend) struct Opening {
    kind: Kind,
    epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Information(Section),
    Capture(CaptureChoiceValue),
    Category(Category),
}

impl Kind {
    fn choice(self, index: usize, captures: &[CaptureChoice], revision: u64) -> Option<Choice> {
        match self {
            Self::Information => Section::ALL.get(index).copied().map(Choice::Information),
            Self::Capture => captures.get(index).map(|item| Choice::Capture(item.value)),
            Self::Category => Category::at(index, revision).map(Choice::Category),
        }
    }
}

impl From<Category> for Choice {
    fn from(value: Category) -> Self { Self::Category(value) }
}

impl From<Section> for Choice {
    fn from(section: Section) -> Self {
        Self::Information(section)
    }
}

impl From<CaptureChoiceValue> for Choice {
    fn from(value: CaptureChoiceValue) -> Self {
        Self::Capture(value)
    }
}

pub(super) struct Popup {
    kind: Kind,
    owner: WeakEntity<RegexWorkspace>,
    receipt: utility_mount::MountReceipt,
    mount_generation: u64,
    trigger: FocusHandle,
    epoch: u64,
    pending: Option<JumpGeometryDraft>,
    frame: Rc<RefCell<Option<JumpGeometryFrame>>>,
}

// A root repaint may read the detached workspace and change the window GPUI
// associates with its entity. Deliver Select events to the mount's exact host.
pub(super) fn subscribe_confirm<T: 'static, I: SelectItem + 'static>(
    selector: &Entity<SelectState<Vec<Row<I>>>>,
    host: AnyWindowHandle,
    cx: &mut Context<T>,
    mut confirm: impl FnMut(
        &mut T,
        &Entity<SelectState<Vec<Row<I>>>>,
        &SelectEvent<Vec<Row<I>>>,
        &mut Window,
        &mut Context<T>,
    ) + 'static,
) -> Subscription {
    let owner = cx.entity().downgrade();
    let app: &mut App = cx;
    app.subscribe(selector, move |selector, event, app| {
        let Some(owner) = owner.upgrade() else { return };
        let _ = update_kit_window_content(host, &owner, app, |view, window, cx| {
            confirm(view, &selector, event, window, cx);
        });
    })
}

pub(super) fn bind<I: SelectItem + 'static>(
    selector: &Entity<SelectState<Vec<Row<I>>>>,
    kind: Kind,
    receipt: utility_mount::MountReceipt,
    mount_generation: u64,
    cx: &mut Context<RegexWorkspace>,
) -> (Rc<RefCell<Popup>>, Subscription) {
    let popup = Rc::new(RefCell::new(Popup {
        kind,
        owner: cx.entity().downgrade(),
        receipt: receipt.clone(),
        mount_generation,
        trigger: selector.read(cx).focus_handle(cx),
        epoch: 1,
        pending: None,
        frame: Default::default(),
    }));
    let collector = popup.clone();
    let dismissed = cx.subscribe(selector, move |view, selector, _: &DismissEvent, cx| {
        if receipt.is_current()
            && receipt.matches(&view.mount.receipt)
            && Rc::ptr_eq(&collector, view.collector(kind))
            && selector.read(cx).focus_handle(cx) == collector.borrow().trigger
        {
            collector.borrow_mut().dismiss();
            let current = view.selector_popup_open(cx);
            view.mount.jump.set_popup(current);
            cx.notify();
        }
    });
    (popup, dismissed)
}

fn target(mount: u64, epoch: u64, choice: impl Into<Choice>) -> TargetId {
    let (surface, name) = match choice.into() {
        Choice::Information(section) => ("regex-information", format!("section-{section:?}")),
        Choice::Category(value) => ("regex-reference-category", format!("category-{}-{:?}", value.revision, value.category)),
        Choice::Capture(value) => (
            "regex-captures",
            format!(
                "capture-{}-{}-{}-{}",
                value.revision,
                value.information_generation,
                value.match_id.index(),
                value.capture_index
            ),
        ),
    };
    TargetId::new(
        SurfaceId::popup(surface, epoch, SurfaceId::dialog("regex-tester", mount)),
        SemanticTargetId::named(name),
        TargetGeneration(epoch),
    )
}

impl Popup {
    pub(super) fn dismiss(&mut self) {
        self.epoch = self.epoch.wrapping_add(1).max(1);
        self.pending = None;
        *self.frame.borrow_mut() = None;
    }
    fn opening(&self) -> Opening {
        Opening {
            kind: self.kind,
            epoch: self.epoch,
        }
    }
    fn target(&self, value: Choice) -> TargetId {
        target(self.mount_generation, self.epoch, value)
    }
    fn finish(
        &self,
        draft: &JumpGeometryDraft,
        jump: &JumpModeController,
        cx: &App,
    ) -> JumpGeometryFrame {
        draft.finish(
            jump.session_generation(),
            jump.target_ids(),
            &jump.alphabet(),
            appearance::current(cx).metrics,
        )
    }
}

#[derive(Clone)]
pub(super) struct Row<I = CaptureChoice> {
    item: I,
    choice: Choice,
    index: usize,
    popup: Rc<RefCell<Popup>>,
}

pub(super) fn rows<I: SelectItem>(choices: Vec<I>, popup: Rc<RefCell<Popup>>) -> Vec<Row<I>>
where
    I::Value: Copy + Into<Choice>,
{
    choices
        .into_iter()
        .enumerate()
        .map(|(index, item)| Row {
            choice: (*item.value()).into(),
            item,
            index,
            popup: popup.clone(),
        })
        .collect()
}

impl<I: SelectItem> SelectItem for Row<I> {
    type Value = I::Value;
    fn value(&self) -> &Self::Value {
        self.item.value()
    }
    fn title(&self) -> SharedString {
        self.item.title()
    }
    fn render(&self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let inner = self.item.render(window, cx).into_any_element();
        let state = self.popup.borrow();
        let Some(owner) = state.owner.upgrade() else {
            return inner;
        };
        let controller = &owner.read(cx).mount.jump.core.controller;
        if !state.receipt.is_current() || !controller.enabled() {
            return inner;
        }
        let epoch = state.epoch;
        let id = state.target(self.choice);
        let theme = appearance::current(cx);
        let badge = jump_hint_badge(
            controller.hint_for(&id),
            &id,
            epoch,
            state.frame.clone(),
            theme.palette,
            theme.metrics,
        );
        let index = self.index;
        let body = div()
            .id(format!("regex-{:?}-row-{epoch}-{index}", state.kind))
            .relative()
            .flex()
            .items_center()
            .w_full()
            .min_w(px(0.))
            .min_h(px(jump_badge_height(theme.metrics)))
            .pr(px(jump_badge_width(2, theme.metrics) + 4.))
            .child(inner)
            .children(badge);
        let metadata = TargetMetadata::new(
            id,
            self.title().to_string(),
            TargetKind::Selectable,
            index as u64,
        );
        let popup = self.popup.clone();
        JumpGeometryElement::observe(body, metadata, move |geometry, window, cx| {
            collect(&popup, epoch, geometry, window, cx);
        })
        .into_any_element()
    }
}

fn collect(
    popup: &Rc<RefCell<Popup>>,
    epoch: u64,
    geometry: Option<JumpTargetGeometry>,
    window: &Window,
    cx: &mut App,
) {
    let mut state = popup.borrow_mut();
    if state.epoch != epoch || !state.receipt.is_current() {
        return;
    }
    let schedule = state.pending.is_none();
    let draft = state
        .pending
        .get_or_insert_with(|| JumpGeometryDraft::new(epoch));
    if let Some(row) = geometry
        && !draft
            .targets
            .iter()
            .any(|prior| prior.metadata.id() == row.metadata.id())
    {
        draft.targets.push(row);
    }
    if !schedule {
        return;
    }
    let opening = state.opening();
    let owner = state.owner.clone();
    drop(state);
    let popup = popup.clone();
    // All visible rows have prepainted before this deferred publication.
    window.defer(cx, move |window, app| {
        let draft = {
            let mut state = popup.borrow_mut();
            if state.epoch != epoch || !state.receipt.is_current() {
                return;
            }
            state.pending.take()
        };
        let Some(draft) = draft else { return };
        let _ = owner.update(app, |view, cx| {
            if !Rc::ptr_eq(&popup, view.collector(opening.kind))
                || view.popup_focus(opening, window, cx).is_none()
            {
                return;
            }
            view.mount.jump.set_popup(Some(opening));
            let frame = popup
                .borrow()
                .finish(&draft, &view.mount.jump.core.controller, cx);
            let controller = &mut view.mount.jump.core.controller;
            let retired = controller.reconcile_frame(Some(&frame));
            let changed = {
                let popup = popup.borrow();
                let mut slot = popup.frame.borrow_mut();
                let changed = slot.as_ref().is_none_or(|old| {
                    !old.same_geometry(&frame)
                        || old.matches_active_session != frame.matches_active_session
                });
                *slot = Some(frame);
                changed
            };
            if retired || (changed && controller.is_active()) {
                view.notify_selector(opening.kind, cx);
                cx.notify();
            }
        });
    });
}

fn identity(session: &RegexSession, generation: u64) -> Option<(u64, MatchId, usize)> {
    if session.evaluated_revision() != Some(session.revision()) {
        return None;
    }
    let matched = session.matches().get(session.selected_index()?)?;
    (!matched.captures.is_empty()).then_some((generation, matched.id, matched.captures.len()))
}

impl RegexWorkspace {
    pub(in crate::gpui_frontend) fn capture_jump_identity(&self) -> Option<(u64, MatchId, usize)> {
        if !self.showing(Section::SelectedMatch) || !self.can_change_information() {
            return None;
        }
        identity(&self.session, self.information_generation)
    }

    fn collector(&self, kind: Kind) -> &Rc<RefCell<Popup>> {
        match kind {
            Kind::Information => &self.mount.information_popup,
            Kind::Category => &self.mount.category_popup,
            Kind::Capture => &self.mount.capture_popup,
        }
    }

    fn notify_selector(&self, kind: Kind, cx: &mut App) {
        match kind {
            Kind::Information => self.mount.selector.update(cx, |_, cx| cx.notify()),
            Kind::Category => self.mount.category_selector.update(cx, |_, cx| cx.notify()),
            Kind::Capture => self.mount.capture_selector.update(cx, |_, cx| cx.notify()),
        }
    }

    fn selector_focus(&self, kind: Kind, cx: &App) -> FocusHandle {
        match kind {
            Kind::Information => self.mount.selector.read(cx).focus_handle(cx),
            Kind::Category => self.mount.category_selector.read(cx).focus_handle(cx),
            Kind::Capture => self.mount.capture_selector.read(cx).focus_handle(cx),
        }
    }

    pub(in crate::gpui_frontend) fn selector_popup_open(&self, cx: &App) -> Option<Opening> {
        [Kind::Information, Kind::Capture, Kind::Category]
            .into_iter()
            .find_map(|kind| {
                if kind == Kind::Category && !self.showing(Section::Reference) { return None; }
                let popup = self.collector(kind).borrow();
                (self.selector_focus(kind, cx) != popup.trigger).then_some(popup.opening())
            })
    }

    pub(in crate::gpui_frontend) fn information_trigger(&self) -> FocusHandle {
        self.mount.information_popup.borrow().trigger.clone()
    }

    pub(in crate::gpui_frontend) fn category_trigger(&self) -> FocusHandle {
        self.mount.category_popup.borrow().trigger.clone()
    }

    pub(in crate::gpui_frontend) fn focus_capture_trigger(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.capture_jump_identity().is_some()
            && self.selector_popup_open(cx).is_none()
            && self.information_change_current(window, cx)
        {
            self.mount
                .capture_popup
                .borrow()
                .trigger
                .clone()
                .focus(window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn capture_trigger_focused(&self, window: &Window) -> bool {
        self.mount.capture_popup.borrow().trigger.is_focused(window)
    }

    pub(super) fn selector_host_active(&self, window: &Window) -> bool {
        if !window.is_window_active() {
            return false;
        }
        #[cfg(windows)]
        {
            let Some(native) = self.mount.native else {
                return false;
            };
            checked_native_window(window).ok().flatten() == Some(native)
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
        }
        #[cfg(not(windows))]
        true
    }

    fn popup_focus(
        &self,
        opening: Opening,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<FocusHandle> {
        let focus = self.selector_focus(opening.kind, cx);
        if self.selector_popup_open(cx) != Some(opening)
            || !focus.is_focused(window)
            || !self.selector_host_active(window)
            || !context_stack_has_primary(&window.context_stack(), "List")
            || !self.information_change_current(window, cx)
        {
            return None;
        }
        match opening.kind {
            Kind::Category => {
                if !self.showing(Section::Reference)
                    || self.mount.category_selector.read(cx).selected_value() != Some(&self.current_category())
                {
                    return None;
                }
            }
            Kind::Information => {
                if self.active_section()? != *self.mount.selector.read(cx).selected_value()? {
                    return None;
                }
            }
            Kind::Capture => {
                let (generation, id, count) = self.capture_jump_identity()?;
                let value = self
                    .mount
                    .capture_selector
                    .read(cx)
                    .selected_value()
                    .copied()?;
                if self.mount.capture_choices.len() != count
                    || !value.belongs_to(self.session.revision(), generation, id)
                    || value.capture_index != self.selected_capture
                {
                    return None;
                }
            }
        }
        Some(focus)
    }

    pub(in crate::gpui_frontend) fn handle_selector_popup_jump(
        &mut self,
        opening: Opening,
        key: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let epoch = opening.epoch;
        let Some(focus) = self.popup_focus(opening, window, cx) else {
            self.retire_jump(cx);
            return false;
        };
        if key.held && key.modifiers == Modifiers::default() && key.virtual_key == 0x0d {
            return true;
        }
        let collector = self.collector(opening.kind).clone();
        let controller = &mut self.mount.jump.core.controller;
        if !controller.should_process_key_down(key) {
            return false;
        }
        let (retired, result, selected) = {
            let popup = collector.borrow();
            let pending = popup
                .pending
                .as_ref()
                .map(|draft| popup.finish(draft, controller, cx));
            let published = popup.frame.borrow();
            let frame = pending
                .as_ref()
                .or(published.as_ref())
                .filter(|frame| frame.generation == epoch);
            let retired = controller.reconcile_frame(frame);
            let result = controller.process_key_down(key, frame, epoch);
            let selected = result.selected_target.as_ref().and_then(|target| {
                let row = frame?.target_geometry(target)?;
                let index = usize::try_from(row.metadata.visual_order()).ok()?;
                let choice = opening.kind.choice(index, &self.mount.capture_choices, self.inspectors.revision)?;
                (popup.target(choice) == *target).then_some((index, choice))
            });
            (retired, result, selected)
        };
        if let Some((index, choice)) = selected {
            self.move_selector_cursor(index, choice, focus, opening, window, cx);
        }
        if retired || result.repaint {
            self.notify_selector(opening.kind, cx);
            cx.notify();
        }
        result.consumed
    }

    // Kit's set_selected_index also commits the value. Use only list cursor
    // actions so Return, clicks and Escape keep their ordinary semantics.
    fn move_selector_cursor(
        &self,
        index: usize,
        choice: Choice,
        focus: FocusHandle,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.entity().downgrade();
        let receipt = self.mount.receipt.clone();
        let generation = self.information_generation;
        let section = self.section;
        let capture = self.selected_capture;
        let category = self.current_category();
        let count = match opening.kind {
            Kind::Information => Section::ALL.len(),
            Kind::Category => Category::COUNT,
            Kind::Capture => self.mount.capture_choices.len(),
        };
        window.defer(cx, move |window, app| {
            let mut previous = None;
            for _ in 0..=count {
                let cursor = owner
                    .update(app, |view, cx| {
                        if !receipt.is_current()
                            || !receipt.matches(&view.mount.receipt)
                            || view.information_generation != generation
                            || view.section != section
                            || (opening.kind == Kind::Capture && capture != view.selected_capture)
                            || (opening.kind == Kind::Category && category != view.current_category())
                            || view.popup_focus(opening, window, cx).as_ref() != Some(&focus)
                            || opening.kind.choice(index, &view.mount.capture_choices, view.inspectors.revision)? != choice
                        {
                            return None;
                        }
                        let popup = view.collector(opening.kind).borrow();
                        let pending = popup
                            .pending
                            .as_ref()
                            .map(|draft| popup.finish(draft, &view.mount.jump.core.controller, cx));
                        let published = popup.frame.borrow();
                        let frame = pending.as_ref().or(published.as_ref())?;
                        if frame.generation != opening.epoch
                            || !frame.has_target(&popup.target(choice))
                        {
                            return None;
                        }
                        let cursor = match opening.kind {
                            Kind::Information => view.mount.selector.read(cx).selected_index(cx),
                            Kind::Category => view.mount.category_selector.read(cx).selected_index(cx),
                            Kind::Capture => {
                                view.mount.capture_selector.read(cx).selected_index(cx)
                            }
                        };
                        Some(cursor.map(|index| index.row))
                    })
                    .ok()
                    .flatten();
                let Some(cursor) = cursor else { return };
                if previous == Some(cursor) {
                    return;
                }
                previous = Some(cursor);
                match cursor_move(cursor, index) {
                    Some(CursorMove::Up) => {
                        focus.dispatch_action(&gpui_kit::base::actions::SelectUp, window, app)
                    }
                    Some(CursorMove::Down) => {
                        focus.dispatch_action(&gpui_kit::base::actions::SelectDown, window, app)
                    }
                    None => return,
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn category_targets_bind_revision_opening_and_kind_even_for_all_categories() {
        use super::Kind;
        let all = Kind::Category.choice(0, &[], 1).unwrap();
        let character_classes = Kind::Category.choice(1, &[], 1).unwrap();
        assert_ne!(target(1, 3, all), target(1, 3, character_classes));
        assert_ne!(target(1, 3, all), target(1, 4, all));
        assert_ne!(target(1, 3, all), target(1, 3, Kind::Category.choice(0, &[], 2).unwrap()));
        assert_ne!(target(1, 3, all), target(1, 3, Kind::Information.choice(0, &[], 1).unwrap()));
        assert!(Kind::Category.choice(9, &[], 1).is_none());
    }
    use super::{identity, target};
    use multi_launcher::regex_tester::{CaptureValue, RegexSession};
    use std::time::{Duration, Instant};

    #[test]
    fn capture_confirmation_uses_selector_host_once_even_with_foreign_subscriber_window() {
        use super::*;
        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        struct Subscriber {
            _subscription: Subscription,
            deliveries: Vec<(WindowId, CaptureChoiceValue)>,
        }
        impl Render for Subscriber {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
        });
        let host = app.open_window(size(px(320.), px(180.)), |_, _| Host);
        let (selector, exact_host) = host
            .update(&mut app, |_, window, cx| {
                (
                    cx.new(|cx| SelectState::new(Vec::<Row>::new(), None, window, cx)),
                    window.window_handle(),
                )
            })
            .unwrap();
        let subscriber = app.open_window(
            size(px(320.), px(180.)),
            |window, cx: &mut Context<Subscriber>| {
                assert_ne!(window.window_handle().window_id(), exact_host.window_id());
                let subscription =
                    subscribe_confirm(&selector, exact_host, cx, |owner, _, event, window, _| {
                        if let SelectEvent::Confirm(Some(value)) = event {
                            owner
                                .deliveries
                                .push((window.window_handle().window_id(), *value));
                        }
                    });
                Subscriber {
                    _subscription: subscription,
                    deliveries: Vec::new(),
                }
            },
        );
        let value = CaptureChoiceValue {
            revision: 3,
            information_generation: 5,
            match_id: MatchId::new(0),
            capture_index: 1,
        };
        app.update(|cx| {
            selector.update(cx, |_, cx| {
                cx.emit(SelectEvent::<Vec<Row>>::Confirm(Some(value)))
            })
        });
        subscriber
            .update(&mut app, |owner, _, _| {
                assert_eq!(owner.deliveries, vec![(exact_host.window_id(), value)]);
            })
            .unwrap();
    }

    #[test]
    fn capture_trigger_tracks_optional_named_and_replaced_matches() {
        let mut session = RegexSession::default();
        let now = Instant::now();
        session.draft.pattern = "a".into();
        session.draft.test_text = "aa".into();
        session.mark_changed(now);
        assert!(session.tick(now + Duration::from_millis(200)));
        session.select_match(0);
        assert_eq!(identity(&session, 8), None);
        session.draft.pattern = "(?P<letter>a)(x)?".into();
        session.mark_changed(now);
        assert!(session.tick(now + Duration::from_millis(200)));
        session.select_match(0);
        let matched = &session.matches()[0];
        assert_eq!(identity(&session, 8), Some((8, matched.id, 2)));
        assert_eq!(matched.captures[0].name.as_deref(), Some("letter"));
        assert!(matches!(
            &matched.captures[1].value,
            CaptureValue::Unmatched
        ));
        let choice = super::capture_choices(session.revision(), 8, matched)[1].value;
        let first = target(1, 2, choice);
        assert_ne!(first, target(2, 2, choice));
        assert_ne!(first, target(1, 3, choice));
        assert_ne!(
            first,
            target(
                1,
                2,
                super::CaptureChoiceValue {
                    information_generation: 9,
                    ..choice
                }
            )
        );
        session.select_match(1);
        assert_ne!(identity(&session, 8).unwrap().1, choice.match_id);
        session.mark_changed(now);
        assert!(identity(&session, 8).is_none());
        assert!(session.tick(now + Duration::from_millis(200)));
        let replaced =
            super::capture_choices(session.revision(), 8, &session.matches()[0])[1].value;
        assert_eq!(choice.match_id, replaced.match_id);
        assert_ne!(first, target(1, 2, replaced));
    }

    #[test]
    fn information_hints_are_isolated_from_capture_reopen_and_rehost_without_matches() {
        use super::*;
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::settings::{HintAlphabet, JumpModeChord};

        let opening = Opening {
            kind: Kind::Information,
            epoch: 1,
        };
        assert_ne!(
            opening,
            Opening {
                kind: Kind::Capture,
                ..opening
            }
        );
        assert_ne!(
            opening,
            Opening {
                epoch: 2,
                ..opening
            }
        );
        assert_eq!(Kind::Capture.choice(1, &[], 0), None);
        let selected = Kind::Information.choice(1, &[], 0).unwrap();
        assert_eq!(selected, Choice::Information(Section::SelectedMatch));
        assert_eq!(Kind::Information.choice(Section::ALL.len(), &[], 0), None);
        let mut draft = JumpGeometryDraft::new(opening.epoch);
        let mask = Bounds::from_corners(point(px(0.), px(0.)), point(px(180.), px(193.)));
        for (index, section) in Section::ALL.iter().copied().enumerate() {
            let y = index as f32 * 32.;
            let bounds = Bounds::from_corners(point(px(0.), px(y)), point(px(180.), px(y + 32.)));
            let metadata = TargetMetadata::new(
                target(1, opening.epoch, section),
                section.title().to_string(),
                TargetKind::Selectable,
                index as u64,
            );
            if let Some(row) = jump_mode::clipped_jump_geometry(metadata, bounds, mask) {
                draft.targets.push(row);
            }
        }
        let alphabet = HintAlphabet::parse("ABCDEFG").unwrap();
        let frame = draft.finish(
            None,
            &[],
            &alphabet,
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        for (index, section) in Section::ALL.iter().copied().enumerate() {
            assert_eq!(frame.has_target(&target(1, 1, section)), index < 6);
        }
        assert!(!frame.has_target(&target(2, 1, selected)));
        assert!(!frame.has_target(&target(1, 2, selected)));
        assert!(!frame.has_target(&target(
            1,
            1,
            CaptureChoiceValue {
                revision: 1,
                information_generation: 1,
                match_id: MatchId::new(0),
                capture_index: 1,
            }
        )));
        let mut controller = JumpModeController::new(true, JumpModeChord::default(), alphabet);
        assert!(controller.start(&frame));
        let key = PhysicalKeydown {
            hwnd: 1,
            virtual_key: 0x42,
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let hint = controller.process_key_down(key, Some(&frame), opening.epoch);
        let target_id = hint.selected_target.unwrap();
        assert_eq!(target_id, target(1, 1, selected));
        let index = frame
            .target_geometry(&target_id)
            .unwrap()
            .metadata
            .visual_order() as usize;
        assert_eq!(cursor_move(Some(0), index), Some(CursorMove::Down));
        assert_eq!(cursor_move(Some(1), index), None);
    }

    #[test]
    fn only_visible_rows_receive_a_single_nonrepeating_cursor_hint() {
        use super::*;
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::settings::{HintAlphabet, JumpModeChord};
        let choice = CaptureChoiceValue {
            revision: 4,
            information_generation: 7,
            match_id: MatchId::new(0),
            capture_index: 1,
        };
        let visible = target(1, 2, choice);
        let clipped = target(
            1,
            2,
            CaptureChoiceValue {
                capture_index: 0,
                ..choice
            },
        );
        let mut draft = JumpGeometryDraft::new(2);
        let bounds = Bounds::from_corners(point(px(0.), px(0.)), point(px(180.), px(32.)));
        for (id, height) in [(visible.clone(), 32.), (clipped.clone(), 1.)] {
            let mask = Bounds::from_corners(point(px(0.), px(0.)), point(px(180.), px(height)));
            draft.targets.push(
                jump_mode::clipped_jump_geometry(
                    TargetMetadata::new(id, "Capture", TargetKind::Selectable, 1),
                    bounds,
                    mask,
                )
                .unwrap(),
            );
        }
        let alphabet = HintAlphabet::parse("AB").unwrap();
        let frame = draft.finish(
            None,
            &[],
            &alphabet,
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert!(frame.has_target(&visible));
        assert!(!frame.has_target(&clipped));
        assert!(!frame.has_target(&target(1, 3, choice)));
        let mut controller = JumpModeController::new(true, JumpModeChord::default(), alphabet);
        assert!(controller.start(&frame));
        let mut key = PhysicalKeydown {
            hwnd: 1,
            virtual_key: 0x41,
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        assert_eq!(
            controller
                .process_key_down(key, Some(&frame), 2)
                .selected_target,
            Some(visible)
        );
        key.held = true;
        let repeat = controller.process_key_down(key, Some(&frame), 2);
        assert!(repeat.consumed && repeat.selected_target.is_none());
        assert_eq!(cursor_move(Some(0), 1), Some(CursorMove::Down));
        assert_eq!(cursor_move(Some(1), 1), None);
    }
}
