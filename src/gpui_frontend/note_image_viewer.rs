//! Retained full-size viewer for images activated from the Note Editor.

use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use gpui_kit::{RenderImage, img};
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use multi_launcher::settings::{UtilitySizeRevision, UtilityToolKey};
use std::path::{Path, PathBuf};

pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 620.,
    height: 480.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 200.,
    height: 160.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = note_editor::FLOATING_MAX_SIZE;

const JUMP_SURFACE: &str = "note-image-viewer";
const GEOMETRY_KEY: &str = "image-viewer";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JumpControl {
    Presentation,
    Zoom,
    External,
    Close,
}

impl JumpControl {
    const ALL: [Self; 4] = [Self::Presentation, Self::Zoom, Self::External, Self::Close];

    fn metadata(self) -> (&'static str, &'static str, TargetKind) {
        match self {
            Self::Presentation => ("presentation", "Dock or pop out", TargetKind::Button),
            Self::Zoom => ("zoom", "Image zoom", TargetKind::Slider),
            Self::External => ("external", "Open in Default Viewer", TargetKind::Button),
            Self::Close => ("close", "Close image", TargetKind::Button),
        }
    }

    fn from_target(target: &TargetId, generation: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|control| {
            *target == scoped_jump::target_id(JUMP_SURFACE, generation, control.metadata().0)
        })
    }
}

pub(super) struct Session {
    view: Entity<NoteImageViewer>,
    pub(super) native: Option<AnyWindowHandle>,
    geometry: Option<ViewerNativeGeometry>,
    generation: u64,
    dock_owner: utility_mount::MountOwner,
    dock_receipt: Option<utility_mount::MountReceipt>,
}

struct ViewerNativeGeometry {
    owner: utility_mount::MountOwner,
    observer: utility_host::ShellGeometry,
}

impl Drop for ViewerNativeGeometry {
    fn drop(&mut self) { self.owner.retire(); }
}

type ViewerGeometrySample = (UtilityNativeGeometrySample, Option<PreferredWindowSize>, NativeWindow);

impl ViewerNativeGeometry {
    fn take(&self) -> Option<ViewerGeometrySample> {
        self.observer.take().map(|(sample, factory)| (sample, factory, self.observer.native))
    }
}

#[derive(Clone)]
struct ViewerResetOwner {
    path: PathBuf,
    view: gpui::EntityId,
    generation: u64,
    window: WindowId,
    native: NativeWindow,
    observer: utility_mount::MountReceipt,
}

impl ViewerResetOwner {
    fn matches_current(&self, current: &Self) -> bool {
        self.path == current.path && self.view == current.view && self.generation == current.generation
            && self.window == current.window && self.native == current.native
            && self.observer.is_current() && self.observer.matches(&current.observer)
    }
}

impl Session {
    fn key(&self) -> FloatingWindowKey {
        FloatingWindowKey::NoteImageViewer(self.view.entity_id())
    }

    pub(super) fn attached_mount(&self) -> Option<MountIdentity> {
        self.native.is_none().then_some(MountIdentity {
            generation: self.generation,
            session_epoch: 1,
        })
    }
}

struct ViewerImage {
    texture: Arc<RenderImage>,
    width: f32,
    height: f32,
}

impl ViewerImage {
    fn load(path: &Path) -> Option<Self> {
        let rgba = image::open(path).ok()?.into_rgba8();
        let (width, height) = rgba.dimensions();
        let pixels = screenshot_editor::bgra_for_render_image(&rgba)?;
        Some(Self {
            texture: Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)])),
            width: width as f32,
            height: height as f32,
        })
    }
}

struct NoteImageViewer {
    path: PathBuf,
    root: WeakEntity<RootWindow>,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    scroll: ScrollHandle,
    popout: bool,
    docking: bool,
    jump: scoped_jump::ScopedJump,
    jump_focus: [FocusHandle; 4],
    zoom_control: Entity<SliderState>,
    zoom: f32,
    image: Option<ViewerImage>,
    loading: bool,
    error: Option<String>,
    _zoom_subscription: Subscription,
}

