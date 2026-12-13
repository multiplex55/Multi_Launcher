//! GPUI window exclusion for a single static Screenshot Pin. The selector and
//! readback worker keep their shared ownership through the final restore.

use super::{
    NativeWindow, RootVisibility, WindowId, current_foreground_identity, native_window_is_valid,
    native_window_is_visible, set_native_window_visible,
};
use multi_launcher::{
    launcher_parking::LauncherParkingTransaction,
    mkmacro::ScreenRect,
    pinboard::{PinCaptureGeneration, PinCaptureIdentity, PinId, PinSnapshot, Pinboard},
};
use std::sync::atomic::Ordering;

pub(super) type Mount = (WindowId, NativeWindow);

/// The host supplies freshly checked mounts on every transition. Closing a
/// view, replacing its window, or changing its visibility intent retires the
/// corresponding restoration ticket, even if Windows reuses the HWND.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PinMount {
    pub id: PinId,
    pub mount: Mount,
    pub visibility_revision: u64,
}

trait Windows {
    fn park(
        &mut self,
        root: NativeWindow,
        generation: PinCaptureGeneration,
        desktop: ScreenRect,
    ) -> Result<(), String>;
    fn parked(&self) -> Result<bool, String>;
    fn visible(&self, window: NativeWindow) -> Result<bool, String>;
    fn set_visible(&mut self, window: NativeWindow, visible: bool) -> Result<(), String>;
    fn restore_root(
        &mut self,
        root: NativeWindow,
        current: bool,
        superseded: bool,
    ) -> Result<(), String>;
}

#[derive(Default)]
struct Native {
    parking: Option<LauncherParkingTransaction<PinCaptureGeneration>>,
}

impl Windows for Native {
    fn park(
        &mut self,
        root: NativeWindow,
        generation: PinCaptureGeneration,
        desktop: ScreenRect,
    ) -> Result<(), String> {
        if current_foreground_identity() != Some(root.identity) || !native_window_is_visible(root)?
        {
            return Err("Activate the launcher before capturing a screenshot pin.".into());
        }
        self.parking = Some(LauncherParkingTransaction::begin(
            generation,
            root.identity.hwnd,
            desktop,
        )?);
        Ok(())
    }

    fn parked(&self) -> Result<bool, String> {
        self.parking
            .as_ref()
            .ok_or("The launcher was never parked.")?
            .verify()
    }

    fn visible(&self, window: NativeWindow) -> Result<bool, String> {
        native_window_is_visible(window)
    }

    fn set_visible(&mut self, window: NativeWindow, visible: bool) -> Result<(), String> {
        set_native_window_visible(window, visible)
    }

    fn restore_root(
        &mut self,
        root: NativeWindow,
        current: bool,
        superseded: bool,
    ) -> Result<(), String> {
        if let Some(parking) = &mut self.parking {
            if !current || !native_window_is_valid(root) {
                parking.commit_hidden();
            } else if superseded {
                parking.restore_if_still_parked()?;
            } else {
                parking.restore()?;
            }
        }
        Ok(())
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        // Forced shutdown must not restore an unverified or recycled HWND.
        if let Some(parking) = &mut self.parking {
            parking.commit_hidden();
        }
    }
}

#[must_use = "keep the native exclusion owner through selector and readback retirement"]
pub(super) struct Exclusion {
    identity: PinCaptureIdentity,
    root: Mount,
    visibility: RootVisibility,
    revision: u64,
    desktop: ScreenRect,
    pins: Vec<PinMount>,
    hidden: Vec<PinMount>,
    windows: Box<dyn Windows>,
    parked: bool,
    revoked: bool,
    restored: bool,
}

impl Exclusion {
    pub(super) fn root_mount(&self) -> Mount {
        self.root
    }

    /// A failed GPUI update is not a native close receipt. A missing mount
    /// may only be retired after the original HWND is known to be invalid.
    /// A checked replacement has a different WindowId even on HWND reuse.
    pub(super) fn resolve_root(
        &self,
        checked: Option<Mount>,
        original_alive: bool,
    ) -> Result<Option<Mount>, String> {
        if !original_alive {
            return Ok(None);
        }
        checked
            .map(|mount| (mount == self.root).then_some(self.root))
            .ok_or_else(|| {
                "Capture cancelled because the parked launcher could not be verified.".into()
            })
    }

