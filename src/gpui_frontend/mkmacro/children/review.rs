//! A Review-owned instance of the ordinary retained action form and host.
use super::*;
use multi_launcher::mkmacro::{RecordingReviewSession, RecordingReviewView, ReviewStepId};
use recording_review::Pane as Review;
use utility_host::HostedUtility as _;
use utility_mount::MountReceipt;
#[cfg(test)]
use utility_mount::MountOwner;

#[derive(Clone)]
pub(in crate::gpui_frontend::mkmacro) struct Offer {
    epoch: u64,
    id: ReviewStepId,
    original: MkStep,
    parent_mount: MountReceipt,
}

impl Offer {
    pub(in crate::gpui_frontend::mkmacro) fn capture(
        session: &RecordingReviewSession, parent_mount: MountReceipt,
    ) -> Option<Self> {
        if !parent_mount.is_current() || session.epoch() == 0
            || session.view() != RecordingReviewView::Actions || session.selection().len() != 1 {
            return None;
        }
        // Ctrl-removing the last clicked row can clear the range anchor.
        let id = *session.selection().first()?;
        let original = session.step_for_editor(id)?;
        if !matches!(&original.action, MkAction::Delay(_) | MkAction::Text(_)
            | MkAction::KeyPress(_) | MkAction::KeyDown(_) | MkAction::KeyUp(_)
            | MkAction::MouseDown(_) | MkAction::MouseUp(_) | MkAction::MouseScroll { .. })
        {
            return None;
        }
        Some(Self { epoch: session.epoch(), id, original, parent_mount })
    }

    fn current(&self, session: &RecordingReviewSession, mount: &MountReceipt) -> bool {
        self.parent_mount.is_current() && self.parent_mount.matches(mount)
            && self.epoch == session.epoch() && session.view() == RecordingReviewView::Actions
            && session.selection().len() == 1 && session.selection().contains(&self.id)
            && session.step_for_editor(self.id).as_ref() == Some(&self.original)
    }

    fn apply(
        &self, session: &mut RecordingReviewSession, mount: &MountReceipt, action: MkAction,
        common: step_fields::Common, settings: action_draft::StepSettings,
    ) -> Result<(), String> {
        if !self.current(session, mount) || !action_edit_matches(&self.original.action, &action) {
            return Err("The selected Review action changed. Reopen the Action Editor.".into());
        }
        let mut step = self.original.clone();
        step.action = action;
        common.apply(&mut step);
        settings.apply(&mut step);
        session.replace_step(self.id, &step).map_err(|error| error.to_string())
    }
}

#[derive(Clone)]
pub(super) struct Link {
    parent: WeakEntity<Review>,
    offer: Rc<Offer>,
    admission: Arc<RestartAdmission>,
}

pub(in crate::gpui_frontend::mkmacro) struct Host {
    offer: Rc<Offer>,
    child: Entity<Pane>,
    parent_window: AnyWindowHandle,
    parent_native: NativeWindow,
}

impl Link {
    pub(super) fn live(&self, pane: &Pane) -> bool {
        !pane.rehosting && pane.mount.is_current() && self.offer.parent_mount.is_current()
            && pane.receipt == (Receipt::Review { epoch: self.offer.epoch, step: self.offer.id })
            && self.parent.upgrade().is_some() && !self.admission.is_fenced()
    }

    pub(super) fn scope_current(&self, manager: &Manager, cx: &App) -> bool {
        let Some(parent) = self.parent.upgrade() else { return false; };
        let review = parent.read(cx);
        manager.recording_review_owner_current(parent.entity_id(), self.offer.epoch)
            && manager.action_editor.is_none()
            && review.open() && !review.rehosting()
            && review.editor.as_ref().is_some_and(|host| Rc::ptr_eq(&host.offer, &self.offer))
            && review.session.as_ref().is_some_and(|session| self.offer.current(session, &review.mount))
    }

