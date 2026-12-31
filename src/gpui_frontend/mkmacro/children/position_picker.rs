use super::*;
use action_draft::{
    CLICK_CLASS, CLICK_PROCESS, CLICK_REGEX, CLICK_TITLE, CLICK_X, CLICK_Y, ClickTarget,
    DragEndpoint,
};
use multi_launcher::mkmacro::{
    MkPoint, MkWindowMatcher,
    windows::{WindowCandidate, candidate_matches},
};
use window_picker::{pointed_identity, selected_candidate};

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

    fn observe_for_picker(&mut self, current: Self, pending_match: bool) -> Option<PositionAction> {
        self.observe(current)
            .filter(|action| !pending_match || *action == PositionAction::Cancel)
    }
}

#[derive(Clone, Copy)]
enum CoordinateSpace {
    Screen,
    ActiveWindow(NativeWindow),
    MatchedWindow,
}

#[derive(Clone, Copy)]
pub(super) enum PositionSlot {
    Click,
    Pixel,
    PixelFindColor,
    PixelCheckColor,
    Move,
    Drag(DragEndpoint),
    SetVariablePoint,
}

impl PositionSlot {
    pub(super) fn fields_start(self) -> usize {
        match self {
            Self::Click | Self::Pixel | Self::PixelFindColor | Self::PixelCheckColor | Self::Move | Self::SetVariablePoint => 0,
            Self::Drag(endpoint) => endpoint.fields_start(),
        }
    }

    fn coordinate_indices(self) -> [usize; 2] {
        match self {
            Self::PixelFindColor => [10, 10],
            Self::PixelCheckColor => [7, 7],
            Self::SetVariablePoint => [
                action_draft::VARIABLE_POINT_X_FIELD,
                action_draft::VARIABLE_POINT_Y_FIELD,
            ],
            _ => [CLICK_X, CLICK_Y].map(|index| self.fields_start() + index),
        }
    }

    pub(super) fn target(self, payload: &action_draft::Payload) -> Option<ClickTarget> {
        use action_draft::Payload;
        match (self, payload) {
            (Self::Click, Payload::MouseClick { draft, .. }) => Some(draft.target()),
            (Self::Pixel, Payload::PixelCheck(draft)) => Some(draft.target()),
            (Self::PixelFindColor, Payload::PixelFind(_))
            | (Self::PixelCheckColor, Payload::PixelCheck(_)) => Some(ClickTarget::Screen),
            (Self::Move, Payload::MouseMove(draft)) => Some(draft.target()),
            (Self::Drag(endpoint), Payload::MouseDrag(draft)) => Some(draft.target(endpoint)),
            (
                Self::SetVariablePoint,
                Payload::SetVariable {
                    value: MkValue::Point(_),
                    ..
                },
            ) => Some(ClickTarget::Screen),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Click => "Pick Click Position",
            Self::Pixel => "Pick Pixel Position",
            Self::PixelFindColor | Self::PixelCheckColor => "Pick Pixel Color",
            Self::Move => "Pick Move Position",
            Self::Drag(DragEndpoint::Start) => "Pick Start Position",
            Self::Drag(DragEndpoint::Destination) => "Pick Destination Position",
            Self::SetVariablePoint => "Pick Variable Point Position",
        }
    }
}

struct MatcherReceipt {
    fields: [Entity<InputState>; 4],
    authored: [String; 4],
    matcher: MkWindowMatcher,
}

const MATCHER_FIELDS: [usize; 4] = [CLICK_PROCESS, CLICK_TITLE, CLICK_REGEX, CLICK_CLASS];

enum Capture {
    WaitForMatch,
    Ready(Result<MkPoint, String>),
    Match { screen: MkPoint, owner: usize },
}

pub(super) struct PositionPicker {
    token: Arc<()>,
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    draft: EntityId,
    host: AnyWindowHandle,
    native: NativeWindow,
    slot: PositionSlot,
    condition: Option<condition::VisualTarget>,
    pixel_color_target: Option<ClickTarget>,
    target: ClickTarget,
    space: CoordinateSpace,
    x_y: [Entity<InputState>; 2],
    authored: [String; 2],
    matcher: Option<MatcherReceipt>,
    pending_match: bool,
    keys: Keys,
}

