//! Attached Mermaid viewer. Studio remains the sole document and preview owner.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity};
use utility_mount::{MountOwner, MountReceipt};

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Receipt {
    child: MountReceipt,
    parent: MountReceipt,
    document: RenderKey,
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

pub(in crate::gpui_frontend) struct CloseRequested(pub(in crate::gpui_frontend) Receipt);
impl EventEmitter<CloseRequested> for Viewer {}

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
            (w / width).min(h / height).clamp(0.025, 8.)
        } else {
            1.
        }
    }

    fn step(current: f32, factor: f32) -> Self {
        Self::Manual((current * factor).clamp(0.025, 8.))
    }
}

pub(in crate::gpui_frontend) struct Viewer {
    parent: WeakEntity<DiagramStudio>,
    host: WindowId,
    key: FloatingWindowKey,
    owner: MountOwner,
    receipt: Receipt,
    focus: FocusHandle,
    pub(in crate::gpui_frontend) resize_focus: FocusHandle,
    camera: Camera,
    viewport: (f32, f32),
    frame: Option<preview::Frame>,
    status: String,
    locked: bool,
}

fn document_key(studio: &DiagramStudio) -> Option<RenderKey> {
    let session = studio.document.as_ref()?.session()?;
    Some(RenderKey::new(
        studio.identity.clone(),
        session.revision(),
        RenderOptions::default(),
    ))
}

impl DiagramStudio {
    pub(super) fn publish_viewer(&mut self, cx: &mut Context<Self>) {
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
            child.update(cx, |viewer, cx| viewer.retire(cx));
        }
    }

    pub(super) fn viewer_button(&self, locked: bool, cx: &mut Context<Self>) -> Button {
        let mount = self.mount.clone();
        let document = document_key(self);
        let current = self.viewer.as_ref().map(Entity::entity_id);
        Button::new("diagram-open-viewer")
            .label(if current.is_some() {
                "Focus viewer"
            } else {
                "Open viewer"
            })
            .disabled(locked)
            .on_click(cx.listener(move |studio, _, window, cx| {
                if !studio.input_owner_current(window, cx)
                    || window.has_active_prompt()
                    || !studio.mount.matches(&mount)
                    || studio.busy()
                    || studio.pending()
                    || document_key(studio) != document
                    || studio.source.read(cx).has_active_composition()
                    || !studio.sync_source(cx)
                    || document_key(studio) != document
                {
                    return;
                }
                let root = studio.root.clone();
                let mount = mount.clone();
                let document = document.clone();
                window.defer(cx, move |window, app| {
                    let _ = root.update(app, |root, cx| {
                        if window.has_active_dialog(cx) {
                            return;
                        }
                        let Some(parent) = root.diagram_studio.clone() else {
                            return;
                        };
                        let studio = parent.read(cx);
                        if !root.diagram_input_allowed(FLOATING_KEY, window, cx)
                            || !studio.mount.matches(&mount)
                            || !studio.mounted(window.window_handle().window_id(), false)
                            || studio.busy()
                            || studio.pending()
                            || document_key(studio) != document
                            || studio.viewer.as_ref().map(Entity::entity_id) != current
                            || studio.source.read(cx).has_active_composition()
                            || !studio
                                .document
                                .as_ref()
                                .and_then(DiagramDocumentController::session)
                                .is_some_and(|session| {
                                    session.draft() == studio.source.read(cx).value().as_str()
                                })
                        {
                            return;
                        }
                        let child = if let Some(view) = &studio.viewer {
                            view.clone()
                        } else {
                            let Some(child) = parent.update(cx, |studio, cx| {
                                let child = Viewer::open(studio, VIEWER_KEY, cx)?;
                                studio.viewer = Some(child.clone());
                                cx.notify();
                                Some(child)
                            }) else {
                                return;
                            };
                            cx.subscribe_in(
                                &child,
                                window,
                                |root, child, event: &CloseRequested, window, cx| {
                                    if root.diagram_viewer(cx).as_ref() == Some(child) {
                                        root.close_diagram_viewer(&event.0, window, cx);
                                    }
                                },
                            )
                            .detach();
                            child
                        };
                        if let Some(mount) = child.read(cx).mount() {
                            root.mount_diagram_frame(VIEWER_KEY, mount);
                            root.raise_floating_workspace_window(VIEWER_KEY, mount, window, cx);
                            cx.notify();
                        }
                    });
                });
            }))
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn diagram_viewer(&self, cx: &App) -> Option<Entity<Viewer>> {
        self.diagram_studio.as_ref()?.read(cx).viewer.clone()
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
        if !self.diagram_input_allowed(VIEWER_KEY, window, cx)
            || !viewer
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(VIEWER_KEY, mount))
            || !viewer.accepts(receipt, parent.read(cx), cx)
        {
            return;
        }
        parent.update(cx, |studio, cx| {
            studio.retire_viewer(cx);
            cx.notify();
        });
        self.floating_workspace.unmount(VIEWER_KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }
}

