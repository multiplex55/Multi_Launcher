use super::*;
use action_draft::{CLICK_X, CLICK_Y, ClickTarget, DragEndpoint};
use multi_launcher::mkmacro::MkPoint;

#[derive(Clone, Copy, Default)]
struct Keys {
    left: bool,
    enter: bool,
    escape: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PositionAction {
    Confirm,
    ConfirmClick,
    Cancel,
}

impl Keys {
    fn observe(&mut self, current: Self) -> Option<PositionAction> {
        let action = if current.escape && !self.escape {
            Some(PositionAction::Cancel)
        } else if current.enter && !self.enter {
            Some(PositionAction::Confirm)
        } else if current.left && !self.left {
            Some(PositionAction::ConfirmClick)
        } else {
            None
        };
        *self = current;
        action
    }
}

#[derive(Clone, Copy)]
enum CoordinateSpace {
    Screen,
    ActiveWindow(NativeWindow),
}

#[derive(Clone, Copy)]
pub(super) enum PositionSlot {
    Click,
    Move,
    Drag(DragEndpoint),
}

impl PositionSlot {
    pub(super) fn fields_start(self) -> usize {
        match self {
            Self::Click | Self::Move => 0,
            Self::Drag(endpoint) => endpoint.fields_start(),
        }
    }

    pub(super) fn target(self, payload: &action_draft::Payload) -> Option<ClickTarget> {
        use action_draft::Payload;
        match (self, payload) {
            (Self::Click, Payload::MouseClick { draft, .. }) => Some(draft.target()),
            (Self::Move, Payload::MouseMove(draft)) => Some(draft.target()),
            (Self::Drag(endpoint), Payload::MouseDrag(draft)) => Some(draft.target(endpoint)),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Click => "Pick Click Position",
            Self::Move => "Pick Move Position",
            Self::Drag(DragEndpoint::Start) => "Pick Start Position",
            Self::Drag(DragEndpoint::Destination) => "Pick Destination Position",
        }
    }
}

pub(super) struct PositionPicker {
    token: Arc<()>,
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    host: AnyWindowHandle,
    native: NativeWindow,
    slot: PositionSlot,
    target: ClickTarget,
    space: CoordinateSpace,
    x_y: [Entity<InputState>; 2],
    authored: [String; 2],
    keys: Keys,
}

impl PositionPicker {
    fn endpoint_is_current(&self, pane: &Pane, cx: &App) -> bool {
        let Some(Editor {
            payload, fields, ..
        }) = &pane.editor
        else {
            return false;
        };
        let offset = self.slot.fields_start();
        self.slot.target(payload) == Some(self.target)
            && [CLICK_X, CLICK_Y]
                .into_iter()
                .zip(&self.x_y)
                .zip(&self.authored)
                .all(|((index, issued), expected)| {
                    fields.get(offset + index) == Some(issued)
                        && issued.read(cx).value().as_str() == expected.as_str()
                        && !issued.read(cx).has_active_composition()
                })
    }

