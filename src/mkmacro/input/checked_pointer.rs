use super::*;
use crate::mkmacro::{RunControl, VirtualDesktop};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerMode {
    Standard,
    Drag,
    Tap,
    Scroll,
}

#[derive(PartialEq)]
enum Phase {
    Ready,
    Moved(MkPoint),
    Released,
    Spent,
}

pub(crate) struct CheckedPointerInput<S = SystemInputSink> {
    backend: Win32InputBackend<S>,
    current: KeyboardRunGuard,
    control: Arc<RunControl>,
    allows: Box<dyn Fn(MkPoint) -> bool + Send + Sync>,
    allows_scroll: Box<dyn Fn(MkPoint, i32) -> bool + Send + Sync>,
    allows_region: Box<dyn Fn(i32, i32, u32, u32) -> bool + Send + Sync>,
    mode: PointerMode,
    cursor: Box<dyn Fn() -> ExecResult<MkPoint> + Send + Sync>,
    desktop: fn() -> ExecResult<VirtualDesktop>,
    escape: fn(&Win32InputBackend<S>) -> bool,
    phase: Mutex<Phase>,
}

impl CheckedPointerInput {
    pub(crate) fn system(
        target: crate::active_window::ExternalKeyboardTarget,
        current: KeyboardRunGuard,
        control: Arc<RunControl>,
        mode: PointerMode,
    ) -> Self {
        Self {
            backend: Win32InputBackend::system(LiveInputOptIn::production()),
            current,
            control,
            allows: Box::new(move |point| target.allows_pointer_at(point.x, point.y)),
            allows_scroll: Box::new(move |p, delta| {
                target.allows_pointer_scroll_at(p.x, p.y, delta)
            }),
            allows_region: Box::new(move |x, y, w, h| target.allows_pointer_region(x, y, w, h)),
            mode,
            cursor: Box::new(cursor_position),
            desktop: system_virtual_desktop,
            escape: InputBackend::escape_pressed,
            phase: Mutex::new(Phase::Ready),
        }
    }
}

fn unsupported<T>() -> ExecResult<T> {
    Err(ExecutionDiagnostic::new(
        DiagnosticKind::InvalidPlan,
        "The pointer action is outside the approved playback sequence.",
    ))
}

impl<S: InputSink> CheckedPointerInput<S> {
    fn consume(&self, expected: Phase) -> ExecResult {
        let mut phase = self.phase.lock().unwrap_or_else(|e| e.into_inner());
        if std::mem::replace(&mut *phase, Phase::Spent) != expected {
            return unsupported();
        }
        Ok(())
    }

