use super::*;

#[cfg(windows)]
pub(super) fn system_key_down(vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: the caller supplies a virtual-key code in the Windows key range.
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

#[cfg(not(windows))]
pub(super) fn system_key_down(_: u16) -> bool {
    true
}

/// Match the authored keys themselves. A raw VK alias must not grant the
/// editor the same authority as an explicitly reviewed navigation key.
pub(crate) fn shift_navigation(keys: &[MkKey]) -> Option<&MkKey> {
    match keys {
        [
            MkKey::Shift,
            key @ (MkKey::Left | MkKey::Right | MkKey::Home | MkKey::End | MkKey::Up | MkKey::Down),
        ] => Some(key),
        _ => None,
    }
}

impl<S: InputSink> CheckedKeyboardInput<S> {
    pub(super) fn checked_shift_navigation(&self, keys: &[MkKey]) -> ExecResult {
        let Some(key) = shift_navigation(keys) else {
            return unsupported_checked_input();
        };
        let Some(vk) = checked_tap_key(key) else {
            return unsupported_checked_input();
        };
        let events = [
            keyboard_event(&MkKey::Shift, false)?,
            keyboard_event(key, false)?,
            keyboard_event(key, true)?,
            keyboard_event(&MkKey::Shift, true)?,
        ];
        // Shift could activate an inclusive shortcut on any already held
        // primary. Scan only for chords, then resample modifiers and target key.
        self.check_submission_with(|| {
            !(1..=0xfe).any(self.chord_key_down) && (self.keys_clear)(Some(vk))
        })?;
        let sent = self
            .backend
            .sink
            .send(&events)
            .map_err(|e| rejected(4, 0, e))?;
        if sent == events.len() {
            return Ok(());
        }

        // Only prefix 2 still owns the navigation key. All nonempty partial
        // prefixes own Shift. An intervening stop must not strand either key.
        let mut failed = Vec::new();
        for (owned, index, name) in [
            (sent == 2, 2, "navigation key"),
            ((1..=3).contains(&sent), 3, "Shift"),
        ] {
            if owned && !matches!(self.backend.sink.send(&events[index..=index]), Ok(1)) {
                failed.push(name);
            }
        }
        if failed.is_empty() {
            return Err(rejected(
                4,
                sent,
                "the operating system rejected Shift navigation",
            ));
        }
        let keys = failed.join(" and ");
        Err(rejected(
            4,
            sent,
            format!(
                "cleanup failed to release {keys}. Release the affected keys before continuing."
            ),
        )
        .context("unreleased_keys", keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkmacro::RunControl;
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    };

    struct Sink {
        calls: Mutex<Vec<Vec<RawInputEvent>>>,
        prefix: usize,
        fail_release: Option<usize>,
        control: Arc<RunControl>,
    }

    impl InputSink for Sink {
        fn send(&self, events: &[RawInputEvent]) -> Result<usize, String> {
            let mut calls = self.calls.lock().unwrap();
            calls.push(events.to_vec());
            if calls.len() == 1 {
                if self.prefix != 4 {
                    self.control.stop();
                }
                return Ok(self.prefix);
            }
            if self.fail_release == Some(calls.len()) {
                return if calls.len() == 2 {
                    Ok(0)
                } else {
                    Err("fixture release failure".into())
                };
            }
            Ok(events.len())
        }
    }

    fn fixture(prefix: usize) -> CheckedKeyboardInput<Sink> {
        let control = Arc::new(RunControl::default());
        control.reset();
        let sink = Sink {
            calls: Mutex::new(Vec::new()),
            prefix,
            fail_release: None,
            control: control.clone(),
        };
        CheckedKeyboardInput::with_test_sink(sink, Arc::new(|| true), control)
    }

    fn submit(input: &CheckedKeyboardInput<Sink>) -> ExecResult {
        input.paired_hotkey(&[MkKey::Shift, MkKey::Left]).unwrap()
    }

    #[test]
    fn all_prefixes_release_only_unmatched_keys_in_reverse_even_after_stop() {
        let events = [
            keyboard_event(&MkKey::Shift, false).unwrap(),
            keyboard_event(&MkKey::Left, false).unwrap(),
            keyboard_event(&MkKey::Left, true).unwrap(),
            keyboard_event(&MkKey::Shift, true).unwrap(),
        ];
        for prefix in 0..=4 {
            let input = fixture(prefix);
            assert_eq!(submit(&input).is_ok(), prefix == 4);
            let calls = input.backend.sink.calls.lock().unwrap();
            let mut expected = vec![events.to_vec()];
            match prefix {
                1 | 3 => expected.push(vec![events[3]]),
                2 => expected.extend([vec![events[2]], vec![events[3]]]),
                _ => {}
            }
            assert_eq!(*calls, expected);
        }
    }

    #[test]
    fn cleanup_failures_are_explicit_and_never_skip_shift_release() {
        for (failed, key) in [(2, "navigation key"), (3, "Shift")] {
            let mut input = fixture(2);
            input.backend.sink.fail_release = Some(failed);
            let error = submit(&input).unwrap_err();
            assert_eq!(error.kind, DiagnosticKind::InputRejected);
            assert_eq!(error.context["unreleased_keys"], key);
            let calls = input.backend.sink.calls.lock().unwrap();
            assert_eq!(calls.len(), 3);
            assert_eq!(calls[2], [keyboard_event(&MkKey::Shift, true).unwrap()]);
        }
    }

    #[test]
    fn unrelated_held_primary_blocks_shift_but_does_not_change_singleton_checks() {
        let mut input = fixture(4);
        input.chord_key_down = |vk| vk == 0x41;
        assert_eq!(
            submit(&input).unwrap_err().kind,
            DiagnosticKind::InputRejected
        );
        assert!(input.backend.sink.calls.lock().unwrap().is_empty());
        input.backend.sink.prefix = 2;
        input.paired_key_press(&MkKey::Left).unwrap().unwrap();
        assert_eq!(input.backend.sink.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn held_keys_stop_and_target_drift_prevent_any_chord() {
        for mode in 0..4 {
            let mut input = fixture(4);
            let control = input.control.clone();
            match mode {
                0 => input.keys_clear = |key| key != Some(0x25),
                1 => input.current = Arc::new(|| false),
                2 => {
                    input.current = Arc::new(move || {
                        control.stop();
                        true
                    })
                }
                _ => {
                    let first = AtomicBool::new(true);
                    input.current = Arc::new(move || {
                        control.pause();
                        control.resume();
                        first.swap(false, Ordering::SeqCst)
                    });
                }
            }
            assert!(submit(&input).is_err());
            assert!(input.backend.sink.calls.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn checked_sink_refuses_unsupported_chords_without_split_fallback() {
        let input = fixture(4);
        for keys in [
            vec![MkKey::Control, MkKey::Left],
            vec![MkKey::Shift, MkKey::Alt, MkKey::End],
            vec![MkKey::Shift, MkKey::Character("A".into())],
            vec![
                MkKey::Shift,
                MkKey::RawVirtualKey {
                    vk: 0x25,
                    scan_code: 0,
                    extended: true,
                },
            ],
        ] {
            assert!(input.paired_hotkey(&keys).unwrap().is_err());
        }
        assert!(input.backend.sink.calls.lock().unwrap().is_empty());
    }
}