    fn current(&self, pane: &Pane, window: &mut Window, cx: &mut Context<Pane>) -> bool {
        self.mount.is_current()
            && self.mount.matches(&pane.mount)
            && self.receipt == pane.receipt
            && pane.in_host(window)
            && pane.host.window_id() == self.host.window_id()
            && pane.field_host == self.host.window_id()
            && pane.native_host == Some(self.native)
            && native_window_is_valid(self.native)
            && pane.interactive(cx)
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && pane.manager.upgrade().is_some_and(|manager| {
                manager
                    .read(cx)
                    .action_editor
                    .as_ref()
                    .is_some_and(|editor| editor.entity_id() == cx.entity_id())
            })
            && self.endpoint_is_current(pane, cx)
    }
}

impl Pane {
    fn start_position_picker(
        &mut self,
        slot: PositionSlot,
        target: ClickTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.position_picker.is_some()
            || !self.interactive(cx)
            || !self.in_host(window)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(native) = self
            .native_host
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return;
        };
        let space = match target {
            ClickTarget::Screen => CoordinateSpace::Screen,
            ClickTarget::ActiveWindow => CoordinateSpace::ActiveWindow(native),
            _ => return,
        };
        let Some(Editor {
            payload, fields, ..
        }) = &self.editor
        else {
            return;
        };
        if slot.target(payload) != Some(target) {
            return;
        }
        let start = slot.fields_start();
        let x_y = [
            fields[start + CLICK_X].clone(),
            fields[start + CLICK_Y].clone(),
        ];
        let authored = x_y
            .each_ref()
            .map(|field| field.read(cx).value().to_string());
        let token = Arc::new(());
        let picker = PositionPicker {
            token: token.clone(),
            mount: self.mount.clone(),
            receipt: self.receipt,
            host: self.host,
            native,
            slot,
            target,
            space,
            x_y,
            authored,
            keys: key_state(),
        };
        if !picker.current(self, window, cx) {
            return;
        }
        self.position_picker = Some(picker);
        if let Some(editor) = self.editor.as_mut() {
            editor.error = None;
        }
        self.focus.focus(window, cx);
        cx.notify();

        let host = self.host;
        cx.spawn(async move |pane, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let Some(view) = pane.upgrade() else {
                    return;
                };
                match update_kit_window_content(host, &view, cx, |pane, window, cx| {
                    pane.poll_position_picker(&token, window, cx)
                }) {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(_) => {
                        let _ = pane.update(cx, |pane, cx| pane.clear_position_picker(&token, cx));
                        return;
                    }
                }
            }
        })
        .detach();
    }

    fn clear_position_picker(&mut self, token: &Arc<()>, cx: &mut Context<Self>) {
        if self
            .position_picker
            .as_ref()
            .is_some_and(|picker| Arc::ptr_eq(&picker.token, token))
        {
            self.position_picker = None;
            cx.notify();
        }
    }

    fn poll_position_picker(
        &mut self,
        token: &Arc<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(picker) = self
            .position_picker
            .as_ref()
            .filter(|picker| Arc::ptr_eq(&picker.token, token))
        else {
            return false;
        };
        if !picker.current(self, window, cx) {
            self.clear_position_picker(token, cx);
            return false;
        }
        let Some(picker) = self.position_picker.as_mut() else {
            return false;
        };
        match picker.keys.observe(key_state()) {
            None => true,
            Some(PositionAction::ConfirmClick) => {
                let sample = pointer_sample();
                if sample
                    .as_ref()
                    .is_ok_and(|(_, owner)| *owner == picker.native.identity.hwnd)
                {
                    // The host's GPUI mouse event owns every local click, including its chrome.
                    return true;
                }
                self.finish_position_picker(window, cx, |picker| {
                    sample.and_then(|(screen, _)| match picker.space {
                        CoordinateSpace::Screen => Ok(screen),
                        CoordinateSpace::ActiveWindow(_) => {
                            Err("The active window changed during position capture.".into())
                        }
                    })
                });
                false
            }
            Some(action) => {
                self.finish_position_picker(window, cx, |picker| {
                    keyboard_position(action, picker.space)
                });
                false
            }
        }
    }

    fn finish_position_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        capture: impl FnOnce(&PositionPicker) -> Result<MkPoint, String>,
    ) -> bool {
        let Some(picker) = self.position_picker.take() else {
            return false;
        };
        if !picker.current(self, window, cx) {
            cx.notify();
            return false;
        }
        let result = capture(&picker);
        if let Some(editor) = self.editor.as_mut() {
            match result {
                Ok(point) => {
                    for (field, coordinate) in picker.x_y.iter().zip([point.x, point.y]) {
                        field.update(cx, |input, cx| {
                            input.set_value(coordinate.to_string(), window, cx)
                        });
                    }
                    editor.error = None;
                }
                Err(error) => editor.error = Some(error),
            }
        }
        cx.notify();
        true
    }

    pub(super) fn position_picker_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.position_picker.is_none()
            || event.keystroke.modifiers != Modifiers::default()
            || !self.owns_focus(window, cx)
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let action = match event.keystroke.key.as_str() {
            "enter" => PositionAction::Confirm,
            "escape" => PositionAction::Cancel,
            _ => return false,
        };
        if !event.is_held {
            return self.finish_position_picker(window, cx, |picker| {
                keyboard_position(action, picker.space)
            });
        }
        let current = self
            .position_picker
            .as_ref()
            .is_some_and(|picker| picker.current(self, window, cx));
        if !current {
            self.position_picker.take();
            cx.notify();
        }
        current
    }

    pub(super) fn position_picker_mouse(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.button != MouseButton::Left {
            return false;
        }
        if self
            .rehost_button_bounds
            .get()
            .is_some_and(|bounds| bounds.contains(&event.position))
        {
            self.retire_position_picker(cx);
            return false;
        }
        let scale = window.scale_factor();
        self.finish_position_picker(window, cx, |picker| {
            let client = MkPoint {
                x: (f32::from(event.position.x) * scale).round() as i32,
                y: (f32::from(event.position.y) * scale).round() as i32,
            };
            let screen = client_origin(picker.native)
                .and_then(|origin| {
                    Some(MkPoint {
                        x: origin.x.checked_add(client.x)?,
                        y: origin.y.checked_add(client.y)?,
                    })
                })
                .ok_or_else(|| "Could not determine the pointer's screen position.".to_owned())?;
            resolve_position(screen, picker.space)
        })
    }

    pub(super) fn retire_position_picker(&mut self, cx: &mut Context<Self>) {
        if self.position_picker.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn render_position_picker_button(
        &self,
        slot: PositionSlot,
        target: ClickTarget,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount.clone();
        Button::new(slot.label())
            .small()
            .h(px(28.0))
            .label("Pick Position")
            .accessibility_label(slot.label())
            .disabled(!enabled || self.position_picker.is_some() || !cfg!(windows))
            .on_click(cx.listener(move |pane, _, window, cx| {
                if mount.is_current() && mount.matches(&pane.mount) {
                    pane.start_position_picker(slot, target, window, cx);
                }
            }))
            .into_any_element()
    }
}

