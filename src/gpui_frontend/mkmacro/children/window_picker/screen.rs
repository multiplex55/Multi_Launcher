use super::*;

#[derive(Clone, Copy, Default)]
struct Keys {
    left: bool,
    escape: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Select,
    Cancel,
}

impl Keys {
    fn observe(&mut self, current: Self, allow_select: bool) -> Option<Edge> {
        let edge = if current.escape && !self.escape {
            Some(Edge::Cancel)
        } else if allow_select && current.left && !self.left {
            Some(Edge::Select)
        } else {
            None
        };
        *self = current;
        edge
    }

    fn read() -> Self {
        let (left, escape) = position_picker::pointer_and_escape_buttons();
        Self { left, escape }
    }
}

#[derive(Clone)]
struct Attempt {
    token: Arc<()>,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: NativeWindow,
}

pub(super) struct ScreenPick {
    attempt: Attempt,
    keys: Keys,
    pending_lookup: Option<ForegroundIdentity>,
}

enum Poll {
    Wait,
    Stop,
    Cancel,
    Select(ForegroundIdentity),
}

impl Picker {
    pub(super) fn arm_screen_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cfg!(windows) {
            self.error = Some("Direct screen picking is available only on Windows".into());
            cx.notify();
            return;
        }
        let Some(native) = checked_native_window(window).ok().flatten() else {
            return;
        };
        let attempt = Attempt {
            token: Arc::new(()),
            mount: self.window_mount.clone(),
            host: self.host,
            native,
        };
        self.phase = Phase::ScreenPick(ScreenPick {
            attempt: attempt.clone(),
            keys: Keys::read(),
            pending_lookup: None,
        });
        self.error = None;
        self.focus_index = None;
        self.focus.focus(window, cx);
        cx.notify();
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let poll = view
                    .update(cx, |view, cx| view.poll_screen_pick(&attempt, cx))
                    .unwrap_or(Poll::Stop);
                match poll {
                    Poll::Wait => continue,
                    Poll::Stop => break,
                    Poll::Cancel => {
                        cx.update(|app| {
                            let _ = attempt.host.update(app, |_, window, app| {
                                let _ = view.update(app, |view, cx| {
                                    if view.screen_pick_current(&attempt, cx)
                                        && checked_native_window(window).ok().flatten()
                                            == Some(attempt.native)
                                    {
                                        view.finish(None, window, cx);
                                    }
                                });
                            });
                        });
                        break;
                    }
                    Poll::Select(target) => {
                        let attempt = attempt.clone();
                        let view = view.clone();
                        cx.spawn(async move |cx| {
                            let result = cx
                                .background_executor()
                                .spawn(async move { selected_candidate(target) })
                                .await;
                            cx.update(|app| {
                                let _ = attempt.host.update(app, |_, window, app| {
                                    let _ = view.update(app, |view, cx| {
                                        view.finish_screen_lookup(
                                            &attempt, target, result, window, cx,
                                        );
                                    });
                                });
                            });
                        })
                        .detach();
                    }
                }
            }
        })
        .detach();
    }

    fn screen_pick_current(&self, attempt: &Attempt, cx: &Context<Self>) -> bool {
        let Phase::ScreenPick(screen) = &self.phase else {
            return false;
        };
        Arc::ptr_eq(&screen.attempt.token, &attempt.token)
            && !self.transition
            && self.host.window_id() == attempt.host.window_id()
            && self.window_mount.is_current()
            && attempt.mount.matches(&self.window_mount)
            && native_window_is_valid(attempt.native)
            && self.parent_current(cx.entity_id(), cx)
    }

    fn poll_screen_pick(&mut self, attempt: &Attempt, cx: &mut Context<Self>) -> Poll {
        if !self.screen_pick_current(attempt, cx) {
            return Poll::Stop;
        }
        let Phase::ScreenPick(screen) = &mut self.phase else {
            return Poll::Stop;
        };
        match screen
            .keys
            .observe(Keys::read(), screen.pending_lookup.is_none())
        {
            None => Poll::Wait,
            Some(Edge::Cancel) => Poll::Cancel,
            Some(Edge::Select) => {
                let target = position_picker::pointer_sample().and_then(|(_, root)| {
                    if root == attempt.native.identity.hwnd {
                        return Ok(None);
                    }
                    pointed_identity(root)
                        .map(Some)
                        .ok_or_else(pointed_window_disappeared)
                });
                match target {
                    Ok(None) => Poll::Wait,
                    Ok(Some(target)) => {
                        screen.pending_lookup = Some(target);
                        Poll::Select(target)
                    }
                    Err(error) => {
                        self.error = Some(error);
                        cx.notify();
                        Poll::Wait
                    }
                }
            }
        }
    }

    fn finish_screen_lookup(
        &mut self,
        attempt: &Attempt,
        target: ForegroundIdentity,
        result: Result<WindowCandidate, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.screen_pick_current(attempt, cx)
            || checked_native_window(window).ok().flatten() != Some(attempt.native)
        {
            return;
        }
        let Phase::ScreenPick(screen) = &mut self.phase else {
            return;
        };
        if screen.pending_lookup != Some(target) {
            return;
        }
        // Honor an Escape edge pressed after the last poll and before this result's delivery.
        if screen.keys.observe(Keys::read(), false) == Some(Edge::Cancel) {
            self.finish(None, window, cx);
            return;
        }
        screen.pending_lookup = None;
        match result {
            Ok(candidate) if pointed_identity(target.hwnd) == Some(target) => {
                self.preview_candidate(candidate, window, cx);
            }
            result => {
                self.error = Some(result.err().unwrap_or_else(pointed_window_disappeared));
                cx.notify();
            }
        }
    }

    pub(super) fn screen_pick_view(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("mkmacro-picker-screen")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .gap_2()
            .child(Label::new("Pick From Screen").id("mkmacro-picker-screen-heading"))
            .child(
                Label::new("Move the pointer over a window. Click to select it. Esc cancels.")
                    .id("mkmacro-picker-screen-instructions"),
            )
            .child(div().flex_1())
            .child(self.footer(cx).child(self.button(
                "back-screen",
                "Back",
                true,
                cx,
                |view, window, cx| {
                    view.phase = Phase::List;
                    view.error = None;
                    view.input[0].focus_handle(cx).focus(window, cx);
                    cx.notify();
                },
            )))
            .into_any_element()
    }
}

