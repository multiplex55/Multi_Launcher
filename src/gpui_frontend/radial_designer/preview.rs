use super::*;
use multi_launcher::radial::{
    geometry::{LogicalPoint, LogicalRect, PhysicalPoint, PhysicalRect, ScaleFactor, CascadeDirection, cascade_placement_with_direction},
    model::{CellId, MenuId, SkinId, SessionId, InvocationId, SubmenuPresentation},
    preparation::{PreparedFrameInput, PreparedPlacement, PreviewPlacement, ensure_preview_center_back},
    render::{SceneLayer, InputOwner, input_owner, compose_layered_scene},
    session::{FrameId, SessionReducer, SessionEvent, CellRole, visible_frame_ids},
};
use gpui_kit::RenderImage;
use std::time::{Duration, Instant};
use std::collections::BTreeMap;

fn work_area() -> PhysicalRect {
    PhysicalRect { min: PhysicalPoint { x: 0.0, y: 0.0 }, max: PhysicalPoint { x: 800.0, y: 600.0 } }
}

fn image_point(bounds: LogicalRect, x: f32, y: f32) -> Option<LogicalPoint> {
    if !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y) {
        return None;
    }
    Some(LogicalPoint {
        x: bounds.min.x + x * (bounds.max.x - bounds.min.x),
        y: bounds.min.y + y * (bounds.max.y - bounds.min.y),
    })
}

fn preview_transform(width: u32, height: u32, viewport: (f32, f32), zoom: f32, pan: (f32, f32)) -> (f32, f32, f32, f32) {
    let fit = (viewport.0 / width.max(1) as f32).min(viewport.1 / height.max(1) as f32).min(1.0);
    let w = width as f32 * fit * zoom;
    let h = height as f32 * fit * zoom;
    (w, h, (viewport.0 - w) / 2.0 + pan.0, (viewport.1 - h) / 2.0 + pan.1)
}

#[derive(Clone)]
struct Frame {
    menu: MenuId,
    input: Arc<PreparedFrameInput>,
    presentation: SubmenuPresentation,
}

struct Navigation {
    reducer: SessionReducer,
    frames: BTreeMap<FrameId, Frame>,
}

enum Destination {
    Root,
    Child { menu: MenuId, presentation: SubmenuPresentation, direction: Option<CascadeDirection> },
    Page,
}

