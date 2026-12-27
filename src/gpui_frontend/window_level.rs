//! Ordinary utility windows are independent top-level windows. Only borrow topmost
//! while the pinned launcher could cover the foreground utility.
use super::*;
use std::collections::HashMap;

type CurrentHost = Box<dyn Fn(&RootWindow, WindowId, NativeWindow, &App) -> bool>;

struct Launcher(WeakEntity<RootWindow>);
impl gpui::Global for Launcher {}

pub(super) fn ordinary_child(kind: &WindowKind) -> bool {
    matches!(kind, WindowKind::Normal)
}

pub(super) fn watch_child(host: AnyWindowHandle, app: &mut App) {
    let Some(Launcher(owner)) = app.try_global::<Launcher>() else {
        return;
    };
    let owner = owner.clone();
    // The child may have been opened synchronously from a RootWindow update.
    app.defer(move |app| {
        let _ = host.update(app, |_, window, app| {
            let native = checked_native_window(window).ok().flatten();
            let _ = owner.update(app, |root, cx| {
                // Unlike a rehostable workspace this child lives exactly as
                // long as its registered GPUI window.
                root.watch_utility_level(host, native, |_, _, _, _| true, cx);
            });
        });
    });
}

struct Watch {
    native: NativeWindow,
    current: CurrentHost,
    elevated_here: bool,
    _subscriptions: Vec<Subscription>,
}

#[derive(Default)]
pub(super) struct WindowLevel {
    enabled: bool,
    queued: bool,
    launcher: Vec<Subscription>,
    utilities: HashMap<WindowId, Watch>,
}

#[derive(Debug, PartialEq, Eq)]
enum Change {
    Elevate,
    Release,
    Keep,
}

fn retain_elevation(elevate: bool, result: &Result<bool, root_placement::TopmostFailure>) -> bool {
    match result {
        // A matching style before promotion means the utility was independently topmost.
        Ok(changed) => elevate && *changed,
        // If Windows accepted the write but readback failed, release it on the
        // next loss of eligibility. A failed release keeps the existing lease.
        Err(failure) => !elevate || failure.write_unconfirmed,
    }
}

fn change(
    owned: bool,
    launcher_pinned_visible: bool,
    current_visible: bool,
    foreground: bool,
) -> Change {
    match (
        owned,
        launcher_pinned_visible && current_visible && foreground,
    ) {
        (false, true) => Change::Elevate,
        (true, false) => Change::Release,
        _ => Change::Keep,
    }
}

fn checked_order(
    current: impl Fn() -> bool,
    mut above: impl FnMut() -> Result<bool, String>,
    raise: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let check = || {
        current()
            .then_some(())
            .ok_or("Window order request expired.")
    };
    check()?;
    let ordered = above()?;
    check()?;
    if !ordered {
        raise()?;
        check()?;
        let ordered = above()?;
        check()?;
        if !ordered {
            return Err("The launcher is still above the foreground utility.".into());
        }
    }
    Ok(())
}

fn utility_above_launcher(utility: NativeWindow, launcher: NativeWindow) -> Result<bool, String> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{GW_HWNDFIRST, GW_HWNDNEXT, GetWindow},
    };
    // A failed readback after SetWindowPos may have retained a tentative
    // lease. Never move a window between bands to repair order within a band.
    if !root_placement::read_topmost(utility)? || !root_placement::read_topmost(launcher)? {
        return Err("The launcher and utility no longer share the topmost window band.".into());
    }
    let mut cursor = HWND(utility.identity.hwnd as *mut _);
    let mut direction = GW_HWNDFIRST;
    // Stop at the first member of the pair. Bound the traversal because other
    // applications can change the list while we walk it.
    for _ in 0..1024 {
        // SAFETY: query only, with a checked HWND or a sibling returned by Windows.
        cursor = unsafe { GetWindow(cursor, direction) }
            .map_err(|error| format!("Could not read utility window order: {error}"))?;
        if cursor.0 as usize == utility.identity.hwnd {
            return Ok(true);
        }
        if cursor.0 as usize == launcher.identity.hwnd {
            return Ok(false);
        }
        direction = GW_HWNDNEXT;
    }
    Err("Could not establish utility window order.".into())
}