#[cfg(windows)]
pub(in crate::gpui_frontend::mkmacro::children) fn pointed_identity(
    root: usize,
) -> Option<ForegroundIdentity> {
    native_identity(windows::Win32::Foundation::HWND(
        root as *mut std::ffi::c_void,
    ))
}

#[cfg(not(windows))]
pub(in crate::gpui_frontend::mkmacro::children) fn pointed_identity(
    _: usize,
) -> Option<ForegroundIdentity> {
    None
}

fn pointed_window_disappeared() -> String {
    "The pointed window disappeared; move the pointer and retry".into()
}

pub(in crate::gpui_frontend::mkmacro::children) fn selected_candidate(
    identity: ForegroundIdentity,
) -> Result<WindowCandidate, String> {
    use multi_launcher::multi_manager::win::{
        window_class_name, window_executable, window_process_path, window_title,
    };
    let root = identity.hwnd;
    let verify = || {
        (pointed_identity(root) == Some(identity))
            .then_some(())
            .ok_or_else(pointed_window_disappeared)
    };
    verify()?;
    let candidate = WindowCandidate {
        handle: root,
        title: window_title(root).ok_or("Could not read the selected window title")?,
        executable: window_executable(root).ok_or("Could not read the selected executable")?,
        class_name: window_class_name(root).ok_or("Could not read the selected window class")?,
        process_path: window_process_path(root)
            .ok_or("Could not read the selected process path")?,
    };
    verify()?;
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::{Edge, Keys};

    #[test]
    fn mkmacro_screen_window_picker_ignores_opening_held_click_and_prefers_escape() {
        let mut keys = Keys {
            left: true,
            escape: false,
        };
        assert_eq!(
            keys.observe(
                Keys {
                    left: true,
                    escape: false
                },
                true
            ),
            None
        );
        assert_eq!(keys.observe(Keys::default(), true), None);
        assert_eq!(
            keys.observe(
                Keys {
                    left: true,
                    escape: false
                },
                true
            ),
            Some(Edge::Select)
        );
        assert_eq!(keys.observe(Keys::default(), true), None);
        assert_eq!(
            keys.observe(
                Keys {
                    left: true,
                    escape: true
                },
                true
            ),
            Some(Edge::Cancel)
        );
        assert_eq!(
            keys.observe(
                Keys {
                    left: true,
                    escape: true
                },
                true
            ),
            None
        );
    }
    #[test]
    fn mkmacro_screen_window_picker_pending_lookup_still_admits_escape() {
        let mut keys = Keys::default();
        assert_eq!(
            keys.observe(
                Keys {
                    left: true,
                    escape: false
                },
                false
            ),
            None
        );
        assert_eq!(
            keys.observe(
                Keys {
                    left: true,
                    escape: true
                },
                false
            ),
            Some(Edge::Cancel)
        );
        assert_eq!(
            keys.observe(
                Keys {
                    left: true,
                    escape: true
                },
                true
            ),
            None
        );
    }
}
