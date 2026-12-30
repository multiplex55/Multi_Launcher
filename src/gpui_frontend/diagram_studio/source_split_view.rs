//! GPUI measurement and pointer ownership for diagram workspace dividers.
use super::*;
use super::source_split::{Layout, Panes, SourceSplit, SplitSpec};
use gpui::{Bounds, HitboxBehavior, HitboxId, Pixels};
use gpui_kit::component::ActiveTheme as _;
use std::cell::Cell;

#[derive(Clone, PartialEq, Eq)]
enum SplitDisplay {
    Mermaid(PreviewKey, u64),
    Visual(u64),
}

struct Owner {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    mode: ViewMode,
    display: Option<SplitDisplay>,
    bounds: Bounds<Pixels>,
    pointer: Rc<Cell<Option<HitboxId>>>,
    token: Rc<()>,
    _activation: Subscription,
}

#[derive(Clone)]
struct PaintAuthority {
    spec: SplitSpec,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    mode: ViewMode,
    display: Option<SplitDisplay>,
    nonce: Rc<Cell<u64>>,
    serial: u64,
}

impl PaintAuthority {
    fn current(&self, studio: &DiagramStudio, window: &Window) -> bool {
        self.nonce.get() == self.serial && Rc::ptr_eq(&self.nonce, &studio.split_view(self.spec).measure_nonce)
            && self.mount.is_current() && self.mount.matches(&studio.mount) && studio.open
            && self.host == studio.host.window_id() && self.host == window.window_handle().window_id()
            && self.native == studio.native && self.identity == studio.identity && studio.mode == self.mode
            && studio.split_enabled(self.spec) && self.display == studio.split_display(self.spec)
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
    pub(super) fn inspector() -> Self {
        Self { split: SourceSplit::new(SplitSpec::InspectorCanvas), ..Self::default() }
    }

    pub(super) fn visual() -> Self {
        Self { split: SourceSplit::new(SplitSpec::VisualProperties), ..Self::default() }
    }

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
    fn split_view(&self, spec: SplitSpec) -> &SplitView {
        match spec { SplitSpec::SourcePreview => &self.source_split, SplitSpec::InspectorCanvas => &self.inspector_split,
            SplitSpec::VisualProperties => &self.visual_split }
    }

    fn split_view_mut(&mut self, spec: SplitSpec) -> &mut SplitView {
        match spec { SplitSpec::SourcePreview => &mut self.source_split, SplitSpec::InspectorCanvas => &mut self.inspector_split,
            SplitSpec::VisualProperties => &mut self.visual_split }
    }

    fn split_enabled(&self, spec: SplitSpec) -> bool {
        match spec {
            SplitSpec::SourcePreview => self.document.as_ref().and_then(DiagramDocumentController::session).is_some() && self.mode == ViewMode::Split,
            SplitSpec::InspectorCanvas => self.document.as_ref().and_then(DiagramDocumentController::session).is_some()
                && !self.mode.is_source() && self.preview.structural_view().is_some(),
            SplitSpec::VisualProperties => self.visual_inspector.is_open()
                && self.document.as_ref().and_then(DiagramDocumentController::visual_revision).is_some(),
        }
    }

    fn split_display(&self, spec: SplitSpec) -> Option<SplitDisplay> {
        match spec {
            SplitSpec::SourcePreview => None,
            SplitSpec::InspectorCanvas => self.preview.structural_view().map(|(key, _, _, _)| SplitDisplay::Mermaid(key.clone(), self.preview.lifecycle())),
            SplitSpec::VisualProperties => self.document.as_ref().and_then(DiagramDocumentController::visual_revision).map(SplitDisplay::Visual),
        }
    }

    pub(super) fn source_split_active(&self) -> bool {
        [SplitSpec::SourcePreview, SplitSpec::InspectorCanvas, SplitSpec::VisualProperties].into_iter()
            .any(|spec| self.split_view(spec).split.owner().is_some())
    }

    fn split_input_current(&self, spec: SplitSpec, window: &mut Window, cx: &mut App) -> bool {
        let others_idle = [SplitSpec::SourcePreview, SplitSpec::InspectorCanvas, SplitSpec::VisualProperties].into_iter()
            .filter(|other| *other != spec).all(|other| self.split_view(other).split.owner().is_none());
        self.split_enabled(spec) && others_idle
            && self.input_owner_current(window, cx) && !window.has_active_prompt()
            && !self.busy() && !self.pending() && !self.inline_label_active()
            && !self.visual.connector_tool_active()
            && (if spec == SplitSpec::VisualProperties { self.visual_inspector_ready(cx) } else { !self.visual.template_interaction_blocked() })
            && !self.editor_camera.structural_capture_active() && !self.source.read(cx).has_active_composition()
            && self.mermaid_graph_rehost_ready(cx) && self.mermaid_colors_rehost_ready(cx)
    }

    fn split_owner_current(&self, spec: SplitSpec, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> bool {
        self.split_view(spec).split.owner().is_some_and(|owner| {
            owner.mount.is_current() && owner.mount.matches(&self.mount) && owner.host == self.host.window_id()
                && owner.host == window.window_handle().window_id() && owner.native == self.native
                && owner.identity == self.identity && owner.mode == self.mode && owner.display == self.split_display(spec)
                && owner.bounds == bounds && self.split_view(spec).bounds == Some(bounds)
                && owner.pointer.get().is_some() && owner.pointer.get() == window.captured_hitbox()
        }) && self.split_input_current(spec, window, cx)
    }

    fn cancel_split(&mut self, spec: SplitSpec, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let active = self.split_view(spec).split.owner().is_some();
        let pointer = self.split_view_mut(spec).cancel();
        if window.window_handle().window_id() == self.host.window_id() {
            release(window, pointer);
        } else if pointer.is_some() {
            let host = self.host;
            let _ = host.update(cx, |_, window, _| release(window, pointer));
        }
        if active { cx.notify(); }
        active
    }

    pub(super) fn cancel_source_split(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let outer = self.cancel_split(SplitSpec::SourcePreview, window, cx);
        let inner = self.cancel_split(SplitSpec::InspectorCanvas, window, cx);
        let visual = self.cancel_split(SplitSpec::VisualProperties, window, cx);
        outer || inner || visual
    }

    pub(super) fn reset_source_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_source_split(window, cx);
        self.source_split.invalidate();
        self.inspector_split.invalidate();
        self.visual_split.invalidate();
    }

    pub(super) fn reset_visual_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_split(SplitSpec::VisualProperties, window, cx);
        self.visual_split.invalidate();
    }