impl NoteImageViewer {
    fn new(
        path: PathBuf,
        root: WeakEntity<RootWindow>,
        jump: JumpModeController,
        cx: &mut Context<Self>,
    ) -> Self {
        let zoom_control = cx.new(|_| {
            SliderState::new()
                .min(0.1)
                .max(5.0)
                .step(0.01)
                .default_value(1.0)
        });
        let zoom_subscription = cx.subscribe(&zoom_control, |view, _, event, cx| {
            if let SliderEvent::Change(SliderValue::Single(zoom))
            | SliderEvent::Release(SliderValue::Single(zoom)) = event
            {
                view.zoom = *zoom;
                cx.notify();
            }
        });
        let source = path.clone();
        let load = cx
            .background_executor()
            .spawn(async move { ViewerImage::load(&source) });
        cx.spawn(async move |viewer, cx| {
            let image = load.await;
            let _ = viewer.update(cx, |viewer, cx| {
                viewer.image = image;
                viewer.loading = false;
                cx.notify();
            });
        })
        .detach();
        let focus = cx.focus_handle();
        Self {
            path,
            root,
            focus,
            resize_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            popout: false,
            docking: false,
            jump: scoped_jump::ScopedJump::new(JUMP_SURFACE, jump),
            jump_focus: std::array::from_fn(|index| {
                cx.focus_handle().tab_index(index as isize).tab_stop(true)
            }),
            zoom_control,
            zoom: 1.0,
            image: None,
            loading: true,
            error: None,
            _zoom_subscription: zoom_subscription,
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .root
            .update(cx, |root, cx| {
                root.retire_note_image_viewer(&self.path, window, cx)
            })
            .unwrap_or(false)
            && self.popout
        {
            window.remove_window();
        }
    }

    fn retire_jump(&mut self) {
        self.jump = scoped_jump::ScopedJump::new(JUMP_SURFACE, self.jump.controller.fresh());
    }

    fn handle_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.jump.controller.should_process_key_down(receipt) {
            return false;
        }
        let frame = self.jump.frame.clone();
        let frame = frame.borrow();
        let retired = self.jump.controller.reconcile_frame(frame.as_ref());
        let outcome =
            self.jump
                .controller
                .process_key_down(receipt, frame.as_ref(), self.jump.generation);
        if let Some(target) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|frame| frame.has_target(&target))
            && let Some(control) = JumpControl::from_target(&target, self.jump.generation)
        {
            self.jump_focus[control as usize].focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }

    fn zoom_slider(&self, cx: &App) -> impl IntoElement {
        use gpui_kit::base::LogicalStyledExt as _;
        let palette = appearance::current(cx).palette;
        let track = appearance::to_hsla(palette.control_border);
        let thumb = appearance::to_hsla(palette.accent);
        let progress = gpui::relative(self.zoom_control.read(cx).percentage().end);
        Slider::new(&self.zoom_control)
            .track_focus(&self.jump_focus[JumpControl::Zoom as usize])
            .accessibility_label("Image zoom")
            .w(px(140.))
            .h(px(24.))
            .flex()
            .items_center()
            .child(
                SliderTrack::new(&self.zoom_control)
                    .w_full()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .child(
                        SliderIndicator::new(&self.zoom_control)
                            .relative()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(track)
                            .child(
                                div()
                                    .absolute()
                                    .inset_s(px(0.), cx)
                                    .h_full()
                                    .w(progress)
                                    .rounded_full()
                                    .bg(thumb),
                            )
                            .child(
                                SliderThumb::new(&self.zoom_control)
                                    .absolute()
                                    .inset_s(progress, cx)
                                    .top(px(-3.))
                                    .ms(px(-6.), cx)
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(thumb),
                            ),
                    ),
            )
    }
}

