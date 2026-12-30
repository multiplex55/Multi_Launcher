//! A retained request spans one native activation and the target's first
//! active frame. Only the owner retains the request; observers are weak.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Armed,
    Requested,
    Departed,
    Activated,
    Delivered,
    Cancelled,
}

fn source_edge(phase: Phase, active: bool, target_foreground: bool) -> Phase {
    if matches!(phase, Phase::Delivered | Phase::Cancelled) {
        return phase;
    }
    if active {
        return Phase::Cancelled;
    }
    match phase {
        Phase::Requested | Phase::Departed if target_foreground => Phase::Departed,
        Phase::Activated if target_foreground => Phase::Activated,
        _ => Phase::Cancelled,
    }
}

fn target_edge(phase: Phase, active: bool) -> Phase {
    match (phase, active) {
        (Phase::Requested | Phase::Departed, true) => Phase::Activated,
        (Phase::Activated, true) => Phase::Activated,
        (Phase::Delivered | Phase::Cancelled, _) => phase,
        _ => Phase::Cancelled,
    }
}

type Endpoint = (AnyWindowHandle, NativeWindow);
type Finish = dyn Fn(&mut RootWindow, bool, &mut Context<RootWindow>);
type Apply = dyn FnOnce(&mut Window, &mut App) -> bool;

struct Pending {
    phase: Cell<Phase>,
    subscriptions: RefCell<Option<Subscription>>,
    permit: RefCell<Option<EffectPermit>>,
    retired: Cell<bool>,
    apply: RefCell<Option<Box<Apply>>>,
    finish: Box<Finish>,
}

impl Pending {
    fn retired(&self) -> bool {
        self.retired.get()
    }

    fn settle(&self, root: &mut RootWindow, delivered: bool, cx: &mut Context<RootWindow>) {
        if self.retired.replace(true) {
            return;
        }
        let _permit = self.permit.take();
        self.phase.set(if delivered {
            Phase::Delivered
        } else {
            Phase::Cancelled
        });
        self.subscriptions.take();
        self.apply.take();
        (self.finish)(root, delivered, cx);
    }

    // Never call an owner's rollback while its source window is borrowed.
    fn cancel(self: &Rc<Self>, cx: &mut Context<RootWindow>) {
        if self.retired() {
            return;
        }
        self.phase.set(Phase::Cancelled);
        let weak = Rc::downgrade(self);
        let owner = cx.weak_entity();
        cx.defer(move |app| {
            if let Some(request) = weak.upgrade() {
                let _ = owner.update(app, |root, cx| request.settle(root, false, cx));
            }
        });
    }
}

pub(in crate::gpui_frontend) struct ForegroundDelivery(Rc<Pending>);

impl Drop for ForegroundDelivery {
    fn drop(&mut self) {
        if !self.0.retired.replace(true) {
            self.0.phase.set(Phase::Cancelled);
            self.0.subscriptions.take();
            self.0.apply.take();
            self.0.permit.take();
        }
    }
}

fn host_clear(window: &mut Window, native: NativeWindow, app: &mut App) -> bool {
    let contexts = window.context_stack();
    !window.has_active_dialog(app)
        && !window.has_active_prompt()
        && !context_stack_has_primary(&contexts, "PopupMenu")
        && !context_stack_has_primary(&contexts, "Dialog")
        && !context_stack_has_primary(&contexts, "AlertDialog")
        && checked_native_window(window).ok().flatten() == Some(native)
}

impl ForegroundDelivery {
    /// Store the return value in the owner's replaceable slot immediately.
    /// Validate runs with the expected foreground (source, then target).
    /// Delivery runs inside the target window and must not reopen that host.
    pub(in crate::gpui_frontend) fn start(
        cx: &mut Context<RootWindow>,
        permit: EffectPermit,
        source: Endpoint,
        target: Endpoint,
        validate: impl Fn(&RootWindow, ForegroundIdentity, &mut Context<RootWindow>) -> bool + 'static,
        live: impl Fn() -> bool + 'static,
        prepare: impl FnOnce() -> bool + 'static,
        deliver: impl FnOnce(&mut RootWindow, &mut Window, &mut Context<RootWindow>) -> bool + 'static,
        finish: impl Fn(&mut RootWindow, bool, &mut Context<RootWindow>) + 'static,
    ) -> Self {
        let owner = cx.weak_entity();
        Self::start_unbound(
            cx,
            permit,
            source,
            target,
            validate,
            live,
            prepare,
            move |window, app| {
                owner
                    .update(app, |root, cx| deliver(root, window, cx))
                    .unwrap_or(false)
            },
            finish,
        )
    }