    pub(super) fn native_closed(&self, child: EntityId, cx: &mut App) {
        let _ = self.parent.update(cx, |review, cx| {
            if review.editor.as_ref().is_some_and(|host| {
                Rc::ptr_eq(&host.offer, &self.offer) && host.child.entity_id() == child
            }) && let Some(host) = review.editor.take() {
                host.child.read(cx).owner.retire();
                cx.notify();
            }
        });
    }

    pub(super) fn deliver(&self, pane: &Pane, action: Action, window: &mut Window, cx: &mut Context<Pane>) {
        let parent = self.parent.clone();
        let offer = self.offer.clone();
        let child = cx.entity_id();
        let mount = pane.mount.clone();
        window.defer(cx, move |window, app| {
            let _ = parent.update(app, |review, cx| {
                let Some(host) = review.editor.as_ref() else { return; };
                let pane = host.child.read(cx);
                let Some(native) = pane.native_host else { return; };
                if !host.owns(&offer, child, &mount, pane) || !pane.in_host(window)
                    || checked_native_window(window) != Ok(Some(native))
                    || !native_window_is_valid(native) || !review.open() || review.rehosting()
                    || !review.mount.matches(&offer.parent_mount) || review.host != host.parent_window
                    || review.session_epoch() != Some(offer.epoch)
                {
                    return;
                }
                let foreground = current_foreground_identity() == Some(native.identity);
                match action {
                    Action::Close => {}
                    Action::Apply(action, common, settings, None, None, related) if related.is_empty() => {
                        let Some(_permit) = review.admission.admit() else { return; };
                        if !foreground || !window.is_window_active() || window.has_active_dialog(cx)
                            || window.has_active_prompt() || !native_window_is_valid(host.parent_native)
                            || !review.manager.upgrade().is_some_and(|manager|
                                manager.read(cx).recording_review_owner_current(cx.entity_id(), offer.epoch))
                        {
                            return;
                        }
                        let Some(session) = review.session.as_mut() else { return; };
                        if let Err(error) = offer.apply(session, &review.mount, action, common, settings) {
                            host.child.update(cx, |pane, cx| {
                                if let Some(editor) = &mut pane.editor { editor.error = Some(error); }
                                cx.notify();
                            });
                            return;
                        }
                    }
                    _ => return,
                }
                let Some(host) = review.editor.take() else { return; };
                if foreground && native_window_is_valid(host.parent_native) {
                    // Only hand focus back from this exact editor. Never reveal a
                    // hidden parent or steal activation after a foreground change.
                    if native_window_is_visible(host.parent_native).unwrap_or(false)
                        && current_foreground_identity() == Some(native.identity)
                        && native != host.parent_native
                    {
                        let _ = activate_native_window(host.parent_native);
                    }
                }
                review.set_error(None);
                cx.notify();
                let parent = cx.weak_entity();
                let parent_window = host.parent_window;
                let native = host.parent_native;
                host.retire(cx);
                cx.defer(move |app| {
                    let _ = parent_window.update(app, |_, window, app| {
                        let _ = parent.update(app, |review, cx| {
                            if review.can_interact(&offer.parent_mount, offer.epoch, window)
                                && checked_native_window(window) == Ok(Some(native))
                                && current_foreground_identity() == Some(native.identity)
                            {
                                review.edit_focus.focus(window, cx);
                            }
                        });
                    });
                });
            });
        });
    }
}

impl Host {
    fn owns(&self, offer: &Rc<Offer>, child: EntityId, mount: &MountReceipt, pane: &Pane) -> bool {
        Rc::ptr_eq(offer, &self.offer) && self.child.entity_id() == child
            && delivery_current(mount, &pane.mount, pane.rehosting)
    }

    pub(super) fn child(&self) -> Entity<Pane> { self.child.clone() }