    fn take_move(&self, mode: PointerMode) -> ExecResult<MkPoint> {
        let mut phase = self.phase.lock().unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *phase, Phase::Spent) {
            Phase::Moved(point) if self.mode == mode => Ok(point),
            _ => unsupported(),
        }
    }

    fn check(&self, point: MkPoint, before_move: Option<VirtualDesktop>) -> ExecResult {
        self.check_with(point, before_move, || Ok(true))
    }

    fn check_with(
        &self,
        point: MkPoint,
        before_move: Option<VirtualDesktop>,
        extra: impl Fn() -> ExecResult<bool>,
    ) -> ExecResult {
        loop {
            // A pause can outlive a foreground window or editor session. Never
            // carry results obtained before a blocking checkpoint into a send.
            self.control.checkpoint()?;
            if !(self.current)()
                || (before_move.is_some() && Some((self.desktop)()?) != before_move)
                || !extra()?
                || !(self.allows)(point)
                || (before_move.is_none() && (self.cursor)()? != point)
                // The window and cursor probes can outlive playback authority.
                || !(self.current)()
            {
                return Err(ExecutionDiagnostic::new(
                    DiagnosticKind::InvalidTarget,
                    "The pointer or its approved editor target changed.",
                ));
            }
            if self.escape_pressed() || !self.control.is_active() || self.control.is_stopped() {
                return Err(ExecutionDiagnostic::new(
                    DiagnosticKind::Cancelled,
                    "Pointer playback stopped.",
                ));
            }
            if !self.control.is_paused() {
                return Ok(());
            }
        }
    }

    fn tap(&self, point: MkPoint, button: MkMouseButton) -> ExecResult {
        if self.take_move(PointerMode::Standard)? != point {
            return unsupported();
        }
        self.send_tap(point, button)
    }

    fn send_tap(&self, point: MkPoint, button: MkMouseButton) -> ExecResult {
        if button != MkMouseButton::Left {
            return unsupported();
        }
        let pair = [
            button_event(MOUSEEVENTF_LEFTDOWN_),
            button_event(MOUSEEVENTF_LEFTUP_),
        ];
        self.check(point, None)?;
        self.send_paired(&pair)
    }

    fn drag(
        &self,
        from: MkPoint,
        to: MkPoint,
        button: MkMouseButton,
        duration: Duration,
    ) -> ExecResult {
        if self.take_move(PointerMode::Drag)? != from
            || !duration.is_zero()
            || button != MkMouseButton::Left
            || from == to
        {
            return unsupported();
        }
        let width = from.x.abs_diff(to.x).checked_add(1);
        let height = from.y.abs_diff(to.y).checked_add(1);
        let (Some(w), Some(h)) = (width, height) else {
            return unsupported();
        };
        if u64::from(w) * u64::from(h) > 16_384 {
            return unsupported();
        }
        let desktop = (self.desktop)()?;
        let movement = RawInputEvent::Mouse {
            dx: absolute_pixel(to.x, desktop.x, desktop.width)?,
            dy: absolute_pixel(to.y, desktop.y, desktop.height)?,
            flags: MOUSEEVENTF_MOVE_ | MOUSEEVENTF_ABSOLUTE_ | MOUSEEVENTF_VIRTUALDESK_,
            data: 0,
            extra: MKMACRO_EXTRA_INFO,
        };
        let events = [
            button_event(MOUSEEVENTF_LEFTDOWN_),
            movement,
            button_event(MOUSEEVENTF_LEFTUP_),
        ];
        self.check_with(from, None, || {
            Ok(
                (self.allows_region)(from.x.min(to.x), from.y.min(to.y), w, h)
                    && (self.current)()
                    && (self.desktop)()? == desktop
                    && (self.allows)(to),
            )
        })?;
        self.send_paired(&events)?;
        // The recipient may still hold capture while processing the accepted
        // batch. A later focus or stop change cannot undo an injected gesture.
        if (self.cursor)()? != to {
            return Err(ExecutionDiagnostic::new(
                DiagnosticKind::InvalidTarget,
                "The pointer did not reach the approved drag endpoint.",
            ));
        }
        Ok(())
    }

    // The only batches here are down/up or down/move/up.
    fn send_paired(&self, events: &[RawInputEvent]) -> ExecResult {
        let expected = events.len();
        let sent = self
            .backend
            .sink
            .send(events)
            .map_err(|error| rejected(expected, 0, error))?;
        if sent == expected {
            return Ok(());
        }
        // An accepted down belongs to this run even if the target or authority
        // changed during SendInput. Release only that unmatched down.
        if (1..expected).contains(&sent)
            && !matches!(self.backend.sink.send(&events[expected - 1..]), Ok(1))
        {
            return Err(rejected(
                expected,
                sent,
                "the compensating left-button release also failed",
            ));
        }
        Err(rejected(
            expected,
            sent,
            "the operating system rejected the pointer action",
        ))
    }
}

fn button_event(flags: u32) -> RawInputEvent {
    RawInputEvent::Mouse {
        dx: 0,
        dy: 0,
        data: 0,
        flags,
        extra: MKMACRO_EXTRA_INFO,
    }
}

// Aim inside the pixel's 16-bit absolute input interval. Rounding its
// lower edge down can put the pointer on the preceding pixel.
fn absolute_pixel(value: i32, origin: i32, extent: i32) -> ExecResult<i32> {
    let offset = i64::from(value) - i64::from(origin);
    if !(1..=65_536).contains(&extent) || !(0..i64::from(extent)).contains(&offset) {
        return Err(ExecutionDiagnostic::new(
            DiagnosticKind::InvalidTarget,
            "The pointer destination cannot be represented on this virtual desktop.",
        ));
    }
    let extent = i64::from(extent);
    let center = ((2 * offset + 1) * 32_768) / extent;
    // Above 32768 pixels even the rounded-down center can cross the
    // lower boundary. Keep it at least at the first representable value.
    let first = (offset * 65_536 + extent - 1) / extent;
    Ok(center.max(first) as i32)
}