    /// Called after reserving the shared selector and the canonical board slot.
    /// No native effect occurs until the caller has retained this owner.
    pub(super) fn new(
        board: &Pinboard,
        identity: PinCaptureIdentity,
        root: Mount,
        visibility: &RootVisibility,
        desktop: ScreenRect,
        pins: Vec<PinMount>,
    ) -> Result<Self, String> {
        desktop
            .validate_capture()
            .map_err(|error| error.to_string())?;
        let revision = visibility.request_revision.load(Ordering::Acquire);
        if !visibility.is_current(revision, true)
            || board.active_capture() != Some(identity)
            || board.len() != pins.len()
            || pins.iter().enumerate().any(|(i, pin)| {
                board.get(pin.id).is_none()
                    || pin.mount.0 == root.0
                    || pin.mount.1.identity.hwnd == root.1.identity.hwnd
                    || pins[..i].iter().any(|prior| {
                        prior.id == pin.id
                            || prior.mount.0 == pin.mount.0
                            || prior.mount.1.identity.hwnd == pin.mount.1.identity.hwnd
                    })
            })
        {
            return Err("The launcher or a screenshot pin changed before capture.".into());
        }
        Ok(Self {
            identity,
            root,
            visibility: visibility.clone(),
            revision,
            desktop,
            pins,
            hidden: Vec::new(),
            windows: Box::<Native>::default(),
            parked: false,
            revoked: false,
            restored: false,
        })
    }

    fn current(&self, board: &Pinboard, root: Option<Mount>, pins: &[PinMount]) -> bool {
        board.active_capture() == Some(self.identity)
            && root == Some(self.root)
            && self.visibility.is_current(self.revision, true)
            && board.len() == self.pins.len()
            && pins.len() == self.pins.len()
            && self
                .pins
                .iter()
                .all(|pin| board.get(pin.id).is_some() && pins.contains(pin))
    }

    /// Suppression is synchronous on the GPUI thread. Keep each ticket before
    /// the potentially fallible Windows call so a partial hide can be undone.
    pub(super) fn hide(
        &mut self,
        board: &Pinboard,
        root: Option<Mount>,
        pins: &[PinMount],
    ) -> Result<(), String> {
        if self.parked || self.revoked || self.restored || !self.current(board, root, pins) {
            self.revoked = true;
            return Err("Screenshot pin exclusion is no longer current.".into());
        }
        self.revoked = true;
        self.windows
            .park(self.root.1, self.identity.generation, self.desktop)?;
        self.parked = true;
        if !self.visibility.is_current(self.revision, true) {
            return Err("Launcher visibility changed during screenshot pin capture.".into());
        }
        self.windows.set_visible(self.root.1, false)?;
        for pin in &self.pins {
            if self.windows.visible(pin.mount.1)? {
                self.hidden.push(*pin);
                self.windows.set_visible(pin.mount.1, false)?;
            }
        }
        self.revoked = false;
        self.verify(board, root, pins)
    }

    /// Recheck before dispatching the selector, before reading pixels and
    /// before publishing. A lost acknowledgement cannot revive on a later tick.
    pub(super) fn verify(
        &mut self,
        board: &Pinboard,
        root: Option<Mount>,
        pins: &[PinMount],
    ) -> Result<(), String> {
        let permitted = self.parked && !self.revoked && !self.restored;
        self.revoked = true;
        if !permitted
            || !self.current(board, root, pins)
            || !self.windows.parked()?
            || self.windows.visible(self.root.1)?
        {
            return Err("The launcher was not excluded from screenshot pin capture.".into());
        }
        for pin in pins {
            if self.windows.visible(pin.mount.1)? {
                return Err("An existing screenshot pin is still visible.".into());
            }
        }
        self.revoked = false;
        Ok(())
    }

    /// The selector must have acknowledged closure for this exact operation.
    /// Narrow the existing allocation before allowing the shared pixel worker.
    pub(super) fn reserve_selection(
        &mut self,
        board: &mut Pinboard,
        expected: PinCaptureIdentity,
        rect: ScreenRect,
        root: Option<Mount>,
        pins: &[PinMount],
    ) -> Result<(), String> {
        if expected != self.identity {
            return Err("The screenshot pin selection belongs to another capture.".into());
        }
        self.verify(board, root, pins)?;
        self.revoked = true;
        if !self.desktop.contains(rect) {
            return Err("The selected screenshot pin is outside the virtual desktop.".into());
        }
        board
            .reserve_selected_rect(self.identity, rect)
            .map_err(|error| error.to_string())?;
        self.revoked = false;
        Ok(())
    }