    pub(super) fn retire_source_split(&mut self, cx: &mut Context<Self>) {
        let outer = self.source_split.cancel();
        let inner = self.inspector_split.cancel();
        let visual = self.visual_split.cancel();
        self.source_split.invalidate();
        self.inspector_split.invalidate();
        self.visual_split.invalidate();
        if outer.is_some() || inner.is_some() || visual.is_some() {
            let host = self.host;
            cx.spawn(async move |_, cx| {
                let _ = host.update(cx, |_, window, _| { release(window, outer); release(window, inner); release(window, visual); });
            }).detach();
        }
    }

    pub(super) fn split_layout(&mut self, spec: SplitSpec, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Layout {
        if self.split_view(spec).split.owner().is_some()
            && (!enabled || !self.split_view(spec).bounds.is_some_and(|bounds| self.split_owner_current(spec, bounds, window, cx)))
        {
            self.cancel_split(spec, window, cx);
        }
        if !enabled {
            if self.split_view(spec).bounds.is_some() { self.split_view_mut(spec).invalidate(); }
            return Layout::Stacked;
        }
        self.split_view_mut(spec).layout()
    }

    pub(super) fn split_grip(&self, spec: SplitSpec, panes: Panes, frame: Frame, cx: &App) -> impl IntoElement {
        let border = cx.theme().border;
        let active_color = cx.theme().primary;
        let active = self.split_view(spec).split.owner().is_some();
        let divider = frame.divider;
        div().relative().w(px(panes.divider)).flex_shrink_0().h_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(gpui::canvas(|_, _, _| (), move |bounds, _, window, _| {
                divider.set(Some((bounds, bounds.intersect(&window.content_mask().bounds))));
                window.paint_quad(gpui::fill(bounds, if active { active_color } else { border }));
            }).absolute().inset_0())
    }

    pub(super) fn structural_workspace(&self, editor: impl IntoElement, layout: Layout, frame: Frame,
        locked: bool, cx: &Context<Self>) -> impl IntoElement
    {
        let panes = match layout { Layout::Wide(panes) => Some(panes), Layout::Stacked => None };
        let mut inspector = div().id("diagram-mermaid-inspector").flex().flex_col().gap_1().min_w_0()
            .overflow_y_scroll().child(self.mermaid_structure_panel(locked, cx))
            .child(Label::new("Properties").id("diagram-inspector-properties-heading"));
        if let Some(properties) = self.mermaid_graph_panel(locked, cx) {
            inspector = inspector.child(properties);
        } else {
            inspector = inspector.child(Label::new("Select an element to view its properties.").id("diagram-inspector-no-selection"));
        }
        inspector = match panes {
            Some(panes) => inspector.w(px(panes.source)).h_full().flex_shrink_0(),
            None => inspector.max_h(px(220.)).flex_shrink_0(),
        };
        let canvas = div().flex().flex_col().min_w_0().min_h_0().child(editor);
        let canvas = match panes {
            Some(panes) => canvas.w(px(panes.preview)).h_full().flex_shrink_0(),
            None => canvas.flex_auto().flex_shrink_0(),
        };
        let mut workspace = div().relative().flex().flex_1().min_w_0().min_h_0();
        if let Some(panes) = panes {
            workspace = workspace.child(inspector)
                .child(self.split_grip(SplitSpec::InspectorCanvas, panes, frame.clone(), cx))
                .child(canvas);
        } else {
            // Keep the canvas usable when this preview is nested in a short Source split.
            workspace = workspace.child(div().id("diagram-mermaid-stacked-workspace")
                .flex().flex_col().flex_1().min_h_0().min_w_0().gap_2().overflow_y_scroll()
                .child(inspector).child(canvas));
        }
        workspace.child(self.split_measurement(SplitSpec::InspectorCanvas, panes, frame, cx))
    }

    pub(super) fn split_measurement(&self, spec: SplitSpec, panes: Option<Panes>, frame: Frame, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let host = self.host.window_id();
        let native = self.native;
        let identity = self.identity.clone();
        let mode = self.mode;
        let display = self.split_display(spec);
        let previous = self.split_view(spec).bounds;
        let nonce = self.split_view(spec).measure_nonce.clone();
        let pointer = self.split_view(spec).pointer();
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
            let authority = PaintAuthority { spec, mount: mount.clone(), host, native, identity: identity.clone(), mode,
                display: display.clone(), nonce: nonce.clone(), serial };
            if previous != Some(bounds) {
                let owner = owner.clone();
                let authority = authority.clone();
                window.defer(app, move |window, app| {
                    let _ = owner.update(app, |studio, cx| {
                        if !authority.current(studio, window) { return; }
                        if studio.split_view(spec).bounds != Some(bounds) {
                            studio.cancel_split(spec, window, cx);
                            studio.split_view_mut(spec).bounds = Some(bounds);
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
                    if !down_authority.current(studio, window) || studio.split_view(spec).bounds != Some(bounds)
                        || !studio.split_input_current(spec, window, cx) { return; }
                    let token = Rc::new(());
                    let watch = token.clone();
                    let activation = cx.observe_window_activation(window, move |studio, window, cx| {
                        if !window.is_window_active() && studio.split_view(spec).split.owner().is_some_and(|owner| Rc::ptr_eq(&owner.token, &watch)) {
                            studio.cancel_split(spec, window, cx);
                        }
                    });
                    let pointer = Rc::new(Cell::new(Some(down_hitbox.id)));
                    let owner = Owner { mount: down_authority.mount.clone(), host: down_authority.host,
                        native: down_authority.native, identity: down_authority.identity.clone(),
                        mode: down_authority.mode, display: down_authority.display.clone(),
                        bounds, pointer, token, _activation: activation };
                    if studio.split_view_mut(spec).split.begin(owner, panes, f32::from(divider.left()), f32::from(event.position.x)) {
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
                    if !move_authority.current(studio, window) || studio.split_view(spec).split.owner().is_none() { return; }
                    let current = move_frame.parent.get().is_some_and(|bounds| studio.split_owner_current(spec, bounds, window, cx));
                    if !current || event.pressed_button != Some(MouseButton::Left) {
                        studio.cancel_split(spec, window, cx);
                    } else if let Some(bounds) = move_frame.parent.get() {
                        studio.split_view_mut(spec).split.move_to(f32::from(bounds.size.width), f32::from(event.position.x), true);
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
                    if !up_authority.current(studio, window) || studio.split_view(spec).split.owner().is_none() { return; }
                    let current = up_frame.parent.get().is_some_and(|bounds| studio.split_owner_current(spec, bounds, window, cx));
                    let pointer = studio.split_view(spec).pointer().and_then(|p| p.get());
                    if let Some(bounds) = up_frame.parent.get() {
                        studio.split_view_mut(spec).split.finish(f32::from(bounds.size.width), f32::from(event.position.x), current);
                    } else { studio.split_view_mut(spec).split.cancel(); }
                    release(window, pointer);
                    cx.notify();
                });
            });
        }).absolute().inset_0()
    }
}