fn checked_offset(screen: MkPoint, origin: MkPoint) -> Option<MkPoint> {
    Some(MkPoint {
        x: screen.x.checked_sub(origin.x)?,
        y: screen.y.checked_sub(origin.y)?,
    })
}

#[cfg(windows)]
fn key_state() -> Keys {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VIRTUAL_KEY, VK_ESCAPE, VK_LBUTTON, VK_RETURN,
    };
    let down = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 };
    Keys {
        left: down(VK_LBUTTON),
        enter: down(VK_RETURN),
        escape: down(VK_ESCAPE),
    }
}

#[cfg(not(windows))]
fn key_state() -> Keys {
    Keys::default()
}

pub(super) fn pointer_and_escape_buttons() -> (bool, bool) {
    let keys = key_state();
    (keys.left, keys.escape)
}

fn keyboard_position(action: PositionAction, space: CoordinateSpace) -> Result<MkPoint, String> {
    if action == PositionAction::Cancel {
        return Err("Position capture cancelled.".into());
    }
    let (screen, _) = pointer_sample()?;
    resolve_position(screen, space)
}

#[cfg(windows)]
pub(super) fn pointer_sample() -> Result<(MkPoint, usize), String> {
    use windows::Win32::{
        Foundation::POINT,
        UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetCursorPos, WindowFromPoint},
    };
    let mut cursor = POINT::default();
    unsafe { GetCursorPos(&mut cursor) }
        .map_err(|error| format!("Could not read the pointer position: {error}"))?;
    let owner = unsafe { GetAncestor(WindowFromPoint(cursor), GA_ROOT) };
    Ok((
        MkPoint {
            x: cursor.x,
            y: cursor.y,
        },
        owner.0 as usize,
    ))
}