fn raise_within_band(utility: NativeWindow) -> Result<(), String> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos,
        },
    };
    // SAFETY: checked_order revalidates both GUI-thread identities and the
    // foreground receipt immediately before this z-order-only operation.
    unsafe {
        SetWindowPos(
            HWND(utility.identity.hwnd as *mut _),
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
        )
    }
    .map_err(|error| format!("Could not raise foreground utility: {error}"))
}

impl RootWindow {
    fn level_observers(window: &mut Window, cx: &Context<Self>) -> Vec<Subscription> {
        vec![
            cx.observe_window_activation(window, |root, _, cx| root.queue_window_level(cx)),
            cx.observe_window_visibility(window, |root, _, _, cx| root.queue_window_level(cx)),
        ]
    }

    pub(super) fn watch_launcher_level(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        cx.set_global(Launcher(owner));
        self.window_level.launcher = Self::level_observers(window, cx);
    }

    pub(super) fn set_launcher_level_policy(&mut self, enabled: bool, cx: &Context<Self>) {
        self.window_level.enabled = enabled;
        self.queue_window_level(cx);
    }

    pub(super) fn watch_utility_level(
        &self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        current: impl Fn(&RootWindow, WindowId, NativeWindow, &App) -> bool + 'static,
        cx: &Context<Self>,
    ) {
        let Some(native) = native else { return };
        let id = host.window_id();
        // The host may still be borrowed by its transfer. Attach to the exact
        // GPUI window on the foreground executor after that update returns.
        cx.spawn(async move |owner, cx| {
            let _ = host.update(cx, |_, window, app| {
                if checked_native_window(window).ok().flatten() != Some(native) {
                    return;
                }
                let _ = owner.update(app, |root, cx| {
                    if root.window_level.utilities.contains_key(&id) {
                        return;
                    }
                    let mut subscriptions = Self::level_observers(window, cx);
                    let weak = cx.weak_entity();
                    subscriptions.push(cx.on_window_closed(move |app, closed| {
                        if closed == id {
                            let _ = weak.update(app, |root, cx| {
                                // Never touch a destroyed HWND, even if Windows
                                // has already reused its value on this thread.
                                root.window_level.utilities.remove(&id);
                                root.queue_window_level(cx);
                            });
                        }
                    }));
                    root.window_level.utilities.insert(
                        id,
                        Watch {
                            native,
                            current: Box::new(current),
                            elevated_here: false,
                            _subscriptions: subscriptions,
                        },
                    );
                    root.queue_window_level(cx);
                });
            });
        })
        .detach();
    }

    pub(super) fn queue_window_level(&mut self, cx: &Context<Self>) {
        let policy = &mut self.window_level;
        if policy.queued
            || policy.utilities.is_empty()
            || (!policy.enabled && !policy.utilities.values().any(|host| host.elevated_here))
        {
            return;
        }
        policy.queued = true;
        // Activation and visibility events can arrive in either order. Never
        // carry an activation decision across the deferred boundary.
        cx.spawn(async move |owner, cx| {
            let _ = owner.update(cx, |root, cx| {
                root.window_level.queued = false;
                root.reconcile_window_level(cx);
            });
        })
        .detach();
    }

    fn pinned_visible(&self) -> bool {
        self.window_level.enabled
            && self.root_window.is_some()
            && !self.root_visibility.retired.load(Ordering::Acquire)
            && !self.restart_admission.is_fenced()
            && self.native_window.is_some_and(checked_hash_popup_visible)
    }