fn effective_presentation(requested: SubmenuPresentation, placement: PreparedPlacement) -> SubmenuPresentation {
    if requested == SubmenuPresentation::Cascade && placement != PreparedPlacement::Cascade {
        SubmenuPresentation::SameCenter
    } else {
        requested
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreviewCommand {
    Open,
    Back,
    NextPage,
    PreviousPage,
    SelectOnly,
}

fn owns_paint(current: Option<(u64, &Key)>, receipt: u64, expected: &Key) -> bool {
    current.is_some_and(|(serial, key)| serial == receipt && key == expected)
}

fn matches_press(pressed: Option<(u64, InputOwner)>, interaction: u64, owner: &InputOwner) -> bool {
    pressed.as_ref().is_some_and(|(serial, pressed_owner)| *serial == interaction && pressed_owner == owner)
}

fn release_press(pressed: &mut Option<(u64, InputOwner)>, hit: Option<(u64, InputOwner)>) -> Option<InputOwner> {
    let pressed = pressed.take();
    let (interaction, owner) = hit?;
    matches_press(pressed, interaction, &owner).then_some(owner)
}

fn preview_command(role: CellRole) -> PreviewCommand {
    match role {
        CellRole::Submenu => PreviewCommand::Open,
        CellRole::Back => PreviewCommand::Back,
        CellRole::NextPage => PreviewCommand::NextPage,
        CellRole::PreviousPage => PreviewCommand::PreviousPage,
        _ => PreviewCommand::SelectOnly,
    }
}

fn restore_frame(reducer: &mut SessionReducer, target: Option<FrameId>, generation: u64, center: LogicalPoint) -> Option<(usize, usize)> {
    let event = match target {
        Some(frame_id) => SessionEvent::NavigateToFrame { frame_id, geometry_generation: generation, pointer_baseline: center },
        None => SessionEvent::Back { geometry_generation: generation, pointer_baseline: center },
    };
    reducer.reduce(event);
    reducer.state.stack.last().map(|frame| (frame.page, frame.page_count))
}

struct Displayed {
    receipt: u64,
    interaction: u64,
    token: u64,
    key: Key,
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    bounds: LogicalRect,
    layout: multi_launcher::radial::geometry::LayoutSnapshot,
}

#[derive(Clone, PartialEq, Eq)]
struct Key {
    generation: authoring::DraftGeneration,
    selection: Option<StableSelection>,
    proposal: Option<u64>,
    page: usize,
}

#[derive(Default)]
pub(super) struct Preview {
    wanted: Option<Key>,
    token: u64,
    paint_serial: u64,
    interaction_serial: u64,
    image: Option<Displayed>,
    navigation: Option<Navigation>,
    destination: Option<Destination>,
    started: Option<Instant>,
    deadline: Option<Instant>,
    pressed: Option<(u64, InputOwner)>,
    redraw: bool,
    pages: usize,
    error: Option<String>,
    rasterizing: bool,
    native: Option<Key>,
    close_after_native: bool,
    stop_requested: bool,
}

use multi_launcher::hotkey::launcher_invocation::{ExclusiveOwner, exclusive_owners, set_exclusive_owner};

impl Drop for Preview {
    fn drop(&mut self) {
        if self.native.is_some() { set_exclusive_owner(ExclusiveOwner::RadialDesignerPreview, false); }
    }
}

fn target(session: &RadialAuthoringSession) -> (MenuId, Option<CellId>, Option<SkinId>) {
    match session.selection.as_ref() {
        Some(StableSelection::Menu(menu)) => (menu.clone(), None, None),
        Some(StableSelection::Ring { menu_id, .. }) => (menu_id.clone(), None, None),
        Some(StableSelection::Cell { menu_id, cell_id, .. }) => (menu_id.clone(), Some(cell_id.clone()), None),
        Some(StableSelection::CellSet(cells)) => (cells.primary.menu_id.clone(), Some(cells.primary.cell_id.clone()), None),
        Some(StableSelection::Skin(skin)) => (session.draft.default_menu_id.clone(), None, Some(skin.clone())),
        _ => (session.draft.default_menu_id.clone(), None, None),
    }
}

impl Designer {
    pub(super) fn native_preview_active(&self) -> bool { self.preview.native.is_some() }

    fn embedded_allowed(&self) -> bool {
        !self.retired && !self.prompt_close && !self.session.is_closed()
            && self.session.conflict.is_none() && self.style_picker.is_none()
            && !self.admission.is_fenced() && !self.native_preview_active()
            && !self.preview.close_after_native && exclusive_owners() == 0
    }

    pub(super) fn retire_embedded_preview(&mut self) {
        if self.preview.wanted.is_none() { return; }
        self.preview.token = self.preview.token.wrapping_add(1);
        self.preview.wanted = None;
        self.preview.image = None;
        self.preview.navigation = None;
        self.preview.destination = None;
        self.preview.pressed = None;
        self.preview.deadline = None;
        self.preview.started = None;
        self.preview.redraw = false;
    }

    pub(super) fn retire_proposal_preview(&mut self) {
        if self.preview.wanted.as_ref().is_some_and(|key| key.proposal.is_some()) {
            self.retire_embedded_preview();
        }
    }

    fn start_native_preview(&mut self, cx: &mut Context<Self>) {
        if !self.gallery.native_available(&self.session) || !self.embedded_allowed() || !self.apply_name(cx) || self.session.pending_request.is_some() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        if exclusive_owners() != 0 || !root.read(cx).radial_runtime.idle() {
            self.status = Some("Close the current radial or exclusive tool before previewing.".into());
            cx.notify();
            return;
        }
        let (menu, _, skin) = target(&self.session);
        match self.session.request_start_native_preview(menu, false, skin) {
            Ok(request) => {
                self.retire_embedded_preview();
                root.update(cx, |root, _| root.radial_runtime.invalidate_saved_invocation());
                set_exclusive_owner(ExclusiveOwner::RadialDesignerPreview, true);
                self.preview.native = Some(self.preview_key(0));
                self.preview.stop_requested = false;
                self.send(Ok(request));
            }
            Err(error) => self.status = Some(format!("{error:?}")),
        }
        cx.notify();
    }

    pub(super) fn stop_native_preview(&mut self, cx: &mut Context<Self>) {
        if !self.native_preview_active() { return; }
        if self.session.pending_native_preview.is_some_and(|pending| pending.kind == authoring::PendingRequestKind::StopNativePreview) { return; }
        let request = self.session.request_stop_native_preview();
        if request.is_ok() { self.preview.stop_requested = true; }
        self.send(request);
        cx.notify();
    }

    pub(super) fn close_after_native_preview(&mut self, cx: &mut Context<Self>) {
        self.preview.close_after_native = true;
        self.stop_native_preview(cx);
    }

    fn update_native_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview.native.is_none() || self.preview.stop_requested || self.session.native_preview_lease.is_none()
            || self.session.pending_native_preview.is_some() || self.session.pending_request.is_some() { return; }
        let (menu, _, skin) = target(&self.session);
        let request = self.session.request_update_native_preview(menu, false, skin);
        self.send(request);
        cx.notify();
    }

    pub(super) fn poll_native_preview(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.preview.native.clone() else { return; };
        if !self.session.native_preview_may_be_open && self.session.pending_native_preview.is_none() {
            self.preview.native = None;
            self.preview.stop_requested = false;
            set_exclusive_owner(ExclusiveOwner::RadialDesignerPreview, false);
            if std::mem::take(&mut self.preview.close_after_native) {
                match self.session.close_decision() {
                    CloseDecision::AwaitingRequest => self.status = Some("Wait for the current operation to finish.".into()),
                    CloseDecision::PromptDirty => self.prompt_close = true,
                    CloseDecision::CloseClean => match self.session.request_commit(CommitDisposition::RevertAppliedAndClose) {
                        Err(authoring::AuthoringError::NothingToRevert) => self.retire(cx),
                        request => self.send(request),
                    },
                }
            }
            cx.notify();
        } else if !self.preview.stop_requested && (self.preview_key(0) != key || self.session.conflict.is_some() || self.admission.is_fenced()
            || exclusive_owners() & !(ExclusiveOwner::RadialDesignerPreview as u32) != 0) {
            self.stop_native_preview(cx);
        }
    }
    fn preview_key(&self, page: usize) -> Key {
        Key { generation: self.session.generation, selection: self.session.selection.clone(),
            proposal: self.gallery.proposal(&self.session).map(|c| c.token), page }
    }

    fn appearance_target(&self) -> (MenuId, Option<CellId>, Option<SkinId>) {
        if let Some(choice) = self.gallery.proposal(&self.session) {
            // The candidate already assigns the skin to this menu. Child menus
            // retain their own assignments while navigating the candidate.
            (choice.destination.clone(), None, None)
        } else { target(&self.session) }
    }

    pub(super) fn request_preview(&mut self, page: usize, cx: &mut Context<Self>) {
        let proposal = self.gallery.proposal(&self.session).map(|c| c.token);
        if !self.embedded_allowed() || !self.apply_name(cx) || self.session.pending_request.is_some() { return; }
        if proposal != self.gallery.proposal(&self.session).map(|c| c.token) {
            self.retire_embedded_preview();
            self.status = Some("The appearance proposal changed. Choose it again to preview.".into());
            cx.notify();
            return;
        }
        let key = self.preview_key(page);
        let (menu, cell, skin) = self.appearance_target();
        self.preview.navigation = None;
        self.preview.started = Some(Instant::now());
        self.prepare_preview(key, menu, cell, skin, PhysicalPoint { x: 400.0, y: 300.0 }, PreviewPlacement::FlexibleRoot, Destination::Root, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_preview(&mut self, key: Key, menu: MenuId, cell: Option<CellId>, skin: Option<SkinId>, anchor: PhysicalPoint, placement: PreviewPlacement, destination: Destination, cx: &mut Context<Self>) {
        if !self.embedded_allowed() || self.session.pending_request.is_some() { return; }
        self.preview.token = self.preview.token.wrapping_add(1);
        self.preview.wanted = Some(key);
        self.preview.destination = Some(destination);
        self.preview.error = None;
        self.preview.image = None;
        self.preview.pressed = None;
        self.preview.deadline = None;
        self.preview.redraw = false;
        let token = self.preview.token.to_string();
        let page = self.preview.wanted.as_ref().map_or(0, |key| key.page);
        let request = self.session.request_embedded_preview_placed(
            self.gallery.document(&self.session), menu, cell, anchor, work_area(),
            ScaleFactor::new(1.0).expect("unit scale"), token, page, skin, placement,
        );
        self.send(request);
        cx.notify();
    }

    fn install_preview(&mut self, input: Arc<PreparedFrameInput>, key: &Key) {
        if !self.embedded_allowed() { self.retire_embedded_preview(); return; }
        let Some(destination) = self.preview.destination.take() else { return; };
        let (root_menu, _, _) = self.appearance_target();
        let generation = self.preview.token;
        let mut input = (*input).clone();
        match destination {
            Destination::Root => {
                let mut reducer = SessionReducer::new(
                    SessionId::new("embedded-preview"), self.session.draft.revision, root_menu.clone(),
                    input.layout.origin, generation, InteractionMode::StickyClick,
                    InvocationId(generation), input.layout.center,
                );
                if let Some(frame) = reducer.state.stack.last_mut() {
                    frame.page = input.page;
                    frame.page_count = input.page_count;
                }
                if let (_, Some(cell), _) = self.appearance_target() {
                    reducer.reduce(SessionEvent::SelectKeyboard { cell });
                }
                self.preview.navigation = Some(Navigation {
                    reducer,
                    frames: BTreeMap::from([(FrameId(1), Frame { menu: root_menu, input: Arc::new(input.clone()), presentation: SubmenuPresentation::SameCenter })]),
                });
            }
            Destination::Child { menu, presentation, direction } => {
                let Some(nav) = self.preview.navigation.as_mut() else { return; };
                let document = self.gallery.document(&self.session);
                let Some(definition) = document.menus.iter().find(|entry| entry.id == menu) else { return; };
                ensure_preview_center_back(&mut input.layout, definition);
                let presentation = effective_presentation(presentation, input.placement);
                if !nav.reducer.reduce(SessionEvent::OpenChild {
                    menu_id: menu.clone(), origin: input.layout.origin,
                    geometry_generation: generation, pointer_baseline: input.layout.center,
                }).is_empty() { return; }
                let Some(frame) = nav.reducer.state.stack.last_mut() else { return; };
                frame.cascade_direction = direction;
                frame.page = input.page;
                frame.page_count = input.page_count;
                nav.frames.insert(frame.frame_id, Frame { menu, input: Arc::new(input), presentation });
            }
            Destination::Page => {
                let Some(nav) = self.preview.navigation.as_mut() else { return; };
                let Some(frame) = nav.reducer.state.stack.last_mut() else { return; };
                let id = frame.frame_id;
                frame.page_count = input.page_count;
                frame.page = input.page;
                nav.reducer.reduce(SessionEvent::DisplayRelayout { geometry_generation: generation, pointer_baseline: input.layout.center });
                if nav.reducer.state.stack.len() > 1 {
                    if let Some(frame) = self.session.draft.menus.iter().find(|menu| nav.frames.get(&id).is_some_and(|f| f.menu == menu.id)) {
                        ensure_preview_center_back(&mut input.layout, frame);
                    }
                }
                if let Some(frame) = nav.frames.get_mut(&id) { frame.input = Arc::new(input); }
            }
        }
        self.preview.pages = self.preview.navigation.as_ref()
            .and_then(|nav| nav.reducer.state.stack.last()).map_or(1, |frame| frame.page_count);
        self.preview.redraw = true;
        let _ = key;
    }

    fn preview_navigate(&mut self, owner: InputOwner, cx: &mut Context<Self>) {
        if !self.embedded_allowed() { self.retire_embedded_preview(); return; }
        let Some(key) = self.preview.wanted.clone() else { return; };
        if self.preview_key(key.page) != key || self.session.pending_request.is_some() { return; }
        let Some(nav) = self.preview.navigation.as_mut() else { return; };
        let Some(current) = nav.reducer.state.stack.last().cloned() else { return; };
        let Some(frame) = nav.frames.get(&current.frame_id).cloned() else { return; };
        let generation = current.geometry_generation;
        let center = frame.input.layout.center;
        match owner {
            InputOwner::NavigateToFrame(id) => {
                let page = restore_frame(&mut nav.reducer, Some(id), self.preview.token.wrapping_add(1), center);
                let ids: Vec<_> = nav.reducer.state.stack.iter().map(|entry| entry.frame_id).collect();
                nav.frames.retain(|id, _| ids.contains(id));
                if let Some((page, count)) = page {
                    if let Some(key) = self.preview.wanted.as_mut() { key.page = page; }
                    self.preview.pages = count;
                }
                self.preview.token = self.preview.token.wrapping_add(1);
                self.preview.image = None;
                self.preview.redraw = true;
            }
            InputOwner::Actionable(cell) => {
                let document = self.gallery.document(&self.session);
                let role = multi_launcher::radial::authoring::native_preview::cell_role(
                    &document, &frame.menu, &cell, &frame.input.provenance, None);
                let role = if nav.reducer.state.stack.len() > 1 && cell.as_str() == "__center" { CellRole::Back } else { role };
                nav.reducer.reduce(SessionEvent::SelectKeyboard { cell: cell.clone() });
                let command = preview_command(role);
                match command {
                    PreviewCommand::Open => {
                        let Some(menu) = multi_launcher::radial::authoring::native_preview::submenu_target(&document, &frame.menu, &cell) else { return; };
                        let Some(parent) = document.menus.iter().find(|entry| entry.id == frame.menu) else { return; };
                        let Some(child) = document.menus.iter().find(|entry| entry.id == menu) else { return; };
                        let (anchor, presentation, direction, placement) = match parent.submenu_presentation {
                            SubmenuPresentation::SameCenter => (frame.input.layout.origin, SubmenuPresentation::SameCenter, None, PreviewPlacement::FixedCenter),
                            SubmenuPresentation::Cascade => {
                                let Ok(choice) = cascade_placement_with_direction(&document, &frame.input.layout, child, work_area(), ScaleFactor::new(1.0).unwrap(), 0.55, current.cascade_direction) else { return; };
                                let placement = if choice.presentation == SubmenuPresentation::Cascade {
                                    PreviewPlacement::Cascade { fallback_center: frame.input.layout.origin }
                                } else { PreviewPlacement::FixedCenter };
                                (choice.anchor, choice.presentation, choice.direction, placement)
                            }
                        };
                        let (_, _, skin) = self.appearance_target();
                        self.prepare_preview(self.preview_key(0), menu.clone(), None, skin, anchor, placement, Destination::Child { menu, presentation, direction }, cx);
                        return;
                    }
                    PreviewCommand::Back => {
                        let page = restore_frame(&mut nav.reducer, None, self.preview.token.wrapping_add(1), center);
                        let ids: Vec<_> = nav.reducer.state.stack.iter().map(|entry| entry.frame_id).collect();
                        nav.frames.retain(|id, _| ids.contains(id));
                        if let Some((page, count)) = page {
                            if let Some(key) = self.preview.wanted.as_mut() { key.page = page; }
                            self.preview.pages = count;
                        }
                        self.preview.token = self.preview.token.wrapping_add(1);
                        self.preview.image = None;
                        self.preview.redraw = true;
                    }
                    PreviewCommand::NextPage | PreviewCommand::PreviousPage => {
                        let page = if command == PreviewCommand::NextPage { current.page.saturating_add(1) } else { current.page.saturating_sub(1) };
                        self.preview_page(page, cx);
                        return;
                    }
                    PreviewCommand::SelectOnly => {
                        let _ = nav.reducer.reduce(SessionEvent::PointerMoved { point: center, hovered: Some(cell), geometry_generation: generation });
                        self.preview.token = self.preview.token.wrapping_add(1);
                        self.preview.image = None;
                        self.preview.redraw = true;
                    }
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn preview_page(&mut self, page: usize, cx: &mut Context<Self>) {
        if !self.embedded_allowed() || self.session.pending_request.is_some() { return; }
        let Some(key) = self.preview.wanted.as_ref() else { return; };
        if self.preview_key(key.page) != *key { return; }
        let Some(nav) = self.preview.navigation.as_ref() else { return; };
        let Some(current) = nav.reducer.state.stack.last() else { return; };
        let Some(frame) = nav.frames.get(&current.frame_id) else { return; };
        if page >= current.page_count { return; }
        let menu = frame.menu.clone();
        let anchor = frame.input.layout.origin;
        let (_, _, skin) = self.appearance_target();
        self.prepare_preview(self.preview_key(page), menu, None, skin, anchor, PreviewPlacement::FixedCenter, Destination::Page, cx);
    }

    fn preview_hit(&self, receipt: u64, bounds: Option<gpui::Bounds<gpui::Pixels>>, position: gpui::Point<gpui::Pixels>) -> Option<(u64, InputOwner)> {
        if !self.embedded_allowed() || self.session.pending_request.is_some() { return None; }
        let display = self.preview.image.as_ref()?;
        if !owns_paint(Some((display.receipt, &display.key)), receipt, &self.preview_key(display.key.page)) { return None; }
        let bounds = bounds?;
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        if width <= 0.0 || height <= 0.0 { return None; }
        let relative = position - bounds.origin;
        let x = relative.x.as_f32() / width;
        let y = relative.y.as_f32() / height;
        let point = image_point(display.bounds, x, y)?;
        Some((display.interaction, input_owner(&display.layout, point, false)))
    }

    pub(super) fn poll_preview(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.preview.wanted.clone() else { return; };
        if !self.embedded_allowed() {
            self.retire_embedded_preview();
            cx.notify();
            return;
        }
        if self.preview_key(key.page) != key {
            if key.proposal.is_some() {
                self.retire_embedded_preview();
                cx.notify();
                return;
            }
            self.preview.image = None;
            self.preview.navigation = None;
            self.preview.deadline = None;
            self.preview.pressed = None;
            if self.session.pending_request.is_none() {
                self.request_preview(0, cx);
            }
            return;
        }
        if let Some((token, frame)) = self.session.embedded_preview.take() {
            if token == self.preview.token.to_string() {
                self.install_preview(frame, &key);
            }
        }
        if !self.preview.redraw || self.preview.rasterizing { return; }
        let Some(nav) = self.preview.navigation.as_ref() else { return; };
        let layers: Vec<_> = visible_frame_ids(&nav.reducer.state.stack, |id| {
            nav.frames.get(&id).map_or(SubmenuPresentation::SameCenter, |frame| frame.presentation)
        }).into_iter().filter_map(|id| {
            let frame = nav.frames.get(&id)?;
            let selected = nav.reducer.state.stack.iter().find(|entry| entry.frame_id == id)?.selected.clone();
            Some(SceneLayer { frame_id: id, layout: frame.input.layout.clone(), resources: frame.input.resources.clone(), selected, visible_tooltip: None })
        }).collect();
        let Some(layered) = compose_layered_scene(&layers, self.preview.token, work_area()) else { return; };
        let token = self.preview.token;
        let started = self.preview.started.unwrap_or_else(Instant::now);
        let elapsed = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        self.preview.redraw = false;
        self.preview.rasterizing = true;
        let task = cx.background_executor().spawn(async move {
            let raster = multi_launcher::radial::compositor::rasterize(&layered.scene, ScaleFactor::new(1.0).expect("unit scale"), elapsed)
                .map_err(|error| format!("{error:?}"))?;
            let width = raster.image.width();
            let height = raster.image.height();
            let pixels = super::super::screenshot_editor::bgra_for_render_image(&raster.image)
                .ok_or("Could not display the radial preview.")?;
            Ok::<_, String>((Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)])), width, height, raster.logical_bounds, layered.layout, raster.animation_deadline_ms))
        });
        cx.spawn(async move |owner, cx| {
            let result = task.await;
            let _ = owner.update(cx, |view, cx| {
                view.preview.rasterizing = false;
                if !view.embedded_allowed() {
                    view.retire_embedded_preview();
                    cx.notify();
                    return;
                }
                if view.preview.token != token || view.preview.wanted.as_ref() != Some(&key) || view.preview_key(key.page) != key { cx.notify(); return; }
                match result {
                    Ok((image, width, height, bounds, layout, deadline)) => {
                        view.gallery.prepared = key.proposal;
                        view.preview.paint_serial = view.preview.paint_serial.wrapping_add(1);
                        let receipt = view.preview.paint_serial;
                        let interaction = view.preview.image.as_ref().filter(|previous| {
                            previous.token == token && previous.key == key
                                && previous.bounds == bounds && previous.layout == layout
                        }).map(|previous| previous.interaction);
                        let interaction = interaction.unwrap_or_else(|| {
                            view.preview.interaction_serial = view.preview.interaction_serial.wrapping_add(1);
                            view.preview.pressed = None;
                            view.preview.interaction_serial
                        });
                        view.preview.image = Some(Displayed { receipt, interaction, token, key, image, width, height, bounds, layout });
                        view.preview.deadline = deadline.and_then(|ms| started.checked_add(Duration::from_millis(ms)));
                        if let Some(deadline) = view.preview.deadline {
                            let delay = deadline.saturating_duration_since(Instant::now());
                            cx.spawn(async move |owner, cx| {
                                cx.background_executor().timer(delay).await;
                                let _ = owner.update(cx, |view, cx| {
                                    if view.embedded_allowed() && view.preview.token == token
                                        && view.preview.image.as_ref().is_some_and(|image| image.receipt == receipt)
                                        && view.preview.deadline == Some(deadline) {
                                        view.preview.deadline = None;
                                        view.preview.redraw = true;
                                        view.poll_preview(cx);
                                    }
                                });
                            }).detach();
                        }
                    }
                    Err(error) => view.preview.error = Some(error),
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn preview_panel(&mut self, ready: bool, window_size: (f32, f32), cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.preview.wanted.as_ref().filter(|key| self.preview_key(key.page) == **key);
        let page = current.map_or(0, |key| key.page);
        let busy = self.preview.rasterizing || self.session.pending_request.is_some();
        let mut body = div().flex().flex_col().gap_2().child(div().flex().gap_2()
            .child(Button::new("radial-preview-refresh").label("Preview draft").disabled(!ready || busy)
                .on_click(cx.listener(move |view, _, _, cx| view.request_preview(0, cx))))
            .child(Button::new("radial-preview-back").label("Previous preview page").disabled(!ready || busy || page == 0)
                .on_click(cx.listener(move |view, _, _, cx| view.preview_page(page.saturating_sub(1), cx))))
            .child(Button::new("radial-preview-next").label("Next preview page").disabled(!ready || busy || current.is_none() || page + 1 >= self.preview.pages)
                .on_click(cx.listener(move |view, _, _, cx| view.preview_page(page + 1, cx)))));
        body = body.child(div().flex().gap_2()
            .child(Button::new("designer-zoom-out").label("−").on_click(cx.listener(|view, _, _, cx| {
                view.work_area.preferences.zoom = (view.work_area.preferences.zoom / 1.25).max(0.25);
                view.work_area.changed(); cx.notify();
            })))
            .child(Label::new(format!("{:.0}%", self.work_area.preferences.zoom * 100.0)))
            .child(Button::new("designer-zoom-in").label("+").on_click(cx.listener(|view, _, _, cx| {
                view.work_area.preferences.zoom = (view.work_area.preferences.zoom * 1.25).min(4.0);
                view.work_area.changed(); cx.notify();
            })))
            .child(Button::new("designer-fit").label("Fit").on_click(cx.listener(|view, _, _, cx| {
                view.work_area.fit(); cx.notify();
            }))));
        if self.embedded_allowed() && let Some(display) = &self.preview.image {
            if self.preview_key(display.key.page) == display.key {
                let viewport = ((window_size.0 - 24.0).max(1.0), (window_size.1 * 0.4).clamp(100.0, 320.0));
                let (width, height, left, top) = preview_transform(display.width, display.height, viewport,
                    self.work_area.preferences.zoom, self.work_area.preferences.pan);
                let bounds = std::rc::Rc::new(std::cell::Cell::new(None::<gpui::Bounds<gpui::Pixels>>));
                let painted_bounds = bounds.clone();
                let canvas = gpui::canvas(|_, _, _| (), move |rect, _, _, _| painted_bounds.set(Some(rect)))
                    .absolute().size_full();
                let token = display.receipt;
                let down_bounds = bounds.clone();
                let down = cx.listener(move |view: &mut Self, event: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let owner = view.preview_hit(token, down_bounds.get(), event.position);
                    view.preview.pressed = owner;
                    cx.notify();
                });
                let up = cx.listener(move |view: &mut Self, event: &gpui::MouseUpEvent, _, cx| {
                    let owner = view.preview_hit(token, bounds.get(), event.position);
                    if let Some(owner) = release_press(&mut view.preview.pressed, owner) {
                        view.preview_navigate(owner, cx);
                    }
                });
                let image = div().absolute().left(px(left)).top(px(top)).w(px(width)).h(px(height))
                    .child(gpui::img(display.image.clone()).size_full()).child(canvas)
                    .on_mouse_down(gpui::MouseButton::Left, down).on_mouse_up(gpui::MouseButton::Left, up)
                    .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|view, _, _, _| { view.preview.pressed = None; }));
                body = body.child(div().id("designer-preview-viewport").relative().overflow_hidden()
                    .w(px(viewport.0)).h(px(viewport.1)).child(image)
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(|view, event: &gpui::MouseDownEvent, _, _| {
                        let (x, y) = view.work_area.preferences.pan;
                        view.work_area.pan_drag = Some((event.position.x.as_f32(), event.position.y.as_f32(), x, y));
                    }))
                    .on_mouse_move(cx.listener(|view, event: &gpui::MouseMoveEvent, _, cx| {
                        if let Some((sx, sy, x, y)) = view.work_area.pan_drag {
                            view.work_area.preferences.pan = ((x + event.position.x.as_f32() - sx).clamp(-10000.0, 10000.0),
                                (y + event.position.y.as_f32() - sy).clamp(-10000.0, 10000.0));
                            view.work_area.changed(); cx.notify();
                        }
                    }))
                    .on_mouse_up(gpui::MouseButton::Left, cx.listener(|view, _, _, _| { view.work_area.pan_drag = None; }))
                    .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|view, _, _, _| { view.work_area.pan_drag = None; view.preview.pressed = None; })));
            }
        }
        body = body.child(div().flex().gap_2()
            .child(Button::new("radial-preview-native").label("Native preview").disabled(!ready || self.native_preview_active() || busy || !self.gallery.native_available(&self.session))
                .on_click(cx.listener(|view, _, _, cx| view.start_native_preview(cx))))
            .child(Button::new("radial-preview-native-update").label("Update native preview").disabled(!self.native_preview_active() || self.preview.stop_requested || self.session.native_preview_lease.is_none() || self.session.pending_native_preview.is_some() || busy)
                .on_click(cx.listener(|view, _, _, cx| view.update_native_preview(cx))))
            .child(Button::new("radial-preview-native-stop").label("Stop native preview").disabled(!self.native_preview_active())
                .on_click(cx.listener(|view, _, _, cx| view.stop_native_preview(cx)))));
        if let Some(error) = &self.preview.error { body = body.child(error.clone()); }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn fit_zoom_and_pan_share_the_hit_test_transform() {
        assert_eq!(preview_transform(800, 400, (400.0, 300.0), 1.0, (0.0, 0.0)),
            (400.0, 200.0, 0.0, 50.0));
        let (width, height, left, top) = preview_transform(800, 400, (400.0, 300.0), 2.0, (25.0, -10.0));
        assert_eq!((width, height, left, top), (800.0, 400.0, -175.0, -60.0));
        let bounds = LogicalRect { min: LogicalPoint { x: -100.0, y: -50.0 }, max: LogicalPoint { x: 100.0, y: 50.0 } };
        assert_eq!(image_point(bounds, (25.0 - left) / width, (40.0 - top) / height),
            Some(LogicalPoint { x: -50.0, y: -25.0 }));
    }

    fn navigation_fixture() -> SessionReducer {
        SessionReducer::new(
            SessionId::new("test-preview"), Default::default(), MenuId::new("root"),
            PhysicalPoint::default(), 1, InteractionMode::StickyClick, InvocationId(1),
            LogicalPoint::default(),
        )
    }

    fn open_test_child(reducer: &mut SessionReducer, name: &str, generation: u64) {
        let intents = reducer.reduce(SessionEvent::OpenChild {
            menu_id: MenuId::new(name), origin: PhysicalPoint::default(),
            geometry_generation: generation, pointer_baseline: LogicalPoint::default(),
        });
        assert!(intents.is_empty());
    }

    #[::core::prelude::v1::test]
    fn cascade_fallback_and_retained_back_restore_frame_page() {
        assert_eq!(effective_presentation(SubmenuPresentation::Cascade, PreparedPlacement::Cascade), SubmenuPresentation::Cascade);
        assert_eq!(effective_presentation(SubmenuPresentation::Cascade, PreparedPlacement::SameCenterFallback), SubmenuPresentation::SameCenter);
        let mut reducer = navigation_fixture();
        let root = reducer.state.stack[0].frame_id;
        reducer.state.stack[0].page = 2;
        reducer.state.stack[0].page_count = 4;
        open_test_child(&mut reducer, "child", 2);
        let child = reducer.state.stack[1].frame_id;
        reducer.state.stack[1].page_count = 3;
        open_test_child(&mut reducer, "grandchild", 3);
        assert_eq!(restore_frame(&mut reducer, None, 4, LogicalPoint::default()), Some((0, 3)));
        assert_eq!(reducer.state.stack.last().unwrap().frame_id, child);
        assert_eq!(restore_frame(&mut reducer, Some(root), 5, LogicalPoint::default()), Some((2, 4)));
        assert_eq!(reducer.state.stack.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn preview_commands_never_dispatch_or_close_the_application() {
        for role in [CellRole::Action, CellRole::Close, CellRole::Drag, CellRole::Spacer, CellRole::Unavailable] {
            assert_eq!(preview_command(role), PreviewCommand::SelectOnly);
        }
        assert_eq!(preview_command(CellRole::Submenu), PreviewCommand::Open);
        assert_eq!(preview_command(CellRole::NextPage), PreviewCommand::NextPage);
        assert_eq!(preview_command(CellRole::PreviousPage), PreviewCommand::PreviousPage);
        assert_eq!(preview_command(CellRole::Back), PreviewCommand::Back);
    }

    #[::core::prelude::v1::test]
    fn paint_receipt_rejects_old_rasters_and_changed_drafts() {
        let key = Key { generation: authoring::DraftGeneration(1), selection: None, proposal: None, page: 0 };
        let changed = Key { generation: authoring::DraftGeneration(2), ..key.clone() };
        assert!(owns_paint(Some((8, &key)), 8, &key));
        assert!(!owns_paint(Some((9, &key)), 8, &key));
        assert!(!owns_paint(Some((8, &key)), 8, &changed));
        assert!(!owns_paint(None, 8, &key));
    }

    #[::core::prelude::v1::test]
    fn press_survives_animation_repaint_but_not_interaction_change() {
        let owner = InputOwner::Actionable(CellId::new("cell"));
        let press = Some((42, owner.clone()));
        // Paint receipts may change while the interaction geometry remains 42.
        assert!(matches_press(press.clone(), 42, &owner));
        assert!(!matches_press(press.clone(), 43, &owner));
        assert!(!matches_press(press, 42, &InputOwner::Actionable(CellId::new("other"))));
    }

    #[::core::prelude::v1::test]
    fn invalid_release_retires_press_before_later_valid_release() {
        let owner = InputOwner::Actionable(CellId::new("cell"));
        let mut pressed = Some((42, owner.clone()));
        assert_eq!(release_press(&mut pressed, None), None);
        assert_eq!(release_press(&mut pressed, Some((42, owner.clone()))), None);
        pressed = Some((42, owner.clone()));
        assert_eq!(release_press(&mut pressed, Some((42, owner.clone()))), Some(owner));
        assert!(pressed.is_none());
    }
    #[::core::prelude::v1::test]
    fn image_mapping_preserves_logical_origin_and_rejects_outside_points() {
        let bounds = LogicalRect {
            min: LogicalPoint { x: -20.0, y: 50.0 },
            max: LogicalPoint { x: 180.0, y: 150.0 },
        };
        assert_eq!(image_point(bounds, 0.5, 0.25), Some(LogicalPoint { x: 80.0, y: 75.0 }));
        assert!(image_point(bounds, 1.0, 0.5).is_none());
        assert!(image_point(bounds, f32::NAN, 0.5).is_none());
    }
    #[::core::prelude::v1::test]
    fn preview_key_carries_unreferenced_skin_override() {
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(Arc::new(RadialDocument::starter()), ""));
        let skin = authoring::skin::create_skin(&mut session, "Preview only").unwrap();
        let (menu, cell, override_skin) = target(&session);
        assert_eq!((menu.clone(), cell.clone(), override_skin.clone()), (session.draft.default_menu_id.clone(), None, Some(skin.clone())));
        let request = session.request_embedded_preview(Arc::clone(&session.draft), menu, cell,
            PhysicalPoint { x: 400.0, y: 300.0 }, PhysicalRect { min: PhysicalPoint { x: 0.0, y: 0.0 }, max: PhysicalPoint { x: 800.0, y: 600.0 } },
            ScaleFactor::new(1.0).unwrap(), "skin-test".into(), 0, override_skin).unwrap();
        let authoring::AuthoringRequest::PrepareEmbeddedPreview { candidate, projection, .. } = request else { panic!("wrong request") };
        assert_eq!(projection.selected_skin, Some(skin.clone()));
        assert!(candidate.skins.iter().any(|entry| entry.id == skin));
    }
}