    pub(in crate::gpui_frontend::mkmacro) fn retire(self, app: &mut App) {
        let root = self.child.read(app).root.clone();
        let child = self.child;
        // Parent replacement and shutdown can run inside a RootWindow update.
        // Fence input now, but keep the native receipt live for its final sample.
        let retiring = child.update(app, |pane, cx| {
            if pane.popout && let Some(native) = pane.native_host {
                pane.set_rehosting(true, cx);
                Some((pane.receipt(), pane.host.window_id(), native))
            } else {
                pane.retire(cx);
                None
            }
        });
        app.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                let lane = &root.mkmacro_children.editor;
                if let Some((mount, id, native)) = &retiring
                    && let (Some(view), Some(popup)) = (&lane.view, &lane.popup)
                    && let Some(shell) = &popup.geometry
                    && popup.window.window_id() == *id && popup.native == Some(*native)
                    && shell.native == *native
                    && view.read(cx).pane.entity_id() == child.entity_id()
                    && view.read(cx).host.window_id() == *id
                    && retirement_mount_current(mount, &view.read(cx).receipt, &shell.receipt)
                {
                    root.drain_host_geometry::<NativeChild<true>>(cx, true);
                }
                let lane = &mut root.mkmacro_children.editor;
                if lane.popup.is_none() && lane.view.as_ref().is_some_and(|view| {
                    view.read(cx).pane.entity_id() == child.entity_id()
                }) {
                    lane.view = None;
                    root.floating_workspace.unmount(EDITOR_KEY);
                }
                cx.notify();
            });
            if retiring.is_some() {
                child.update(app, |pane, cx| pane.retire(cx));
            }
        });
    }

    pub(in crate::gpui_frontend::mkmacro) fn open(
        review: &Review, offer: Offer, serial: u64, window: &mut Window, cx: &mut Context<Review>,
    ) -> Result<Self, String> {
        if !review.can_interact(&offer.parent_mount, offer.epoch, window)
            || !review.session.as_ref().is_some_and(|session| offer.current(session, &review.mount))
            || !review.manager.upgrade().is_some_and(|manager|
                manager.read(cx).recording_review_owner_current(cx.entity_id(), offer.epoch))
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
        {
            return Err("The selected Review action changed.".into());
        }
        let parent_window = window.window_handle();
        let launcher = review.root.upgrade().ok_or("The launcher is unavailable.")?;
        let lane = &launcher.read(cx).mkmacro_children.editor;
        if lane.popup.is_some() || !lane.retiring.is_empty()
            || review.manager.upgrade().is_none_or(|manager| manager.read(cx).action_editor.is_some())
        {
            return Err("Finish or cancel the existing Action Editor first.".into());
        }
        let parent_native = checked_native_window(window)?.filter(|native|
            native_window_is_valid(*native) && current_foreground_identity() == Some(native.identity))
            .ok_or("Activate Recording Review before editing an action.")?;
        let offer = Rc::new(offer);
        let payload = action_draft::Payload::from_action(offer.original.action.clone())
            .ok_or("This recorded action cannot be edited.")?;
        let receipt = Receipt::Review { epoch: offer.epoch, step: offer.id };
        let link = Link { parent: cx.weak_entity(), offer: offer.clone(), admission: review.admission.clone() };
        let root = review.root.clone();
        let manager = review.manager.clone();
        let title = format!("Action Editor — {serial}");
        let key = UtilityToolKey::parse(NativeChild::<true>::TOOL)
            .map_err(|_| "Missing Action Editor size key.")?;
        let saved = {
            let mut store = launcher.read(cx).utility_size_store.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            store.effective_native_geometry(key)
        };
        let initial = NativeChild::<true>::INITIAL;
        let minimum = NativeChild::<true>::MINIMUM;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(initial.0), px(initial.1)), cx)),
            window_min_size: Some(size(px(minimum.0), px(minimum.1))),
            titlebar: Some(TitlebarOptions { title: Some(title.clone().into()), ..Default::default() }),
            show: false,
            focus: false,
            ..Default::default()
        };
        let (window, child) = crate::gpui_frontend::open_ordinary_window(options, cx, move |window, app| {
            window.set_window_title(&title);
            let child = app.new(|cx| {
                let mut pane = Pane::editor(manager, root, receipt, payload,
                    step_fields::Common::read(&link.offer.original),
                    action_draft::StepSettings::from_step(&link.offer.original),
                    None, None, None, window, cx);
                pane.review = Some(link);
                pane.popout = true;
                pane
            });
            let weak = child.downgrade();
            window.on_window_should_close(app, move |window, app| {
                weak.update(app, |pane, cx| {
                    if !pane.mount.is_current() { return true; }
                    pane.deliver(Action::Close, window, cx);
                    false
                }).unwrap_or(true)
            });
            child
        }).map_err(|error| format!("Could not open the Action Editor: {error}"))?;
        let owner = child.read(cx).owner.clone();
        let prepared = window.update(cx, |_, window, app| {
            let native = checked_native_window(window)?.ok_or("Missing Action Editor window.")?;
            let target = checked_geometry_target(native).ok_or("Missing Action Editor geometry.")?;
            let geometry = utility_host::initial_native_popup_geometry::<NativeChild<true>>(saved, || {
                native_window_metrics(target, 1.).ok().flatten()
            }).ok_or("Could not measure the Action Editor.")?;
            restore_native_window_geometry(target, Some(geometry),
                (minimum.0 as i32, minimum.1 as i32), 1.)?;
            if !offer.parent_mount.is_current() || !native_window_is_valid(parent_native)
                || current_foreground_identity() != Some(parent_native.identity)
            {
                return Err("Recording Review lost focus before the editor opened.".to_owned());
            }
            set_native_window_visible(native, true)?;
            activate_native_window(native)?;
            child.update(app, |pane, cx| pane.focus_trigger(window, cx));
            Ok(native)
        }).map_err(|error| error.to_string()).and_then(|result| result);
        let native = match prepared {
            Ok(native) => native,
            Err(error) => {
                owner.retire();
                let _ = window.update(cx, |_, window, _| window.remove_window());
                return Err(error);
            }
        };
        let id = window.window_id();
        let entity = child.entity_id();
        let root = review.root.clone();
        let closed = cx.on_window_closed(move |app, closed| {
            if closed != id { return; }
            let _ = root.update(app, |root, cx| {
                let lane = &root.mkmacro_children.editor;
                if lane.popup.as_ref().is_none_or(|popup| popup.window.window_id() != id || popup.native != Some(native))
                    || lane.view.as_ref().is_none_or(|view| {
                        let view = view.read(cx);
                        view.pane.entity_id() != entity || view.host.window_id() != id
                    })
                {
                    return;
                }
                root.drain_host_geometry::<NativeChild<true>>(cx, true);
                let lane = &mut root.mkmacro_children.editor;
                lane.popup = None;
                if let Some(view) = lane.view.take() {
                    let pane = view.read(cx).pane.clone();
                    root.retire_mkmacro_child(EDITOR_KEY, &pane, cx);
                }
                cx.notify();
            });
        });
        launcher.update(cx, |root, cx| {
            // Review is still borrowed and has not published its editor. Report
            // observer errors directly to this pane instead of looking up Review.
            let geometry = match utility_host::ShellGeometry::attach(
                native, key, child.read(cx).receipt(), root.hash_geometry_sequence.clone(), root.hash_wake_signal.clone(),
            ) {
                Ok(geometry) => Some(geometry),
                Err(error) => {
                    child.update(cx, |pane, cx| pane.set_host_error(
                        Some(format!("Could not observe Action Editor window geometry: {error}")), cx,
                    ));
                    None
                }
            };
            let lane = &mut root.mkmacro_children.editor;
            lane.view = Some(cx.new(|cx| NativeChild::<true>::new(child.clone(), review.admission.clone(), cx)));
            lane.popup = Some(utility_mount::UtilityPopup {
                window, native: Some(native), _subscription: closed, geometry, pending_reveal: None,
            });
            cx.notify();
        });
        let prefers_dock = launcher.read(cx).utility_presentations.preference(key) == Some(RememberedPresentation::Docked);
        if prefers_dock {
            // The native origin stays available if the launcher cannot be revealed.
            let weak = child.downgrade();
            let shown = child.read(cx).mount.clone();
            cx.defer(move |app| {
                let _ = window.update(app, |_, window, app| {
                    let _ = weak.update(app, |pane, cx| {
                        if pane.popout && pane.mount.matches(&shown) {
                            pane.request_rehost(window, cx);
                        }
                    });
                });
            });
        }
        Ok(Self { offer, child, parent_window, parent_native })
    }
}