    /// Ordinary utility callbacks update a child which may itself read the root.
    /// Release the root update before entering those callbacks.
    pub(in crate::gpui_frontend) fn start_unbound(
        cx: &mut Context<RootWindow>,
        permit: EffectPermit,
        source: Endpoint,
        target: Endpoint,
        validate: impl Fn(&RootWindow, ForegroundIdentity, &mut Context<RootWindow>) -> bool + 'static,
        live: impl Fn() -> bool + 'static,
        prepare: impl FnOnce() -> bool + 'static,
        deliver: impl FnOnce(&mut Window, &mut App) -> bool + 'static,
        finish: impl Fn(&mut RootWindow, bool, &mut Context<RootWindow>) + 'static,
    ) -> Self {
        let owned = Self(Rc::new(Pending {
            phase: Cell::new(Phase::Armed),
            subscriptions: RefCell::new(None),
            permit: RefCell::new(Some(permit)),
            retired: Cell::new(false),
            apply: RefCell::new(Some(Box::new(deliver))),
            finish: Box::new(finish),
        }));
        let weak = Rc::downgrade(&owned.0);
        let live = Rc::new(live);
        let validate = Rc::new(validate);
        cx.spawn(async move |owner, cx| {
            let Some(request) = weak.upgrade() else {
                return;
            };
            let (from, source_native) = source;
            let (to, target_native) = target;
            let source_weak = weak.clone();
            let armed = from
                .update(cx, |_, window, app| {
                    if from.window_id() == to.window_id()
                        || source_native == target_native
                        || !window.is_window_active()
                        || !host_clear(window, source_native, app)
                        || current_foreground_identity() != Some(source_native.identity)
                    {
                        return None;
                    }
                    let focus = window.focused(app)?;
                    let visibility_weak = source_weak.clone();
                    let subscription = owner
                        .update(app, |_, cx| {
                            Subscription::join(
                                cx.observe_window_visibility(
                                    window,
                                    move |_, visibility, _, cx| {
                                        // The target can cover the entire source without the
                                        // source being minimized or hidden by its owner.
                                        if !visibility.is_visible()
                                            && !checked_hash_popup_visible(source_native)
                                            && let Some(request) = visibility_weak.upgrade()
                                        {
                                            request.cancel(cx);
                                        }
                                    },
                                ),
                                cx.observe_window_activation(window, move |_, window, cx| {
                                    let Some(request) = source_weak.upgrade() else {
                                        return;
                                    };
                                    let next = source_edge(
                                        request.phase.get(),
                                        window.is_window_active(),
                                        current_foreground_identity()
                                            == Some(target_native.identity),
                                    );
                                    request.phase.set(next);
                                    if next == Phase::Cancelled {
                                        request.cancel(cx);
                                    }
                                }),
                            )
                        })
                        .ok()?;
                    Some((focus, subscription))
                })
                .ok()
                .flatten();
            let Some((focus, source_subscription)) = armed else {
                let _ = owner.update(cx, |root, cx| request.settle(root, false, cx));
                return;
            };
            let target_weak = weak.clone();
            let target_visibility = weak.clone();
            let frame_weak = weak.clone();
            let frame_owner = owner.clone();
            let target_validate = validate.clone();
            let target_live = live.clone();
            let mut schedule = Some(move |window: &mut Window| {
                window.on_next_frame(move |window, app| {
                    let Some(request) = frame_weak.upgrade() else {
                        return;
                    };
                    let admission = frame_owner
                        .update(app, |root, _| root.restart_admission.admit())
                        .ok()
                        .flatten();
                    let current = admission.is_some()
                        && request.phase.get() == Phase::Activated
                        && to.window_id() == window.window_handle().window_id()
                        && window.is_window_active()
                        && host_clear(window, target_native, app)
                        && current_foreground_identity() == Some(target_native.identity)
                        && checked_hash_popup_visible(target_native)
                        && from
                            .update(app, |_, source, app| {
                                host_clear(source, source_native, app)
                                    && source.focused(app).as_ref() == Some(&focus)
                            })
                            .unwrap_or(false)
                        && frame_owner
                            .update(app, |root, cx| {
                                !root.restart_admission.is_fenced()
                                    && target_validate(root, target_native.identity, cx)
                            })
                            .unwrap_or(false)
                        && request.phase.get() == Phase::Activated
                        && target_live();
                    let delivered = current
                        && request
                            .apply
                            .take()
                            .is_some_and(|deliver| deliver(window, app));
                    let _ = frame_owner.update(app, |root, cx| request.settle(root, delivered, cx));
                });
            });
            let target_subscription = to
                .update(cx, |_, window, app| {
                    if !host_clear(window, target_native, app) {
                        return None;
                    }
                    owner
                        .update(app, |_, cx| {
                            Subscription::join(
                                cx.observe_window_visibility(
                                    window,
                                    move |_, visibility, _, cx| {
                                        if !visibility.is_visible()
                                            && let Some(request) = target_visibility.upgrade()
                                        {
                                            request.cancel(cx);
                                        }
                                    },
                                ),
                                cx.observe_window_activation(window, move |_, window, cx| {
                                    let Some(request) = target_weak.upgrade() else {
                                        return;
                                    };
                                    let next =
                                        target_edge(request.phase.get(), window.is_window_active());
                                    request.phase.set(next);
                                    if next == Phase::Cancelled {
                                        request.cancel(cx);
                                    }
                                    if next == Phase::Activated
                                        && let Some(schedule) = schedule.take()
                                    {
                                        schedule(window);
                                    }
                                }),
                            )
                        })
                        .ok()
                })
                .ok()
                .flatten();
            let Some(target_subscription) = target_subscription else {
                let _ = owner.update(cx, |root, cx| request.settle(root, false, cx));
                return;
            };
            let closed_owner = owner.clone();
            let close = cx.update(|app| {
                app.on_window_closed(move |app, id| {
                    if (id == from.window_id() || id == to.window_id())
                        && let Some(request) = weak.upgrade()
                    {
                        let _ =
                            closed_owner.update(app, |root, cx| request.settle(root, false, cx));
                    }
                })
            });
            *request.subscriptions.borrow_mut() = Some(Subscription::join(
                close,
                Subscription::join(source_subscription, target_subscription),
            ));
            let admission = owner
                .update(cx, |root, cx| {
                    (request.phase.get() == Phase::Armed
                        && !root.restart_admission.is_fenced()
                        && validate(root, source_native.identity, cx))
                    .then(|| root.restart_admission.clone())
                })
                .ok()
                .flatten();
            let ready = admission
                .as_ref()
                .is_some_and(|admission| !admission.is_fenced())
                && request.phase.get() == Phase::Armed
                && live()
                && current_foreground_identity() == Some(source_native.identity)
                && prepare()
                && checked_hash_popup_visible(target_native);
            let accepted = if ready && request.phase.get() == Phase::Armed {
                request.phase.set(Phase::Requested);
                activate_for_secondary_window_if(
                    &AtomicU64::new(1),
                    1,
                    target_native,
                    Some(source_native.identity),
                    &|| {
                        matches!(
                            request.phase.get(),
                            Phase::Requested | Phase::Departed | Phase::Activated
                        ) && admission
                            .as_ref()
                            .is_some_and(|admission| !admission.is_fenced())
                            && native_window_is_valid(source_native)
                            && checked_hash_popup_visible(target_native)
                            && live()
                    },
                )
            } else {
                false
            };
            // The native request is complete. A platform that never emits an
            // activation must not hold restart open. Re-admit on the active
            // frame so a restart accepted meanwhile always wins.
            request.permit.take();
            if !accepted {
                let _ = owner.update(cx, |root, cx| request.settle(root, false, cx));
            }
        })
        .detach();
        owned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn popup_reveal_requires_the_requested_activation_and_never_revives_after_cancellation() {
        assert_eq!(target_edge(Phase::Armed, true), Phase::Cancelled);
        let departed = source_edge(Phase::Requested, false, true);
        assert_eq!(departed, Phase::Departed);
        assert_eq!(target_edge(departed, true), Phase::Activated);
        let foreign = source_edge(Phase::Requested, false, false);
        assert_eq!(foreign, Phase::Cancelled);
        assert_eq!(target_edge(foreign, true), Phase::Cancelled);
        let returned = source_edge(Phase::Activated, true, false);
        assert_eq!(returned, Phase::Cancelled);
        assert_eq!(target_edge(returned, true), Phase::Cancelled);
        assert_eq!(target_edge(Phase::Activated, false), Phase::Cancelled);
    }

    #[::core::prelude::v1::test]
    fn dropped_or_replaced_delivery_releases_permit_and_callback_before_frame() {
        let admission = Arc::new(RestartAdmission::default());
        let retained = Rc::new(());
        let marker = retained.clone();
        let request = ForegroundDelivery(Rc::new(Pending {
            phase: Cell::new(Phase::Activated),
            subscriptions: RefCell::new(None),
            retired: Cell::new(false),
            permit: RefCell::new(admission.admit()),
            apply: RefCell::new(Some(Box::new(move |_, _| {
                drop(marker);
                panic!("late delivery")
            }))),
            finish: Box::new(|_, _, _| panic!("retired owner")),
        }));
        let frame = request.0.clone();
        assert_eq!(admission.pending_effects(), 1);
        assert_eq!(Rc::strong_count(&retained), 2);
        drop(request);
        assert_eq!(admission.pending_effects(), 0);
        assert_eq!(Rc::strong_count(&retained), 1);
        assert!(frame.retired() && frame.apply.borrow().is_none());
        assert_eq!(target_edge(frame.phase.get(), true), Phase::Cancelled);
    }

    #[::core::prelude::v1::test]
    fn target_first_activation_remains_one_shot_and_foreign_ownership_rejects_it() {
        let activated = target_edge(Phase::Requested, true);
        assert_eq!(source_edge(activated, false, true), Phase::Activated);
        assert_eq!(source_edge(activated, false, false), Phase::Cancelled);
        assert_eq!(target_edge(Phase::Delivered, true), Phase::Delivered);
        assert_eq!(source_edge(Phase::Delivered, true, false), Phase::Delivered);
    }
}