#[cfg(not(windows))]
pub(super) fn pointer_sample() -> Result<(MkPoint, usize), String> {
    Err("Position capture is available only on Windows.".into())
}

#[cfg(windows)]
fn client_origin(native: NativeWindow) -> Option<MkPoint> {
    use windows::Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::ClientToScreen,
    };
    let mut origin = POINT::default();
    let hwnd = HWND(native.identity.hwnd as *mut core::ffi::c_void);
    if native_window_is_valid(native) && unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        Some(MkPoint {
            x: origin.x,
            y: origin.y,
        })
    } else {
        None
    }
}

#[cfg(not(windows))]
fn client_origin(_: NativeWindow) -> Option<MkPoint> {
    None
}

fn resolve_position(screen: MkPoint, space: CoordinateSpace) -> Result<MkPoint, String> {
    let CoordinateSpace::ActiveWindow(native) = space else {
        return Ok(screen);
    };
    let active =
        || native_window_is_valid(native) && current_foreground_identity() == Some(native.identity);
    if !active() {
        return Err("The active window changed during position capture.".into());
    }
    let origin = client_origin(native)
        .ok_or_else(|| "Could not determine the active window's client origin.".to_owned())?;
    if !active() {
        return Err("The active window changed during position capture.".into());
    }
    checked_offset(screen, origin)
        .ok_or_else(|| "The pointer is outside the supported coordinate range.".into())
}

#[cfg(test)]
mod tests {
    use super::{Keys, MkPoint, PositionAction, checked_offset};

    #[test]
    fn position_slots_reject_same_offset_from_a_different_action() {
        use super::super::action_draft::{Kind, Payload};
        use super::{ClickTarget, DragEndpoint, PositionSlot};

        let click = Payload::from_action(Kind::MouseClick.default_action()).unwrap();
        let move_action = Payload::from_action(Kind::MouseMove.default_action()).unwrap();
        let drag = Payload::from_action(Kind::MouseDrag.default_action()).unwrap();
        assert_eq!(
            PositionSlot::Click.target(&click),
            Some(ClickTarget::Screen)
        );
        assert_eq!(
            PositionSlot::Move.target(&move_action),
            Some(ClickTarget::Screen)
        );
        assert_eq!(PositionSlot::Click.target(&move_action), None);
        assert_eq!(PositionSlot::Move.target(&click), None);
        let start = PositionSlot::Drag(DragEndpoint::Start);
        let destination = PositionSlot::Drag(DragEndpoint::Destination);
        assert_eq!(start.target(&drag), Some(ClickTarget::Screen));
        assert_eq!(destination.target(&drag), Some(ClickTarget::Screen));
        assert_ne!(start.fields_start(), destination.fields_start());
        assert_eq!(start.target(&click), None);
        assert_eq!(PositionSlot::Move.target(&drag), None);
    }

    #[test]
    fn drag_position_ignores_opening_input_until_release_and_prioritizes_escape() {
        let mut previous = Keys {
            left: true,
            enter: true,
            escape: false,
        };
        assert_eq!(previous.observe(previous), None);
        assert_eq!(previous.observe(Keys::default()), None);
        assert_eq!(
            previous.observe(Keys {
                left: true,
                enter: true,
                escape: true
            }),
            Some(PositionAction::Cancel)
        );
        assert_eq!(previous.observe(previous), None);
        assert_eq!(previous.observe(Keys::default()), None);
        assert_eq!(
            previous.observe(Keys {
                left: true,
                ..Keys::default()
            }),
            Some(PositionAction::ConfirmClick)
        );
    }

    #[test]
    fn drag_position_keeps_negative_screen_and_checks_client_subtraction() {
        assert_eq!(
            checked_offset(MkPoint { x: -80, y: 25 }, MkPoint { x: -50, y: 100 }),
            Some(MkPoint { x: -30, y: -75 })
        );
        assert_eq!(
            checked_offset(MkPoint { x: i32::MAX, y: 0 }, MkPoint { x: -1, y: 0 }),
            None
        );
    }
}