fn retirement_mount_current(child: &MountReceipt, view: &MountReceipt, observer: &MountReceipt) -> bool {
    child.is_current() && child.matches(view) && child.matches(observer)
}

fn delivery_current(shown: &MountReceipt, current: &MountReceipt, moving: bool) -> bool {
    !moving && shown.is_current() && shown.matches(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::mkmacro::{
        MkCoordinateTarget, MkKey, MkMouseButton, MkMousePayload, MkMouseScrollAxis,
        MkPoint, MkTextMode, MkTextPayload, PlannedStep, RecordingProvenance, RecordingResult,
        RecordingReviewMode, RecordingSourceSpan,
    };

    fn session(epoch: u64) -> RecordingReviewSession {
        let mut document = MkMacroDocument::default();
        let macro_id = add_macro(&mut document).unwrap();
        let mut draft = diagnostics::Draft::default();
        draft.replace(document);
        let row = |action| PlannedStep {
            review_id: ReviewStepId(0),
            source: RecordingSourceSpan { first: 0, last: 0 },
            association_source: 0,
            provenance: RecordingProvenance::Literal,
            action,
            enabled: true,
            breakpoint: false,
            delay_after_ms: 0,
            repeat: 1,
            on_error: Default::default(),
            metadata: Default::default(),
        };
        let mut delay = row(MkAction::Delay(MkDelayPayload { fixed_ms: 2200, ..Default::default() }));
        delay.metadata.label = "QA trial delay 2 · 2200 ms".into();
        let mut mouse_down = row(MkAction::MouseDown(MkMouseButton::Left));
        mouse_down.metadata.label = "QA recorded mouse down".into();
        mouse_down.metadata.comment = "Recorded button edge".into();
        mouse_down.repeat = 3;
        mouse_down.delay_after_ms = 17;
        let mut mouse_up = row(MkAction::MouseUp(MkMouseButton::Middle));
        mouse_up.metadata.label = "QA recorded mouse up".into();
        mouse_up.metadata.comment = "Recorded release edge".into();
        mouse_up.repeat = 2;
        mouse_up.delay_after_ms = 11;
        let mut mouse_scroll = row(MkAction::MouseScroll {
            axis: MkMouseScrollAxis::Vertical,
            i32_delta: -120,
        });
        mouse_scroll.metadata.label = "QA recorded wheel".into();
        mouse_scroll.metadata.comment = "One signed notch".into();
        mouse_scroll.repeat = 4;
        mouse_scroll.delay_after_ms = 23;
        let mut raw_mouse_scroll = row(MkAction::MouseScroll {
            axis: MkMouseScrollAxis::Horizontal,
            i32_delta: 37,
        });
        raw_mouse_scroll.metadata.label = "QA raw wheel".into();
        raw_mouse_scroll.metadata.comment = "Unnormalized wheel units".into();
        raw_mouse_scroll.repeat = 5;
        raw_mouse_scroll.delay_after_ms = 31;
        let mouse_click = row(MkAction::MouseClick(MkMousePayload {
            target: MkCoordinateTarget::Screen { point: MkPoint::default() },
            button: MkMouseButton::Left,
            clicks: 1,
        }));
        let mut review = RecordingReviewSession::new(RecordingResult {
            target: draft.recording_target(macro_id, None).unwrap(),
            literal_steps: Vec::new(),
            plan: RecordingPlan { steps: vec![
                row(MkAction::KeyPress(MkKey::Character("a".into()))),
                delay,
                mouse_down,
                row(MkAction::Text(MkTextPayload { text: "sample".into(), mode: MkTextMode::Type })),
                mouse_up,
                mouse_scroll,
                mouse_click,
                raw_mouse_scroll,
            ] },
            suggestions: Vec::new(),
            clipboard_observations: Vec::new(),
            click_inspections: Vec::new(),
            window_observations: Vec::new(),
            notes: Vec::new(),
            dropped_event_count: 0,
            capture_duration: std::time::Duration::ZERO,
            raw_event_count: 0,
        });
        assert!(review.assign_epoch(epoch));
        review.select(ReviewStepId(2), false, false);
        review
    }

    #[::core::prelude::v1::test]
    fn mkmacro_review_editor_retirement_only_drains_the_live_child_and_observer() {
        let owner = MountOwner::default();
        let child = owner.attach();
        let sibling = MountOwner::default().attach();
        assert!(retirement_mount_current(&child, &child, &child));
        assert!(!retirement_mount_current(&child, &sibling, &child));
        assert!(!retirement_mount_current(&child, &child, &sibling));
        let replacement = owner.attach();
        assert!(!retirement_mount_current(&child, &child, &child));
        assert!(!retirement_mount_current(&replacement, &replacement, &child));
        owner.retire();
        assert!(!retirement_mount_current(&replacement, &replacement, &replacement));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_review_editor_rehost_rejects_stale_apply_and_close_and_preserves_one_proposal() {
        let mut review = session(1);
        let parent = MountOwner::default().attach();
        let offer = Offer::capture(&review, parent.clone()).unwrap();
        let child = MountOwner::default();
        let original = child.attach();
        let docked = child.attach();
        assert!(!delivery_current(&original, &docked, false));
        assert!(!delivery_current(&docked, &docked, true));
        assert!(delivery_current(&docked, &docked, false));
        let popped = child.attach();
        assert!(!delivery_current(&docked, &popped, false));
        assert!(offer.current(&review, &parent));
        let before = review.proposed_steps().to_vec();
        let action = MkAction::Delay(MkDelayPayload { fixed_ms: 1666, ..Default::default() });
        let apply = |review: &mut RecordingReviewSession| offer.apply(
            review, &parent, action.clone(), step_fields::Common::read(&offer.original),
            action_draft::StepSettings::from_step(&offer.original),
        );
        assert!(delivery_current(&popped, &popped, false));
        apply(&mut review).unwrap();
        child.retire();
        assert!(!delivery_current(&popped, &popped, false));
        assert!(apply(&mut review).is_err());
        let mut expected = before;
        expected[1].action = action;
        assert_eq!(review.proposed_steps(), expected);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_review_editor_detaches_validates_and_replaces_only_one_proposal_with_local_history() {
        let mut review = session(1);
        let before = review.proposed_steps().to_vec();
        let mount = MountOwner::default().attach();
        let mut canceled = Offer::capture(&review, mount.clone()).unwrap();
        canceled.original.metadata.label.clear();
        drop(canceled);
        assert_eq!(review.mode(), RecordingReviewMode::Generated);
        assert_eq!(review.proposed_steps(), before);
        let offer = Offer::capture(&review, mount.clone()).unwrap();
        let payload = action_draft::Payload::from_action(offer.original.action.clone()).unwrap();
        assert!(payload.compose(["oops", "0", "0"]).is_err());
        assert!(step_fields::Common::parse("0", "0").is_err());
        let apply = |session: &mut RecordingReviewSession, action| offer.apply(
            session, &mount, action, step_fields::Common::read(&offer.original),
            action_draft::StepSettings::from_step(&offer.original),
        );
        assert!(apply(&mut review, before[0].action.clone()).is_err());
        assert!(!review.can_undo());
        let edited = payload.compose(["1777", "0", "0"]).unwrap();
        apply(&mut review, edited.clone()).unwrap();
        assert!(apply(&mut review, edited.clone()).is_err());
        let mut after = before.clone();
        after[1].action = edited;
        assert_eq!(review.mode(), RecordingReviewMode::Editable);
        assert_eq!(review.proposed_steps(), after);
        assert!(review.undo());
        assert_eq!(review.proposed_steps(), before);
        assert!(!review.can_undo());
        assert!(review.redo());
        assert_eq!(review.proposed_steps(), after);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_review_editor_edits_exact_recorded_mouse_button_edges_with_local_history() {
        for (id, replacement, expected) in [
            (3, MkMouseButton::Right, MkAction::MouseDown(MkMouseButton::Right)),
            (5, MkMouseButton::X1, MkAction::MouseUp(MkMouseButton::X1)),
        ] {
            let mut review = session(1);
            review.select(ReviewStepId(id), false, false);
            let parent = MountOwner::default().attach();
            let offer = Offer::capture(&review, parent.clone())
                .expect("single selected recorded button edge is editable");
            let before = review.proposed_steps().to_vec();
            let original = offer.original.clone();
            let mut payload = action_draft::Payload::from_action(original.action.clone())
                .expect("recorded mouse button has the ordinary editor payload");
            *payload.mouse_button_mut().expect("mouse button field") = replacement;
            let values = payload.values();
            let action = payload.compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                .expect("button selection composes without extra fields");
            assert_eq!(action, expected);
            let wrong_edge = match id {
                3 => MkAction::MouseUp(MkMouseButton::Right),
                5 => MkAction::MouseDown(MkMouseButton::X1),
                _ => unreachable!("test covers only mouse button edges"),
            };
            assert!(offer.apply(
                &mut review,
                &parent,
                wrong_edge,
                step_fields::Common::read(&original),
                action_draft::StepSettings::from_step(&original),
            ).is_err(), "a button edit cannot change the recorded edge type");
            assert_eq!(review.proposed_steps(), before);

            offer.apply(
                &mut review,
                &parent,
                action.clone(),
                step_fields::Common::read(&original),
                action_draft::StepSettings::from_step(&original),
            ).expect("the exact offered button edge can be replaced");

            let mut expected_steps = before.clone();
            expected_steps[(id - 1) as usize].action = action;
            assert_eq!(review.proposed_steps(), expected_steps);
            assert_eq!(review.proposed_steps()[(id - 1) as usize].metadata, original.metadata);
            assert_eq!(review.proposed_steps()[(id - 1) as usize].repeat, original.repeat);
            assert_eq!(review.proposed_steps()[(id - 1) as usize].delay_after_ms, original.delay_after_ms);
            assert!(review.undo(), "button edit has one Review undo entry");
            assert_eq!(review.proposed_steps(), before);
            assert!(review.redo(), "button edit can be restored from Review history");
            assert_eq!(review.proposed_steps(), expected_steps);
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_review_editor_edits_signed_scroll_and_preserves_raw_delta_during_common_edits() {
        let mut review = session(1);
        review.select(ReviewStepId(6), false, false);
        let parent = MountOwner::default().attach();
        let offer = Offer::capture(&review, parent.clone())
            .expect("single selected recorded wheel row is editable");
        let before = review.proposed_steps().to_vec();
        let original = offer.original.clone();
        let mut payload = action_draft::Payload::from_action(original.action.clone())
            .expect("recorded wheel row has the ordinary editor payload");
        let action_draft::Payload::MouseScroll { axis, i32_delta } = &mut payload else {
            panic!("expected mouse scroll payload");
        };
        assert_eq!(
            multi_launcher::mkmacro::editor_mutation::mouse_scroll_direction(*axis, *i32_delta),
            multi_launcher::mkmacro::editor_mutation::MouseScrollDirection::VerticalDown,
        );
        multi_launcher::mkmacro::editor_mutation::apply_mouse_scroll_direction(
            axis,
            i32_delta,
            multi_launcher::mkmacro::editor_mutation::MouseScrollDirection::HorizontalLeft,
        );
        let values = payload.values();
        assert_eq!(values[0], "1");
        let action = payload.compose(values.iter().map(String::as_str).collect::<Vec<_>>())
            .expect("selected direction retains the captured notch magnitude");
        assert_eq!(action, MkAction::MouseScroll { axis: MkMouseScrollAxis::Horizontal, i32_delta: -120 });
        offer.apply(
            &mut review,
            &parent,
            action.clone(),
            step_fields::Common::read(&original),
            action_draft::StepSettings::from_step(&original),
        ).expect("the exact offered wheel row can be replaced");
        let mut expected_steps = before.clone();
        expected_steps[5].action = action;
        assert_eq!(review.proposed_steps(), expected_steps);
        assert_eq!(review.proposed_steps()[5].metadata, original.metadata);
        assert_eq!(review.proposed_steps()[5].repeat, original.repeat);
        assert_eq!(review.proposed_steps()[5].delay_after_ms, original.delay_after_ms);
        assert!(review.undo());
        assert_eq!(review.proposed_steps(), before);
        assert!(review.redo());
        assert_eq!(review.proposed_steps(), expected_steps);

        let mut raw_review = session(1);
        raw_review.select(ReviewStepId(8), false, false);
        let stale_offer = Offer::capture(&raw_review, parent.clone())
            .expect("single selected raw wheel row is editable");
        raw_review.select(ReviewStepId(6), false, false);
        assert!(!stale_offer.current(&raw_review, &parent));
        raw_review.select(ReviewStepId(8), false, false);
        let raw_offer = Offer::capture(&raw_review, parent.clone())
            .expect("single selected raw wheel row is editable");
        let raw_original = raw_offer.original.clone();
        let raw_payload = action_draft::Payload::from_action(raw_original.action.clone())
            .expect("raw wheel row uses the ordinary editor payload");
        let raw_values = raw_payload.values();
        assert_eq!(raw_values, vec![String::new(); 3]);
        let raw_action = raw_payload.compose(raw_values.iter().map(String::as_str).collect::<Vec<_>>())
            .expect("unrepresentable raw delta remains unchanged on a no-op payload round trip");
        assert_eq!(raw_action, raw_original.action);
        let raw_before = raw_review.proposed_steps().to_vec();
        let mut common = step_fields::Common::read(&raw_original);
        common.repeat += 1;
        common.delay += 1;
        raw_offer.apply(
            &mut raw_review,
            &parent,
            raw_action,
            common,
            action_draft::StepSettings::from_step(&raw_original),
        ).expect("an unrelated common-field edit preserves the signed raw wheel payload");
        let mut raw_expected = raw_before.clone();
        raw_expected[7].repeat = common.repeat;
        raw_expected[7].delay_after_ms = common.delay;
        assert_eq!(raw_review.proposed_steps(), raw_expected);
        assert_eq!(raw_review.proposed_steps()[7].action, raw_original.action);
        assert_eq!(raw_review.proposed_steps()[7].metadata, raw_original.metadata);
        assert!(raw_review.undo());
        assert_eq!(raw_review.proposed_steps(), raw_before);
        assert!(raw_review.redo());
        assert_eq!(raw_review.proposed_steps(), raw_expected);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_review_editor_rejects_changed_epoch_mount_selection_view_and_unsupported_actions() {
        let mut review = session(1);
        let owner = MountOwner::default();
        let mount = owner.attach();
        let capture = |session: &RecordingReviewSession| Offer::capture(session, mount.clone());
        let offer = capture(&review).unwrap();
        assert!(!offer.current(&session(2), &mount));
        review.select(ReviewStepId(1), true, false);
        assert!(capture(&review).is_none());
        assert!(!offer.current(&review, &mount));
        review.select(ReviewStepId(1), true, false);
        assert_eq!(review.primary(), None);
        assert_eq!(capture(&review).unwrap().id, ReviewStepId(2));
        assert!(offer.current(&review, &mount));
        review.select(ReviewStepId(7), false, false);
        assert!(capture(&review).is_none());
        for id in [1, 4] {
            review.select(ReviewStepId(id), false, false);
            assert!(capture(&review).is_some());
        }
        review.select(ReviewStepId(2), false, false);
        review.set_view(RecordingReviewView::Literal);
        assert!(capture(&review).is_none());
        review.set_view(RecordingReviewView::Actions);
        assert!(offer.current(&review, &mount));
        let receipt = Receipt::Review { epoch: offer.epoch, step: offer.id };
        assert!(!receipt.admits(Some(1), Child::Editor { editor: 1, step: Some(2) }, true, &mount));
        let replacement = owner.attach();
        assert!(!offer.current(&review, &replacement));
        assert!(capture(&review).is_none());
    }
}
