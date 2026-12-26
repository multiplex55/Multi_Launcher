//! GPUI measurement and pointer ownership for the Mermaid Source/Visual divider.
use super::*;
use super::source_split::{Layout, Panes, SourceSplit};
use gpui::{Bounds, HitboxBehavior, HitboxId, Pixels};
use gpui_kit::component::ActiveTheme as _;
use std::cell::Cell;

struct Owner {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    bounds: Bounds<Pixels>,
    pointer: Rc<Cell<Option<HitboxId>>>,
    token: Rc<()>,
    _activation: Subscription,
}

#[derive(Clone)]
struct PaintAuthority {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    nonce: Rc<Cell<u64>>,
    serial: u64,
}

impl PaintAuthority {
    fn current(&self, studio: &DiagramStudio, window: &Window) -> bool {
        self.nonce.get() == self.serial && Rc::ptr_eq(&self.nonce, &studio.source_split.measure_nonce)
            && self.mount.is_current() && self.mount.matches(&studio.mount) && studio.open
            && self.host == studio.host.window_id() && self.host == window.window_handle().window_id()
            && self.native == studio.native && self.identity == studio.identity && studio.mode == ViewMode::Split
    }
}

impl Drop for Owner {
    fn drop(&mut self) { self.pointer.set(None); }
}

#[derive(Default)]
pub(super) struct SplitView {
    split: SourceSplit<Owner>,
    bounds: Option<Bounds<Pixels>>,
    measure_nonce: Rc<Cell<u64>>,
}

#[derive(Clone, Default)]
pub(super) struct Frame {
    parent: Rc<Cell<Option<Bounds<Pixels>>>>,
    divider: Rc<Cell<Option<(Bounds<Pixels>, Bounds<Pixels>)>>>,
}

impl SplitView {
    pub(super) fn layout(&mut self) -> Layout {
        self.split.layout(self.bounds.map_or(0., |bounds| f32::from(bounds.size.width)))
    }

    fn pointer(&self) -> Option<Rc<Cell<Option<HitboxId>>>> {
        self.split.owner().map(|owner| owner.pointer.clone())
    }

    fn cancel(&mut self) -> Option<HitboxId> {
        let pointer = self.split.owner().and_then(|owner| owner.pointer.get());
        self.split.cancel();
        pointer
    }

    fn invalidate(&mut self) {
        self.bounds = None;
        self.measure_nonce.set(self.measure_nonce.get().wrapping_add(1));
    }
}

fn release(window: &mut Window, pointer: Option<HitboxId>) {
    if pointer.is_some() && window.captured_hitbox() == pointer { window.release_pointer(); }
}

impl DiagramStudio {
    pub(super) fn source_split_active(&self) -> bool { self.source_split.split.owner().is_some() }

    fn split_input_current(&self, window: &mut Window, cx: &mut App) -> bool {
        self.mode == ViewMode::Split && self.document.as_ref().and_then(DiagramDocumentController::session).is_some()
            && self.input_owner_current(window, cx) && !window.has_active_prompt()
            && !self.busy() && !self.pending() && !self.inline_label_active()
            && !self.visual.connector_tool_active() && !self.visual.template_interaction_blocked()
            && !self.editor_camera.structural_capture_active() && !self.source.read(cx).has_active_composition()
            && self.mermaid_graph_rehost_ready(cx) && self.mermaid_colors_rehost_ready(cx)
    }

    fn split_owner_current(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> bool {
        self.source_split.split.owner().is_some_and(|owner| {
            owner.mount.is_current() && owner.mount.matches(&self.mount) && owner.host == self.host.window_id()
                && owner.host == window.window_handle().window_id() && owner.native == self.native
                && owner.identity == self.identity && owner.bounds == bounds && self.source_split.bounds == Some(bounds)
                && owner.pointer.get().is_some() && owner.pointer.get() == window.captured_hitbox()
        }) && self.split_input_current(window, cx)
    }

    pub(super) fn cancel_source_split(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let active = self.source_split.split.owner().is_some();
        let pointer = self.source_split.cancel();
        if window.window_handle().window_id() == self.host.window_id() {
            release(window, pointer);
        } else if pointer.is_some() {
            let host = self.host;
            let _ = host.update(cx, |_, window, _| release(window, pointer));
        }
        if active { cx.notify(); }
        active
    }

    pub(super) fn reset_source_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_source_split(window, cx);
        self.source_split.invalidate();
    }

    pub(super) fn retire_source_split(&mut self, cx: &mut Context<Self>) {
        let pointer = self.source_split.cancel();
        self.source_split.invalidate();
        if pointer.is_some() {
            let host = self.host;
            cx.spawn(async move |_, cx| {
                let _ = host.update(cx, |_, window, _| release(window, pointer));
            }).detach();
        }
    }