    /// Called only after the selector terminal and any readback worker have
    /// drained. An error retains the owner and outstanding tickets for retry.
    /// A failed or cancelled operation can never produce a publication receipt.
    pub(super) fn restore(
        &mut self,
        board: &mut Pinboard,
        root: Option<Mount>,
        pins: &[PinMount],
        staged: bool,
    ) -> Result<Option<Publication>, String> {
        if self.restored {
            return Ok(None);
        }
        if board.static_readback_pending(self.identity) {
            return Err("The screenshot pin capture worker is still draining.".into());
        }
        let publish = staged && self.verify(board, root, pins).is_ok();
        self.revoked = true;
        while let Some(pin) = self.hidden.last() {
            if pins.contains(pin) && board.get(pin.id).is_some() {
                self.windows.set_visible(pin.mount.1, true)?;
            }
            self.hidden.pop();
        }
        if self.parked {
            let current = root == Some(self.root);
            let superseded = !self.visibility.is_current(self.revision, true);
            self.windows
                .restore_root(self.root.1, current, superseded)?;
            if current && self.visibility.is_current(self.revision, true) {
                self.windows.set_visible(self.root.1, true)?;
            }
        }
        self.restored = true;
        if publish && self.current(board, root, pins) {
            Ok(Some(Publication {
                identity: self.identity,
                visibility: self.visibility.clone(),
                revision: self.revision,
            }))
        } else {
            board.cancel_capture(self.identity);
            Ok(None)
        }
    }
}

#[must_use = "publish the restored pin or cancel its board reservation"]
pub(super) struct Publication {
    identity: PinCaptureIdentity,
    visibility: RootVisibility,
    revision: u64,
}