impl Render for NoteImageViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draft = (!self.docking).then(|| self.jump.begin()).flatten();
        let generation = self.jump.generation;
        let host = window.window_handle().window_id();
        let publisher = draft.clone().map(|draft| {
            self.jump
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    if generation != view.jump.generation
                        || host != window.window_handle().window_id()
                    {
                        return;
                    }
                    if view.docking || !view.focus.contains_focused(window, cx) {
                        if view.jump.controller.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    if view.jump.controller.reconcile_frame(Some(frame))
                        || (changed
                            && view.jump.controller.is_active()
                            && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                })
        });
        let wrap = |element: AnyElement, control: JumpControl| {
            let (name, label, kind) = control.metadata();
            self.jump.wrap(
                element,
                name.into(),
                label,
                kind,
                control as u64,
                draft.clone(),
                cx,
            )
        };
        let presentation = Button::new("note-image-presentation")
            .track_focus(&self.jump_focus[JumpControl::Presentation as usize])
            .label(if self.popout { "Dock" } else { "Pop Out" })
            .disabled(self.docking)
            .on_click(cx.listener(|view, _, window, cx| {
                if !window.is_window_active() || window.has_active_dialog(cx) {
                    return;
                }
                let root = view.root.clone();
                let path = view.path.clone();
                let id = cx.entity_id();
                window.defer(cx, move |window, app| {
                    let _ = root.update(app, |root, cx| {
                        root.rehost_note_image_viewer(&path, id, window, cx)
                    });
                });
            }));
        let external = Button::new("note-image-external")
            .track_focus(&self.jump_focus[JumpControl::External as usize])
            .label("Open in Default Viewer")
            .on_click(cx.listener(|view, _, _, cx| {
                if let Err(error) = open::that(&view.path) {
                    view.error = Some(format!("Could not open image: {error}"));
                    cx.notify();
                }
            }));
        let close = Button::new("note-image-close")
            .track_focus(&self.jump_focus[JumpControl::Close as usize])
            .label("Close")
            .on_click(cx.listener(|view, _, window, cx| view.close(window, cx)));
        div()
            .id("note-image-viewer")
            .key_context("NoteImageViewer")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .p_2()
            .gap_2()
            .on_action(
                cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                    view.close(window, cx)
                }),
            )
            .child(wrap(
                presentation.into_any_element(),
                JumpControl::Presentation,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("Zoom")
                    .child(wrap(
                        self.zoom_slider(cx).into_any_element(),
                        JumpControl::Zoom,
                    ))
                    .child(wrap(external.into_any_element(), JumpControl::External))
                    .child(wrap(close.into_any_element(), JumpControl::Close)),
            )
            .children(publisher)
            .children(self.error.as_ref().map(|error| div().child(error.clone())))
            .child(
                div()
                    .id("note-image-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .children(self.image.as_ref().map(|image| {
                        img(image.texture.clone())
                            .w(px(image.width * self.zoom))
                            .h(px(image.height * self.zoom))
                            .flex_shrink_0()
                    }))
                    .when(self.image.is_none(), |content| {
                        content.child(if self.loading {
                            "Loading image…"
                        } else {
                            "Failed to load image"
                        })
                    }),
            )
    }
}