    pub(super) fn source_split_layout(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Layout {
        if self.source_split_active() && (!enabled || !self.split_input_current(window, cx)) {
            self.cancel_source_split(window, cx);
        }
        if !enabled {
            self.reset_source_split(window, cx);
            return Layout::Stacked;
        }
        self.source_split.layout()
    }

    pub(super) fn source_split_grip(&self, panes: Panes, frame: Frame, cx: &App) -> impl IntoElement {
        let border = cx.theme().border;
        let active_color = cx.theme().primary;
        let active = self.source_split.split.owner().is_some();
        let divider = frame.divider;
        div().relative().w(px(panes.divider)).flex_shrink_0().h_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(gpui::canvas(|_, _, _| (), move |bounds, _, window, _| {
                divider.set(Some((bounds, bounds.intersect(&window.content_mask().bounds))));
                window.paint_quad(gpui::fill(bounds, if active { active_color } else { border }));
            }).absolute().inset_0())
    }

    pub(super) fn source_split_measurement(&self, panes: Option<Panes>, frame: Frame, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let host = self.host.window_id();
        let native = self.native;
        let identity = self.identity.clone();
        let previous = self.source_split.bounds;
        let nonce = self.source_split.measure_nonce.clone();
        let pointer = self.source_split.pointer();
        gpui::canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), move |bounds, hitbox, window, app| {
            if !mount.is_current() { return; }
            frame.parent.set(Some(bounds));
            // Hitbox IDs belong to a rendered frame. Keep the same capture attached
            // to the newly painted hitbox while the divider is being dragged.
            if let Some(pointer) = &pointer && let Some(old) = pointer.get() && window.captured_hitbox() == Some(old) {
                window.capture_pointer(hitbox.id);
                pointer.set(Some(hitbox.id));
            }
            let serial = nonce.get().wrapping_add(1);
            nonce.set(serial);
            let authority = PaintAuthority { mount: mount.clone(), host, native, identity: identity.clone(), nonce: nonce.clone(), serial };
            if previous != Some(bounds) {
                let owner = owner.clone();
                let mount = mount.clone();
                let identity = identity.clone();
                let nonce = nonce.clone();
                window.defer(app, move |window, app| {
                    let _ = owner.update(app, |studio, cx| {
                        if nonce.get() != serial || !mount.is_current() || !studio.mount.matches(&mount)
                            || studio.host.window_id() != host || window.window_handle().window_id() != host
                            || studio.native != native || studio.identity != identity || studio.mode != ViewMode::Split || !studio.open { return; }
                        if studio.source_split.bounds != Some(bounds) {
                            studio.cancel_source_split(window, cx);
                            studio.source_split.bounds = Some(bounds);
                            cx.notify();
                        }
                    });
                });
            }
            let down_owner = owner.clone();
            let down_frame = frame.clone();
            let down_hitbox = hitbox.clone();
            let down_authority = authority.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, app| {
                if phase != gpui::DispatchPhase::Capture || event.button != MouseButton::Left
                    || !down_hitbox.is_hovered_at(event.position, window) || window.captured_hitbox().is_some() { return; }
                let (Some(panes), Some(bounds), Some((divider, clip))) = (panes, down_frame.parent.get(), down_frame.divider.get()) else { return; };
                if !clip.contains(&event.position) { return; }
                let _ = down_owner.update(app, |studio, cx| {
                    if !down_authority.current(studio, window) || studio.source_split.bounds != Some(bounds)
                        || !studio.split_input_current(window, cx) { return; }
                    let token = Rc::new(());
                    let watch = token.clone();
                    let activation = cx.observe_window_activation(window, move |studio, window, cx| {
                        if !window.is_window_active() && studio.source_split.split.owner().is_some_and(|owner| Rc::ptr_eq(&owner.token, &watch)) {
                            studio.cancel_source_split(window, cx);
                        }
                    });
                    let pointer = Rc::new(Cell::new(Some(down_hitbox.id)));
                    let owner = Owner { mount: down_authority.mount.clone(), host: down_authority.host,
                        native: down_authority.native, identity: down_authority.identity.clone(),
                        bounds, pointer, token, _activation: activation };
                    if studio.source_split.split.begin(owner, panes, f32::from(divider.left()), f32::from(event.position.x)) {
                        window.capture_pointer(down_hitbox.id);
                        studio.focus.focus(window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                });
            });
            let move_owner = owner.clone();
            let move_frame = frame.clone();
            let move_authority = authority.clone();
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, app| {
                if phase != gpui::DispatchPhase::Capture { return; }
                let _ = move_owner.update(app, |studio, cx| {
                    if !move_authority.current(studio, window) || studio.source_split.split.owner().is_none() { return; }
                    let current = move_frame.parent.get().is_some_and(|bounds| studio.split_owner_current(bounds, window, cx));
                    if !current || event.pressed_button != Some(MouseButton::Left) {
                        studio.cancel_source_split(window, cx);
                    } else if let Some(bounds) = move_frame.parent.get() {
                        studio.source_split.split.move_to(f32::from(bounds.size.width), f32::from(event.position.x), true);
                        cx.notify();
                    }
                });
            });
            let up_owner = owner.clone();
            let up_frame = frame.clone();
            let up_authority = authority;
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, app| {
                if phase != gpui::DispatchPhase::Capture || event.button != MouseButton::Left { return; }
                let _ = up_owner.update(app, |studio, cx| {
                    if !up_authority.current(studio, window) || studio.source_split.split.owner().is_none() { return; }
                    let current = up_frame.parent.get().is_some_and(|bounds| studio.split_owner_current(bounds, window, cx));
                    let pointer = studio.source_split.pointer().and_then(|p| p.get());
                    if let Some(bounds) = up_frame.parent.get() {
                        studio.source_split.split.finish(f32::from(bounds.size.width), f32::from(event.position.x), current);
                    } else { studio.source_split.split.cancel(); }
                    release(window, pointer);
                    cx.notify();
                });
            });
        }).absolute().inset_0()
    }
}