impl Viewer {
    pub(in crate::gpui_frontend) fn open(
        studio: &DiagramStudio,
        key: FloatingWindowKey,
        cx: &mut Context<DiagramStudio>,
    ) -> Option<Entity<Self>> {
        let host = studio.host.window_id();
        if !studio.mounted(host, false) || studio.busy() || studio.pending() {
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
            host,
            key,
            owner,
            receipt,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            camera: Camera::Fit,
            viewport: (0., 0.),
            frame: None,
            status: String::new(),
            locked: false,
        };
        view.copy_preview(studio);
        Some(cx.new(|_| view))
    }

    fn copy_preview(&mut self, studio: &DiagramStudio) {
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
            || !studio.mounted(self.host, false)
        {
            return false;
        }
        self.locked = studio.busy() || studio.pending();
        if let Some(key) = document_key(studio) {
            if key.document != self.receipt.document.document {
                self.camera = Camera::Fit;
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
            && studio.mounted(self.host, false)
            && !studio.busy()
            && !studio.pending()
            && !studio.admission.is_fenced()
            && document_key(studio).as_ref() == Some(&receipt.document)
            && studio
                .document
                .as_ref()
                .and_then(DiagramDocumentController::session)
                .is_some_and(|session| session.draft() == studio.source.read(cx).value().as_str())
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
        if window.window_handle().window_id() != self.host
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
        self.accepts(receipt, studio, cx)
            && studio.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.floating_workspace.is_mounted(self.key, mount)
                    && root.diagram_input_allowed(self.key, window, cx)
            })
    }

    pub(in crate::gpui_frontend) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount().is_some()
            && !self.locked
            && window.window_handle().window_id() == self.host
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
        self.frame = None;
        cx.notify();
    }
}

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = self.camera.zoom(self.viewport, self.frame.as_ref());
        let button = |id: &'static str, label: &'static str, camera: Option<Camera>| {
            let receipt = self.receipt();
            Button::new(id)
                .label(label)
                .disabled(self.locked)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.input_current(&receipt, window, cx) {
                        return;
                    }
                    if let Some(camera) = camera {
                        view.camera = camera;
                        cx.notify();
                    } else {
                        cx.emit(CloseRequested(receipt.clone()));
                    }
                }))
        };
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new("Diagram Viewer"))
            .child(button(
                "diagram-viewer-minus",
                "−",
                Some(Camera::step(zoom, 1. / 1.2)),
            ))
            .child(Label::new(format!("{:.0}%", zoom * 100.)))
            .child(button(
                "diagram-viewer-plus",
                "+",
                Some(Camera::step(zoom, 1.2)),
            ))
            .child(button("diagram-viewer-fit", "Fit", Some(Camera::Fit)))
            .child(button(
                "diagram-viewer-reset",
                "100%",
                Some(Camera::Manual(1.)),
            ))
            .child(button("diagram-viewer-close", "Close viewer", None));
        let owner = cx.weak_entity();
        let receipt = self.receipt();
        let viewport = self.viewport;
        let host = self.host;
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
                                cx.notify();
                            }
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let pane = div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .child(measure)
            .when_some(self.frame.as_ref(), |pane, frame| {
                pane.child(
                    gpui::img(frame.image.clone())
                        .flex_none()
                        .w(px(frame.width as f32 * zoom))
                        .h(px(frame.height as f32 * zoom)),
                )
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .p_2()
            .gap_1()
            .track_focus(&self.focus)
            .child(toolbar)
            .child(Label::new(self.status.clone()))
            .child(pane)
    }
}

#[cfg(test)]
mod tests {
    use super::{Camera, MountOwner, Receipt, RenderDocumentIdentity, RenderKey, RenderOptions};
    use super::{FLOATING_KEY, VIEWER_KEY};
    use crate::gpui_frontend::floating_workspace::{FloatingWorkspace, MountIdentity};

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
    fn viewer_camera_follows_fit_until_manual_zoom() {
        let fit = Camera::fit((480., 480.), (960., 720.));
        assert_eq!(fit, 0.5);
        let manual = Camera::step(fit, 1.2);
        assert_eq!(manual.zoom((960., 720.), None), 0.6);
        assert_eq!(Camera::fit((960., 720.), (960., 720.)), 1.);
        assert_eq!(Camera::step(8., 1.2), Camera::Manual(8.));
        assert_eq!(Camera::step(0.025, 1. / 1.2), Camera::Manual(0.025));
    }

    #[test]
    fn viewer_rejects_old_revision_document_child_and_parent() {
        let owner = MountOwner::default();
        let parent = MountOwner::default();
        let original = Receipt {
            child: owner.attach(),
            parent: parent.attach(),
            document: RenderKey::new(RenderDocumentIdentity::fresh(), 1, RenderOptions::default()),
        };
        assert!(original.matches(&original));
        let mut live = original.clone();
        live.document.accepted_revision += 1;
        assert!(!original.matches(&live));
        live = original.clone();
        live.document.document = RenderDocumentIdentity::fresh();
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