impl PositionPicker {
    fn endpoint_is_current(&self, pane: &Pane, cx: &App) -> bool {
        if let Some(target) = &self.condition {
            return target.picker_fields(pane, cx).is_some_and(|fields| {
                pane.editor.as_ref().is_some_and(|editor| editor.comment.entity_id() == self.draft)
                    && fields.first() == self.x_y.first()
                    && (target.kind() == condition::VisualPickerKind::Color
                        || fields.get(1) == self.x_y.get(1))
            });
        }
        let Some(Editor {
            payload, fields, comment, ..
        }) = &pane.editor
        else {
            return false;
        };
        let offset = self.slot.fields_start();
        comment.entity_id() == self.draft
            && self.slot.target(payload) == Some(self.target)
            && self.pixel_color_target.is_none_or(|target| {
                matches!(payload, action_draft::Payload::PixelCheck(draft) if draft.target() == target)
            })
            && self
                .slot
                .coordinate_indices()
                .into_iter()
                .zip(&self.x_y)
                .zip(&self.authored)
                .all(|((index, issued), expected)| {
                    fields.get(index) == Some(issued)
                        && issued.read(cx).value().as_str() == expected.as_str()
                        && !issued.read(cx).has_active_composition()
                })
            && self.matcher.as_ref().is_none_or(|receipt| {
                MATCHER_FIELDS
                    .into_iter()
                    .zip(&receipt.fields)
                    .zip(&receipt.authored)
                    .all(|((index, issued), expected)| {
                        fields.get(offset + index) == Some(issued)
                            && issued.read(cx).value().as_str() == expected.as_str()
                            && !issued.read(cx).has_active_composition()
                    })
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
            && pane.window_picker.is_none()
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
        self.start_position_picker_for(slot, target, None, window, cx);
    }

    pub(super) fn start_condition_position_picker(
        &mut self, receipt: condition::VisualTarget, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(target) = receipt.position_target(self, cx) else { return; };
        let (slot, target) = if receipt.kind() == condition::VisualPickerKind::Color {
            // Screen capture accepts physical screen coordinates.
            (PositionSlot::PixelCheckColor, ClickTarget::Screen)
        } else { (PositionSlot::Pixel, target) };
        self.start_position_picker_for(slot, target, Some(receipt), window, cx);
    }

    fn start_position_picker_for(
        &mut self, slot: PositionSlot, target: ClickTarget, condition: Option<condition::VisualTarget>,
        window: &mut Window, cx: &mut Context<Self>,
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
        let Some(root) = self.root.upgrade() else { return };
        if let Err(error) = root.read(cx).recording.admit_capture() {
            self.position_capture_error = Some(error);
            cx.notify();
            return;
        }
        if root.read(cx).ocr_session.is_some() {
            self.position_capture_error = Some(crate::gpui_frontend::ocr_selection::WAIT.into());
            cx.notify();
            return;
        }
        let space = match target {
            ClickTarget::Screen => CoordinateSpace::Screen,
            ClickTarget::ActiveWindow => CoordinateSpace::ActiveWindow(native),
            ClickTarget::MatchedWindow => CoordinateSpace::MatchedWindow,
            _ => return,
        };
        let Some(Editor {
            payload, fields, comment, ..
        }) = &self.editor
        else {
            return;
        };
        if condition.is_none() && slot.target(payload) != Some(target) {
            return;
        }
        let fields = if let Some(condition) = &condition {
            let Some(fields) = condition.all_fields(self, cx) else { return; };
            fields
        } else { fields };
        let (start, [x, y]) = if let Some(condition) = &condition {
            if condition.picker_fields(self, cx).is_none() { return; }
            (0, if condition.kind() == condition::VisualPickerKind::Color { [7, 7] } else { [0, 1] })
        } else { (slot.fields_start(), slot.coordinate_indices()) };
        let (Some(x), Some(y)) = (fields.get(x), fields.get(y)) else {
            return;
        };
        let x_y = [x.clone(), y.clone()];
        let authored = x_y
            .each_ref()
            .map(|field| field.read(cx).value().to_string());
        let matcher = if matches!(space, CoordinateSpace::MatchedWindow) {
            let fields = MATCHER_FIELDS.map(|index| fields[start + index].clone());
            let authored = fields
                .each_ref()
                .map(|field| field.read(cx).value().to_string());
            let [process, title, title_regex, class] = authored
                .each_ref()
                .map(|text| (!text.is_empty()).then(|| text.clone()));
            Some(MatcherReceipt {
                fields,
                authored,
                matcher: MkWindowMatcher {
                    process,
                    title,
                    title_regex,
                    class,
                },
            })
        } else {
            None
        };
        let token = Arc::new(());
        let picker = PositionPicker {
            token: token.clone(),
            mount: self.mount.clone(),
            receipt: self.receipt,
            draft: comment.entity_id(),
            host: self.host,
            native,
            slot,
            condition,
            pixel_color_target: match (slot, payload) {
                (PositionSlot::PixelCheckColor, action_draft::Payload::PixelCheck(draft)) => Some(draft.target()),
                _ => None,
            },
            target,
            space,
            x_y,
            authored,
            matcher,
            pending_match: false,
            keys: key_state(),
        };
        if !picker.current(self, window, cx) {
            return;
        }
        self.position_picker = Some(picker);
        self.position_capture_error = None;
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
        match picker
            .keys
            .observe_for_picker(key_state(), picker.pending_match)
        {
            None => return true,
            Some(PositionAction::ConfirmClick) => {
                let sample = pointer_sample();
                if sample
                    .as_ref()
                    .is_ok_and(|(_, owner)| *owner == picker.native.identity.hwnd)
                {
                    // The host's GPUI mouse event owns every local click, including its chrome.
                    return true;
                }
                self.finish_position_picker(window, cx, |picker| match sample {
                    Ok((screen, owner)) => match picker.space {
                        CoordinateSpace::ActiveWindow(_) => Capture::Ready(Err(
                            "The active window changed during position capture.".into(),
                        )),
                        _ => capture_at(screen, owner, picker.space),
                    },
                    Err(error) => Capture::Ready(Err(error)),
                });
            }
            Some(action) => {
                self.finish_position_picker(window, cx, |picker| {
                    keyboard_position(action, picker.space)
                });
            }
        }
        self.position_picker
            .as_ref()
            .is_some_and(|picker| picker.pending_match && Arc::ptr_eq(&picker.token, token))
    }

    fn finish_position_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        capture: impl FnOnce(&PositionPicker) -> Capture,
    ) -> bool {
        let Some(picker) = self.position_picker.take() else {
            return false;
        };
        if !picker.current(self, window, cx) {
            cx.notify();
            return false;
        }
        match capture(&picker) {
            Capture::WaitForMatch => self.position_picker = Some(picker),
            Capture::Ready(result) => self.apply_position_result(picker, result, window, cx),
            Capture::Match { screen, owner } => {
                self.start_matched_position(picker, screen, owner, window, cx);
            }
        }
        true
    }

    fn start_matched_position(
        &mut self,
        mut picker: PositionPicker,
        screen: MkPoint,
        owner: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(identity) = pointed_identity(owner) else {
            self.apply_position_result(
                picker,
                Err("No pointed window is available".into()),
                window,
                cx,
            );
            return;
        };
        let Some(matcher) = picker
            .matcher
            .as_ref()
            .map(|receipt| receipt.matcher.clone())
        else {
            return;
        };
        picker.pending_match = true;
        let token = picker.token.clone();
        let host = picker.host;
        self.position_picker = Some(picker);
        cx.spawn(async move |pane, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let candidate = selected_candidate(identity)?;
                    let origin = client_origin(NativeWindow { identity })
                        .ok_or("Could not determine the pointed window's client origin")?;
                    matched_position(&matcher, &candidate, screen, origin)
                })
                .await;
            let Some(pane) = pane.upgrade() else {
                return;
            };
            if update_kit_window_content(host, &pane, cx, |pane, window, cx| {
                if !pane.position_picker.as_ref().is_some_and(|picker| {
                    picker.pending_match && Arc::ptr_eq(&picker.token, &token)
                }) {
                    return;
                }
                let result = result.and_then(|point| {
                    (pointed_identity(identity.hwnd) == Some(identity))
                        .then_some(point)
                        .ok_or_else(|| {
                            "The pointed window disappeared; move the pointer and retry".into()
                        })
                });
                pane.finish_position_picker(window, cx, |_| Capture::Ready(result));
            })
            .is_err()
            {
                let _ = pane.update(cx, |pane, cx| pane.clear_position_picker(&token, cx));
            }
        })
        .detach();
    }

    fn apply_position_result(
        &mut self,
        picker: PositionPicker,
        result: Result<MkPoint, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(picker.slot, PositionSlot::PixelFindColor | PositionSlot::PixelCheckColor) {
            if let Ok(point) = result {
                self.sample_pixel_color(picker, point, cx);
                return;
            }
        }
        self.position_capture_error = match result {
            Ok(point) => {
                for (field, coordinate) in picker.x_y.iter().zip([point.x, point.y]) {
                    field.update(cx, |input, cx| {
                        input.set_value(coordinate.to_string(), window, cx)
                    });
                }
                None
            }
            Err(error) => Some(error),
        };
        cx.notify();
    }

    fn sample_pixel_color(&mut self, mut picker: PositionPicker, point: MkPoint, cx: &mut Context<Self>) {
        let Some(root) = self.root.upgrade() else { return; };
        let Some(permit) = root.read(cx).restart_admission.admit() else { return; };
        let token = picker.token.clone();
        let host = picker.host;
        picker.pending_match = true;
        self.position_picker = Some(picker);
        let task = cx.background_executor().spawn(async move {
            #[cfg(windows)]
            {
                multi_launcher::mkmacro::WindowsScreenCaptureBackend::bounded().read_pixel(point)
                    .map(|rgba| multi_launcher::mkmacro::format_rgb([rgba[0], rgba[1], rgba[2]]))
                    .map_err(|error| error.to_string())
            }
            #[cfg(not(windows))]
            {
                let _ = point;
                Err("Pixel sampling is available only on Windows.".to_owned())
            }
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(pane) = weak.upgrade() else { return; };
            if update_kit_window_content(host, &pane, cx, |pane, window, cx| {
                if !pane.position_picker.as_ref().is_some_and(|p| Arc::ptr_eq(&p.token, &token)) {
                    return;
                }
                let Some(picker) = pane.position_picker.take() else { return; };
                if !picker.current(pane, window, cx) { cx.notify(); return; }
                match result {
                    Ok(color) => {
                        if picker.condition.is_none() && let Some(control) = &pane.pixel_color {
                            control.sync(&color, window, cx);
                        }
                        picker.x_y[0].update(cx, |input, cx| input.set_value(color, window, cx));
                        pane.position_capture_error = None;
                    }
                    Err(error) => pane.position_capture_error = Some(error),
                }
                cx.notify();
            }).is_err() {
                let _ = pane.update(cx, |pane, cx| pane.clear_position_picker(&token, cx));
            }
        }).detach();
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
                if picker.pending_match && action != PositionAction::Cancel {
                    Capture::WaitForMatch
                } else {
                    keyboard_position(action, picker.space)
                }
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
            if picker.pending_match {
                return Capture::WaitForMatch;
            }
            let client = MkPoint {
                x: (f32::from(event.position.x) * scale).round() as i32,
                y: (f32::from(event.position.y) * scale).round() as i32,
            };
            let Some(screen) = client_origin(picker.native).and_then(|origin| {
                Some(MkPoint {
                    x: origin.x.checked_add(client.x)?,
                    y: origin.y.checked_add(client.y)?,
                })
            }) else {
                return Capture::Ready(Err(
                    "Could not determine the pointer's screen position.".into()
                ));
            };
            capture_at(screen, picker.native.identity.hwnd, picker.space)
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
        let receipt = self.receipt;
        let draft = self.editor.as_ref().map(|editor| editor.comment.entity_id());
        Button::new(slot.label())
            .small()
            .h(px(28.0))
            .label(if matches!(slot, PositionSlot::PixelFindColor | PositionSlot::PixelCheckColor) {
                "Pick Color"
            } else { "Pick Position" })
            .accessibility_label(slot.label())
            .disabled(!enabled || self.position_picker.is_some() || !cfg!(windows))
            .on_click(cx.listener(move |pane, _, window, cx| {
                if mount.is_current()
                    && mount.matches(&pane.mount)
                    && pane.receipt == receipt
                    && pane.editor.as_ref().map(|editor| editor.comment.entity_id()) == draft
                {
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

fn keyboard_position(action: PositionAction, space: CoordinateSpace) -> Capture {
    if action == PositionAction::Cancel {
        return Capture::Ready(Err("Position capture cancelled.".into()));
    }
    match pointer_sample() {
        Ok((screen, owner)) => capture_at(screen, owner, space),
        Err(error) => Capture::Ready(Err(error)),
    }
}

fn capture_at(screen: MkPoint, owner: usize, space: CoordinateSpace) -> Capture {
    match space {
        CoordinateSpace::MatchedWindow => Capture::Match { screen, owner },
        _ => Capture::Ready(resolve_position(screen, space)),
    }
}

fn matched_position(
    matcher: &MkWindowMatcher,
    candidate: &WindowCandidate,
    screen: MkPoint,
    origin: MkPoint,
) -> Result<MkPoint, String> {
    if !candidate_matches(matcher, candidate).map_err(|error| error.to_string())? {
        return Err("The pointed window does not match this target. Use Choose Window… to deliberately replace the matcher, then pick the position again".into());
    }
    checked_offset(screen, origin)
        .ok_or_else(|| "The pointer is outside the supported coordinate range.".into())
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
    use super::{
        Keys, MkPoint, MkWindowMatcher, PositionAction, WindowCandidate, checked_offset,
        matched_position,
    };

    #[test]
    fn matched_position_refuses_other_title_before_returning_coordinates() {
        let matcher = MkWindowMatcher {
            title: Some("fixture B".into()),
            process: Some("fixture.exe".into()),
            class: Some("FixtureWindow".into()),
            ..MkWindowMatcher::default()
        };
        let mut candidate = WindowCandidate {
            handle: 123,
            title: "fixture A".into(),
            executable: "fixture.exe".into(),
            class_name: "FixtureWindow".into(),
            process_path: String::new(),
        };
        let screen = MkPoint { x: 134, y: 118 };
        let origin = MkPoint { x: 1, y: 31 };
        let mut point = MkPoint { x: 31, y: -12 };
        if let Ok(value) = matched_position(&matcher, &candidate, screen, origin) {
            point = value;
        }
        assert_eq!(point, MkPoint { x: 31, y: -12 });
        candidate.title = "fixture B".into();
        assert_eq!(
            matched_position(&matcher, &candidate, screen, origin),
            Ok(MkPoint { x: 133, y: 87 })
        );
    }

    #[test]
    fn variable_point_picker_targets_only_current_screen_coordinates() {
        use super::super::action_draft::{Kind, Payload, VariableValueKind};
        use super::{ClickTarget, PositionSlot};

        let slot = PositionSlot::SetVariablePoint;
        let mut payload = Payload::from_action(Kind::SetVariable.default_action()).unwrap();
        assert_eq!(slot.target(&payload), None);
        assert!(payload.select_variable_value_kind(VariableValueKind::Point));
        assert_eq!(slot.target(&payload), Some(ClickTarget::Screen));
        assert_eq!(PositionSlot::Click.target(&payload), None);
        let mut fields = ["name", "hidden", "0", "1", "repeat", "delay"];
        let [x, y] = slot.coordinate_indices();
        fields[x] = "-120";
        fields[y] = "82";
        assert_eq!(fields, ["name", "hidden", "-120", "82", "repeat", "delay"]);
        assert!(payload.select_variable_value_kind(VariableValueKind::String));
        assert_eq!(slot.target(&payload), None);
        let click = Payload::from_action(Kind::MouseClick.default_action()).unwrap();
        assert_eq!(slot.target(&click), None);
    }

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
    fn pending_match_ignores_confirmation_but_admits_global_escape() {
        let mut keys = Keys::default();
        let confirming = Keys {
            left: true,
            enter: true,
            escape: false,
        };
        assert_eq!(keys.observe_for_picker(confirming, true), None);
        let cancelling = Keys {
            escape: true,
            ..confirming
        };
        assert_eq!(
            keys.observe_for_picker(cancelling, true),
            Some(PositionAction::Cancel)
        );
        assert_eq!(keys.observe_for_picker(cancelling, true), None);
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