impl RootWindow {
    pub(super) fn handle_note_image_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) {
            return false;
        }
        let window_id = window.window_handle().window_id();
        let view = self.note_image_viewers.values().find_map(|session| {
            let host = session.native.or(self.root_window)?;
            let view = session.view.read(cx);
            let visible = session.native.is_some()
                || (self.root_visibility.active.load(Ordering::Acquire)
                    && self.root_visibility.visible.load(Ordering::Acquire));
            (visible
                && host.window_id() == window_id
                && !view.docking
                && view.focus.contains_focused(window, cx))
            .then(|| session.view.clone())
        });
        if !scoped_jump::host_matches(
            checked_native_window(window).ok().flatten(),
            view.is_some(),
            true,
            window.is_window_active(),
            receipt,
        ) {
            return false;
        }
        view.is_some_and(|view| view.update(cx, |view, cx| view.handle_jump(receipt, window, cx)))
    }
    pub(super) fn note_image_viewer_session(&self, id: gpui::EntityId) -> Option<&Session> {
        self.note_image_viewers
            .values()
            .find(|session| session.view.entity_id() == id)
    }

    pub(super) fn focus_note_image_viewer(
        &self,
        id: gpui::EntityId,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(session) = self.note_image_viewer_session(id) {
            let view = session.view.read(cx);
            if !view.focus.contains_focused(window, cx) && !view.resize_focus.is_focused(window) {
                view.focus.clone().focus(window, cx);
            }
        }
    }

    pub(super) fn note_image_viewer_owns_focus(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.note_image_viewer_session(id).is_some_and(|session| {
            let view = session.view.read(cx);
            view.focus.contains_focused(window, cx) || view.resize_focus.is_focused(window)
        })
    }

    pub(super) fn focus_note_image_resize(
        &self,
        id: gpui::EntityId,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(session) = self.note_image_viewer_session(id) {
            session.view.read(cx).resize_focus.clone().focus(window, cx);
        }
    }

    pub(super) fn note_image_resize_focused(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.note_image_viewer_session(id)
            .is_some_and(|session| session.view.read(cx).resize_focus.is_focused(window))
    }

    fn retire_note_image_viewer(
        &mut self,
        path: &Path,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.note_image_viewers.get(path) else {
            return false;
        };
        let expected = session.native.or(self.root_window);
        if expected.map(|host| host.window_id()) != Some(window.window_handle().window_id()) {
            return false;
        }
        session.dock_owner.retire();
        self.floating_workspace.retire(session.key());
        let sample = self
            .note_image_viewers
            .remove(path)
            .and_then(|session| session.geometry)
            .and_then(|geometry| geometry.take());
        if let Some(sample) = sample {
            self.remember_note_image_geometry(sample, cx);
        }
        cx.notify();
        true
    }

    fn native_note_image_viewer(
        &self,
        path: &Path,
        view: Entity<NoteImageViewer>,
        preferred: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) -> Result<(AnyWindowHandle, Option<ViewerNativeGeometry>), String> {
        let key = UtilityToolKey::parse(GEOMETRY_KEY).map_err(|error| error.to_string())?;
        let remembered = {
            let mut store = self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            store.effective_native_geometry(key)
        };
        let title = image_title(path).to_owned();
        let root = cx.weak_entity();
        let close_path = path.to_owned();
        let (host, _) = crate::gpui_frontend::open_ordinary_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(
                    size(px(preferred.width), px(preferred.height)),
                    cx,
                )),
                window_min_size: Some(size(px(MIN_SIZE.width), px(MIN_SIZE.height))),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            cx,
            move |window, app| {
                window.on_window_should_close(app, move |window, app| {
                    let _ = root.update(app, |root, cx| {
                        root.retire_note_image_viewer(&close_path, window, cx)
                    });
                    true
                });
                view.read(app).focus.clone().focus(window, app);
                view
            },
        )
        .map_err(|error| format!("Could not open image viewer: {error}"))?;
        let native = host
            .update(cx, |_, window, _| {
                checked_native_window(window).ok().flatten()
            })
            .ok()
            .flatten();
        let geometry = native.and_then(|native| {
            if let Some(remembered) = remembered
                && let Some(target) = checked_geometry_target(native)
                && let Err(error) = restore_native_window_geometry(
                    target,
                    Some(remembered),
                    (MIN_SIZE.width as i32, MIN_SIZE.height as i32),
                    1.0,
                )
            {
                tracing::warn!(%error, "Could not restore Image Viewer geometry");
            }
            let owner = utility_mount::MountOwner::default();
            utility_host::ShellGeometry::attach(
                native,
                key,
                owner.attach(),
                self.hash_geometry_sequence.clone(),
                self.hash_wake_signal.clone(),
            )
            .map(|observer| ViewerNativeGeometry { owner, observer })
            .map_err(|error| tracing::warn!(%error, "Could not observe Image Viewer geometry"))
            .ok()
        });
        Ok((host, geometry))
    }

    fn remember_note_image_geometry(
        &self,
        (sample, factory, native): ViewerGeometrySample,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse(GEOMETRY_KEY) else {
            return;
        };
        let result = {
            let mut store = self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let factory = if store.native_reset_size_is_current(key) {
                utility_host::reset_factory_outer_size(native, (DEFAULT_SIZE.width, DEFAULT_SIZE.height))
            } else {
                store.effective_native_geometry(key).is_none().then_some(factory).flatten()
            };
            store.observe_native_geometry(key, sample, factory)
        };
        match result {
            Ok(Some(_)) => self.start_utility_size_ack_poll(cx),
            Err(error) => tracing::warn!(%error, "Could not save Image Viewer geometry"),
            Ok(None) => {}
        }
    }

    fn note_image_reset_owner(&self, path: &Path, key: UtilityToolKey, cx: &App) -> Option<ViewerResetOwner> {
        if self.restart_admission.is_fenced() { return None; }
        let session = self.note_image_viewers.get(path)?;
        let window = session.native?.window_id();
        let geometry = session.geometry.as_ref()?;
        let view = session.view.read(cx);
        let native = geometry.observer.native;
        if !view.popout || view.docking || session.dock_receipt.is_some() || view.path.as_path() != path
            || !native_window_is_valid(native)
            || !geometry.observer.reset_owner_current(key, native, &geometry.observer.receipt)
        { return None; }
        Some(ViewerResetOwner {
            path: path.to_owned(), view: session.view.entity_id(), generation: session.generation,
            window, native, observer: geometry.observer.receipt.clone(),
        })
    }

    fn note_image_reset_geometry_mut(&mut self, owner: &ViewerResetOwner) -> Option<&mut utility_host::ShellGeometry> {
        let session = self.note_image_viewers.get_mut(&owner.path)?;
        if session.view.entity_id() != owner.view || session.generation != owner.generation
            || session.native.map(|window| window.window_id()) != Some(owner.window) || session.dock_receipt.is_some()
        { return None; }
        let geometry = &mut session.geometry.as_mut()?.observer;
        (owner.observer.is_current() && geometry.receipt.matches(&owner.observer)).then_some(geometry)
    }

    fn prepare_note_image_native_reset(
        &mut self, owner: &ViewerResetOwner, key: UtilityToolKey, revision: UtilitySizeRevision, cx: &mut Context<Self>,
    ) -> Option<(CheckedNativeWindow, multi_launcher::utility_geometry_binding::NativeGeometrySuppression)> {
        let current = self.note_image_reset_owner(&owner.path, key, cx)?;
        if !owner.matches_current(&current) { return None; }
        let target = checked_geometry_target(owner.native)?;
        let window = self.note_image_viewers.get(&owner.path)?.native?;
        if window.window_id() != owner.window || !window.update(cx, |_, window, _| {
            checked_native_window(window).ok().flatten() == Some(owner.native)
        }).unwrap_or(false) { return None; }
        self.note_image_reset_geometry_mut(owner)?.clear_pending_reset(revision);
        // A newer resize in any viewer supersedes the shared size preference.
        self.drain_note_image_geometry(cx);
        let current = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_current_accepted_native_reset(key, revision);
        if !current { return None; }
        let suppression = self.note_image_reset_geometry_mut(owner)?.prepare_reset(revision)?;
        Some((target, suppression))
    }

    fn schedule_note_image_reset_owner(
        &mut self, owner: ViewerResetOwner, key: UtilityToolKey, revision: UtilitySizeRevision, cx: &mut Context<Self>,
    ) {
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let prepared = root.update(cx, |root, cx| root.prepare_note_image_native_reset(&owner, key, revision, cx)).ok().flatten();
            let Some((target, suppression)) = prepared else { return; };
            let result = multi_launcher::utility_geometry_binding::reset_native_window_client_size(
                target, (DEFAULT_SIZE.width, DEFAULT_SIZE.height), (MIN_SIZE.width, MIN_SIZE.height), 1.0,
            );
            drop(suppression);
            if let Err(error) = result { tracing::warn!(%error, "Could not reset Image Viewer window size"); }
        }).detach();
    }

    pub(super) fn schedule_note_image_native_reset(&mut self, key: UtilityToolKey, revision: UtilitySizeRevision, cx: &mut Context<Self>) {
        if key.as_str() != GEOMETRY_KEY { return; }
        let owners = self.note_image_viewers.keys().filter_map(|path| self.note_image_reset_owner(path, key, cx)).collect::<Vec<_>>();
        for owner in owners { self.schedule_note_image_reset_owner(owner, key, revision, cx); }
    }

    pub(super) fn drain_note_image_geometry(&mut self, cx: &mut Context<Self>) {
        let mut samples = Vec::new();
        let mut resets = Vec::new();
        for (path, session) in &mut self.note_image_viewers {
            let Some(geometry) = session.geometry.as_mut() else { continue; };
            if let Some(sample) = geometry.take() { samples.push(sample); }
            if let Some(revision) = geometry.observer.take_ready_reset() {
                resets.push((path.clone(), session.view.entity_id(), session.generation, revision));
            }
        }
        for sample in samples {
            self.remember_note_image_geometry(sample, cx);
        }
        let Ok(key) = UtilityToolKey::parse(GEOMETRY_KEY) else { return; };
        for (path, view, generation, revision) in resets {
            if let Some(owner) = self.note_image_reset_owner(&path, key, cx)
                && owner.view == view && owner.generation == generation
            { self.schedule_note_image_reset_owner(owner, key, revision, cx); }
        }
    }

    pub(super) fn open_note_image_viewer(
        &mut self,
        path: PathBuf,
        popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(session) = self.note_image_viewers.get(&path) {
            if let Some(host) = session.native {
                if host
                    .update(cx, |_, window, _| window.activate_window())
                    .is_ok()
                {
                    return Ok(());
                }
                self.floating_workspace.retire(session.key());
                self.note_image_viewers.remove(&path);
            } else {
                let key = session.key();
                let view = session.view.clone();
                if let Some(root) = self.native_window
                    && current_foreground_identity() != Some(root.identity)
                {
                    activate_native_window(root)?;
                }
                self.floating_workspace.raise(key);
                let root_is_source = self.root_window.map(|root| root.window_id())
                    == Some(window.window_handle().window_id());
                if root_is_source {
                    view.read(cx).focus.clone().focus(window, cx);
                } else if let Some(root) = self.root_window {
                    let _ = root.update(cx, |_, window, app| {
                        view.read(app).focus.clone().focus(window, app)
                    });
                }
                cx.notify();
                return Ok(());
            }
        }
        if !path.is_file() {
            return Err(format!("Image not found: {}", path.display()));
        }
        if image::ImageFormat::from_path(&path).is_err() {
            return Err(format!("Unsupported image format: {}", path.display()));
        }
        let root = cx.weak_entity();
        let jump = self.search_jump_mode.fresh();
        let view = cx.new(|cx| NoteImageViewer::new(path.clone(), root, jump, cx));
        let mut session = Session {
            view: view.clone(),
            native: None,
            geometry: None,
            generation: 1,
            dock_owner: utility_mount::MountOwner::default(),
            dock_receipt: None,
        };
        if popout {
            let (native, geometry) =
                self.native_note_image_viewer(&path, view.clone(), DEFAULT_SIZE, cx)?;
            session.native = Some(native);
            session.geometry = geometry;
            view.update(cx, |view, cx| {
                view.popout = true;
                cx.notify();
            });
        } else if let Some(mount) = session.attached_mount() {
            self.floating_workspace.mount(session.key(), mount);
            view.read(cx).focus.clone().focus(window, cx);
        }
        self.note_image_viewers.insert(path, session);
        cx.notify();
        Ok(())
    }

    fn rehost_note_image_viewer(
        &mut self,
        path: &Path,
        id: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.note_image_viewers.get(path) else {
            return;
        };
        let Some(source) = checked_native_window(window).ok().flatten() else {
            return;
        };
        let expected = session.native.or(self.root_window);
        if session.view.entity_id() != id
            || !window.is_window_active()
            || self.restart_admission.is_fenced()
            || !native_window_is_valid(source)
            || current_foreground_identity() != Some(source.identity)
            || expected.map(|host| host.window_id()) != Some(window.window_handle().window_id())
        {
            return;
        }
        if let Some(popup) = session.native {
            self.begin_note_image_dock(path, popup, source, cx);
            return;
        }
        let view = session.view.clone();
        let key = session.key();
        let preferred = self.floating_workspace.preferred_size(key, DEFAULT_SIZE);
        let (native, geometry) =
            match self.native_note_image_viewer(path, view.clone(), preferred, cx) {
                Ok(native) => native,
                Err(error) => {
                    view.update(cx, |view, cx| {
                        view.error = Some(error);
                        cx.notify();
                    });
                    return;
                }
            };
        let Some(session) = self.note_image_viewers.get_mut(path) else {
            return;
        };
        session.native = Some(native);
        session.geometry = geometry;
        session.generation = session.generation.wrapping_add(1).max(1);
        view.update(cx, |view, cx| {
            view.popout = true;
            view.retire_jump();
            view.error = None;
            cx.notify();
        });
        self.floating_workspace.unmount(key);
        cx.notify();
    }

    pub(super) fn note_image_dock_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
    ) -> Option<&Session> {
        (receipt.is_current()
            && self
                .root_window
                .is_some_and(|root| root.window_id() == window))
        .then(|| {
            self.note_image_viewers.values().find(|session| {
                session.native.is_some()
                    && session
                        .dock_receipt
                        .as_ref()
                        .is_some_and(|pending| receipt.matches(pending))
            })
        })
        .flatten()
    }

    pub(super) fn focus_note_image_dock_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(session) =
            self.note_image_dock_destination(receipt, window.window_handle().window_id())
        else {
            return false;
        };
        let focus = session.view.read(cx).focus.clone();
        focus.focus(window, cx);
        focus.is_focused(window)
    }

    fn begin_note_image_dock(
        &mut self,
        path: &Path,
        popup: AnyWindowHandle,
        source: NativeWindow,
        cx: &mut Context<Self>,
    ) {
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let Some(session) = self.note_image_viewers.get_mut(path) else {
            return;
        };
        if session.dock_receipt.is_some()
            || self.root_window.is_none()
            || self.native_window.is_none()
        {
            return;
        }
        let receipt = session.dock_owner.attach();
        let gesture = hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let Some((ack, accepted)) = self.root_visibility.request_utility_visible(
            utility_mount::UtilityKind::NoteImageViewer,
            gesture,
            receipt.clone(),
        ) else {
            session.dock_owner.retire();
            session.view.update(cx, |view, cx| {
                view.error = Some("Could not show the launcher to dock this Image Viewer.".into());
                cx.notify();
            });
            return;
        };
        session.dock_receipt = Some(receipt.clone());
        session.view.update(cx, |view, cx| {
            view.docking = true;
            view.retire_jump();
            view.error = None;
            cx.notify();
        });
        let path = path.to_owned();
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            ack.wait().await;
            let revision = accepted.load(Ordering::Acquire);
            let docked = root
                .update(cx, |root, cx| {
                    root.finish_note_image_dock(&path, popup, source, &receipt, revision, cx)
                })
                .unwrap_or(false);
            if docked {
                let _ = popup.update(cx, |_, window, _| {
                    if checked_native_window(window).ok().flatten() == Some(source) {
                        window.remove_window();
                    }
                });
                if wait_for_hash_window_retirement(cx, Some(source)).await {
                    let _ = root.update(cx, |root, cx| {
                        root.note_image_viewer_retiring
                            .retain(|item| item.window != popup);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn finish_note_image_dock(
        &mut self,
        path: &Path,
        popup: AnyWindowHandle,
        source: NativeWindow,
        receipt: &utility_mount::MountReceipt,
        revision: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.note_image_viewers.get_mut(path) else {
            return false;
        };
        if session.native != Some(popup)
            || !receipt.is_current()
            || !session
                .dock_receipt
                .as_ref()
                .is_some_and(|pending| receipt.matches(pending))
        {
            return false;
        }
        let docked = revision != 0
            && native_window_is_valid(source)
            && !self.restart_admission.is_fenced()
            && self.native_window.is_some_and(|native| {
                self.root_visibility
                    .is_current_visible_revision(revision, native)
                    && current_foreground_identity() == Some(native.identity)
            });
        session.dock_receipt = None;
        session.dock_owner.retire();
        let view = session.view.clone();
        let mut sample = None;
        if docked {
            self.note_image_viewer_retiring.push(RetiringHashWindow {
                window: popup,
                native_window: Some(source),
            });
            session.native = None;
            sample = session.geometry.take().and_then(|geometry| geometry.take());
            session.generation = session.generation.wrapping_add(1).max(1);
            if let Some(mount) = session.attached_mount() {
                self.floating_workspace.mount(session.key(), mount);
            }
        }
        if let Some(sample) = sample {
            self.remember_note_image_geometry(sample, cx);
        }
        view.update(cx, |view, cx| {
            view.docking = false;
            view.popout = !docked;
            view.error = (!docked).then(|| {
                "The launcher could not accept this Image Viewer. It is still open here.".into()
            });
            cx.notify();
        });
        cx.notify();
        docked
    }

    pub(super) fn render_note_image_viewer(
        &mut self,
        id: gpui::EntityId,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let session = self.note_image_viewer_session(id)?;
        let mount = session.attached_mount()?;
        let key = session.key();
        let view = session.view.clone();
        let state = view.read(cx);
        let path = state.path.clone();
        let resize_focus = state.resize_focus.clone();
        let focused = state.focus.contains_focused(window, cx) || resize_focus.is_focused(window);
        let viewport = self
            .root_body_viewport
            .unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
        let preferred = self.floating_workspace.preferred_size(key, DEFAULT_SIZE);
        let fitted = self
            .floating_workspace
            .fitted_rect(key, preferred, viewport)?;
        let movement = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Move)?;
        let resizing = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Resize)?;
        let title = div()
            .id(("note-image-title", id))
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .child(
                Label::new(image_title(&path).to_owned()).text_size(px(metrics.heading_text_size)),
            );
        let title = div()
            .flex()
            .flex_shrink_0()
            .h(px(36.))
            .items_center()
            .px_2()
            .child(floating_workspace::pointer_region(
                title, movement, fitted, cx,
            ))
            .child(
                Button::new(("note-image-close-title", id))
                    .label("×")
                    .accessibility_label("Close Image Viewer")
                    .tab_stop(false)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.retire_note_image_viewer(&path, window, cx);
                    })),
            );
        let grip = div()
            .id(("note-image-resize", id))
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .track_focus(&resize_focus)
            .tab_index(0)
            .role(Role::Button)
            .aria_label("Resize Image Viewer")
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        key,
                        mount,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .child(Label::new("↘"));
        Some(
            floating_workspace::floating_frame(
                SharedString::from(format!("note-image-viewer-{id}")),
                "Image Viewer",
                fitted,
                appearance::to_hsla(palette.panel_surface),
                appearance::to_hsla(if focused {
                    palette.focus
                } else {
                    palette.control_border
                }),
                metrics.corner_radius,
                title,
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .child(view)
                    .child(floating_workspace::pointer_region(
                        grip, resizing, fitted, cx,
                    )),
            )
            .capture_any_mouse_down(
                cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, _, window, cx| {
                    root.raise_floating_workspace_window(key, mount, window, cx);
                }),
            )
            .on_drag_move(cx.listener(
                move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                    let payload = event.drag(cx).clone();
                    root.update_floating_workspace_pointer_drag(
                        key,
                        &payload,
                        event.event.position,
                        cx,
                    );
                },
            ))
            .into_any_element(),
        )
    }
}

