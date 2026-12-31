//! Retained read-only viewer. Studio remains the sole document and asset owner.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity};
use utility_mount::{MountOwner, MountReceipt};
use std::{cell::{Cell, RefCell}, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ViewerDocument {
    Mermaid(RenderKey),
    Visual { document: RenderDocumentIdentity, revision: u64 },
}

impl ViewerDocument {
    fn identity(&self) -> &RenderDocumentIdentity {
        match self { Self::Mermaid(key) => &key.document, Self::Visual { document, .. } => document }
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Receipt {
    child: MountReceipt,
    parent: MountReceipt,
    document: ViewerDocument,
}

impl Receipt {
    fn matches(&self, live: &Self) -> bool {
        self.child.is_current()
            && self.child.matches(&live.child)
            && self.parent.is_current()
            && self.parent.matches(&live.parent)
            && self.document == live.document
    }
}

fn transfer_document_current(expected: Option<&ViewerDocument>, receipt: &Receipt) -> bool {
    expected == Some(&receipt.document)
}

fn render_root_viewer(rehosting: bool, attached_to_parent: bool, mounted_on_root: bool, staged_dock_current: bool) -> bool {
    !attached_to_parent && mounted_on_root && (!rehosting || staged_dock_current)
}

fn staged_root_dock_current(source_popout: Option<bool>, parent_current: bool, document_current: bool, registered: bool) -> bool {
    source_popout == Some(true) && parent_current && document_current && registered
}

fn staged_viewer_focus_current(accepts: bool, parent_current: bool, mounted: bool, root_host_current: bool, blocked: bool) -> bool {
    accepts && parent_current && mounted && root_host_current && !blocked
}

fn attached_raster_drag_supported(visual: bool, has_frame: bool, popout: bool, attached_to_parent: bool, rehosting: bool, locked: bool) -> bool {
    !visual && has_frame && !popout && !attached_to_parent && !rehosting && !locked
}

fn detached_raster_caption_supported(visual: bool, has_frame: bool, popout: bool, attached_to_parent: bool, rehosting: bool, locked: bool) -> bool {
    cfg!(target_os = "windows") && !visual && has_frame && popout && !attached_to_parent && !rehosting && !locked
}

fn detached_caption_press_allowed(receipt_current: bool, caption_current: bool, frame_current: bool, bounds_current: bool, popup: bool) -> bool {
    receipt_current && caption_current && frame_current && bounds_current && !popup
}

fn visual_pan_center(center: multi_launcher::diagram::ScenePoint, delta: (f64, f64), zoom: f64) -> Option<multi_launcher::diagram::ScenePoint> {
    if !zoom.is_finite() || zoom <= 0. || !delta.0.is_finite() || !delta.1.is_finite() { return None; }
    Some(multi_launcher::diagram::ScenePoint { x: center.x - delta.0 / zoom, y: center.y - delta.1 / zoom })
}

fn visual_fit((w, h): (f32, f32), (width, height): (f64, f64)) -> f64 {
    if ![w, h].iter().all(|v| v.is_finite()) || ![width, height].iter().all(|v| v.is_finite()) { return 1.; }
    ((f64::from(w) - 48.) / width.max(1.)).min((f64::from(h) - 48.) / height.max(1.)).clamp(0.025, 8.)
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
enum Camera {
    #[default]
    Fit,
    Manual(f32),
}

impl Camera {
    fn zoom(self, viewport: (f32, f32), frame: Option<&preview::Frame>) -> f32 {
        match self {
            Self::Manual(zoom) => zoom,
            Self::Fit => frame.map_or(1., |frame| {
                Self::fit(viewport, (frame.width as f32, frame.height as f32))
            }),
        }
    }

    fn fit((w, h): (f32, f32), (width, height): (f32, f32)) -> f32 {
        if [w, h, width, height]
            .iter()
            .all(|v| v.is_finite() && *v > 0.)
        {
            ((w - 48.) / width).min((h - 48.) / height).clamp(0.025, 8.)
        } else {
            1.
        }
    }

    fn step(current: f32, factor: f32) -> Self {
        Self::Manual((current * factor).clamp(0.025, 8.))
    }

    fn wheel(current: f32, delta: f32) -> Option<Self> {
        if !current.is_finite() || current <= 0. || !delta.is_finite() || delta.abs() <= 0.01 {
            return None;
        }
        Some(Self::Manual((current * (delta * 0.001).exp()).clamp(0.025, 8.)))
    }
}

struct VisualPan {
    start: gpui::Point<Pixels>,
    center: multi_launcher::diagram::ScenePoint,
    zoom: f64,
    button: MouseButton,
    visual: bool,
    moved: bool,
    click_eligible: bool,
    reset_on_click: bool,
    capture: Rc<Cell<bool>>,
    _activation: Option<Subscription>,
}

fn fresh_middle_pan_allowed(pan: Option<&VisualPan>, visual: bool) -> bool {
    pan.is_none() || (!visual && pan.is_some_and(|pan| !pan.visual && pan.button == MouseButton::Middle))
}

fn fresh_middle_capture(painted: &Rc<Cell<bool>>, visual: bool, occupied: bool) -> Rc<Cell<bool>> {
    if visual || (!occupied && !painted.get()) { painted.clone() } else { Rc::new(Cell::new(false)) }
}

fn near_pan_start(start: gpui::Point<Pixels>, position: gpui::Point<Pixels>) -> bool {
    let dx = (position.x - start.x).as_f32();
    let dy = (position.y - start.y).as_f32();
    dx.is_finite() && dy.is_finite() && dx * dx + dy * dy <= 16.
}

struct ViewerMinimap {
    drag: visual_canvas::MinimapDrag,
    receipt: Receipt,
    bounds: gpui::Bounds<Pixels>,
    visible: gpui::Bounds<Pixels>,
    zoom: f64,
    _activation: Option<Subscription>,
}

fn captured_viewer_minimap_current(drag: Option<&ViewerMinimap>, capture: &Rc<Cell<bool>>, receipt: &Receipt,
    live: &Receipt, bounds: gpui::Bounds<Pixels>, visible: gpui::Bounds<Pixels>) -> bool {
    receipt.matches(live) && drag.is_some_and(|drag| drag.receipt.matches(live)
        && Rc::ptr_eq(&drag.drag.capture, capture) && drag.bounds == bounds && drag.visible == visible)
}

fn captured_pan_current(pan: Option<&VisualPan>, capture: &Rc<Cell<bool>>, receipt: &Receipt, live: &Receipt, host: WindowId, live_host: WindowId) -> bool {
    host == live_host && receipt.matches(live) && pan.is_some_and(|pan| Rc::ptr_eq(&pan.capture, capture))
}

fn raster_middle_pan_current(pan: Option<&VisualPan>, capture: &Rc<Cell<bool>>, receipt: &Receipt, live: &Receipt,
    host: WindowId, live_host: WindowId) -> bool {
    captured_pan_current(pan, capture, receipt, live, host, live_host)
        && pan.is_some_and(|pan| !pan.visual && pan.button == MouseButton::Middle)
}

pub(in crate::gpui_frontend) struct Viewer {
    jump: jump::Jump,
    parent: WeakEntity<DiagramStudio>,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    popout: bool,
    attached_to_parent: bool,
    rehosting: bool,
    transfer_source: Option<hash_dock::Gesture>,
    transfer_host: Option<(AnyWindowHandle, bool)>,
    transfer_document: Option<ViewerDocument>,
    open: bool,
    notice: Option<String>,
    key: FloatingWindowKey,
    owner: MountOwner,
    receipt: Receipt,
    focus: FocusHandle,
    canvas_focus: FocusHandle,
    pub(in crate::gpui_frontend) resize_focus: FocusHandle,
    camera: Camera,
    viewport: (f32, f32),
    frame: Option<preview::Frame>,
    visual: Option<visual_canvas::VisualViewerSnapshot>,
    visual_center: Option<multi_launcher::diagram::ScenePoint>,
    raster_center: Option<multi_launcher::diagram::ScenePoint>,
    pan: Option<VisualPan>,
    middle_click: Option<Receipt>,
    minimap: Option<ViewerMinimap>,
    status: String,
    locked: bool,
}

pub(super) fn document_key(studio: &DiagramStudio) -> Option<ViewerDocument> {
    let document = studio.document.as_ref()?;
    if let Some(revision) = document.visual_revision() {
        Some(ViewerDocument::Visual { document: studio.identity.clone(), revision })
    } else {
        let session = document.session()?;
        Some(ViewerDocument::Mermaid(RenderKey::new(studio.identity.clone(), session.revision(), RenderOptions::default())))
    }
}

fn source_current(studio: &DiagramStudio, cx: &App) -> bool {
    studio.document.as_ref().is_some_and(|document| {
        document.visual_revision().is_some() || document.session()
            .is_some_and(|session| session.draft() == studio.source.read(cx).value().as_str())
    })
}

impl DiagramStudio {
    pub(super) fn publish_viewer(&mut self, cx: &mut Context<Self>) {
        if self.viewer.is_some() && self.document.as_ref().and_then(DiagramDocumentController::visual_revision).is_some() {
            self.hydrate_visual_assets(cx);
        }
        if let Some(child) = self.viewer.clone()
            && !child.update(cx, |viewer, cx| viewer.publish(self, cx))
        {
            self.retire_viewer(cx);
            let root = self.root.clone();
            cx.spawn(async move |_, cx| {
                let _ = root.update(cx, |root, cx| {
                    if root.diagram_viewer(cx).is_none() {
                        root.floating_workspace.unmount(VIEWER_KEY);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub(super) fn retire_viewer(&mut self, cx: &mut Context<Self>) {
        if let Some(child) = self.viewer.take() {
            let id = child.entity_id();
            child.update(cx, |viewer, cx| viewer.retire(cx));
            let root = self.root.clone();
            cx.spawn(async move |_, cx| {
                let _ = root.update(cx, |root, cx| root.retire_diagram_viewer(id, cx));
            }).detach();
        }
    }

    pub(super) fn open_or_focus_viewer(
        &mut self, current: Option<gpui::EntityId>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let studio = self;
        let mount = studio.mount.clone();
        let document = document_key(studio);
        if studio.viewer.as_ref().map(Entity::entity_id) != current { return; }
        if !studio.input_owner_current(window, cx)
            || window.has_active_prompt()
            || studio.busy()
            || studio.pending()
            || studio.source.read(cx).has_active_composition()
            || !studio.sync_source(cx)
            || document_key(studio) != document
        {
            return;
        }
        let root = studio.root.clone();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                if window.has_active_dialog(cx) {
                    return;
                }
                let Some(parent) = root.diagram_studio.clone() else {
                    return;
                };
                let studio = parent.read(cx);
                let source_host_current = studio.mounted(window.window_handle().window_id(), studio.popout)
                    && window.is_window_active() && !window.has_active_prompt()
                    && checked_native_window(window).ok().flatten() == studio.native
                    && studio.native.is_some_and(|native| current_foreground_identity() == Some(native.identity))
                    && if studio.popout {
                        root.diagram_studio_popup.as_ref().is_some_and(|popup| popup.window.window_id() == studio.host.window_id() && popup.native == studio.native)
                    } else { root.diagram_input_allowed(FLOATING_KEY, window, cx) };
                if !source_host_current || !studio.mount.matches(&mount)
                    || studio.busy()
                    || studio.pending()
                    || document_key(studio) != document
                    || studio.viewer.as_ref().map(Entity::entity_id) != current
                    || studio.source.read(cx).has_active_composition()
                    || !source_current(studio, cx)
                {
                    return;
                }
                let parent_popout = studio.popout;
                let fresh = studio.viewer.is_none();
                if fresh && (root.diagram_viewer_view.is_some() || root.diagram_viewer_popup.is_some() || !root.diagram_viewer_retiring.is_empty()) {
                    return;
                }
                let child = if let Some(view) = &studio.viewer {
                    view.clone()
                } else {
                    let Some(child) = parent.update(cx, |studio, cx| {
                        let child = Viewer::open(studio, VIEWER_KEY, cx)?;
                        studio.viewer = Some(child.clone());
                        studio.publish_viewer(cx);
                        cx.notify();
                        Some(child)
                    }) else {
                        return;
                    };
                    root.diagram_viewer_view = Some(child.clone());
                    child
                };
                if child.read(cx).popout {
                    root.reveal_diagram_viewer(window, parent_popout, cx);
                    return;
                }
                if let Some(mount) = child.read(cx).mount() {
                    let preference = multi_launcher::settings::UtilityToolKey::parse("diagram-viewer").ok()
                        .and_then(|key| root.utility_presentations.preference(key));
                    if !parent_popout {
                        root.mount_diagram_frame(VIEWER_KEY, mount);
                        root.raise_floating_workspace_window(VIEWER_KEY, mount, window, cx);
                    } else if !fresh {
                        root.reveal_docked_diagram_viewer(window, cx);
                    }
                    if fresh && super::diagram_viewer_cold_popout(parent_popout, preference) {
                        let child = child.clone();
                        window.defer(cx, move |window, app| { let _ = child.update(app, |view, cx| view.request_rehost(window, cx)); });
                    }
                    cx.notify();
                }
            });
        });
    }
}

impl RootWindow {
    fn return_diagram_viewer_focus(&self, parent_mount: &MountReceipt, window: &Window, cx: &mut Context<Self>) {
        #[cfg(not(windows))]
        { let _ = (parent_mount, window, cx); return; }
        #[cfg(windows)]
        {
            let Some(source) = checked_native_window(window).ok().flatten() else { return; };
            if current_foreground_identity() != Some(source.identity)
                || !self.diagram_viewer_popup.as_ref().is_some_and(|p| p.native == Some(source) && p.window.window_id() == window.window_handle().window_id())
                || self.restart_admission.is_fenced() { return; }
            let Some(parent) = self.diagram_studio.clone() else { return; };
            let studio = parent.read(cx);
            if !parent_mount.matches(&studio.mount) || !parent_mount.is_current() || !studio.mounted(studio.host.window_id(), studio.popout) { return; }
            let (host, popout) = (studio.host, studio.popout);
            let Some(native) = studio.native else { return; };
            if popout && !self.diagram_studio_popup.as_ref().is_some_and(|p| p.window.window_id() == host.window_id() && p.native == Some(native)) { return; }
            if !popout && (!self.root_window.is_some_and(|root| root.window_id() == host.window_id()) || self.native_window != Some(native)) { return; }
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let expected = visibility.request_revision.load(Ordering::Acquire);
            let mut revision = expected;
            let mut was_visible = true;
            let mut shown = popout;
            if !popout {
                let _ = visibility.claim_without_visibility_request(|| {
                    if visibility.request_revision.load(Ordering::Acquire) != expected || current_foreground_identity() != Some(source.identity) || !parent_mount.is_current() { return 0; }
                    was_visible = visibility.visible.load(Ordering::Acquire);
                    revision = if was_visible { expected } else { visibility.set_visible(true).0 };
                    shown = set_native_window_visible(native, true).is_ok();
                    if !shown && !was_visible { visibility.set_visible(false); let _ = set_native_window_visible(native, false); }
                    revision
                });
            }
            if !shown { return; }
            let mount = parent_mount.clone();
            let guard = AtomicU64::new(1);
            let activated = activate_for_secondary_window_if(&guard, 1, native, Some(source.identity), &||
                mount.is_current() && !admission.is_fenced() && visibility.request_revision.load(Ordering::Acquire) == revision
                && (popout || visibility.is_current(revision, true)));
            if !activated {
                if !popout && !was_visible {
                    let _ = visibility.claim_without_visibility_request(|| {
                        if visibility.is_current(revision, true) { visibility.set_visible(false); let _ = set_native_window_visible(native, false); }
                        revision
                    });
                }
                return;
            }
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                for _ in 0..100 {
                    if current_foreground_identity() == Some(native.identity) || !mount.is_current() || admission.is_fenced() { break; }
                    cx.background_executor().timer(Duration::from_millis(10)).await;
                }
                if current_foreground_identity() != Some(native.identity) || !mount.is_current() || admission.is_fenced() { return; }
                let Some(root) = root.upgrade() else { return; };
                let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                    if !mount.is_current() || !visibility.is_current(revision, true) && !popout
                        || checked_native_window(window).ok().flatten() != Some(native) || window.has_active_dialog(cx) || window.has_active_prompt()
                        || current_foreground_identity() != Some(native.identity) || !root.diagram_studio.as_ref().is_some_and(|v| v == &parent)
                    { return; }
                    if !popout && let Some(mount) = root.sync_diagram_studio_workspace_mount(cx) {
                        root.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
                    }
                    parent.update(cx, |studio, cx| { if studio.mount.matches(&mount) { studio.focus_host(window, cx); } });
                });
            }).detach();
        }
    }

    fn reveal_docked_diagram_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(windows))]
        { let _ = (window, cx); return; }
        #[cfg(windows)]
        {
            let (Some(host), Some(native), Some(source)) = (self.root_window, self.native_window, checked_native_window(window).ok().flatten()) else { return; };
            let Some(view) = self.diagram_viewer(cx) else { return; };
            let viewer = view.read(cx);
            if viewer.popout || viewer.rehosting || viewer.attached_to_parent || !viewer.mounted(host.window_id(), false)
                || !viewer.transfer_parent_current(cx) { return; }
            let receipt = viewer.receipt();
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let expected = visibility.request_revision.load(Ordering::Acquire);
            if !self.diagram_studio_popup.as_ref().is_some_and(|p| p.native == Some(source) && p.window.window_id() == window.window_handle().window_id()) { return; }
            let Some(permit) = admission.admit() else { return; };
            let mut was_visible = true;
            let mut claimed = false;
            let Some(revision) = visibility.claim_without_visibility_request(|| {
                if visibility.request_revision.load(Ordering::Acquire) != expected || !receipt.child.is_current()
                    || !receipt.parent.is_current() || !json_utility::native_host_current(&visibility, expected, Some(source), true)
                { return 0; }
                was_visible = visibility.visible.load(Ordering::Acquire);
                let revision = if was_visible { expected } else { visibility.set_visible(true).0 };
                if set_native_window_visible(native, true).is_err() {
                    if !was_visible { visibility.set_visible(false); let _ = set_native_window_visible(native, false); }
                    return revision;
                }
                claimed = true;
                revision
            }) else { return; };
            if !claimed { return; }
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let current = root.update(cx, |root, cx| root.diagram_viewer(cx).is_some_and(|v| v == view
                    && v.read(cx).receipt.matches(&receipt) && v.read(cx).transfer_parent_current(cx)
                    && v.read(cx).mounted(host.window_id(), false) && !v.read(cx).rehosting && !v.read(cx).attached_to_parent)).unwrap_or(false);
                let guard = AtomicU64::new(1);
                let activated = current && activate_for_secondary_window_if(&guard, 1, native, Some(source.identity), &||
                    receipt.child.is_current() && receipt.parent.is_current() && !admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, Some(source), true)
                    && visibility.is_current(revision, true));
                if activated {
                    for _ in 0..100 {
                        if current_foreground_identity() == Some(native.identity) || !visibility.is_current(revision, true) || !receipt.child.is_current() { break; }
                        cx.background_executor().timer(Duration::from_millis(10)).await;
                    }
                }
                if !activated || current_foreground_identity() != Some(native.identity) {
                    if !was_visible {
                        let _ = visibility.claim_without_visibility_request(|| {
                            if visibility.is_current(revision, true) { visibility.set_visible(false); let _ = set_native_window_visible(native, false); }
                            revision
                        });
                    }
                    return;
                }
                let Some(root) = root.upgrade() else { return; };
                let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                    if !admission.is_fenced() && visibility.is_current(revision, true)
                        && checked_native_window(window).ok().flatten() == Some(native)
                        && current_foreground_identity() == Some(native.identity) && !window.has_active_dialog(cx)
                        && root.diagram_viewer(cx).is_some_and(|v| v == view && v.read(cx).receipt.matches(&receipt))
                    { root.focus_attached_diagram_viewer(&receipt, window, cx); }
                });
            }).detach();
        }
    }

    fn reveal_diagram_viewer(&mut self, window: &mut Window, source_popout: bool, cx: &mut Context<Self>) {
        let (Some(view), Some(popup), Some(source)) = (self.diagram_viewer_view.clone(), self.diagram_viewer_popup.as_ref(), checked_native_window(window).ok().flatten()) else { return; };
        let (Some(native), host) = (popup.native, popup.window) else { return; };
        let receipt = view.read(cx).receipt();
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let Some(permit) = admission.admit() else { return; };
        let root = cx.entity().downgrade();
        let guard = Arc::new(AtomicU64::new(1));
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let current = root.update(cx, |root, cx| root.diagram_viewer_view.as_ref().is_some_and(|v| v == &view)
                && root.diagram_viewer_popup.as_ref().is_some_and(|p| p.window.window_id() == host.window_id() && p.native == Some(native))
                && view.read(cx).receipt.matches(&receipt) && view.read(cx).popout).unwrap_or(false);
            if !current || !receipt.child.is_current() || !receipt.parent.is_current() { return; }
            let activated = activate_for_secondary_window_if(&guard, 1, native, Some(source.identity), &||
                receipt.child.is_current() && receipt.parent.is_current() && !admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, Some(source), source_popout));
            if !activated || !checked_hash_popup_visible(native) || current_foreground_identity() != Some(native.identity) { return; }
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if view.receipt.matches(&receipt) && view.mounted(window.window_handle().window_id(), true)
                    && current_foreground_identity() == Some(native.identity) && !window.has_active_dialog(cx) {
                    view.focus(window, cx);
                    cx.notify();
                }
            });
        }).detach();
    }

    fn sync_diagram_viewer_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let mount = self.root_window.and_then(|host| {
            let viewer = self.diagram_viewer_view.as_ref()?.read(cx);
            viewer.mounted(host.window_id(), false).then(|| viewer.mount()).flatten()
        });
        if let Some(mount) = mount { self.mount_diagram_frame(VIEWER_KEY, mount); }
        else { self.floating_workspace.unmount(VIEWER_KEY); }
        mount
    }

    pub(in crate::gpui_frontend) fn rendered_diagram_viewer_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let (Some(host), Some(view)) = (self.root_window, self.diagram_viewer(cx)) else {
            self.floating_workspace.unmount(VIEWER_KEY);
            return None;
        };
        let viewer = view.read(cx);
        let mount = viewer.mount();
        let staged_dock = viewer.rehosting && viewer.transfer_source.is_some() && staged_root_dock_current(
            viewer.transfer_host.map(|(_, popout)| popout), viewer.transfer_parent_current(cx),
            transfer_document_current(viewer.transfer_document.as_ref(), &viewer.receipt),
            mount.is_some_and(|mount| self.floating_workspace.is_mounted(VIEWER_KEY, mount)),
        );
        if !render_root_viewer(viewer.rehosting, viewer.attached_to_parent, viewer.mounted(host.window_id(), false), staged_dock) {
            self.floating_workspace.unmount(VIEWER_KEY);
            return None;
        }
        if viewer.rehosting { return mount; }
        self.sync_diagram_viewer_mount(cx)
    }

    fn focus_attached_diagram_viewer(&mut self, receipt: &Receipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.diagram_viewer(cx) else { return false; };
        let Some(parent) = self.diagram_studio.as_ref() else { return false; };
        let viewer = view.read(cx);
        let Some(host) = self.root_window else { return false; };
        let Some(native) = self.native_window else { return false; };
        let Some(mount) = viewer.mount() else { return false; };
        if viewer.rehosting || viewer.popout || viewer.attached_to_parent || !viewer.mounted(host.window_id(), false)
            || !viewer.accepts(receipt, parent.read(cx), cx) || !self.floating_workspace.is_mounted(VIEWER_KEY, mount)
            || window.window_handle().window_id() != host.window_id() || !window.is_window_active()
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || window.has_active_prompt() || window.has_active_dialog(cx) || self.restart_admission.is_fenced()
        { return false; }
        self.raise_floating_workspace_window(VIEWER_KEY, mount, window, cx);
        view.update(cx, |viewer, cx| viewer.focus(window, cx));
        cx.notify();
        true
    }

    pub(in crate::gpui_frontend) fn focus_diagram_viewer_dock(&mut self, receipt: &MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.diagram_viewer(cx) else { return false; };
        let viewer = view.read(cx);
        let Some(mount) = viewer.mount() else { return false; };
        let Some(native) = self.native_window else { return false; };
        // This stage runs before the shared dock owner activates the root HWND.
        let current = staged_viewer_focus_current(
            !viewer.locked && viewer.accepts_dock(receipt, window.window_handle().window_id()),
            viewer.transfer_parent_current(cx),
            self.floating_workspace.is_mounted(VIEWER_KEY, mount),
            self.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && checked_native_window(window).ok().flatten() == Some(native),
            window.has_active_prompt() || !self.utility_dock_focus_available(window, cx) || self.restart_admission.is_fenced(),
        );
        if !current || !self.floating_workspace.raise(VIEWER_KEY) { return false; }
        let focused = view.update(cx, |view, cx| {
            view.focus(window, cx);
            view.focus.is_focused(window)
        });
        cx.notify();
        focused && self.floating_workspace.is_mounted(VIEWER_KEY, mount)
            && self.floating_workspace.focused_window() == Some(VIEWER_KEY)
    }

    pub(in crate::gpui_frontend) fn diagram_viewer(&self, cx: &App) -> Option<Entity<Viewer>> {
        let view = self.diagram_viewer_view.clone()?;
        self.diagram_studio.as_ref()?.read(cx).viewer.as_ref().is_some_and(|child| child == &view).then_some(view)
    }

    pub(super) fn retire_diagram_viewer(&mut self, id: gpui::EntityId, cx: &mut Context<Self>) {
        if self.diagram_viewer_view.as_ref().is_none_or(|view| view.entity_id() != id) { return; }
        self.drain_host_geometry::<Viewer>(cx, true);
        let view = self.diagram_viewer_view.take().unwrap();
        if let Some(parent) = self.diagram_studio.clone() {
            parent.update(cx, |studio, cx| {
                if studio.viewer.as_ref().is_some_and(|child| child.entity_id() == id) {
                    studio.retire_viewer(cx);
                }
            });
        }
        if view.read(cx).open { view.update(cx, |view, cx| view.retire(cx)); }
        self.floating_workspace.unmount(VIEWER_KEY);
        if let Some(popup) = self.diagram_viewer_popup.take() {
            let retiring = RetiringHashWindow { window: popup.window, native_window: popup.native };
            self.diagram_viewer_retiring.push(retiring);
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                if remove_and_wait_for_hash_window(cx, retiring).await {
                    let _ = root.update(cx, |root, cx| {
                        root.diagram_viewer_retiring.retain(|old| old.window.window_id() != retiring.window.window_id());
                        cx.notify();
                    });
                }
            }).detach();
        }
        cx.notify();
    }

    // Check GPUI's active dialog before borrowing any retained entity for delivery.
    fn diagram_input_allowed(&self, key: FloatingWindowKey, window: &Window, cx: &App) -> bool {
        self.root_window
            .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && self.floating_workspace.focused_window() == Some(key)
            && self.floating_workspace_host_is_current()
            && window.is_window_active()
            && !window.has_active_prompt()
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }

    pub(in crate::gpui_frontend) fn focus_diagram_viewer(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !window.has_active_dialog(cx)
            && let Some(view) = self.diagram_viewer(cx)
            && self.diagram_input_allowed(VIEWER_KEY, window, cx)
            && !view.read(cx).locked
        {
            view.update(cx, |viewer, cx| {
                if resize {
                    viewer.resize_focus.focus(window, cx);
                } else if !viewer.owns_focus(window, cx) {
                    viewer.focus(window, cx);
                }
            });
        }
    }

    pub(super) fn close_diagram_viewer(
        &mut self,
        receipt: &Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(parent) = self.diagram_studio.clone() else {
            return;
        };
        let Some(child) = self.diagram_viewer(cx) else {
            return;
        };
        let viewer = child.read(cx);
        let host_current = viewer.open && !viewer.rehosting && viewer.host.window_id() == window.window_handle().window_id()
            && window.is_window_active() && !window.has_active_prompt()
            && checked_native_window(window).ok().flatten() == viewer.native
            && viewer.native.is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && if viewer.popout {
                self.diagram_viewer_popup.as_ref().is_some_and(|popup| popup.window.window_id() == viewer.host.window_id() && popup.native == viewer.native)
            } else {
                self.diagram_input_allowed(VIEWER_KEY, window, cx)
                    && viewer.mount().is_some_and(|mount| self.floating_workspace.is_mounted(VIEWER_KEY, mount))
            };
        if !host_current
            || !viewer.accepts(receipt, parent.read(cx), cx)
        {
            return;
        }
        let was_popout = viewer.popout;
        if was_popout { self.return_diagram_viewer_focus(&receipt.parent, window, cx); }
        parent.update(cx, |studio, cx| {
            studio.retire_viewer(cx);
            cx.notify();
        });
        self.floating_workspace.unmount(VIEWER_KEY);
        if !was_popout { self.focus_focused_floating_window(window, cx); }
        cx.notify();
    }
}