    fn reconcile_window_level(&mut self, cx: &mut Context<Self>) {
        let foreground = current_foreground_identity();
        let pinned = self.pinned_visible();
        let mut changes = Vec::new();
        for (&id, watch) in &self.window_level.utilities {
            let native = watch.native;
            let active = foreground == Some(native.identity);
            let visible = active
                && pinned
                && (watch.current)(self, id, native, cx)
                && checked_hash_popup_visible(native);
            match change(watch.elevated_here, pinned, visible, active) {
                Change::Keep => continue,
                Change::Elevate => changes.push((id, true)),
                Change::Release => changes.push((id, false)),
            }
        }
        // A registered window keeps its identity until GPUI closes it, even
        // after its presentation receipt retires during Dock.
        changes.sort_by_key(|(_, elevate)| *elevate);
        for (id, elevate) in changes {
            let Some(watch) = self.window_level.utilities.get(&id) else {
                continue;
            };
            let native = watch.native;
            let current = &watch.current;
            let wanted = || {
                self.pinned_visible()
                    && current_foreground_identity() == Some(native.identity)
                    && (current)(self, id, native, cx)
                    && checked_hash_popup_visible(native)
            };
            let result = root_placement::set_window_topmost(
                native,
                elevate,
                || {
                    self.window_level
                        .utilities
                        .get(&id)
                        .is_some_and(|host| host.native == native)
                },
                || wanted() == elevate,
            );
            // Foreground may change during SetWindowPos. Record ownership after
            // readback even then, so the next pass can undo our exact change.
            let superseded = wanted() != elevate;
            if let Some(host) = self.window_level.utilities.get_mut(&id)
                && host.native == native
            {
                host.elevated_here = retain_elevation(elevate, &result);
            }
            if let Err(failure) = result {
                tracing::warn!(error = %failure.message, "could not reconcile utility window level");
            }
            if superseded {
                self.queue_window_level(cx);
            }
        }
        // WS_EX_TOPMOST alone does not determine the relative order of two
        // pinned windows, particularly after a direct utility-to-utility switch.
        self.ensure_foreground_order(cx);
    }

    fn ensure_foreground_order(&self, app: &App) {
        let Some(launcher) = self.native_window else {
            return;
        };
        let Some(foreground) = current_foreground_identity() else {
            return;
        };
        let Some((&id, watch)) = self
            .window_level
            .utilities
            .iter()
            .find(|(_, host)| host.elevated_here && host.native.identity == foreground)
        else {
            return;
        };
        let utility = watch.native;
        let current = || {
            self.native_window == Some(launcher)
                && utility != launcher
                && root_placement::level_target_current(launcher)
                && root_placement::level_target_current(utility)
                && self.pinned_visible()
                && checked_hash_popup_visible(utility)
                && (watch.current)(self, id, utility, app)
                && current_foreground_identity() == Some(utility.identity)
        };
        if current()
            && let Err(error) = checked_order(
                current,
                || utility_above_launcher(utility, launcher),
                || raise_within_band(utility),
            )
        {
            tracing::warn!(%error, "could not confirm foreground utility order");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Change::*, WindowKind, change, checked_order, ordinary_child, retain_elevation,
        root_placement::TopmostFailure,
    };

    #[test]
    fn window_level_corrects_covered_utility_once_and_checks_the_result() {
        let mut order = [false, true].into_iter();
        checked_order(|| true, || Ok(order.next().unwrap()), || Ok(())).unwrap();
        assert!(order.next().is_none());
        checked_order(|| true, || Ok(true), || unreachable!()).unwrap();
        assert!(checked_order(|| true, || Ok(false), || Ok(())).is_err());
        assert!(checked_order(|| true, || Err("unknown".into()), || unreachable!()).is_err());
    }

    #[test]
    fn window_level_does_not_raise_a_stale_foreground_after_reading_order() {
        let active = std::cell::Cell::new(true);
        assert!(
            checked_order(
                || active.get(),
                || {
                    active.set(false);
                    Ok(false)
                },
                || unreachable!()
            )
            .is_err()
        );
    }

    #[test]
    fn window_level_excludes_popup_overlays_and_independent_topmost_windows() {
        assert!(ordinary_child(&WindowKind::Normal));
        assert!(!ordinary_child(&WindowKind::PopUp));
        assert!(!retain_elevation(true, &Ok(false)));
        assert!(retain_elevation(true, &Ok(true)));
    }

    #[test]
    fn window_level_releases_unconfirmed_writes_without_claiming_failed_promotions() {
        let failed = |write_unconfirmed| {
            Err(TopmostFailure {
                message: "failed".into(),
                write_unconfirmed,
            })
        };
        let owned = retain_elevation(true, &failed(true));
        assert_eq!(change(owned, true, true, false), Release);
        assert!(retain_elevation(false, &failed(false)));
        assert!(!retain_elevation(false, &Ok(true)));
        assert!(!retain_elevation(true, &failed(false)));
    }

    #[test]
    fn window_level_releases_only_our_elevation_on_hidden_stale_or_inactive_hosts() {
        assert_eq!(change(false, true, true, true), Elevate);
        assert_eq!(change(true, true, true, true), Keep);
        for (pinned, current, foreground) in [
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            assert_eq!(change(true, pinned, current, foreground), Release);
            assert_eq!(change(false, pinned, current, foreground), Keep);
        }
    }
}