impl Publication {
    /// Mount from the canonical snapshot on the same UI turn. The supplied
    /// host must retire any partial native setup before returning an error.
    pub(super) fn mount<T>(
        self,
        board: &mut Pinboard,
        create: impl FnOnce(PinId, &PinSnapshot) -> Result<T, String>,
    ) -> Result<T, String> {
        if !self.visibility.is_current(self.revision, true) {
            board.cancel_capture(self.identity);
            return Err("Launcher visibility changed before screenshot pin publication.".into());
        }
        let id = board.commit_capture(self.identity).map_err(|error| {
            board.cancel_capture(self.identity);
            error.to_string()
        })?;
        let result = board
            .get(id)
            .and_then(|pin| pin.snapshot())
            .ok_or_else(|| "The new screenshot pin has no static image.".to_owned())
            .and_then(|snapshot| create(id, snapshot));
        if result.is_err() {
            board.close(id);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpui_frontend::ForegroundIdentity;
    use image::{Rgba, RgbaImage};
    use multi_launcher::pinboard::PinCaptureOperationId;
    use std::{cell::RefCell, collections::HashMap, rc::Rc};

    #[derive(Default)]
    struct State {
        visible: HashMap<usize, bool>,
        fail_after: Option<(usize, bool)>,
        ignore_hide: Option<usize>,
        parked: bool,
        restores: Vec<(bool, bool)>,
    }

    struct Fixture(Rc<RefCell<State>>);

    impl Windows for Fixture {
        fn park(
            &mut self,
            _: NativeWindow,
            _: PinCaptureGeneration,
            _: ScreenRect,
        ) -> Result<(), String> {
            Ok(())
        }

        fn parked(&self) -> Result<bool, String> {
            Ok(self.0.borrow().parked)
        }

        fn visible(&self, window: NativeWindow) -> Result<bool, String> {
            Ok(self.0.borrow().visible[&window.identity.hwnd])
        }

        fn set_visible(&mut self, window: NativeWindow, visible: bool) -> Result<(), String> {
            let mut state = self.0.borrow_mut();
            let hwnd = window.identity.hwnd;
            if visible || state.ignore_hide != Some(hwnd) {
                state.visible.insert(hwnd, visible);
            }
            if state.fail_after == Some((hwnd, visible)) {
                state.fail_after = None;
                return Err("Windows did not acknowledge the request".into());
            }
            Ok(())
        }

        fn restore_root(
            &mut self,
            _: NativeWindow,
            current: bool,
            superseded: bool,
        ) -> Result<(), String> {
            self.0.borrow_mut().restores.push((current, superseded));
            Ok(())
        }
    }

    fn mount(hwnd: usize) -> Mount {
        (
            WindowId::from(hwnd as u64),
            NativeWindow {
                identity: ForegroundIdentity {
                    hwnd,
                    process_id: 1,
                    thread_id: 2,
                },
            },
        )
    }

    fn reserve(board: &mut Pinboard, id: u64) -> PinCaptureIdentity {
        board
            .reserve_capture(PinCaptureOperationId::new(id).unwrap())
            .unwrap()
    }

    fn pixels() -> RgbaImage {
        RgbaImage::from_pixel(2, 1, Rgba([17, 19, 23, 255]))
    }

    fn owner() -> (Pinboard, Exclusion, Rc<RefCell<State>>, [PinMount; 2]) {
        let mut board = Pinboard::default();
        let pins = [2, 3].map(|hwnd| {
            let identity = reserve(&mut board, hwnd as u64);
            let rect = ScreenRect::new(-8, 1, 2, 1);
            board.reserve_selected_rect(identity, rect).unwrap();
            board.stage_capture(identity, rect, pixels()).unwrap();
            PinMount {
                id: board.commit_capture(identity).unwrap(),
                mount: mount(hwnd),
                visibility_revision: 1,
            }
        });
        let identity = reserve(&mut board, 4);
        let visibility = RootVisibility::new();
        visibility.active.store(true, Ordering::Release);
        visibility.set_visible(true);
        let mut owner = Exclusion::new(
            &board,
            identity,
            mount(1),
            &visibility,
            ScreenRect::new(-100, -80, 140, 180),
            pins.to_vec(),
        )
        .unwrap();
        let state = Rc::new(RefCell::new(State {
            visible: HashMap::from([(1, true), (2, true), (3, false)]),
            parked: true,
            ..State::default()
        }));
        owner.windows = Box::new(Fixture(state.clone()));
        (board, owner, state, pins)
    }

    #[test]
    fn pinboard_capture_requires_both_hide_acknowledgements_and_rolls_back_partial_suppression() {
        for missing in [1, 2] {
            let (mut board, mut owner, state, pins) = owner();
            if missing == 1 {
                state.borrow_mut().parked = false;
            } else {
                state.borrow_mut().ignore_hide = Some(2);
            }
            let root = Some(owner.root);
            assert!(owner.hide(&board, root, &pins).is_err());
            assert!(owner.verify(&board, root, &pins).is_err());
            assert!(
                owner
                    .restore(&mut board, root, &pins, false)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                state.borrow().visible,
                HashMap::from([(1, true), (2, true), (3, false)])
            );
            assert_eq!(board.active_capture(), None);
        }

        let (mut board, mut owner, state, pins) = owner();
        state.borrow_mut().fail_after = Some((2, false));
        let root = Some(owner.root);
        assert!(owner.hide(&board, root, &pins).is_err());
        assert!(!state.borrow().visible[&2]);
        owner.restore(&mut board, root, &pins, false).unwrap();
        assert!(state.borrow().visible[&2]);
    }

    #[test]
    fn pinboard_capture_restores_before_exact_pixel_publication_and_retires_failed_mounts() {
        for fail in [false, true] {
            let (mut board, mut owner, state, pins) = owner();
            let root = Some(owner.root);
            let identity = owner.identity;
            let rect = ScreenRect::new(-95, -11, 2, 1);
            owner.hide(&board, root, &pins).unwrap();
            assert!(state.borrow().visible.values().all(|visible| !visible));
            owner
                .reserve_selection(&mut board, identity, rect, root, &pins)
                .unwrap();
            assert_eq!(board.pending_bytes(), 8);
            board.stage_capture(identity, rect, pixels()).unwrap();
            let receipt = owner
                .restore(&mut board, root, &pins, true)
                .unwrap()
                .unwrap();
            assert_eq!(board.len(), 2);
            let result = receipt.mount(&mut board, |id, snapshot| {
                assert_eq!(state.borrow().restores, [(true, false)]);
                assert_eq!(
                    state.borrow().visible,
                    HashMap::from([(1, true), (2, true), (3, false)])
                );
                assert_eq!(snapshot.capture_screen_rect(), rect);
                assert_eq!(snapshot.pixels(), &pixels());
                if fail {
                    Err("fixture mount failed".into())
                } else {
                    Ok(id)
                }
            });
            if fail {
                assert!(result.is_err());
            } else {
                let id = result.unwrap();
                assert_eq!(board.len(), 3);
                assert!(board.close(id));
            }
            assert_eq!(board.len(), 2);
            assert_eq!(board.image_bytes(), 16);
            assert_eq!(board.active_capture(), None);
        }
    }

    #[test]
    fn pinboard_capture_keeps_parking_until_the_exact_root_can_be_checked_again() {
        let (mut board, mut owner, state, pins) = owner();
        let root = owner.root_mount();
        owner.hide(&board, Some(root), &pins).unwrap();
        assert!(owner.resolve_root(None, true).is_err());
        assert_eq!(board.active_capture(), Some(owner.identity));
        assert!(state.borrow().restores.is_empty());
        assert!(!state.borrow().visible[&1]);
        owner.visibility.set_visible(false);
        let checked = owner.resolve_root(Some(root), true).unwrap();
        assert!(
            owner
                .restore(&mut board, checked, &pins, false)
                .unwrap()
                .is_none()
        );
        assert_eq!(state.borrow().restores, [(true, true)]);
        assert!(!state.borrow().visible[&1]);
        assert_eq!(board.active_capture(), None);
    }

    #[test]
    fn pinboard_capture_never_restores_a_retired_or_recycled_root() {
        for retired in [true, false] {
            let (mut board, mut owner, state, pins) = owner();
            let root = owner.root_mount();
            owner.hide(&board, Some(root), &pins).unwrap();
            let replacement = (!retired).then_some((WindowId::from(99), root.1));
            let checked = owner.resolve_root(replacement, !retired).unwrap();
            assert!(
                owner
                    .restore(&mut board, checked, &pins, false)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(state.borrow().restores, [(false, false)]);
            assert!(!state.borrow().visible[&1]);
            assert_eq!(board.active_capture(), None);
        }
    }

    #[test]
    fn pinboard_capture_revokes_late_pixels_and_never_reveals_a_replacement() {
        let (mut board, mut owner, state, mut pins) = owner();
        let root = Some(owner.root);
        let rect = ScreenRect::new(-2, 0, 2, 1);
        let identity = owner.identity;
        owner.hide(&board, root, &pins).unwrap();
        owner
            .reserve_selection(&mut board, identity, rect, root, &pins)
            .unwrap();
        owner.visibility.set_visible(false);
        pins[0].mount.0 = WindowId::from(7);
        board.stage_capture(identity, rect, pixels()).unwrap();
        assert!(
            owner
                .restore(&mut board, root, &pins, true)
                .unwrap()
                .is_none()
        );
        assert_eq!(state.borrow().restores, [(true, true)]);
        assert!(state.borrow().visible.values().all(|visible| !visible));
        assert_eq!(board.len(), 2);
        assert_eq!(board.image_bytes(), 16);
    }

    #[test]
    fn pinboard_capture_rejects_stale_selection_and_out_of_desktop_rectangles() {
        let (mut board, mut owner, _, pins) = owner();
        let root = Some(owner.root);
        let identity = owner.identity;
        owner.hide(&board, root, &pins).unwrap();
        let stale = PinCaptureIdentity {
            operation_id: PinCaptureOperationId::new(99).unwrap(),
            ..identity
        };
        let reserved = board.pending_bytes();
        assert!(
            owner
                .reserve_selection(&mut board, stale, ScreenRect::new(-2, 0, 2, 1), root, &pins)
                .is_err()
        );
        assert_eq!(board.pending_bytes(), reserved);
        assert!(
            owner
                .reserve_selection(
                    &mut board,
                    identity,
                    ScreenRect::new(-101, -4, 2, 1),
                    root,
                    &pins,
                )
                .is_err()
        );
        assert_eq!(board.pending_bytes(), reserved);
        assert!(
            owner
                .restore(&mut board, root, &pins, false)
                .unwrap()
                .is_none()
        );
        assert_eq!(board.active_capture(), None);
    }

    #[test]
    fn pinboard_capture_failed_restore_retains_owner_then_discards_staged_pixels() {
        let (mut board, mut owner, state, pins) = owner();
        let root = Some(owner.root);
        let rect = ScreenRect::new(-2, 0, 2, 1);
        let identity = owner.identity;
        owner.hide(&board, root, &pins).unwrap();
        owner
            .reserve_selection(&mut board, identity, rect, root, &pins)
            .unwrap();
        board.stage_capture(identity, rect, pixels()).unwrap();
        state.borrow_mut().fail_after = Some((2, true));
        assert!(owner.restore(&mut board, root, &pins, true).is_err());
        assert_eq!(board.active_capture(), Some(identity));
        assert!(state.borrow().restores.is_empty());
        assert!(
            owner
                .restore(&mut board, root, &pins, true)
                .unwrap()
                .is_none()
        );
        assert_eq!(board.active_capture(), None);
        assert_eq!(board.image_bytes(), 16);
    }
}