impl Viewer {
    fn detached_raster_caption_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !detached_raster_caption_supported(self.visual.is_some(), self.frame.is_some(), self.popout,
            self.attached_to_parent, self.rehosting, self.locked)
            || !self.mounted(window.window_handle().window_id(), true) || window.has_active_prompt()
            || window.has_active_dialog(cx) || self.native.is_none()
            || checked_native_window(window).ok().flatten() != self.native { return false; }
        let contexts = window.context_stack();
        if context_stack_has_primary(&contexts, "Dialog") || context_stack_has_primary(&contexts, "AlertDialog")
            || context_stack_has_primary(&contexts, "PopupMenu") { return false; }
        self.parent.upgrade().is_some_and(|parent| self.accepts(&self.receipt, parent.read(cx), cx))
            && self.root.upgrade().is_some_and(|root| {
                root.read(cx).diagram_viewer_popup.as_ref().is_some_and(|popup|
                    popup.window.window_id() == self.host.window_id() && popup.native == self.native)
            })
    }

    fn attached_canvas_drag_payload(&self, cx: &App) -> Option<FloatingWorkspacePointerPayload> {
        if !attached_raster_drag_supported(self.visual.is_some(), self.frame.is_some(), self.popout,
            self.attached_to_parent, self.rehosting, self.locked) { return None; }
        let mount = self.mount()?;
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        if !root.root_window.is_some_and(|host| host.window_id() == self.host.window_id())
            || !root.floating_workspace.is_mounted(VIEWER_KEY, mount) { return None; }
        let capture = root.floating_workspace.reserved_capture(VIEWER_KEY, mount, floating_workspace::PointerKind::Move)?;
        let available = root.root_body_viewport.unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
        let geometry = root.floating_workspace.fitted_rect(VIEWER_KEY, VIEWER_SIZE, available)?;
        Some(FloatingWorkspacePointerPayload { capture, resize: None, geometry })
    }

    fn attached_canvas_drag_current(&self, receipt: &Receipt, capture: floating_workspace::PointerCapturePayload,
        image: &Arc<gpui_kit::RenderImage>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !attached_raster_drag_supported(self.visual.is_some(), self.frame.is_some(), self.popout,
            self.attached_to_parent, self.rehosting, self.locked)
            || capture.window != VIEWER_KEY || capture.kind != floating_workspace::PointerKind::Move
            || self.mount() != Some(capture.mount) || !receipt.matches(&self.receipt)
            || !self.frame.as_ref().is_some_and(|frame| Arc::ptr_eq(&frame.image, image))
            || window.window_handle().window_id() != self.host.window_id() || !window.is_window_active()
            || self.native.is_none() || checked_native_window(window).ok().flatten() != self.native
            || window.has_active_prompt() || window.has_active_dialog(cx) { return false; }
        let contexts = window.context_stack();
        if context_stack_has_primary(&contexts, "Dialog") || context_stack_has_primary(&contexts, "AlertDialog") { return false; }
        self.parent.upgrade().is_some_and(|parent| self.accepts(receipt, parent.read(cx), cx))
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window.is_some_and(|host| host.window_id() == self.host.window_id())
                    && root.native_window == self.native
                    && root.floating_workspace_host_is_current()
                    && root.floating_workspace.reserved_capture(VIEWER_KEY, capture.mount, floating_workspace::PointerKind::Move) == Some(capture)
            })
    }

    fn image_center(&self) -> multi_launcher::diagram::ScenePoint {
        self.raster_center.or_else(|| self.frame.as_ref().map(|frame| multi_launcher::diagram::ScenePoint {
            x: f64::from(frame.width) * 0.5, y: f64::from(frame.height) * 0.5,
        })).unwrap_or_default()
    }

    fn keyboard_navigate(&mut self, action: super::camera_keyboard::Navigation, receipt: &Receipt,
        painted: Option<(gpui::Bounds<Pixels>, gpui::Bounds<Pixels>)>, minimap: Option<multi_launcher::diagram::SceneRect>,
        image: Option<&Arc<gpui_kit::RenderImage>>,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some((bounds, visible)) = painted else { return; };
        if visible.size.width <= px(0.) || visible.size.height <= px(0.)
            || self.viewport != (bounds.size.width.as_f32(), bounds.size.height.as_f32())
            || !self.input_current(receipt, window, cx) || self.pan.is_some() || self.minimap.is_some()
            || !self.parent.upgrade().is_some_and(|parent| parent.read(cx).camera_composition_ready(cx))
        { return; }
        let visual = self.visual.is_some();
        if visual && super::camera_keyboard::over_minimap(minimap, window.mouse_position()) { return; }
        if !visual && !self.frame.as_ref().zip(image).is_some_and(|(frame, image)| Arc::ptr_eq(&frame.image, image)) { return; }
        let (center, zoom) = if visual { (self.visual_center(), self.visual_zoom()) }
            else { (self.image_center(), f64::from(self.camera.zoom(self.viewport, self.frame.as_ref()))) };
        let Some((center, zoom)) = action.apply(center, zoom) else { return; };
        if visual { self.visual_center = Some(center); } else { self.raster_center = Some(center); }
        self.camera = Camera::Manual(zoom as f32);
        cx.notify();
    }

    fn visual_center(&self) -> multi_launcher::diagram::ScenePoint {
        self.visual_center.or_else(|| self.visual.as_ref()?.bounds().map(|bounds| multi_launcher::diagram::ScenePoint {
            x: (bounds.min.x + bounds.max.x) / 2., y: (bounds.min.y + bounds.max.y) / 2.,
        })).unwrap_or_default()
    }

    fn visual_zoom(&self) -> f64 {
        match self.camera {
            Camera::Manual(zoom) => f64::from(zoom),
            Camera::Fit => self.visual.as_ref().and_then(|visual| visual.bounds()).map_or(1., |bounds| {
                visual_fit(self.viewport, (bounds.width(), bounds.height()))
            }),
        }
    }

    fn step_camera(&self, zoom: f32, factor: f32) -> Camera {
        Camera::step(zoom, factor)
    }

    fn move_pan(&mut self, position: gpui::Point<Pixels>, pressed: Option<MouseButton>, receipt: &Receipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.matches(&self.receipt) { return; }
        let Some(pan) = self.pan.as_ref() else { return; };
        if pressed != Some(pan.button) || self.visual.is_some() != pan.visual
            || (!pan.visual && self.frame.is_none()) || !self.input_current(receipt, window, cx) {
            self.pan = None;
            cx.notify();
            return;
        }
        let (start, center, zoom, visual, moved) = (pan.start, pan.center, pan.zoom, pan.visual, pan.moved);
        if position == start && !moved { return; }
        if let Some(pan) = self.pan.as_mut() {
            pan.moved = true;
            if !near_pan_start(start, position) { pan.click_eligible = false; }
        }
        if let Some(center) = visual_pan_center(center, (f64::from((position.x - start.x).as_f32()), f64::from((position.y - start.y).as_f32())), zoom) {
            if visual { self.visual_center = Some(center); } else { self.raster_center = Some(center); }
            self.camera = Camera::Manual(zoom as f32);
        }
        cx.notify();
    }

    pub(super) fn transfer_pending(&self) -> bool { self.rehosting }
    fn transfer_parent_current(&self, cx: &App) -> bool {
        self.parent.upgrade().is_some_and(|parent| self.accepts(&self.receipt, parent.read(cx), cx))
    }
    pub(in crate::gpui_frontend) fn accepts_dock(&self, receipt: &MountReceipt, window: WindowId) -> bool {
        self.rehosting && transfer_document_current(self.transfer_document.as_ref(), &self.receipt)
            && self.receipt.child.matches(receipt) && self.mounted(window, false)
    }

    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.host.window_id() == id && self.mount().is_some()
    }

    fn replace_host(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, cx: &mut Context<Self>) {
        self.attached_to_parent = self.parent.upgrade().is_some_and(|parent| {
            let parent = parent.read(cx);
            parent.popout && parent.host.window_id() == host.window_id()
        });
        self.host = host;
        self.native = native;
        self.pan = None;
        self.minimap = None;
        self.receipt.child = self.owner.attach();
        cx.notify();
    }

    fn host_current(&self, window: &mut Window, cx: &App) -> bool {
        self.open && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active() && !window.has_active_prompt()
            && checked_native_window(window).ok().flatten() == self.native
            && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                if self.popout {
                    root.diagram_viewer_popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host.window_id() && popup.native == self.native)
                } else if self.attached_to_parent {
                    root.diagram_studio_popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host.window_id() && popup.native == self.native)
                } else {
                    self.mount().is_some_and(|mount| root.floating_workspace.is_mounted(self.key, mount))
                        && root.diagram_input_allowed(self.key, window, cx)
                }
            })
    }

    pub(in crate::gpui_frontend) fn open(
        studio: &DiagramStudio,
        key: FloatingWindowKey,
        cx: &mut Context<DiagramStudio>,
    ) -> Option<Entity<Self>> {
        let host = studio.host;
        if !studio.mounted(host.window_id(), studio.popout) || studio.busy() || studio.pending() {
            return None;
        }
        let owner = MountOwner::default();
        let receipt = Receipt {
            child: owner.attach(),
            parent: studio.mount.clone(),
            document: document_key(studio)?,
        };
        let mut view = Self {
            parent: cx.weak_entity(),
            root: studio.root.clone(),
            host,
            native: studio.native,
            popout: false,
            attached_to_parent: studio.popout,
            rehosting: false,
            transfer_source: None,
            transfer_host: None,
            transfer_document: None,
            open: true,
            notice: None,
            key,
            owner,
            receipt,
            focus: cx.focus_handle(),
            canvas_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            camera: Camera::Fit,
            viewport: (0., 0.),
            frame: None,
            visual: None,
            visual_center: None,
            raster_center: None,
            pan: None,
            middle_click: None,
            minimap: None,
            status: String::new(),
            jump: jump::Jump::default(),
            locked: false,
        };
        view.copy_preview(studio);
        Some(cx.new(|_| view))
    }

    fn copy_preview(&mut self, studio: &DiagramStudio) {
        self.visual = studio.visual_viewer_snapshot();
        if let Some(visual) = &self.visual {
            self.frame = None;
            self.status = visual.error().map_or_else(|| "Read-only visual document preview".into(), str::to_owned);
            return;
        }
        let preview = &studio.preview;
        let shown = preview.frame();
        self.frame = shown.map(|(frame, _)| preview::Frame {
            image: Arc::clone(&frame.image),
            width: frame.width,
            height: frame.height,
        });
        let stale = shown.is_some_and(|(_, stale)| stale);
        self.status = match (stale, preview.pending(), preview.error()) {
            (true, true, _) => "Rendering preview… Showing last good preview".into(),
            (_, true, _) => "Rendering preview…".into(),
            (true, false, Some(error)) => format!("Stale native preview — {error}"),
            (_, false, Some(error)) => error.to_owned(),
            (true, false, None) => format!(
                "Stale native preview — {}",
                studio
                    .message
                    .as_deref()
                    .unwrap_or("The source has changed.")
            ),
            _ if self.frame.is_some() => "Current native graph preview".into(),
            _ => "No preview is available for this source.".into(),
        };
    }

    /// Publish synchronously from the parent on document, job or transition changes.
    /// A missing controller during file I/O temporarily freezes the existing view.
    pub(in crate::gpui_frontend) fn publish(
        &mut self,
        studio: &DiagramStudio,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.mount().is_none()
            || !self.receipt.parent.matches(&studio.mount)
            || !studio.mounted(studio.host.window_id(), studio.popout)
        {
            return false;
        }
        self.locked = studio.busy() || studio.pending();
        if let Some(key) = document_key(studio) {
            if std::mem::discriminant(&key) != std::mem::discriminant(&self.receipt.document) { return false; }
            if key != self.receipt.document { self.pan = None; self.minimap = None; }
            if key.identity() != self.receipt.document.identity() {
                self.camera = Camera::Fit;
                self.visual_center = None;
                self.raster_center = None;
                self.pan = None;
            }
            self.receipt.document = key;
            self.copy_preview(studio);
        } else if !studio.busy() {
            return false;
        }
        cx.notify();
        true
    }

    pub(in crate::gpui_frontend) fn mount(&self) -> Option<MountIdentity> {
        let child = &self.receipt.child;
        (child.is_current() && self.receipt.parent.is_current()).then(|| MountIdentity {
            generation: child.generation(),
            session_epoch: child.owner_identity(),
        })
    }

    pub(in crate::gpui_frontend) fn receipt(&self) -> Receipt {
        self.receipt.clone()
    }

    /// Recheck at delivery, including title-bar requests captured by the host.
    pub(in crate::gpui_frontend) fn accepts(
        &self,
        receipt: &Receipt,
        studio: &DiagramStudio,
        cx: &App,
    ) -> bool {
        !self.locked
            && receipt.matches(&self.receipt)
            && receipt.parent.matches(&studio.mount)
            && studio.mounted(studio.host.window_id(), studio.popout)
            && !studio.busy()
            && !studio.pending()
            && !studio.admission.is_fenced()
            && document_key(studio).as_ref() == Some(&receipt.document)
            && source_current(studio, cx)
    }

    fn input_current(
        &self,
        receipt: &Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mount) = self.mount() else {
            return false;
        };
        if window.window_handle().window_id() != self.host.window_id()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let contexts = window.context_stack();
        if context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog")
        {
            return false;
        }
        let Some(parent) = self.parent.upgrade() else {
            return false;
        };
        let studio = parent.read(cx);
        self.accepts(receipt, studio, cx) && self.host_current(window, cx)
            && self.mount() == Some(mount) && !self.rehosting
    }

    pub(in crate::gpui_frontend) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount().is_some()
            && !self.locked
            && window.window_handle().window_id() == self.host.window_id()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            self.focus.focus(window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount().is_some()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    pub(in crate::gpui_frontend) fn retire(&mut self, cx: &mut Context<Self>) {
        self.owner.retire();
        self.open = false;
        self.frame = None;
        self.visual = None;
        self.pan = None;
        self.minimap = None;
        cx.notify();
    }

    fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || !self.input_current(&self.receipt, window, cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let Some(source) = self.native else { return; };
        let gesture = hash_dock::Gesture {
            source, foreground_authorized: true,
            visibility_revision: root.read(cx).root_visibility.request_revision.load(Ordering::Acquire),
        };
        self.transfer_source = Some(gesture);
        self.transfer_host = Some((self.host, self.attached_to_parent));
        self.transfer_document = Some(self.receipt.document.clone());
        self.rehosting = true;
        let mount = self.receipt.child.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_hosted_rehost::<Viewer>(true, Some(gesture), mount, None, None, cx));
        }).detach();
        cx.notify();
    }

    fn request_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || !self.input_current(&self.receipt, window, cx) { return; }
        let Some(source) = self.native else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let gesture = hash_dock::Gesture { source, foreground_authorized: true,
            visibility_revision: root.read(cx).root_visibility.request_revision.load(Ordering::Acquire) };
        self.transfer_source = Some(gesture);
        self.transfer_host = Some((self.host, true));
        self.transfer_document = Some(self.receipt.document.clone());
        self.rehosting = true;
        let mount = self.receipt.child.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_hosted_rehost::<Viewer>(false, Some(gesture), mount, None, None, cx));
        }).detach();
        cx.notify();
    }
}

