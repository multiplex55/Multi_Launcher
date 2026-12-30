//! One-shot activation handoff for an existing detached utility.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presentation {
    Visible,
    Restore,
    Reject,
}

fn presentation(
    kind: utility_mount::UtilityKind,
    guarded_request: bool,
    strict_gesture: bool,
    state: Option<(bool, bool)>,
) -> Presentation {
    use utility_mount::UtilityKind::*;
    match state {
        Some((true, false)) => Presentation::Visible,
        Some((true, true)) if matches!(kind, QrGenerator | PasswordGenerator) => {
            Presentation::Restore
        }
        // A named sequence can target its suspended editor. Its owner checks
        // the run token and rolls back visibility if the handoff is refused.
        Some(_) if kind == PasteSequences && guarded_request && !strict_gesture => {
            Presentation::Restore
        }
        _ => Presentation::Reject,
    }
}

fn source_revision_current(visibility: &RootVisibility, revision: u64) -> bool {
    visibility.is_current(revision, true)
}

fn prepare_display(
    display: Presentation,
    initial: Option<(bool, bool)>,
    current: Option<(bool, bool)>,
    show: impl FnOnce() -> bool,
    shown: Option<&Cell<bool>>,
) -> bool {
    if current != initial {
        return false;
    }
    match display {
        Presentation::Reject => false,
        Presentation::Visible => true,
        Presentation::Restore => {
            if !show() {
                return false;
            }
            if matches!(initial, Some((false, _)))
                && let Some(marker) = shown
            {
                marker.set(true);
            }
            true
        }
    }
}

pub(super) fn start<T: HostedUtility>(
    root: &mut RootWindow,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
    strict_gesture: bool,
    effect_guard: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    shown: Option<Rc<Cell<bool>>>,
    origin_current: impl Fn(&RootWindow, &App) -> bool + 'static,
    apply: impl FnOnce(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> bool {
    let (Some(popup), Some(view), Some(source)) =
        (T::popup(root), T::workspace(root), root.native_window)
    else {
        return false;
    };
    let Some(native) = popup.native else {
        return false;
    };
    let initial = checked_hash_popup_state(native);
    let display = presentation(T::KIND, effect_guard.is_some(), strict_gesture, initial);
    if view.read(cx).rehosting()
        || !view.read(cx).mounted(popup.window.window_id(), true)
        || display == Presentation::Reject
        || current_foreground_identity() != Some(source.identity)
    {
        return false;
    }
    let Some(permit) = root.restart_admission.admit() else {
        return false;
    };
    let Some(focus) = window.focused(cx) else {
        return false;
    };
    let origin_host = window.window_handle();
    let host = popup.window;
    let mount = view.read(cx).receipt();
    let visibility = root.root_visibility.clone();
    let revision = visibility.request_revision.load(Ordering::Acquire);
    let owner = view.entity_id();
    let weak = view.downgrade();
    let live_mount = mount.clone();
    let live_visibility = visibility.clone();
    let pending = ForegroundDelivery::start_unbound(
        cx,
        permit,
        (origin_host, source),
        (host, native),
        move |root, expected, cx| {
            root.native_window == Some(source)
                && T::popup(root).is_some_and(|popup| {
                    popup.window.window_id() == host.window_id() && popup.native == Some(native)
                })
                && T::workspace(root).is_some_and(|current| current.entity_id() == owner)
                && source_revision_current(&visibility, revision)
                && origin_current(root, cx)
                && root.utility_reveal_origin_current(
                    &focus,
                    origin_host,
                    expected == source.identity,
                    strict_gesture,
                    cx,
                )
        },
        move || {
            live_mount.is_current()
                && json_utility::native_host_current(
                    &live_visibility,
                    revision,
                    Some(source),
                    false,
                )
                && effect_guard.as_ref().is_none_or(|current| current())
        },
        move || {
            prepare_display(
                display,
                initial,
                checked_hash_popup_state(native),
                || set_native_window_visible(native, true).is_ok(),
                shown.as_deref(),
            )
        },
        move |window, app| {
            weak.update(app, |view, cx| {
                if !mount.matches(&view.receipt())
                    || !view.mounted(host.window_id(), true)
                    || view.rehosting()
                {
                    return false;
                }
                apply(view, window, cx);
                cx.notify();
                true
            })
            .unwrap_or(false)
        },
        move |root, delivered, _| {
            if !delivered {
                tracing::debug!(
                    utility = T::KEY,
                    "detached utility activation was rejected or superseded"
                );
            }
            if let Some(popup) = T::popup_mut(root) {
                popup.pending_reveal = None;
            }
        },
    );
    let Some(popup) = T::popup_mut(root) else {
        return false;
    };
    popup.pending_reveal = Some(pending);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn popup_reveal_restores_hidden_editors_only_for_guarded_named_sequences() {
        use utility_mount::UtilityKind::*;
        for state in [
            Some((false, false)),
            Some((false, true)),
            Some((true, true)),
        ] {
            assert_eq!(
                presentation(PasteSequences, true, false, state),
                Presentation::Restore
            );
            assert_eq!(
                presentation(PasteSequences, false, false, state),
                Presentation::Reject
            );
            assert_eq!(
                presentation(PasteSequences, true, true, state),
                Presentation::Reject
            );
            assert_eq!(
                presentation(Snippets, true, false, state),
                Presentation::Reject
            );
        }
        assert_eq!(
            presentation(PasteSequences, true, false, None),
            Presentation::Reject
        );
        assert_eq!(
            presentation(QrGenerator, false, false, Some((true, true))),
            Presentation::Restore
        );
        assert_eq!(
            presentation(PasswordGenerator, true, false, Some((false, false))),
            Presentation::Reject
        );
        assert_eq!(
            presentation(MkMacro, false, false, Some((true, false))),
            Presentation::Visible
        );
    }

    #[::core::prelude::v1::test]
    fn rollback_marker_only_tracks_our_successful_hidden_restore() {
        let hidden = Some((false, false));
        let visible = Some((true, false));
        let shown = Cell::new(false);
        assert!(!prepare_display(
            Presentation::Restore,
            hidden,
            visible,
            || panic!("already shown"),
            Some(&shown)
        ));
        assert!(!shown.get());
        assert!(!prepare_display(
            Presentation::Restore,
            hidden,
            hidden,
            || false,
            Some(&shown)
        ));
        assert!(!shown.get());
        assert!(prepare_display(
            Presentation::Visible,
            visible,
            visible,
            || panic!("visible"),
            Some(&shown)
        ));
        assert!(!shown.get());
        assert!(prepare_display(
            Presentation::Restore,
            hidden,
            hidden,
            || true,
            Some(&shown)
        ));
        assert!(shown.get());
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
