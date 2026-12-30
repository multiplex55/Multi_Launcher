//! One-shot activation handoff for an existing detached utility.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { Armed, Requested, Departed, Activated, Delivered, Cancelled }

fn source_edge(phase: Phase, active: bool, target_foreground: bool) -> Phase {
    if matches!(phase, Phase::Delivered | Phase::Cancelled) { return phase; }
    if active { return Phase::Cancelled; }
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

fn source_revision_current(visibility: &RootVisibility, revision: u64) -> bool {
    visibility.is_current(revision, true)
}

pub(in crate::gpui_frontend) struct PopupReveal {
    phase: Rc<Cell<Phase>>,
    _subscriptions: Subscription,
}

impl Drop for PopupReveal {
    fn drop(&mut self) {
        if self.phase.get() != Phase::Delivered { self.phase.set(Phase::Cancelled); }
    }
}

fn clear<T: HostedUtility>(root: &mut RootWindow, phase: &Rc<Cell<Phase>>) {
    if T::popup(root).and_then(|popup| popup.pending_reveal.as_ref())
        .is_some_and(|pending| Rc::ptr_eq(&pending.phase, phase))
    {
        if let Some(popup) = T::popup_mut(root) { popup.pending_reveal = None; }
    }
}

pub(super) fn start<T: HostedUtility>(
    root: &mut RootWindow, window: &mut Window, cx: &mut Context<RootWindow>, strict_gesture: bool,
    effect_guard: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    origin_current: impl Fn(&RootWindow, &App) -> bool + 'static,
    apply: impl FnOnce(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> bool {
    let (Some(popup), Some(view), Some(source)) = (T::popup(root), T::workspace(root), root.native_window) else { return false; };
    let Some(native) = popup.native else { return false; };
    let generator = matches!(T::KIND, utility_mount::UtilityKind::QrGenerator | utility_mount::UtilityKind::PasswordGenerator);
    if view.read(cx).rehosting() || !view.read(cx).mounted(popup.window.window_id(), true)
        || !(checked_hash_popup_visible(native) || (generator && checked_hash_popup_state(native) == Some((true, true))))
        || current_foreground_identity() != Some(source.identity) { return false; }
    let Some(permit) = root.restart_admission.admit() else { return false; };
    let Some(focus) = window.focused(cx) else { return false; };
    let origin_host = window.window_handle();
    let host = popup.window;
    let mount = view.read(cx).receipt();
    let visibility = root.root_visibility.clone();
    let revision = visibility.request_revision.load(Ordering::Acquire);
    let admission = root.restart_admission.clone();
    let phase = Rc::new(Cell::new(Phase::Armed));
    let origin_current = Rc::new(origin_current);
    let root_weak = cx.entity().downgrade();

    let source_phase = phase.clone();
    let source_root = root_weak.clone();
    let source_subscription = cx.observe_window_activation(window, move |_, window, cx| {
        let next = source_edge(source_phase.get(), window.is_window_active(), current_foreground_identity() == Some(native.identity));
        source_phase.set(next);
        if next == Phase::Cancelled {
            tracing::debug!(utility = T::KEY, "detached utility reveal lost its source activation");
            let root = source_root.clone(); let phase = source_phase.clone();
            window.defer(cx, move |_, app| { let _ = root.update(app, |root, _| clear::<T>(root, &phase)); });
        }
    });
    let target_phase = phase.clone();
    let target_root = root_weak.clone();
    let target_view = view.downgrade();
    let target_mount = mount.clone();
    let target_origin = origin_current.clone();
    let target_focus = focus.clone();
    let target_guard = effect_guard.clone();
    let target_visibility = visibility.clone();
    let mut apply = Some(apply);
    let target_subscription = host.update(cx, |_, window, app| view.update(app, |_, cx| {
        cx.observe_window_activation(window, move |_, window, cx| {
            let next = target_edge(target_phase.get(), window.is_window_active());
            target_phase.set(next);
            if next == Phase::Cancelled {
                tracing::debug!(utility = T::KEY, "detached utility reveal lost its target activation");
                let root = target_root.clone(); let phase = target_phase.clone();
                window.defer(cx, move |_, app| { let _ = root.update(app, |root, _| clear::<T>(root, &phase)); });
                return;
            }
            if next != Phase::Activated { return; }
            let Some(apply) = apply.take() else { return; };
            let root = target_root.clone(); let view = target_view.clone(); let mount = target_mount.clone();
            let phase = target_phase.clone(); let origin = target_origin.clone(); let focus = target_focus.clone();
            let guard = target_guard.clone(); let visibility = target_visibility.clone();
            // The activation event may precede GPUI's next active frame.
            window.on_next_frame(move |window, app| {
                let current = root.update(app, |root, cx| {
                    phase.get() == Phase::Activated
                        && T::popup(root).is_some_and(|popup| popup.window.window_id() == host.window_id() && popup.native == Some(native)
                            && popup.pending_reveal.as_ref().is_some_and(|pending| Rc::ptr_eq(&pending.phase, &phase)))
                        && T::workspace(root).as_ref().is_some_and(|current| view.upgrade().is_some_and(|view| current.entity_id() == view.entity_id()))
                        && !root.restart_admission.is_fenced() && root.native_window == Some(source)
                        && source_revision_current(&visibility, revision)
                        && json_utility::native_host_current(&visibility, revision, Some(source), false)
                        && origin(root, cx)
                        && root.utility_reveal_origin_current(&focus, origin_host, false, strict_gesture, cx)
                        && guard.as_ref().is_none_or(|current| current())
                        && window.window_handle().window_id() == host.window_id() && window.is_window_active()
                        && checked_native_window(window).ok().flatten() == Some(native)
                        && current_foreground_identity() == Some(native.identity)
                        && checked_hash_popup_visible(native) && mount.is_current()
                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                }).unwrap_or(false);
                if current && let Some(view) = view.upgrade() {
                    let _ = view.update(app, |view, cx| {
                        if mount.matches(&view.receipt()) && view.mounted(host.window_id(), true) && !view.rehosting() {
                            phase.set(Phase::Delivered);
                            apply(view, window, cx); cx.notify();
                        }
                    });
                }
                if phase.get() != Phase::Delivered {
                    tracing::debug!(utility = T::KEY, "detached utility reveal expired before delivery");
                    phase.set(Phase::Cancelled);
                }
                let _ = root.update(app, |root, _| clear::<T>(root, &phase));
            });
        })
    }));
    let Ok(target_subscription) = target_subscription else { return false; };
    let pending = PopupReveal { phase: phase.clone(), _subscriptions: Subscription::join(source_subscription, target_subscription) };
    if let Some(popup) = T::popup_mut(root) { popup.pending_reveal = Some(pending); } else { return false; }

    cx.spawn(async move |_, cx| {
        let _permit = permit;
        let current = root_weak.update(cx, |root, cx| {
            phase.get() == Phase::Armed && T::popup(root).and_then(|popup| popup.pending_reveal.as_ref())
                .is_some_and(|pending| Rc::ptr_eq(&pending.phase, &phase))
                && origin_current(root, cx) && root.utility_reveal_origin_current(&focus, origin_host, true, strict_gesture, cx)
        }).unwrap_or(false);
        let valid = current && current_foreground_identity() == Some(source.identity) && mount.is_current()
            && !admission.is_fenced() && json_utility::native_host_current(&visibility, revision, Some(source), false)
            && effect_guard.as_ref().is_none_or(|current| current());
        let ready = valid && (!generator || (restore_direct_hash_popup(false, checked_hash_popup_state(native), ||
            set_native_window_visible(native, true).is_ok()) && checked_hash_popup_visible(native)));
        let accepted = if ready {
            phase.set(Phase::Requested);
            activate_for_secondary_window_if(&AtomicU64::new(1), 1, native, Some(source.identity), &||
                matches!(phase.get(), Phase::Requested | Phase::Departed | Phase::Activated)
                    && mount.is_current() && !admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, Some(source), false)
                    && effect_guard.as_ref().is_none_or(|current| current()))
        } else { false };
        if !accepted {
            tracing::debug!(utility = T::KEY, "detached utility activation was rejected or superseded");
            phase.set(Phase::Cancelled);
            let _ = root_weak.update(cx, |root, _| clear::<T>(root, &phase));
        }
    }).detach();
    true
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
    fn popup_reveal_rejects_a_superseding_visibility_request() {
        let visibility = RootVisibility::new();
        visibility.active.store(true, Ordering::Release);
        let revision = visibility.request_revision.load(Ordering::Acquire);
        assert!(source_revision_current(&visibility, revision));
        visibility.set_visible(false);
        assert!(!source_revision_current(&visibility, revision));
        visibility.set_visible(true);
        assert!(!source_revision_current(&visibility, revision));
    }
}