impl utility_host::HostedUtility for Viewer {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::DiagramViewer;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "diagram-viewer";
    const TITLE: &'static str = "Diagram Viewer";
    const INITIAL: (f32, f32) = (920.0, 700.0);
    const MINIMUM: (f32, f32) = (480.0, 360.0);

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.diagram_viewer_view.clone() }
    fn popup(root: &RootWindow) -> Option<&utility_mount::UtilityPopup> { root.diagram_viewer_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<utility_mount::UtilityPopup> { &mut root.diagram_viewer_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.diagram_viewer_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.diagram_viewer_view.clone() { view.update(cx, |view, cx| { view.notice = value; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: multi_launcher::settings::RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == multi_launcher::settings::RememberedPresentation::Popout { root.floating_workspace.unmount(VIEWER_KEY); }
        else { root.sync_diagram_viewer_mount(cx); }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.diagram_viewer_view.as_ref().is_some_and(|view| view.read(cx).receipt.child.matches(destination))
            && root.sync_diagram_viewer_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.floating_workspace.unmount(VIEWER_KEY); cx.notify(); }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.sync_diagram_viewer_mount(cx); cx.notify(); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.diagram_viewer_view.clone() { root.retire_diagram_viewer(view.entity_id(), cx); }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn popout(&self) -> bool { self.popout }
    fn popout_activation_source(&self, _: &RootWindow) -> Option<(AnyWindowHandle, bool)> { Some((self.host, self.popout || self.attached_to_parent)) }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.transfer_parent_current(cx) && transfer_document_current(self.transfer_document.as_ref(), &self.receipt)
            && self.transfer_source.zip(self.transfer_host).is_some_and(|(gesture, (host, popout))| !modal && !window.has_active_prompt()
            && window.window_handle().window_id() == host.window_id()
            && checked_native_window(window).ok().flatten() == Some(gesture.source)
            && current_foreground_identity() == Some(gesture.source.identity)
            && json_utility::native_host_current(&root.root_visibility, gesture.visibility_revision, Some(gesture.source), popout)
            && !root.restart_admission.is_fenced() && self.receipt.parent.is_current())
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.open && self.transfer_parent_current(cx) && self.receipt.parent.is_current() && transfer_document_current(self.transfer_document.as_ref(), &self.receipt)
            && self.popout && self.native.is_some_and(|native|
            native_window_is_valid(native) && current_foreground_identity() == Some(native.identity)
                && root.diagram_viewer_popup.as_ref().is_some_and(|popup| popup.native == Some(native) && popup.window.window_id() == self.host.window_id()))
    }
    fn fenced(&self) -> bool { !self.open || !self.receipt.parent.is_current() }
    fn receipt(&self) -> MountReceipt { self.receipt.child.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { Viewer::mounted(self, id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) { self.replace_host(host, native, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if value { self.pan = None; }
        if !value {
            self.transfer_source = None;
            self.transfer_host = None;
            self.transfer_document = None;
            if self.attached_to_parent && !self.popout {
                let root = self.root.clone();
                let id = cx.entity_id();
                cx.spawn(async move |_, cx| { let _ = root.update(cx, |root, cx| root.retire_diagram_viewer(id, cx)); }).detach();
            }
        }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) { self.notice = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.notice = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { Viewer::focus(self, window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.retire(cx); }
    fn activation_lost(&mut self, cx: &mut Context<Self>) { self.pan = None; self.middle_click = None; self.minimap = None; cx.notify(); }
    fn close_blocked(&self, _: &App) -> bool { self.rehosting }
    fn allow_native_close_in_window(&mut self, id: WindowId, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.rehosting || !self.mounted(id, true) || self.native != native || window.has_active_dialog(cx) || window.has_active_prompt() { return false; }
        let mount = self.receipt.parent.clone();
        if let Some(root) = self.root.upgrade() {
            let _ = root.update(cx, |root, cx| root.return_diagram_viewer_focus(&mount, window, cx));
        }
        true
    }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.diagram_viewer_popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
            && root.diagram_viewer_view.as_ref().is_some_and(|view| view.read(cx).mounted(id, true))
    }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl Viewer {
    fn jump_scope(&self, cx: &App) -> Option<jump::Scope> {
        if !self.open || self.locked || self.rehosting || !self.receipt.child.is_current() || !self.receipt.parent.is_current()
            || self.minimap.is_some() || self.pan.is_some() { return None; }
        Some(jump::Scope {
            mount: self.receipt.child.generation(), host: self.host.window_id(), popout: self.popout,
            document: self.receipt.document.clone(), mode: ViewMode::Visual, viewer: None,
            pending: false, dirty: false,
            visibility: self.root.upgrade()?.read(cx).root_visibility.request_revision.load(Ordering::Acquire),
        })
    }

    pub(in crate::gpui_frontend) fn handle_viewer_jump(&mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let allowed = self.focus.contains_focused(window, cx) && self.input_current(&self.receipt, window, cx);
        let scope = self.jump_scope(cx);
        self.jump.key(scope, allowed, receipt, &self.root, window, cx)
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scope = self.jump_scope(cx);
        let publisher = self.jump.begin("diagram-viewer", scope, &self.root, cx, |viewer| &mut viewer.jump, Self::owns_focus);
        let zoom = if self.visual.is_some() { self.visual_zoom() as f32 } else { self.camera.zoom(self.viewport, self.frame.as_ref()) };
        let button = |order, id: &'static str, label: &'static str, camera: Option<Camera>| {
            let receipt = self.receipt();
            let hint = match id {
                "diagram-viewer-minus" => "Zoom out",
                "diagram-viewer-plus" => "Zoom in",
                _ => label,
            };
            self.jump.button(Button::new(id)
                .label(label)
                .disabled(self.locked)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.input_current(&receipt, window, cx) {
                        return;
                    }
                    if camera.is_some() && view.minimap.is_some() { return; }
                    if let Some(camera) = camera {
                        view.camera = camera;
                        if camera == Camera::Fit { view.visual_center = None; view.raster_center = None; }
                        view.pan = None;
                        cx.notify();
                    } else {
                        let root = view.root.clone();
                        let receipt = receipt.clone();
                        window.defer(cx, move |window, app| {
                            let _ = root.update(app, |root, cx| root.close_diagram_viewer(&receipt, window, cx));
                        });
                    }
                })), id, hint, order, !self.locked, cx)
        };
        let rehost_receipt = self.receipt();
        let presentation = Button::new("diagram-viewer-presentation")
            .label(if self.popout { "Dock" } else { "Pop Out" }).disabled(self.locked || self.rehosting)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.input_current(&rehost_receipt, window, cx) { return; }
                if view.popout { view.request_dock(window, cx); } else { view.request_rehost(window, cx); }
            }));
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new("Diagram Viewer"))
            .child(self.jump.button(presentation, "presentation", if self.popout { "Dock" } else { "Pop Out" }, 0, !self.locked && !self.rehosting, cx))
            .child(button(
                1, "diagram-viewer-minus",
                "−",
                Some(self.step_camera(zoom, 1. / 1.2)),
            ))
            .child(Label::new(format!("{:.0}%", zoom * 100.)))
            .child(button(
                2, "diagram-viewer-plus",
                "+",
                Some(self.step_camera(zoom, 1.2)),
            ))
            .child(button(3, "diagram-viewer-fit", "Fit", Some(Camera::Fit)))
            .child(button(
                4, "diagram-viewer-reset",
                "100%",
                Some(Camera::Manual(1.)),
            ))
            .child(button(5, "diagram-viewer-close", "Close viewer", None));
        let owner = cx.weak_entity();
        let receipt = self.receipt();
        let viewport = self.viewport;
        let host = self.host.window_id();
        let visual = self.visual.clone();
        let visual_center = self.visual_center();
        let raster = self.frame.as_ref().map(|frame| (frame.image.clone(), frame.width, frame.height));
        let raster_center = self.image_center();
        let capture = self.minimap.as_ref().map(|drag| drag.drag.capture.clone())
            .or_else(|| self.pan.as_ref().map(|pan| pan.capture.clone())).unwrap_or_else(|| Rc::new(Cell::new(false)));
        // The painted surface can receive a fresh press before its next repaint.
        let pan_capture = Rc::new(RefCell::new(capture.clone()));
        let paint_pan_capture = pan_capture.clone();
        let painted_bounds = Rc::new(Cell::new(None));
        let measure_bounds = painted_bounds.clone();
        let painted_minimap = Rc::new(Cell::new(None));
        let paint_minimap = painted_minimap.clone();
        let paint_capture = capture.clone();
        let paint_owner = owner.clone();
        let paint_receipt = receipt.clone();
        let measure = canvas(
            move |bounds, window, app| {
                let size = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
                if size != viewport && window.window_handle().window_id() == host {
                    let owner = owner.clone();
                    let receipt = receipt.clone();
                    window.defer(app, move |_, app| {
                        let _ = owner.update(app, |view, cx| {
                            if receipt.matches(&view.receipt) && view.viewport != size {
                                view.viewport = size;
                                view.minimap = None;
                                cx.notify();
                            }
                        });
                    });
                }
            },
            move |bounds, _, window, app| {
                let visible = bounds.intersect(&window.content_mask().bounds);
                measure_bounds.set(Some((bounds, visible)));
                paint_minimap.set(None);
                let resize_owner = paint_owner.clone();
                let resize_capture = paint_capture.clone();
                let resize_receipt = paint_receipt.clone();
                window.defer(app, move |_, app| {
                    let _ = resize_owner.update(app, |view, cx| {
                        if resize_receipt.matches(&view.receipt) && view.minimap.as_ref().is_some_and(|d|
                            Rc::ptr_eq(&d.drag.capture, &resize_capture) && (d.bounds != bounds || d.visible != visible)) {
                            view.minimap = None; cx.notify();
                        }
                    });
                });
                if let Some(visual) = &visual {
                    visual.paint(bounds, visual_center, f64::from(zoom), window, app);
                    if let Some(layout) = visual.minimap(bounds, visible, visual_center, f64::from(zoom)) {
                        visual_canvas::paint_minimap(&layout, window);
                        paint_minimap.set(Some(layout.frame));
                    }
                } else if let Some((image, width, height)) = &raster {
                    window.paint_quad(gpui::fill(visible, gpui::rgb(0xf8f9fb)));
                    let origin = gpui::point(
                        bounds.origin.x + bounds.size.width * 0.5 - px((raster_center.x * f64::from(zoom)) as f32),
                        bounds.origin.y + bounds.size.height * 0.5 - px((raster_center.y * f64::from(zoom)) as f32),
                    );
                    let image_bounds = gpui::Bounds { origin, size: gpui::size(px(*width as f32 * zoom), px(*height as f32 * zoom)) };
                    let _ = window.paint_image(visible, image_bounds, gpui::Corners::default(), image.clone(), 0, false);
                }
                    let owner = paint_owner.clone();
                    let receipt = paint_receipt.clone();
                    let capture = paint_capture.clone();
                    let pan_capture = paint_pan_capture.clone();
                    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let _ = owner.update(cx, |view, cx| {
                                if host == view.host.window_id() && captured_viewer_minimap_current(view.minimap.as_ref(), &capture, &receipt, &view.receipt, bounds, visible) {
                                    if event.pressed_button == Some(MouseButton::Left) && view.input_current(&receipt, window, cx) {
                                        if let Some(center) = view.minimap.as_ref().and_then(|d| d.drag.center_at(visual_canvas::point(event.position))) {
                                            let zoom = view.minimap.as_ref().unwrap().zoom;
                                            view.visual_center = Some(center); view.camera = Camera::Manual(zoom as f32);
                                        }
                                    } else { view.minimap = None; }
                                    cx.notify();
                                    return;
                                }
                                let pan_capture = pan_capture.borrow().clone();
                                if captured_pan_current(view.pan.as_ref(), &pan_capture, &receipt, &view.receipt, host, view.host.window_id()) {
                                    view.move_pan(event.position, event.pressed_button, &receipt, window, cx);
                                }
                            });
                        }
                    });
                    let owner = paint_owner.clone();
                    let receipt = paint_receipt.clone();
                    let capture = paint_capture.clone();
                    let pan_capture = paint_pan_capture.clone();
                    window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let _ = owner.update(cx, |view, cx| {
                                if event.button == MouseButton::Left && host == view.host.window_id() && captured_viewer_minimap_current(view.minimap.as_ref(), &capture, &receipt, &view.receipt, bounds, visible) {
                                    if view.input_current(&receipt, window, cx) {
                                        if let Some(center) = view.minimap.as_ref().and_then(|d| d.drag.center_at(visual_canvas::point(event.position))) {
                                            let zoom = view.minimap.as_ref().unwrap().zoom;
                                            view.visual_center = Some(center); view.camera = Camera::Manual(zoom as f32);
                                        }
                                    }
                                    view.minimap = None; cx.notify(); return;
                                }
                                let pan_capture = pan_capture.borrow().clone();
                                if captured_pan_current(view.pan.as_ref(), &pan_capture, &receipt, &view.receipt, host, view.host.window_id()) && view.pan.as_ref().is_some_and(|pan| pan.button == event.button) {
                                    let click = view.pan.as_ref().is_some_and(|pan| pan.click_eligible && near_pan_start(pan.start, event.position))
                                        && visible.contains(&event.position) && view.input_current(&receipt, window, cx);
                                    let reset = click && view.pan.as_ref().is_some_and(|pan| pan.reset_on_click);
                                    if reset {
                                        view.camera = Camera::Fit; view.visual_center = None;
                                        view.pan = None; view.middle_click = None; cx.notify(); return;
                                    }
                                    if event.button == MouseButton::Middle { view.middle_click = click.then(|| receipt.clone()); }
                                    view.move_pan(event.position, Some(event.button), &receipt, window, cx);
                                    view.pan = None; cx.notify();
                                }
                            });
                        }
                    });
                    let owner = paint_owner.clone();
                    let receipt = paint_receipt.clone();
                    let capture = paint_capture.clone();
                    let pan_capture = paint_pan_capture.clone();
                    window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let _ = owner.update(cx, |view, cx| {
                                if host == view.host.window_id() && captured_viewer_minimap_current(view.minimap.as_ref(), &capture, &receipt, &view.receipt, bounds, visible) {
                                    view.minimap = None; cx.notify(); return;
                                }
                                let pan_capture = pan_capture.borrow().clone();
                                if captured_pan_current(view.pan.as_ref(), &pan_capture, &receipt, &view.receipt, host, view.host.window_id()) { view.pan = None; cx.notify(); }
                            });
                        }
                    });
            },
        )
        .absolute()
        .size_full();
        let key_bounds = painted_bounds.clone();
        let key_image = self.frame.as_ref().map(|frame| frame.image.clone());
        let middle_capture = capture.clone();
        let middle_pan_capture = pan_capture.clone();
        let middle_bounds = painted_bounds.clone();
        let middle_image = key_image.clone();
        let middle_minimap = painted_minimap.clone();
        let painted_visual = self.visual.is_some();
        let canvas_drag = self.attached_canvas_drag_payload(cx);
        let detached_caption = self.detached_raster_caption_current(window, cx);
        let canvas_mouse = canvas_drag.clone();
        let canvas_image = key_image.clone();
        let pane = div()
            .id("diagram-viewer-canvas")
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&self.canvas_focus)
            .child(measure)
            .when(detached_caption, |pane| pane.window_control_area(gpui::WindowControlArea::Drag))
            .when_some(canvas_drag, |pane, payload| pane.on_drag(payload, |_, _, _, cx| cx.new(|_| gpui::Empty)))
            .on_mouse_down(MouseButton::Left, cx.listener({
                let receipt = self.receipt();
                move |view, event: &MouseDownEvent, window, cx| {
                    if detached_caption {
                        let popup = context_stack_has_primary(&window.context_stack(), "PopupMenu");
                        let frame_current = view.frame.as_ref().zip(canvas_image.as_ref())
                            .is_some_and(|(frame, image)| Arc::ptr_eq(&frame.image, image));
                        let bounds_current = painted_bounds.get().is_some_and(|(bounds, visible)| {
                            visible.contains(&event.position) && view.viewport == viewport
                                && view.viewport == (bounds.size.width.as_f32(), bounds.size.height.as_f32())
                        });
                        if !detached_caption_press_allowed(receipt.matches(&view.receipt),
                            view.detached_raster_caption_current(window, cx), frame_current, bounds_current, popup) {
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                    }
                    if let (Some(payload), Some(image)) = (canvas_mouse.as_ref(), canvas_image.as_ref())
                        && painted_bounds.get().is_some_and(|(_, visible)| visible.contains(&event.position))
                        && view.attached_canvas_drag_current(&receipt, payload.capture, image, window, cx) {
                        let viewer = cx.weak_entity();
                        let root = view.root.clone();
                        let payload = payload.clone();
                        let receipt = receipt.clone();
                        let image = image.clone();
                        let position = event.position;
                        // The workspace focuses the viewer while beginning capture. Deliver after this view update.
                        window.defer(cx, move |window, app| {
                            let admitted = viewer.update(app, |view, cx|
                                view.attached_canvas_drag_current(&receipt, payload.capture, &image, window, cx)
                            ).unwrap_or(false);
                            if admitted {
                                let _ = root.update(app, |root, cx| root.begin_floating_workspace_pointer_capture(&payload, position, window, cx));
                            }
                        });
                    }
                    view.middle_click = None;
                    if view.input_current(&receipt, window, cx) && painted_bounds.get().is_some_and(|(_, visible)| visible.contains(&event.position)) {
                        view.canvas_focus.focus(window, cx);
                    }
                    if view.visual.is_some() && !capture.get() && view.input_current(&receipt, window, cx) {
                        if view.pan.is_some() || view.minimap.is_some() { return; }
                        let Some((bounds, visible)) = painted_bounds.get() else { return; };
                        if view.visual_center() != visual_center || view.visual_zoom() as f32 != zoom { return; }
                        if let Some(layout) = view.visual.as_ref().and_then(|v| v.minimap(bounds, visible, visual_center, f64::from(zoom)))
                            .filter(|layout| layout.frame.contains_point(visual_canvas::point(event.position))) {
                            let pointer = visual_canvas::point(event.position);
                            let Some(drag) = visual_canvas::MinimapDrag::begin(layout, pointer, visual_center, capture.clone()) else { return; };
                            let Some(center) = drag.center_at(pointer) else { return; };
                            capture.set(true);
                            let watch = capture.clone();
                            let mount = receipt.clone();
                            let activation = cx.observe_window_activation(window, move |view, window, cx| {
                                if !window.is_window_active() && captured_viewer_minimap_current(view.minimap.as_ref(), &watch, &mount, &view.receipt, bounds, visible) {
                                    view.minimap = None; cx.notify();
                                }
                            });
                            view.visual_center = Some(center);
                            view.camera = Camera::Manual(zoom);
                            view.minimap = Some(ViewerMinimap { drag, receipt: receipt.clone(), bounds, visible, zoom: f64::from(zoom), _activation: Some(activation) });
                            cx.notify();
                            return;
                        }
                        capture.set(true);
                        let watch = capture.clone();
                        let mount = receipt.clone();
                        let host = view.host.window_id();
                        let activation = cx.observe_window_activation(window, move |view, window, cx| {
                            if !window.is_window_active() && captured_pan_current(view.pan.as_ref(), &watch, &mount, &view.receipt, host, view.host.window_id()) {
                                view.pan = None;
                                cx.notify();
                            }
                        });
                        view.pan = Some(VisualPan { start: event.position, center: view.visual_center(), zoom: view.visual_zoom(), button: MouseButton::Left, visual: true, moved: false, click_eligible: false, reset_on_click: false,
                            capture: capture.clone(), _activation: Some(activation) });
                    }
                }
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener({
                let receipt = self.receipt();
                move |view, event: &MouseDownEvent, window, cx| {
                    if context_stack_has_primary(&window.context_stack(), "PopupMenu")
                        || !view.input_current(&receipt, window, cx) { return; }
                    let old_capture = middle_pan_capture.borrow().clone();
                    let retired = !painted_visual && view.visual.is_none()
                        && raster_middle_pan_current(view.pan.as_ref(), &old_capture, &receipt, &view.receipt, host, view.host.window_id());
                    if retired {
                        // A new press supersedes a release lost outside the window, even before the camera repaints.
                        view.pan = None;
                        cx.notify();
                    }
                    let Some((bounds, visible)) = middle_bounds.get() else { return; };
                    if !visible.contains(&event.position) || view.viewport != viewport
                        || view.viewport != (bounds.size.width.as_f32(), bounds.size.height.as_f32())
                        || (detached_caption && !view.detached_raster_caption_current(window, cx)) { return; }
                    view.canvas_focus.focus(window, cx);
                    if view.minimap.is_some() || view.visual.is_some() != painted_visual
                        || !fresh_middle_pan_allowed(view.pan.as_ref(), painted_visual)
                        || (painted_visual && middle_capture.get()) { return; }
                    let (center, current_zoom) = if painted_visual {
                        if middle_minimap.get().is_some_and(|rect| rect.contains_point(visual_canvas::point(event.position))) { return; }
                        (view.visual_center(), view.visual_zoom())
                    } else {
                        if !view.frame.as_ref().zip(middle_image.as_ref()).is_some_and(|(frame, image)| Arc::ptr_eq(&frame.image, image)) { return; }
                        (view.image_center(), f64::from(view.camera.zoom(view.viewport, view.frame.as_ref())))
                    };
                    let painted_center = if painted_visual { visual_center } else { raster_center };
                    if center != painted_center || current_zoom as f32 != zoom { return; }
                    let prior_click = view.middle_click.take().is_some_and(|prior| prior.matches(&receipt));
                    // A fresh press owns a new capture, even if the previous release was lost.
                    let capture = fresh_middle_capture(&middle_capture, painted_visual, retired || view.pan.is_some());
                    capture.set(true);
                    *middle_pan_capture.borrow_mut() = capture.clone();
                    let watch = capture.clone();
                    let mount = receipt.clone();
                    let host = view.host.window_id();
                    let activation = cx.observe_window_activation(window, move |view, window, cx| {
                        if !window.is_window_active() && captured_pan_current(view.pan.as_ref(), &watch, &mount, &view.receipt, host, view.host.window_id()) {
                            view.pan = None; cx.notify();
                        }
                    });
                    view.pan = Some(VisualPan { start: event.position, center, zoom: current_zoom, button: MouseButton::Middle, visual: painted_visual,
                        moved: false, click_eligible: painted_visual, reset_on_click: painted_visual && prior_click && event.click_count >= 2,
                        capture, _activation: Some(activation) });
                    if detached_caption && view.detached_raster_caption_current(window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener({
                let receipt = self.receipt();
                move |view, event: &gpui::ScrollEvent, window, cx| {
                    if view.minimap.is_none() && (view.visual.is_some() || view.frame.is_some()) && view.input_current(&receipt, window, cx) {
                        let delta = event.delta.pixel_delta(window.line_height()).y.as_f32();
                        let current = if view.visual.is_some() { view.visual_zoom() as f32 } else { view.camera.zoom(view.viewport, view.frame.as_ref()) };
                        let Some(camera) = Camera::wheel(current, delta) else { return; };
                        view.camera = camera;
                        view.pan = None;
                        view.middle_click = None;
                        cx.notify();
                        cx.stop_propagation();
                    }
                }
            }))
            ;
        div()
            .size_full()
            .on_key_down(cx.listener({
                let receipt = self.receipt();
                move |view, event: &KeyDownEvent, window, cx| {
                    if view.minimap.is_some() && view.input_current(&receipt, window, cx) {
                        if event.keystroke.key.as_str() == "escape" { view.minimap = None; cx.notify(); }
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if !view.canvas_focus.is_focused(window) { return; }
                    let Some(action) = super::camera_keyboard::navigation(event.keystroke.key.as_str(), event.keystroke.modifiers, cfg!(target_os = "macos")) else { return; };
                    view.keyboard_navigate(action, &receipt, key_bounds.get(), painted_minimap.get(), key_image.as_ref(), window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .flex()
            .flex_col()
            .p_2()
            .gap_1()
            .track_focus(&self.focus)
            .key_context("DiagramViewerPane")
            .child(toolbar)
            .child(Label::new(self.status.clone()))
            .when_some(self.notice.clone(), |view, notice| view.child(Label::new(notice)))
            .child(pane)
            .children(publisher)
    }
}

#[cfg(test)]
mod tests {
    use super::{Camera, MountOwner, Receipt, RenderDocumentIdentity, RenderKey, RenderOptions, ViewerDocument};

    #[test]
    fn dock_focus_can_be_staged_before_native_activation() {
        use super::staged_viewer_focus_current;
        // Native activation follows this stage, so only the destination and blockers matter.
        assert!(staged_viewer_focus_current(true, true, true, true, false));
        for (accepts, parent, mounted, host, blocked) in [
            (false, true, true, true, false), (true, false, true, true, false),
            (true, true, false, true, false), (true, true, true, false, false),
            (true, true, true, true, true),
        ] {
            assert!(!staged_viewer_focus_current(accepts, parent, mounted, host, blocked));
        }
    }
    use super::{FLOATING_KEY, VIEWER_KEY};
    use crate::gpui_frontend::floating_workspace::{FloatingWorkspace, MountIdentity};

    #[::core::prelude::v1::test]
    fn only_committed_root_viewer_can_render_in_launcher() {
        assert!(super::render_root_viewer(false, false, true, false));
        assert!(!super::render_root_viewer(true, false, true, false));
        assert!(!super::render_root_viewer(false, true, true, false));
        assert!(!super::render_root_viewer(false, false, false, false));
        assert!(super::render_root_viewer(true, false, true, true));
        assert!(!super::render_root_viewer(true, true, true, true));
        assert!(!super::render_root_viewer(true, false, false, true));
    }

    #[::core::prelude::v1::test]
    fn staged_root_viewer_requires_current_dock_source_and_destination() {
        assert!(super::staged_root_dock_current(Some(true), true, true, true));
        assert!(!super::staged_root_dock_current(Some(false), true, true, true));
        assert!(!super::staged_root_dock_current(None, true, true, true));
        assert!(!super::staged_root_dock_current(Some(true), false, true, true));
        assert!(!super::staged_root_dock_current(Some(true), true, false, true));
        assert!(!super::staged_root_dock_current(Some(true), true, true, false));
    }

    #[::core::prelude::v1::test]
    fn visual_receipts_bind_kind_identity_and_revision() {
        let owner = MountOwner::default();
        let parent = MountOwner::default();
        let identity = RenderDocumentIdentity::fresh();
        let receipt = Receipt {
            child: owner.attach(), parent: parent.attach(),
            document: ViewerDocument::Visual { document: identity.clone(), revision: 7 },
        };
        let mut live = receipt.clone();
        assert!(receipt.matches(&live));
        live.document = ViewerDocument::Visual { document: identity.clone(), revision: 8 };
        assert!(!receipt.matches(&live));
        assert!(!super::transfer_document_current(Some(&receipt.document), &live));
        live.document = ViewerDocument::Visual { document: RenderDocumentIdentity::fresh(), revision: 7 };
        assert!(!receipt.matches(&live));
        live.document = ViewerDocument::Mermaid(RenderKey::new(identity, 7, RenderOptions::default()));
        assert!(!receipt.matches(&live));
        parent.retire();
        assert!(!receipt.matches(&receipt));
    }

    #[::core::prelude::v1::test]
    fn visual_pan_preserves_world_scale_and_rejects_invalid_zoom() {
        let center = multi_launcher::diagram::ScenePoint { x: 20., y: -10. };
        assert_eq!(super::visual_pan_center(center, (10., -20.), 0.5),
            Some(multi_launcher::diagram::ScenePoint { x: 0., y: 30. }));
        assert!(super::visual_pan_center(center, (1., 1.), 0.).is_none());
        assert!(super::visual_pan_center(center, (f64::NAN, 1.), 1.).is_none());
    }

    #[::core::prelude::v1::test]
    fn visual_fit_uses_stock_inset_and_zoom_bounds() {
        assert_eq!(super::visual_fit((548., 408.), (1000., 720.)), 0.5);
        assert_eq!(super::visual_fit((20., 20.), (1000., 1000.)), 0.025);
        assert_eq!(super::visual_fit((100., 100.), (0., 0.)), 8.);
        assert_eq!(super::visual_fit((f32::NAN, 100.), (10., 10.)), 1.);
        assert_eq!(Camera::step(0.025, 1. / 1.2), Camera::Manual(0.025));
        assert_eq!(Camera::step(8., 1.2), Camera::Manual(8.));
    }

    #[::core::prelude::v1::test]
    fn pan_capture_retires_on_fast_release_exit_or_deactivation_without_touching_replacement() {
        use std::{cell::Cell, rc::Rc};
        use super::gpui::px;
        use crate::gpui_frontend::WindowId;
        let child = MountOwner::default();
        let parent = MountOwner::default();
        let receipt = Receipt { child: child.attach(), parent: parent.attach(),
            document: ViewerDocument::Visual { document: RenderDocumentIdentity::fresh(), revision: 1 } };
        let capture = Rc::new(Cell::new(false));
        let host = WindowId::from(4);
        assert!(!capture.replace(true));
        let mut pan = Some(super::VisualPan { start: super::gpui::point(px(0.), px(0.)),
            center: multi_launcher::diagram::ScenePoint::default(), zoom: 1., button: super::MouseButton::Middle, visual: false,
            moved: false, click_eligible: false, reset_on_click: false, capture: capture.clone(), _activation: None });
        assert!(super::captured_pan_current(pan.as_ref(), &capture, &receipt, &receipt, host, host));
        assert!(!super::captured_pan_current(pan.as_ref(), &capture, &receipt, &receipt, host, WindowId::from(5)));
        // All three cancellation paths retire the live capture, even before repaint.
        for _ in ["release", "exit", "deactivation"] {
            pan = None;
            assert!(!super::captured_pan_current(pan.as_ref(), &capture, &receipt, &receipt, host, host));
            let replacement = Rc::new(Cell::new(true));
            pan = Some(super::VisualPan { start: super::gpui::point(px(0.), px(0.)),
                center: multi_launcher::diagram::ScenePoint::default(), zoom: 1., button: super::MouseButton::Left, visual: true,
                moved: false, click_eligible: false, reset_on_click: false, capture: replacement, _activation: None });
            assert!(!super::captured_pan_current(pan.as_ref(), &capture, &receipt, &receipt, host, host));
        }
        let mut newer = receipt.clone();
        newer.document = ViewerDocument::Visual { document: RenderDocumentIdentity::fresh(), revision: 2 };
        assert!(!super::captured_pan_current(pan.as_ref(), &capture, &receipt, &newer, host, host));
    }

    #[::core::prelude::v1::test]
    fn viewer_transfer_keeps_camera_and_rejects_changed_publication() {
        let child = MountOwner::default();
        let parent = MountOwner::default();
        let original = Receipt {
            child: child.attach(),
            parent: parent.attach(),
            document: ViewerDocument::Mermaid(RenderKey::new(RenderDocumentIdentity::fresh(), 4, RenderOptions::default())),
        };
        let camera = Camera::Manual(1.75);
        let expected = original.document.clone();
        let mut destination = original.clone();
        destination.child = child.attach();
        assert!(!original.matches(&destination));
        assert!(super::transfer_document_current(Some(&expected), &destination));
        assert_eq!(camera.zoom((100., 100.), None), 1.75);
        if let ViewerDocument::Mermaid(key) = &mut destination.document { key.accepted_revision += 1; }
        assert!(!super::transfer_document_current(Some(&expected), &destination));
        assert!(!super::transfer_document_current(None, &destination));
        parent.retire();
        assert!(!destination.matches(&destination));
    }

    #[test]
    fn viewer_unmount_restores_studio_and_revokes_old_capture() {
        let mut workspace = FloatingWorkspace::default();
        let parent = MountIdentity {
            generation: 1,
            session_epoch: 12,
        };
        let child = MountIdentity {
            generation: 1,
            session_epoch: 13,
        };
        workspace.mount(FLOATING_KEY, parent);
        workspace.mount_preserving_focus(VIEWER_KEY, child);
        assert!(workspace.raise(VIEWER_KEY));
        assert_eq!(workspace.focused_window(), Some(VIEWER_KEY));
        workspace.unmount(VIEWER_KEY);
        assert_eq!(workspace.focused_window(), Some(FLOATING_KEY));
        assert!(workspace.is_mounted(FLOATING_KEY, parent));
        assert!(!workspace.is_mounted(VIEWER_KEY, child));
        workspace.mount(
            VIEWER_KEY,
            MountIdentity {
                session_epoch: 14,
                ..child
            },
        );
        assert!(
            workspace
                .reserve_capture(
                    VIEWER_KEY,
                    child,
                    super::floating_workspace::PointerKind::Move
                )
                .is_none()
        );
    }

    #[test]
    fn native_caption_rejects_stale_or_competing_presses() {
        let allowed = super::detached_caption_press_allowed;
        assert!(allowed(true, true, true, true, false));
        for (receipt, caption, frame, bounds, popup) in [
            (false, true, true, true, false),
            (true, false, true, true, false),
            (true, true, false, true, false),
            (true, true, true, false, false),
            (true, true, true, true, true),
        ] {
            assert!(!allowed(receipt, caption, frame, bounds, popup));
        }
    }

    #[test]
    fn fresh_raster_middle_press_retires_only_the_same_button_capture() {
        use std::{cell::Cell, rc::Rc};
        use super::MouseButton;
        let make_pan = |button, visual| super::VisualPan {
            start: super::gpui::point(super::gpui::px(0.), super::gpui::px(0.)),
            center: multi_launcher::diagram::ScenePoint::default(), zoom: 1., button, visual,
            moved: false, click_eligible: false, reset_on_click: false,
            capture: Rc::new(Cell::new(true)), _activation: None,
        };
        let stale = make_pan(MouseButton::Middle, false);
        let replacement = make_pan(MouseButton::Middle, false);
        let idle = Rc::new(Cell::new(false));
        assert!(Rc::ptr_eq(&super::fresh_middle_capture(&idle, false, false), &idle));
        assert!(!Rc::ptr_eq(&super::fresh_middle_capture(&stale.capture, false, true), &stale.capture));
        assert!(super::fresh_middle_pan_allowed(Some(&stale), false));
        assert!(!super::fresh_middle_pan_allowed(Some(&stale), true));
        assert!(!super::fresh_middle_pan_allowed(Some(&make_pan(MouseButton::Left, false)), false));
        assert!(!super::fresh_middle_pan_allowed(Some(&make_pan(MouseButton::Middle, true)), false));
        let owner = super::MountOwner::default();
        let parent = super::MountOwner::default();
        let receipt = super::Receipt { child: owner.attach(), parent: parent.attach(),
            document: super::ViewerDocument::Mermaid(super::RenderKey::new(super::RenderDocumentIdentity::fresh(), 1, super::RenderOptions::default())) };
        let host = crate::gpui_frontend::WindowId::from(1);
        assert!(super::raster_middle_pan_current(Some(&stale), &stale.capture, &receipt, &receipt, host, host));
        assert!(!super::raster_middle_pan_current(Some(&stale), &stale.capture, &receipt, &receipt, host, crate::gpui_frontend::WindowId::from(2)));
        assert!(!super::raster_middle_pan_current(Some(&replacement), &stale.capture, &receipt, &receipt, host, host));
        let left = make_pan(MouseButton::Left, false);
        let visual = make_pan(MouseButton::Middle, true);
        assert!(!super::raster_middle_pan_current(Some(&left), &left.capture, &receipt, &receipt, host, host));
        assert!(!super::raster_middle_pan_current(Some(&visual), &visual.capture, &receipt, &receipt, host, host));
        let mut changed = receipt.clone();
        changed.document = super::ViewerDocument::Mermaid(super::RenderKey::new(super::RenderDocumentIdentity::fresh(), 2, super::RenderOptions::default()));
        assert!(!super::raster_middle_pan_current(Some(&stale), &stale.capture, &receipt, &changed, host, host));
        assert!(!super::captured_pan_current(Some(&replacement), &stale.capture, &receipt, &receipt, host, host));
        assert!(super::captured_pan_current(Some(&replacement), &replacement.capture, &receipt, &receipt, host, host));
    }

    #[test]
    fn native_caption_is_limited_to_a_stable_detached_raster_viewer() {
        let allowed = super::detached_raster_caption_supported;
        assert_eq!(allowed(false, true, true, false, false, false), cfg!(target_os = "windows"));
        for (visual, frame, popout, parent, rehosting, locked) in [
            (true, true, true, false, false, false),
            (false, false, true, false, false, false),
            (false, true, false, false, false, false),
            (false, true, true, true, false, false),
            (false, true, true, false, true, false),
            (false, true, true, false, false, true),
        ] {
            assert!(!allowed(visual, frame, popout, parent, rehosting, locked));
        }
    }

    #[test]
    fn attached_canvas_drag_requires_a_current_raster_in_the_root_workspace() {
        let allowed = super::attached_raster_drag_supported;
        assert!(allowed(false, true, false, false, false, false));
        for (visual, frame, popout, parent, rehosting, locked) in [
            (true, true, false, false, false, false),
            (false, false, false, false, false, false),
            (false, true, true, false, false, false),
            (false, true, false, true, false, false),
            (false, true, false, false, true, false),
            (false, true, false, false, false, true),
        ] {
            assert!(!allowed(visual, frame, popout, parent, rehosting, locked));
        }
    }

    #[test]
    fn viewer_camera_follows_fit_until_manual_zoom() {
        let fit = Camera::fit((528., 408.), (960., 720.));
        assert_eq!(fit, 0.5);
        let manual = Camera::step(fit, 1.2);
        assert_eq!(manual.zoom((960., 720.), None), 0.6);
        assert_eq!(Camera::fit((1008., 768.), (960., 720.)), 1.);
        assert_eq!(Camera::fit((528., 408.), (960., 360.)), 0.5);
        assert_eq!(Camera::step(8., 1.2), Camera::Manual(8.));
        assert_eq!(Camera::step(0.025, 1. / 1.2), Camera::Manual(0.025));
        assert_eq!(Camera::fit((1., 1.), (1000., 1000.)), 0.025);
    }

    #[test]
    fn wheel_ignores_horizontal_or_invalid_input_and_clamps_zoom() {
        assert_eq!(Camera::wheel(1., 0.), None);
        assert_eq!(Camera::wheel(1., f32::NAN), None);
        assert_eq!(Camera::wheel(f32::INFINITY, 1.), None);
        assert_eq!(Camera::wheel(1., 1000.), Some(Camera::Manual(1f32.exp())));
        assert_eq!(Camera::wheel(8., 1000.), Some(Camera::Manual(8.)));
        assert_eq!(Camera::wheel(0.025, -1000.), Some(Camera::Manual(0.025)));
    }

    #[test]
    fn middle_click_reset_rejects_drag_distance() {
        use super::gpui::{point, px};
        let start = point(px(10.), px(10.));
        assert!(super::near_pan_start(start, point(px(12.), px(12.))));
        assert!(!super::near_pan_start(start, point(px(15.), px(10.))));
    }

    #[test]
    fn viewer_rejects_old_revision_document_child_and_parent() {
        let owner = MountOwner::default();
        let parent = MountOwner::default();
        let original = Receipt {
            child: owner.attach(),
            parent: parent.attach(),
            document: ViewerDocument::Mermaid(RenderKey::new(RenderDocumentIdentity::fresh(), 1, RenderOptions::default())),
        };
        assert!(original.matches(&original));
        let mut live = original.clone();
        if let ViewerDocument::Mermaid(key) = &mut live.document { key.accepted_revision += 1; }
        assert!(!original.matches(&live));
        live = original.clone();
        if let ViewerDocument::Mermaid(key) = &mut live.document { key.document = RenderDocumentIdentity::fresh(); }
        assert!(!original.matches(&live));
        live = original.clone();
        live.child = MountOwner::default().attach();
        assert!(!original.matches(&live));
        owner.retire();
        assert!(!original.matches(&original));
        parent.retire();
        assert!(!live.matches(&live));
    }
}