impl<S: InputSink> InputBackend for CheckedPointerInput<S> {
    fn escape_pressed(&self) -> bool {
        (self.escape)(&self.backend)
    }

    fn move_mouse(&self, point: MkPoint) -> ExecResult {
        self.consume(Phase::Ready)?;
        self.control.checkpoint()?;
        let desktop = (self.desktop)()?;
        let x = absolute_pixel(point.x, desktop.x, desktop.width)?;
        let y = absolute_pixel(point.y, desktop.y, desktop.height)?;
        self.check(point, Some(desktop))?;
        self.backend.mouse(
            x,
            y,
            0,
            MOUSEEVENTF_MOVE_ | MOUSEEVENTF_ABSOLUTE_ | MOUSEEVENTF_VIRTUALDESK_,
        )?;
        self.check(point, None)?;
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = Phase::Moved(point);
        Ok(())
    }

    fn paired_mouse_click(&self, point: MkPoint, button: MkMouseButton) -> Option<ExecResult> {
        Some(self.tap(point, button))
    }

    fn paired_mouse_drag(
        &self,
        from: MkPoint,
        to: MkPoint,
        button: MkMouseButton,
        duration: Duration,
    ) -> Option<ExecResult> {
        Some(self.drag(from, to, button, duration))
    }

    fn move_mouse_smooth(&self, _: &RunControl, _: MkPoint, _: MkPoint, _: Duration) -> ExecResult {
        unsupported()
    }
    fn key_down(&self, _: &MkKey) -> ExecResult {
        unsupported()
    }
    fn key_up(&self, _: &MkKey) -> ExecResult {
        unsupported()
    }
    fn button_down(&self, button: MkMouseButton) -> ExecResult {
        let point = self.take_move(PointerMode::Tap)?;
        self.send_tap(point, button)?;
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = Phase::Released;
        Ok(())
    }
    fn button_up(&self, button: MkMouseButton) -> ExecResult {
        self.consume(Phase::Released)?;
        if self.mode != PointerMode::Tap || button != MkMouseButton::Left {
            return unsupported();
        }
        Ok(())
    }
    fn cursor_position(&self) -> ExecResult<MkPoint> {
        unsupported()
    }
    fn scroll(&self, axis: MkMouseScrollAxis, delta: i32) -> ExecResult {
        let point = self.take_move(PointerMode::Scroll)?;
        if axis != MkMouseScrollAxis::Vertical || !matches!(delta, -120 | 120) {
            return unsupported();
        }
        self.check_with(point, None, || Ok((self.allows_scroll)(point, delta)))?;
        self.backend.mouse(0, 0, delta as u32, MOUSEEVENTF_WHEEL_)
    }
    fn text(&self, _: &MkTextPayload) -> ExecResult {
        unsupported()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

    const POINT: MkPoint = MkPoint { x: -8, y: 12 };

    #[derive(Default)]
    struct Sink {
        batches: Mutex<Vec<Vec<RawInputEvent>>>,
        stop_after_down: Option<Arc<RunControl>>,
        partial_move: bool,
    }

    impl InputSink for Sink {
        fn send(&self, events: &[RawInputEvent]) -> Result<usize, String> {
            self.batches.lock().unwrap().push(events.to_vec());
            if events.len() >= 2
                && let Some(control) = &self.stop_after_down
            {
                control.stop();
                return Ok(if self.partial_move { 2 } else { 1 });
            }
            Ok(events.len())
        }
    }

    fn input() -> CheckedPointerInput<Sink> {
        let control = Arc::new(RunControl::default());
        control.reset();
        CheckedPointerInput {
            backend: Win32InputBackend::with_sink(Sink::default()),
            control,
            current: Arc::new(|| true),
            allows: Box::new(|_| true),
            allows_scroll: Box::new(|_, _| true),
            allows_region: Box::new(|_, _, _, _| true),
            mode: PointerMode::Standard,
            cursor: Box::new(|| Ok(POINT)),
            escape: |_| false,
            desktop: || {
                Ok(VirtualDesktop {
                    x: -100,
                    y: 0,
                    width: 200,
                    height: 100,
                })
            },
            phase: Mutex::new(Phase::Ready),
        }
    }

    #[test]
    fn explicit_tap_submits_once_and_only_acknowledges_matching_release() {
        for matching in [false, true] {
            let mut backend = input();
            backend.mode = PointerMode::Tap;
            backend.move_mouse(POINT).unwrap();
            backend.button_down(MkMouseButton::Left).unwrap();
            let up = if matching {
                MkMouseButton::Left
            } else {
                MkMouseButton::Right
            };
            assert_eq!(backend.button_up(up).is_ok(), matching);
            assert!(backend.button_up(MkMouseButton::Left).is_err());
            let batches = backend.backend.sink.batches.lock().unwrap();
            assert_eq!(batches.len(), 2);
            assert_eq!(
                batches[1],
                [
                    button_event(MOUSEEVENTF_LEFTDOWN_),
                    button_event(MOUSEEVENTF_LEFTUP_)
                ]
            );
        }
        let mut backend = input();
        backend.mode = PointerMode::Tap;
        backend.move_mouse(POINT).unwrap();
        backend.backend.sink.stop_after_down = Some(backend.control.clone());
        assert!(backend.button_down(MkMouseButton::Left).is_err());
        assert!(backend.button_up(MkMouseButton::Left).is_err());
        assert_eq!(
            backend.backend.sink.batches.lock().unwrap()[2],
            [button_event(MOUSEEVENTF_LEFTUP_)]
        );
    }

    #[test]
    fn scroll_checks_exact_direction_and_consumes_one_move() {
        use MkMouseScrollAxis::{Horizontal, Vertical};
        for (axis, delta, allowed) in [
            (Vertical, 120, true),
            (Vertical, -120, true),
            (Vertical, 240, false),
            (Horizontal, 120, false),
            (Vertical, -120, false),
        ] {
            let mut backend = input();
            backend.mode = PointerMode::Scroll;
            backend.move_mouse(POINT).unwrap();
            backend.allows_scroll = Box::new(move |p, d| p == POINT && d == delta && allowed);
            assert_eq!(backend.scroll(axis, delta).is_ok(), allowed);
            assert!(backend.scroll(axis, delta).is_err());
            let batches = backend.backend.sink.batches.lock().unwrap();
            assert_eq!(batches.len(), if allowed { 2 } else { 1 });
            if allowed {
                assert_eq!(
                    batches[1],
                    [RawInputEvent::Mouse {
                        dx: 0,
                        dy: 0,
                        data: delta as u32,
                        flags: MOUSEEVENTF_WHEEL_,
                        extra: MKMACRO_EXTRA_INFO,
                    }]
                );
            }
        }
    }

    const END: MkPoint = MkPoint { x: -13, y: 15 };

    fn drag_input() -> CheckedPointerInput<Sink> {
        let mut backend = input();
        backend.mode = PointerMode::Drag;
        backend.move_mouse(POINT).unwrap();
        let before = AtomicBool::new(true);
        backend.cursor = Box::new(move || {
            Ok(if before.swap(false, SeqCst) {
                POINT
            } else {
                END
            })
        });
        backend.allows_region = Box::new(|x, y, w, h| (x, y, w, h) == (-13, 12, 6, 4));
        backend
    }

    #[test]
    fn executor_drag_dispatches_one_move_and_one_complete_gesture() {
        let mut backend = input();
        backend.mode = PointerMode::Drag;
        let reads = std::sync::atomic::AtomicUsize::new(0);
        backend.cursor = Box::new(move || {
            Ok(if reads.fetch_add(1, SeqCst) < 2 { POINT } else { END })
        });
        crate::mkmacro::input::drag(
            &backend,
            &backend.control,
            MkMouseButton::Left,
            POINT,
            END,
            Duration::ZERO,
        )
        .unwrap();
        let batches = backend.backend.sink.batches.lock().unwrap();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].len(), 1);
        assert_eq!(batches[1].len(), 3);
        assert_eq!(batches[1][0], button_event(MOUSEEVENTF_LEFTDOWN_));
        assert_eq!(batches[1][2], button_event(MOUSEEVENTF_LEFTUP_));
    }

    #[test]
    fn drag_checks_entire_box_and_compensates_each_partial_prefix() {
        for accepted in 1..=3 {
            let mut backend = drag_input();
            if accepted < 3 {
                backend.backend.sink.stop_after_down = Some(backend.control.clone());
                backend.backend.sink.partial_move = accepted == 2;
            }
            let result = backend
                .paired_mouse_drag(POINT, END, MkMouseButton::Left, Duration::ZERO)
                .unwrap();
            assert_eq!(result.is_ok(), accepted == 3);
            let batches = backend.backend.sink.batches.lock().unwrap();
            assert_eq!(batches[1].len(), 3);
            assert_eq!(batches[1][0], button_event(MOUSEEVENTF_LEFTDOWN_));
            assert!(
                matches!(batches[1][1], RawInputEvent::Mouse { flags, extra: MKMACRO_EXTRA_INFO, .. }
                if flags == MOUSEEVENTF_MOVE_ | MOUSEEVENTF_ABSOLUTE_ | MOUSEEVENTF_VIRTUALDESK_)
            );
            assert_eq!(batches[1][2], button_event(MOUSEEVENTF_LEFTUP_));
            if accepted < 3 {
                assert_eq!(batches[2], [batches[1][2]]);
            } else {
                assert_eq!(batches.len(), 2);
            }
        }
    }

    #[test]
    fn accepted_drag_only_reads_back_the_endpoint() {
        let mut backend = drag_input();
        let control = backend.control.clone();
        let first = AtomicBool::new(true);
        backend.cursor = Box::new(move || {
            if first.swap(false, SeqCst) {
                Ok(POINT)
            } else {
                control.stop();
                Ok(END)
            }
        });
        backend
            .drag(POINT, END, MkMouseButton::Left, Duration::ZERO)
            .unwrap();
        assert!(backend.control.is_stopped());
        assert_eq!(backend.backend.sink.batches.lock().unwrap().len(), 2);
    }

    #[test]
    fn drag_rejects_stale_area_endpoint_cursor_and_authority() {
        for mode in 0..8 {
            let mut backend = drag_input();
            let mut duration = Duration::ZERO;
            match mode {
                0 => backend.allows_region = Box::new(|_, _, _, _| false),
                1 => backend.allows = Box::new(|p| p != END),
                2 => backend.allows = Box::new(|p| p != POINT),
                3 => backend.cursor = Box::new(|| Ok(END)),
                4 => {
                    let live = Arc::new(AtomicBool::new(true));
                    let guard = live.clone();
                    backend.current = Arc::new(move || guard.load(SeqCst));
                    backend.allows_region = Box::new(move |_, _, _, _| {
                        live.store(false, SeqCst);
                        true
                    });
                }
                5 => duration = Duration::from_millis(1),
                6 => backend.mode = PointerMode::Standard,
                _ => backend.cursor = Box::new(|| Ok(POINT)),
            }
            assert!(
                backend
                    .drag(POINT, END, MkMouseButton::Left, duration)
                    .is_err()
            );
            assert_eq!(
                backend.backend.sink.batches.lock().unwrap().len(),
                if mode == 7 { 2 } else { 1 }
            );
        }
    }

    #[test]
    fn retirement_during_window_or_cursor_query_blocks_submission() {
        let mut backend = input();
        let live = Arc::new(AtomicBool::new(true));
        let guard = live.clone();
        backend.current = Arc::new(move || guard.load(SeqCst));
        backend.allows = Box::new(move |_| {
            live.store(false, SeqCst);
            true
        });
        assert!(backend.move_mouse(POINT).is_err());
        assert!(backend.backend.sink.batches.lock().unwrap().is_empty());

        let mut backend = input();
        backend.move_mouse(POINT).unwrap();
        let live = Arc::new(AtomicBool::new(true));
        let guard = live.clone();
        backend.current = Arc::new(move || guard.load(SeqCst));
        backend.cursor = Box::new(move || {
            live.store(false, SeqCst);
            Ok(POINT)
        });
        assert!(backend.tap(POINT, MkMouseButton::Left).is_err());
        assert_eq!(backend.backend.sink.batches.lock().unwrap().len(), 1);
    }

    #[test]
    fn escape_blocks_move_and_click_without_native_queries() {
        let mut backend = input();
        backend.escape = |_| true;
        assert!(backend.escape_pressed());
        assert_eq!(
            backend.move_mouse(POINT).unwrap_err().kind,
            DiagnosticKind::Cancelled
        );
        assert!(backend.backend.sink.batches.lock().unwrap().is_empty());

        let mut backend = input();
        backend.move_mouse(POINT).unwrap();
        backend.escape = |_| true;
        assert_eq!(
            backend.tap(POINT, MkMouseButton::Left).unwrap_err().kind,
            DiagnosticKind::Cancelled
        );
        assert_eq!(backend.backend.sink.batches.lock().unwrap().len(), 1);
    }

    #[test]
    fn absolute_pixels_round_trip_without_clamping_negative_desktops() {
        for x in -1920..2560 {
            let normalized = absolute_pixel(x, -1920, 4480).unwrap();
            assert_eq!(normalized * 4480 / 65_536 - 1920, x);
        }
        for extent in [32_769, 60_000, 65_535, 65_536] {
            for offset in 0..extent {
                let normalized = absolute_pixel(offset, 0, extent).unwrap();
                assert_eq!(
                    i64::from(normalized) * i64::from(extent) / 65_536,
                    i64::from(offset)
                );
            }
        }
        assert!(absolute_pixel(-1921, -1920, 4480).is_err());
        assert!(absolute_pixel(2560, -1920, 4480).is_err());
        assert!(absolute_pixel(0, 0, 0).is_err());
    }

    #[test]
    fn one_tagged_move_and_one_pair_only() {
        let backend = input();
        backend.move_mouse(POINT).unwrap();
        backend
            .paired_mouse_click(POINT, MkMouseButton::Left)
            .unwrap()
            .unwrap();
        assert!(backend.tap(POINT, MkMouseButton::Left).is_err());
        assert!(backend.move_mouse(POINT).is_err());
        let batches = backend.backend.sink.batches.lock().unwrap();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].len(), 1);
        assert_eq!(batches[1].len(), 2);
        let flags: Vec<_> = batches
            .iter()
            .flatten()
            .map(|event| {
                let RawInputEvent::Mouse { flags, extra, .. } = event else {
                    panic!("expected mouse event")
                };
                assert_eq!(*extra, MKMACRO_EXTRA_INFO);
                *flags
            })
            .collect();
        assert_eq!(
            flags,
            [
                MOUSEEVENTF_MOVE_ | MOUSEEVENTF_ABSOLUTE_ | MOUSEEVENTF_VIRTUALDESK_,
                MOUSEEVENTF_LEFTDOWN_,
                MOUSEEVENTF_LEFTUP_
            ]
        );
    }

    #[test]
    fn stale_or_stopped_before_send_produces_no_events() {
        for mode in 0..3 {
            let mut backend = input();
            match mode {
                0 => backend.current = Arc::new(|| false),
                1 => backend.allows = Box::new(|_| false),
                _ => {
                    let control = backend.control.clone();
                    backend.allows = Box::new(move |_| {
                        control.stop();
                        true
                    });
                }
            }
            assert!(backend.move_mouse(POINT).is_err());
            assert!(backend.backend.sink.batches.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn move_requires_exact_readback_and_live_hit_after_send() {
        for drift in [false, true] {
            let mut backend = input();
            if drift {
                backend.cursor = Box::new(|| Ok(MkPoint::default()));
            } else {
                let first = AtomicBool::new(true);
                backend.allows = Box::new(move |_| first.swap(false, SeqCst));
            }
            assert!(backend.move_mouse(POINT).is_err());
            assert!(backend.tap(POINT, MkMouseButton::Left).is_err());
            assert_eq!(backend.backend.sink.batches.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn click_requires_preceding_point_and_fresh_authority() {
        assert!(input().tap(POINT, MkMouseButton::Left).is_err());
        for mode in 0..6 {
            let mut backend = input();
            backend.move_mouse(POINT).unwrap();
            let mut button = MkMouseButton::Left;
            let mut point = POINT;
            match mode {
                0 => backend.current = Arc::new(|| false),
                1 => backend.control.stop(),
                2 => backend.cursor = Box::new(|| Ok(MkPoint::default())),
                3 => backend.allows = Box::new(|_| false),
                4 => point.x += 1,
                _ => button = MkMouseButton::Right,
            }
            assert!(backend.paired_mouse_click(point, button).unwrap().is_err());
            assert_eq!(backend.backend.sink.batches.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn partial_click_releases_owned_down_even_after_stop() {
        let mut backend = input();
        backend.backend.sink.stop_after_down = Some(backend.control.clone());
        backend.move_mouse(POINT).unwrap();
        assert_eq!(
            backend.tap(POINT, MkMouseButton::Left).unwrap_err().kind,
            DiagnosticKind::InputRejected
        );
        assert!(backend.control.is_stopped());
        let batches = backend.backend.sink.batches.lock().unwrap();
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[2], [batches[1][1]]);
    }
}