fn image_title(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Image")
}
#[cfg(test)]
mod tests {
    use super::ViewerImage;

    #[::core::prelude::v1::test]
    fn native_reset_requires_exact_path_session_window_and_observer() {
        use super::{ViewerResetOwner, utility_mount::MountOwner};
        use crate::gpui_frontend::{ForegroundIdentity, NativeWindow};
        use gpui_kit::{EntityId, WindowId};
        use std::path::PathBuf;

        let observer = MountOwner::default();
        let owner = ViewerResetOwner {
            path: PathBuf::from("image.png"), view: EntityId::from(7), generation: 3,
            window: WindowId::from(4),
            native: NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } },
            observer: observer.attach(),
        };
        assert!(owner.matches_current(&owner));
        assert!(!owner.matches_current(&ViewerResetOwner { path: PathBuf::from("other.png"), ..owner.clone() }));
        assert!(!owner.matches_current(&ViewerResetOwner { view: EntityId::from(8), ..owner.clone() }));
        assert!(!owner.matches_current(&ViewerResetOwner { generation: 4, ..owner.clone() }));
        assert!(!owner.matches_current(&ViewerResetOwner { window: WindowId::from(5), ..owner.clone() }));
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 9, process_id: 2, thread_id: 3 } };
        assert!(!owner.matches_current(&ViewerResetOwner { native, ..owner.clone() }));
        let next = observer.attach();
        assert!(!owner.matches_current(&ViewerResetOwner { observer: next, ..owner.clone() }));
        assert!(!owner.matches_current(&owner));
    }

    #[test]
    fn image_jump_target_rejects_another_surface_or_viewer_mount() {
        use super::{JUMP_SURFACE, JumpControl, scoped_jump::target_id};

        let target = target_id(JUMP_SURFACE, 7, "close");
        assert_eq!(
            JumpControl::from_target(&target, 7),
            Some(JumpControl::Close)
        );
        assert_eq!(JumpControl::from_target(&target, 8), None);
        let unrelated = target_id("note-editor", 7, "close");
        assert_eq!(JumpControl::from_target(&unrelated, 7), None);
    }

    #[cfg(windows)]
    #[test]
    fn retired_image_dock_reveal_cannot_receive_an_acknowledgement() {
        use super::super::{
            ForegroundIdentity, NativeWindow, RootVisibility, RootVisibilityRequest,
            hash_dock::Gesture,
            utility_mount::{MountOwner, UtilityKind},
        };
        use std::sync::{atomic::Ordering, mpsc};

        let visibility = RootVisibility::new();
        let (tx, _rx) = mpsc::channel();
        visibility.bind_request_sender(tx);
        assert!(visibility.activate());
        let owner = MountOwner::default();
        let receipt = owner.attach();
        let gesture = Gesture {
            source: NativeWindow {
                identity: ForegroundIdentity {
                    hwnd: 1,
                    process_id: 2,
                    thread_id: 3,
                },
            },
            foreground_authorized: true,
            visibility_revision: 0,
        };
        let (signal, accepted) = visibility
            .request_utility_visible(UtilityKind::NoteImageViewer, gesture, receipt)
            .unwrap();
        let request = visibility.take_requested_visible().unwrap();
        assert!(matches!(
            request,
            RootVisibilityRequest::DockUtility(UtilityKind::NoteImageViewer, _)
        ));
        assert!(request.is_current(0, false, false));
        owner.retire();
        assert!(!request.is_current(0, false, false));
        drop(request);
        assert!(signal.state.lock().unwrap().closed);
        assert_eq!(accepted.load(Ordering::Acquire), 0);
    }

    #[test]
    fn note_image_viewer_loads_full_size_png_and_rejects_corrupt_data() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("image.png");
        image::RgbaImage::new(641, 13).save(&path).unwrap();
        let image = ViewerImage::load(&path).unwrap();
        assert_eq!((image.width, image.height), (641.0, 13.0));
        std::fs::write(&path, b"corrupt").unwrap();
        assert!(ViewerImage::load(&path).is_none());
    }
}
