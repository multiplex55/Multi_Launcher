//! Note Graph uses the shared graph model and layout.
use super::*;
use gpui_kit::EntityInputHandler;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::NoteGraph;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize { width: 880., height: 620. };
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize { width: 360., height: 300. };
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize { width: 2400., height: 1600. };
use multi_launcher::graph::note_graph::{
    LayoutConfig, NoteGraphEngine, NoteGraphFilter, RenderSurface, build_draw_primitives,
};
use multi_launcher::plugins::note::{self, Note};
use multi_launcher::settings::NoteGraphSettings;
use std::{cell::Cell, collections::BTreeSet, rc::Rc};

fn command_args(query: &str) -> Option<&str> {
    let mut words = query.trim().splitn(2, char::is_whitespace);
    let prefix = words.next()?;
    if !prefix.eq_ignore_ascii_case("note") && !prefix.eq_ignore_ascii_case("notes") {
        return None;
    }
    let rest = words.next()?.trim();
    let mut words = rest.splitn(2, char::is_whitespace);
    if !words.next()?.eq_ignore_ascii_case("graph") {
        return None;
    }
    Some(words.next().unwrap_or("").trim())
}

pub(super) fn query_action(query: &str) -> Option<Action> {
    let args = command_args(query)?;
    Some(Action {
        label: "Open note graph".into(),
        desc: "Note".into(),
        action: "note:graph_dialog".into(),
        args: Some(args.to_owned()),
    })
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("notes"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "notes")
        && query_action(query).as_ref() == Some(action)
}

fn tag(value: &str) -> String {
    value
        .trim()
        .trim_start_matches(['#', '@'])
        .trim_start_matches("tag:")
        .trim()
        .to_lowercase()
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Arguments {
    include: BTreeSet<String>,
    exclude: BTreeSet<String>,
    root: Option<String>,
    depth: Option<usize>,
    local: bool,
}

fn arguments(raw: Option<&str>) -> Arguments {
    let Some(raw) = raw else {
        return Arguments::default();
    };
    // Direct actions can also carry the JSON accepted by the egui dialog.
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) {
        let tags = |key: &str| -> BTreeSet<String> {
            value
                .get(key)
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
                .map(tag)
                .filter(|v| !v.is_empty())
                .collect()
        };
        return Arguments {
            include: tags("include_tags"),
            exclude: tags("exclude_tags"),
            root: value
                .get("root")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned),
            depth: value
                .get("depth")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(1, 3)),
            local: value
                .get("local_mode")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        };
    }
    let parsed = multi_launcher::common::query::parse_query_filters(raw, &["@", "#", "tag:"]);
    Arguments {
        include: parsed.include_tags.iter().map(|s| tag(s)).collect(),
        exclude: parsed.exclude_tags.iter().map(|s| tag(s)).collect(),
        root: parsed.remaining_tokens.first().cloned(),
        ..Arguments::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Camera {
    pan: [f32; 2],
    zoom: f32,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            pan: [0., 0.],
            zoom: 1.,
        }
    }
}
impl Camera {
    fn world_at(&self, screen: [f32; 2]) -> [f32; 2] {
        [(screen[0] - self.pan[0]) / self.zoom, (screen[1] - self.pan[1]) / self.zoom]
    }
    fn screen_at(&self, world: [f32; 2]) -> [f32; 2] {
        [self.pan[0] + world[0] * self.zoom, self.pan[1] + world[1] * self.zoom]
    }
    fn zoom_at(&mut self, factor: f32, anchor: [f32; 2]) {
        let zoom = (self.zoom * factor).clamp(0.2, 4.);
        for (i, a) in anchor.into_iter().enumerate() {
            self.pan[i] = a - (a - self.pan[i]) * zoom / self.zoom;
        }
        self.zoom = zoom;
    }
    fn center(&mut self, world: [f32; 2]) {
        self.pan = [-world[0] * self.zoom, -world[1] * self.zoom];
    }
}

#[derive(Clone, Debug)]
enum GraphDrag {
    Pan { previous: [f32; 2] },
    Node { id: String, offset: [f32; 2], start: [f32; 2], moved: bool },
}

impl GraphDrag {
    fn click_target(self, current: bool, inside: bool) -> Option<String> {
        match self {
            Self::Node { id, moved: false, .. } if current && inside => Some(id),
            _ => None,
        }
    }
}

fn ranked_notes(query: &str, notes: &[Note], visibility: Option<&NoteVisibility>) -> Vec<usize> {
    use fuzzy_matcher::FuzzyMatcher as _;
    let query = query.trim();
    if query.is_empty() { return Vec::new(); }
    let matcher = fuzzy_matcher::skim::SkimMatcherV2::default();
    let mut scored: Vec<_> = notes.iter().enumerate().filter_map(|(index, note)| {
        if visibility.is_some_and(|filter| !filter.contains(note)) { return None; }
        let score = [&note.title, &note.slug].into_iter().chain(note.alias.iter())
            .filter_map(|value| matcher.fuzzy_match(value, query)).max()?;
        Some((std::cmp::Reverse(score), note.title.to_lowercase(), index))
    }).collect();
    scored.sort_unstable();
    scored.into_iter().take(8).map(|(_, _, index)| index).collect()
}

#[derive(Clone, PartialEq, Eq)]
struct NoteVisibility {
    include: BTreeSet<String>,
    exclude: BTreeSet<String>,
    include_all: bool,
    tagged: bool,
}

impl NoteVisibility {
    fn new(settings: &NoteGraphSettings, include_all: bool, tagged: bool) -> Self {
        Self {
            include: settings.include_tags.iter().map(|s| tag(s)).collect(),
            exclude: settings.exclude_tags.iter().map(|s| tag(s)).collect(),
            include_all,
            tagged,
        }
    }

    fn contains(&self, note: &Note) -> bool {
        let tags: BTreeSet<_> = note.tags.iter().map(|s| tag(s)).collect();
        (!self.tagged || !note.tags.is_empty())
            && (self.include.is_empty()
                || if self.include_all {
                    self.include.is_subset(&tags)
                } else {
                    !self.include.is_disjoint(&tags)
                })
            && self.exclude.is_disjoint(&tags)
    }
}

fn second_click(count: usize, previous: Option<&str>, id: &str) -> bool {
    count == 2 && previous == Some(id)
}

fn drag_allowed(button: Option<MouseButton>, current: bool) -> bool {
    button == Some(MouseButton::Left) && current
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GraphEscape { Retain, CancelDrag, Close }

fn graph_escape(held: bool, dragging: bool) -> GraphEscape {
    if held { GraphEscape::Retain }
    else if dragging { GraphEscape::CancelDrag }
    else { GraphEscape::Close }
}

fn pin_dragged_node(node: &mut multi_launcher::graph::note_graph::NodePhysics, position: [f32; 2]) {
    node.position = position;
    node.pinned = true;
    node.velocity = [0., 0.];
}

fn centered_pointer(position: gpui::Point<Pixels>, rect: gpui::Bounds<Pixels>) -> [f32; 2] {
    let p = screen_point(position - rect.origin);
    [p[0] - rect.size.width.as_f32() / 2., p[1] - rect.size.height.as_f32() / 2.]
}

fn wheel_zoom(camera: &mut Camera, delta: &ScrollDelta, pointer: gpui::Point<Pixels>, rect: gpui::Bounds<Pixels>) -> bool {
    let vertical = match delta {
        ScrollDelta::Pixels(p) => p.y.as_f32(),
        ScrollDelta::Lines(p) => p.y,
    };
    if !rect.contains(&pointer) || !vertical.is_finite() || vertical.abs() <= f32::EPSILON {
        return false;
    }
    camera.zoom_at(if vertical > 0. { 1.1 } else { 0.9 }, centered_pointer(pointer, rect));
    true
}

fn node_drag(camera: Camera, id: String, position: [f32; 2], pointer: [f32; 2]) -> GraphDrag {
    let world = camera.world_at(pointer);
    GraphDrag::Node { id, offset: [position[0] - world[0], position[1] - world[1]], start: pointer, moved: false }
}

fn dragged_position(camera: Camera, pointer: [f32; 2], offset: [f32; 2]) -> [f32; 2] {
    let world = camera.world_at(pointer);
    [world[0] + offset[0], world[1] + offset[1]]
}

pub(super) struct View {
    pub(super) open: bool,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    request: Arguments,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    root: WeakEntity<RootWindow>,
    settings: NoteGraphSettings,
    engine: NoteGraphEngine,
    notes: Vec<Note>,
    version: Option<u64>,
    selected: Option<String>,
    local: bool,
    depth: usize,
    include_all: bool,
    orphan: bool,
    tagged: bool,
    paused: bool,
    details: bool,
    camera: Camera,
    drag: Option<GraphDrag>,
    last_click: Option<String>,
    double_click: bool,
    drag_watch: Option<(Rc<()>, gpui::Subscription)>,
    bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    search: Entity<InputState>,
    include: Entity<InputState>,
    exclude: Entity<InputState>,
    layout_inputs: [Entity<InputState>; 5],
    layout_error: Option<String>,
    settle_frames: u16,
    search_results: Vec<usize>,
    search_query: String,
    search_visibility: Option<NoteVisibility>,
    _search_changes: gpui::Subscription,
    pending_center: bool,
    error: Option<String>,
}

fn graph_settings_from_fields(base: &NoteGraphSettings, fields: [String; 5]) -> Result<NoteGraphSettings, String> {
    let integer = |i: usize| fields[i].trim().parse::<usize>().map_err(|_| "Enter valid whole numbers.".to_owned());
    let number = |i: usize| fields[i].trim().parse::<f32>().ok().filter(|n| n.is_finite())
        .ok_or_else(|| "Enter valid finite numbers.".to_owned());
    let mut settings = base.clone();
    settings.max_nodes = integer(0)?.clamp(20, 1000);
    settings.label_zoom_threshold = number(1)?.clamp(0.2, 4.0);
    settings.layout_iterations_per_frame = integer(2)?.clamp(1, 12);
    settings.repulsion_strength = number(3)?.clamp(100., 10_000.);
    settings.link_distance = number(4)?.clamp(10., 300.);
    Ok(settings)
}

fn graph_settings_fields(settings: &NoteGraphSettings) -> [String; 5] {
    [settings.max_nodes.to_string(), settings.label_zoom_threshold.to_string(),
        settings.layout_iterations_per_frame.to_string(), settings.repulsion_strength.to_string(), settings.link_distance.to_string()]
}

const LAYOUT_FIELDS: [(&str, &str); 5] = [
    ("max-render", "Max render"),
    ("label-zoom", "Label zoom >="),
    ("iterations", "Iterations/frame"),
    ("repulsion", "Repulsion"),
    ("link-distance", "Link distance"),
];

fn invalidate_graph_model(engine: &mut NoteGraphEngine) {
    let layout = std::mem::take(&mut engine.layout);
    *engine = NoteGraphEngine::default();
    engine.layout = layout;
}

fn graph_layout_config(settings: &NoteGraphSettings) -> LayoutConfig {
    LayoutConfig {
        iterations_per_frame: settings.layout_iterations_per_frame.clamp(1, 12),
        repulsion_strength: settings.repulsion_strength.clamp(100., 10_000.),
        link_distance: settings.link_distance.clamp(10., 300.),
        ..Default::default()
    }
}

#[derive(Clone)]
pub(super) struct OpenReceipt {
    view: WeakEntity<View>,
    mount: utility_mount::MountReceipt,
    slug: String,
    version: u64,
}

fn exact_note(
    notes: &[Note],
    slug: &str,
    version: u64,
    current: u64,
    visible: bool,
) -> Option<Note> {
    if version != current || !visible {
        return None;
    }
    let mut matches = notes.iter().filter(|note| note.slug == slug);
    let note = matches.next()?.clone();
    matches.next().is_none().then_some(note)
}

fn selection_current(
    mounted: bool,
    selected: Option<&str>,
    current_version: Option<u64>,
    slug: &str,
    version: u64,
) -> bool {
    mounted && selected == Some(slug) && current_version == Some(version)
}

impl OpenReceipt {
    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        root.note_graph_view.as_ref().is_some_and(|view| {
            view.read(cx).host == window.window_handle().window_id()
                && self
                    .view
                    .upgrade()
                    .is_some_and(|v| v.entity_id() == view.entity_id())
                && view.read(cx).current(&self.mount)
                && view.read(cx).selected.as_deref() == Some(&self.slug)
                && view.read(cx).version == Some(self.version)
                && root.floating_workspace.is_mounted(KEY, view.read(cx).floating_mount_identity())
                && !root.restart_admission.is_fenced()
                && note::note_version() == self.version
        })
    }
    pub(super) fn note_source(&self, cx: &App) -> Option<(u64, Note)> {
        let view = self.view.upgrade()?;
        let view = view.read(cx);
        if !view.current(&self.mount)
            || view.selected.as_deref() != Some(&self.slug)
            || view.version != Some(self.version)
            || !view.engine.model.node_lookup.contains_key(&self.slug)
            || note::note_version() != self.version
        {
            return None;
        }
        exact_note(
            &view.notes,
            &self.slug,
            self.version,
            note::note_version(),
            view.engine.model.node_lookup.contains_key(&self.slug),
        )
        .map(|note| (self.version, note))
    }
}

impl View {
    fn new(
        root: WeakEntity<RootWindow>,
        args: Option<&str>,
        settings: NoteGraphSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let args = arguments(args);
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let mut settings = settings;
        settings.include_tags = args.include.iter().cloned().collect();
        settings.exclude_tags = args.exclude.iter().cloned().collect();
        let request = args.clone();
        let depth = args.depth.unwrap_or(1).clamp(1, 3);
        let layout_fields = graph_settings_fields(&settings);
        let search = cx.new(|cx| InputState::new(window, cx));
        let changes = cx.subscribe(&search, |view, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.search_query = input.read(cx).value().to_string();
                view.search_visibility = None;
                cx.notify();
            }
        });
        Self {
            open: true,
            owner,
            mount,
            host: window.window_handle().window_id(),
            request,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            root,
            settings,
            engine: NoteGraphEngine::default(),
            notes: Vec::new(),
            version: None,
            local: args.local || args.root.is_some(),
            selected: args.root,
            depth,
            include_all: false,
            orphan: false,
            tagged: false,
            paused: false,
            details: true,
            camera: Camera::default(),
            drag: None,
            last_click: None,
            double_click: false,
            drag_watch: None,
            bounds: Rc::new(Cell::new(None)),
            search,
            search_query: String::new(),
            _search_changes: changes,
            include: cx.new(|cx| InputState::new(window, cx)),
            exclude: cx.new(|cx| InputState::new(window, cx)),
            layout_inputs: std::array::from_fn(|i| cx.new(|cx| InputState::new(window, cx).default_value(layout_fields[i].clone()))),
            layout_error: None,
            settle_frames: 120,
            search_results: Vec::new(),
            search_visibility: None,
            pending_center: true,
            error: None,
        }
    }
    pub(super) fn floating_mount_identity(&self) -> MountIdentity {
        MountIdentity { generation: self.mount.generation(), session_epoch: self.mount.owner_identity() }
    }
    pub(super) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.current(&self.mount) && self.floating_mount_identity() == mount
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.current(&self.mount) && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) { self.focus.focus(window, cx); }
    fn apply_request(&mut self, request: Arguments) {
        self.settings.include_tags = request.include.iter().cloned().collect();
        self.settings.exclude_tags = request.exclude.iter().cloned().collect();
        self.local = request.local || request.root.is_some();
        self.selected = request.root.clone();
        self.depth = request.depth.unwrap_or(1).clamp(1, 3);
        self.pending_center = self.selected.is_some();
        invalidate_graph_model(&mut self.engine);
        self.request = request;
    }
    fn reopen(&mut self, window: &Window) {
        self.mount = self.owner.attach();
        self.host = window.window_handle().window_id();
        self.open = true;
        self.bounds.set(None);
        self.cancel_drag();
    }
    fn current(&self, mount: &utility_mount::MountReceipt) -> bool {
        self.open && self.mount.matches(mount) && mount.is_current()
    }
    pub(super) fn shutdown(&mut self) {
        self.open = false;
        self.owner.retire();
        self.bounds.set(None);
        self.cancel_drag();
    }
    pub(super) fn cancel_drag(&mut self) {
        self.last_click = None;
        self.double_click = false;
        self.drag = None;
        self.drag_watch = None;
    }
    fn drag_current(&self, window: &Window) -> bool {
        self.current(&self.mount) && window.is_window_active() && !window.has_active_prompt()
    }
    fn move_drag(&mut self, event: &gpui::MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        if self.drag.is_none() { return; }
        if !drag_allowed(event.pressed_button, self.drag_current(window)) {
            self.cancel_drag();
            cx.notify();
            return;
        }
        match self.drag.take() {
            Some(GraphDrag::Pan { previous }) => {
                let now = screen_point(event.position);
                self.camera.pan[0] += now[0] - previous[0];
                self.camera.pan[1] += now[1] - previous[1];
                self.drag = Some(GraphDrag::Pan { previous: now });
            }
            Some(GraphDrag::Node { id, offset, start, mut moved }) => {
                let Some(rect) = self.bounds.get() else { self.cancel_drag(); return; };
                let pointer = centered_pointer(event.position, rect);
                moved |= (pointer[0] - start[0]).hypot(pointer[1] - start[1]) > 0.5;
                if let Some(node) = self.engine.layout.nodes.get_mut(&id) {
                    if moved {
                        pin_dragged_node(node, dragged_position(self.camera, pointer, offset));
                    }
                    self.drag = Some(GraphDrag::Node { id, offset, start, moved });
                }
            }
            None => return,
        }
        cx.notify();
    }
    fn finish_drag(&mut self, position: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_none() { return; }
        let current = self.drag_current(window);
        let inside = self.bounds.get().is_some_and(|rect| {
            let p = centered_pointer(position, rect);
            rect.contains(&position) && matches!(&self.drag, Some(GraphDrag::Node { start, .. })
                if (p[0] - start[0]).hypot(p[1] - start[1]) <= 0.5)
        });
        let drag = self.drag.take();
        self.drag_watch = None;
        if let Some(id) = drag.and_then(|drag| drag.click_target(current, inside))
            && self.engine.layout.nodes.contains_key(&id) {
            self.last_click = Some(id.clone());
            self.select(id.clone(), false);
            if self.double_click && let Some(version) = self.version {
                self.request_open(&self.mount, &id, version, window, cx);
            }
        }
        cx.notify();
    }
    fn refresh(&mut self) {
        let version = note::note_version();
        if self.version != Some(version) {
            match note::note_cache_snapshot_with_version() {
                Ok((version, notes)) => {
                    self.cancel_drag();
                    self.version = Some(version);
                    self.notes = notes;
                    self.search_visibility = None;
                    self.error = None;
                }
                Err(error) => {
                    self.error = Some(error.to_string());
                    return;
                }
            }
        }
        let visibility = NoteVisibility::new(&self.settings, self.include_all, self.tagged);
        if self.search_visibility.as_ref() != Some(&visibility) {
            self.search_results = ranked_notes(&self.search_query, &self.notes, Some(&visibility));
            self.search_visibility = Some(visibility.clone());
        }
        let notes: Vec<_> = self
            .notes
            .iter()
            .filter(|note| visibility.contains(note))
            .cloned()
            .collect();
        let filter = NoteGraphFilter {
            orphan_notes_only: self.orphan,
            root_slug: self.local.then(|| self.selected.clone()).flatten(),
            depth: self.local.then_some(self.depth),
            include_backlinks: true,
            ..Default::default()
        };
        if self.engine.rebuild_if_needed(&notes, version, &filter) {
            // A local selection changes the root between the two clicks.
            if self.drag.is_some() { self.cancel_drag(); }
            self.settle_frames = 120;
        }
        if self.pending_center {
            if let Some(node) = self
                .selected
                .as_ref()
                .and_then(|id| self.engine.layout.nodes.get(id))
            {
                self.camera.center(node.position);
                self.pending_center = false;
            }
        }
    }
    fn select(&mut self, id: String, center: bool) {
        self.selected = Some(id);
        self.pending_center = center;
    }
    fn save(&self, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let root = self.root.clone();
        let mount = self.mount.clone();
        let view = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = root.update(cx, |root, cx| {
                if root.note_graph_view.as_ref().is_some_and(|v| {
                    v.read(cx).current(&mount)
                        && view
                            .upgrade()
                            .is_some_and(|old| old.entity_id() == v.entity_id())
                }) {
                    let path = root.settings_path.clone();
                    match multi_launcher::settings::Settings::update(&path, |s| {
                        s.note_graph = settings.clone();
                        Ok(())
                    }) {
                        Ok(_) => root.note_graph_settings = settings,
                        Err(e) => {
                            root.launcher_search_error =
                                Some(format!("Failed to save Note Graph settings: {e}"))
                        }
                    }
                    cx.notify();
                }
            });
        });
    }
    fn settings_edit_current(&self, window: &mut Window, cx: &mut App) -> bool {
        self.open && self.mount.is_current() && self.host == window.window_handle().window_id() && window.is_window_active()
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced() && root.floating_workspace.is_mounted(KEY, self.floating_mount_identity())
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }
    fn apply_layout_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_edit_current(window, cx) { return; }
        let fields = std::array::from_fn(|i| self.layout_inputs[i].read(cx).value().to_string());
        match graph_settings_from_fields(&self.settings, fields) {
            Ok(settings) => {
                self.settings = settings;
                self.layout_error = None;
                for (input, value) in self.layout_inputs.iter().zip(graph_settings_fields(&self.settings)) {
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                }
                self.settle_frames = 120;
                self.save(cx);
            }
            Err(error) => self.layout_error = Some(error),
        }
        cx.notify();
    }
}
impl View {
    fn add_tag(&mut self, include: bool, window: &mut Window, cx: &mut Context<Self>) {
        let input = if include {
            &self.include
        } else {
            &self.exclude
        };
        let value = tag(input.read(cx).value().as_str());
        if value.is_empty() {
            return;
        }
        let tags = if include {
            &mut self.settings.include_tags
        } else {
            &mut self.settings.exclude_tags
        };
        if !tags.contains(&value) {
            tags.push(value);
        }
        input.update(cx, |input, cx| input.set_value("", window, cx));
        invalidate_graph_model(&mut self.engine);
        self.save(cx);
        cx.notify();
    }
    fn choose(&mut self, id: String, center: bool, cx: &mut Context<Self>) {
        self.select(id, center);
        cx.notify();
    }
    fn request_open(
        &self,
        mount: &utility_mount::MountReceipt,
        slug: &str,
        version: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !selection_current(
            self.current(mount) && self.settings_edit_current(window, cx),
            self.selected.as_deref(),
            self.version,
            slug,
            version,
        ) {
            return;
        }
        let Some(note) = exact_note(
            &self.notes,
            slug,
            version,
            note::note_version(),
            self.engine.model.node_lookup.contains_key(slug),
        ) else {
            return;
        };
        let receipt = OpenReceipt {
            view: cx.weak_entity(),
            mount: self.mount.clone(),
            slug: slug.to_owned(),
            version,
        };
        let root = self.root.clone();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                if receipt.current(root, window, cx) {
                    root.open_checked_note(
                        note,
                        version,
                        note_editor::OpenOrigin::Graph { source: receipt },
                        window,
                        cx,
                    );
                }
            });
        });
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(&self.mount) {
            return;
        }
        let view = cx.weak_entity();
        let mount = self.mount.clone();
        self.shutdown();
        let root = self.root.clone();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                if root.note_graph_view.as_ref().is_some_and(|current| {
                    view.upgrade()
                        .is_some_and(|old| old.entity_id() == current.entity_id())
                        && current.read(cx).mount.matches(&mount)
                }) {
                    root.close_note_graph(cx);
                    root.focus_focused_floating_window(window, cx);
                }
            });
        });
    }
}

fn screen_point(p: gpui::Point<Pixels>) -> [f32; 2] {
    [p.x.as_f32(), p.y.as_f32()]
}

pub(super) fn paint_graph(
    primitives: &multi_launcher::graph::note_graph::NoteGraphDrawPrimitives,
    selected: Option<&str>,
    labels: bool,
    bounds: gpui::Bounds<Pixels>,
    window: &mut Window,
    app: &mut App,
) {
    let point = |p: [f32; 2]| bounds.origin + gpui::point(px(p[0]), px(p[1]));
    window.paint_quad(gpui::fill(bounds, gpui::rgb(0x20252b)));
    for edge in &primitives.edges {
        let mut path = gpui::PathBuilder::stroke(px(1.));
        path.move_to(point(edge.from));
        path.line_to(point(edge.to));
        if let Ok(path) = path.build() {
            window.paint_path(path, gpui::rgb(0x647583));
        }
    }
    for node in &primitives.nodes {
        let mut path = gpui::PathBuilder::fill();
        let radius = if selected == Some(node.id.as_str()) {
            8.
        } else {
            5.
        };
        for i in 0..20 {
            let a = i as f32 * std::f32::consts::TAU / 20.;
            let p = point([
                node.screen[0] + radius * a.cos(),
                node.screen[1] + radius * a.sin(),
            ]);
            if i == 0 {
                path.move_to(p);
            } else {
                path.line_to(p);
            }
        }
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(
                path,
                gpui::rgb(if selected == Some(node.id.as_str()) {
                    0xf4b64c
                } else {
                    0x62a4df
                }),
            );
        }
        if labels {
            let size = px(11.);
            let run = gpui::TextRun {
                len: node.label.len(),
                font: gpui::font("Segoe UI"),
                color: gpui::rgb(0xe4e9ee).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line =
                window
                    .text_system()
                    .shape_line(node.label.clone().into(), size, &[run], None);
            let _ = line.paint(
                point([node.screen[0] + 9., node.screen[1] - 7.]),
                size,
                gpui::TextAlign::Left,
                None,
                window,
                app,
            );
        }
    }
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_mount = self.floating_mount_identity();
        if !self.settings_edit_current(window, cx) { self.cancel_drag(); }
        self.refresh();
        if !self.paused
            && self.open
            && self.settle_frames > 0
            && !self.engine.model.nodes.is_empty()
        {
            self.settle_frames -= 1;
            self.engine.layout.step(
                &self.engine.model,
                graph_layout_config(&self.settings),
            );
            let view = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            });
        }
        let surface = RenderSurface {
            center: [0., 0.],
            pan: self.camera.pan,
            zoom: self.camera.zoom,
        };
        let primitives = Arc::new(build_draw_primitives(
            &self.engine.model,
            &self.engine.layout,
            surface,
            self.settings.max_nodes.clamp(20, 1000),
        ));
        let bounds = self.bounds.clone();
        let paint_bounds = bounds.clone();
        let paint_nodes = primitives.clone();
        let selected = self.selected.clone();
        let labels =
            self.settings.show_labels && self.camera.zoom >= self.settings.label_zoom_threshold;
        let drag_view = cx.weak_entity();
        let canvas = gpui::canvas(
            |_, _, _| (),
            move |rect, _, window, app| {
                paint_bounds.set(Some(rect));
                // Window listeners continue receiving events outside the canvas hitbox.
                let view = drag_view.clone();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        let _ = view.update(cx, |view, cx| { if view.floating_mount_is_current(render_mount) && view.settings_edit_current(window, cx) { view.move_drag(event, window, cx); } else if view.floating_mount_is_current(render_mount) { view.cancel_drag(); } });
                    }
                });
                let view = drag_view.clone();
                window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = view.update(cx, |view, cx| { if view.floating_mount_is_current(render_mount) && view.settings_edit_current(window, cx) { view.finish_drag(event.position, window, cx); } else if view.floating_mount_is_current(render_mount) { view.cancel_drag(); } });
                    }
                });
                let view = drag_view.clone();
                window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        let _ = view.update(cx, |view, cx| {
                            if view.floating_mount_is_current(render_mount) && view.drag.is_some() { view.cancel_drag(); cx.notify(); }
                        });
                    }
                });
                let offset = [
                    rect.size.width.as_f32() / 2.,
                    rect.size.height.as_f32() / 2.,
                ];
                let mut nodes = (*paint_nodes).clone();
                for node in &mut nodes.nodes {
                    node.screen[0] += offset[0];
                    node.screen[1] += offset[1];
                }
                for edge in &mut nodes.edges {
                    edge.from[0] += offset[0];
                    edge.from[1] += offset[1];
                    edge.to[0] += offset[0];
                    edge.to[1] += offset[1];
                }
                paint_graph(&nodes, selected.as_deref(), labels, rect, window, app);
            },
        )
        .w_full()
        .h_full();
        let hit_nodes = primitives.clone();
        let canvas_version = self.version;
        let down_bounds = bounds.clone();
        let graph = div()
            .id("note-graph-canvas")
            .flex_1()
            .min_w(px(300.))
            .min_h(px(240.))
            .h(px(360.))
            .child(canvas)
            .on_scroll(cx.listener(move |view, event: &gpui::ScrollEvent, window, cx| {
                if !view.floating_mount_is_current(render_mount) || !view.settings_edit_current(window, cx)
                    || view.drag.is_some() || view.version != canvas_version
                { return; }
                if let Some(rect) = view.bounds.get()
                    && wheel_zoom(&mut view.camera, &event.delta, event.position, rect)
                {
                    view.last_click = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if !view.floating_mount_is_current(render_mount) || !view.settings_edit_current(window, cx) { return; }
                    if !view.drag_current(window) || view.version != canvas_version
                        || canvas_version != Some(note::note_version())
                    { view.cancel_drag(); return; }
                    let previous = view.last_click.take();
                    view.cancel_drag();
                    view.focus.focus(window, cx);
                    let Some(rect) = down_bounds.get() else {
                        return;
                    };
                    let p = centered_pointer(event.position, rect);
                    let hit = hit_nodes
                        .nodes
                        .iter()
                        .filter_map(|n| {
                            let position = view.engine.layout.nodes.get(&n.id)?.position;
                            let screen = view.camera.screen_at(position);
                            let d = (screen[0] - p[0]).hypot(screen[1] - p[1]);
                            (d <= 12.).then_some((d, n.id.clone(), position))
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0));
                    if let Some((_, id, position)) = hit {
                        view.double_click = second_click(event.click_count as usize, previous.as_deref(), &id);
                        view.drag = Some(node_drag(view.camera, id, position, p));
                    } else {
                        view.selected = None;
                        view.drag = Some(GraphDrag::Pan { previous: screen_point(event.position) });
                    }
                    let token = Rc::new(());
                    let watch_token = token.clone();
                    let activation = cx.observe_window_activation(window, move |view, window, cx| {
                        if !window.is_window_active() && view.drag_watch.as_ref()
                            .is_some_and(|(current, _)| Rc::ptr_eq(current, &watch_token)) {
                            view.cancel_drag();
                            cx.notify();
                        }
                    });
                    view.drag_watch = Some((token, activation));
                    cx.notify();
                }),
            );
        let mut layout_controls = div().flex().flex_wrap().gap_2();
        for (index, (id, label)) in LAYOUT_FIELDS.into_iter().enumerate() {
            layout_controls = layout_controls.child(div().id(format!("graph-layout-field-{id}")).flex().items_center().gap_1()
                .child(Label::new(label).id(format!("graph-layout-label-{id}")))
                .child(Input::new(&self.layout_inputs[index]).small().aria_label(label)));
        }
        layout_controls = layout_controls
            .child(Button::new("graph-apply-layout").label("Apply layout settings").small()
                .on_click(cx.listener(move |view, _, window, cx| { if view.floating_mount_is_current(render_mount) { view.apply_layout_settings(window, cx); } })))
            .child(Button::new("graph-show-labels").label(if self.settings.show_labels { "Show labels ✓" } else { "Show labels" }).small()
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.floating_mount_is_current(render_mount) || !view.settings_edit_current(window, cx) { return; }
                    view.settings.show_labels = !view.settings.show_labels;
                    view.save(cx);
                    cx.notify();
                })));
        if let Some(error) = &self.layout_error { layout_controls = layout_controls.child(Label::new(error.clone())); }
        let search_version = self.version;
        let mut results = div().id("graph-search-results").max_h(px(110.)).overflow_y_scroll().flex().flex_col();
        for &index in &self.search_results {
            let note = &self.notes[index];
            let slug = note.slug.clone();
            let label = match &note.alias {
                Some(alias) => format!("{} ({alias}) [{slug}]", note.title),
                None => format!("{} [{slug}]", note.title),
            };
            results = results.child(Button::new(format!("graph-result-{index}"))
                .label(label).flex_shrink_0()
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.floating_mount_is_current(render_mount) && view.settings_edit_current(window, cx)
                        && view.version == search_version && search_version == Some(note::note_version())
                        && view.search_results.contains(&index)
                    {
                        view.choose(slug.clone(), true, cx);
                    }
                })));
        }
        let toolbar_mount = self.mount.clone();
        let toolbar_target = self.selected.clone().filter(|id| self.engine.model.node_lookup.contains_key(id))
            .zip(self.version);
        let mut panel =
            div()
                .id("note-graph")
                .key_context("NoteGraphPane")
                .track_focus(&self.focus)
                .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key != "enter" || event.keystroke.modifiers != Modifiers::default()
                        || !view.floating_mount_is_current(render_mount) || !view.settings_edit_current(window, cx)
                    { return; }
                    let search = view.search.focus_handle(cx).is_focused(window);
                    if !search && !view.focus.is_focused(window) { return; }
                    if search && view.search.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) {
                        return;
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                    if event.is_held || view.drag.is_some() || view.version != search_version
                        || search_version != Some(note::note_version()) { return; }
                    let Some(version) = search_version else { return; };
                    if search {
                        let Some(&index) = view.search_results.first() else { return; };
                        let slug = view.notes[index].slug.clone();
                        view.choose(slug, true, cx);
                        view.focus.focus(window, cx);
                        return;
                    }
                    if let Some(id) = &view.selected {
                        view.request_open(&view.mount, id, version, window, cx);
                    }
                }))
                .min_h_0()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .w_full()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(Label::new("Note Graph"))
                        .child(
                            Button::new("graph-global")
                                .label(if self.local { "Global" } else { "Global ✓" })
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.local = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-local")
                                .label(if self.local { "Local ✓" } else { "Local" })
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.local = true;
                                    v.pending_center = true;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-pause")
                                .label(if self.paused { "Resume" } else { "Pause" })
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.paused = !v.paused;
                                    v.settle_frames = 120;
                                    cx.notify();
                                })),
                        )
                        .child(Button::new("graph-reset").label("Reset layout").on_click(
                            cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                v.cancel_drag();
                                for node in v.engine.layout.nodes.values_mut() {
                                    node.velocity = [0., 0.];
                                    node.pinned = false;
                                }
                                v.settle_frames = 120;
                                cx.notify();
                            }),
                        ))
                        .child(Button::new("graph-open-selected").label("Open selected")
                            .disabled(toolbar_target.is_none())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.drag.is_none() && view.floating_mount_is_current(render_mount)
                                    && let Some((slug, version)) = &toolbar_target
                                {
                                    view.request_open(&toolbar_mount, slug, *version, window, cx);
                                }
                            })))
                        .child(
                            Button::new("graph-close")
                                .label("Close")
                                .on_click(cx.listener(move |v, _, window, cx| { if v.floating_mount_is_current(render_mount) && v.settings_edit_current(window, cx) { v.close(window, cx); } })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Label::new("Search"))
                        .child(Input::new(&self.search).aria_label("Search graph notes"))
                )
                .when(!self.search_results.is_empty(), |panel| panel.child(results))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Input::new(&self.include).aria_label("Include tag"))
                        .child(
                            Button::new("graph-include").label("+ Include").on_click(
                                cx.listener(move |v, _, window, cx| { if v.floating_mount_is_current(render_mount) && v.settings_edit_current(window, cx) { v.add_tag(true, window, cx); } }),
                            ),
                        )
                        .child(Input::new(&self.exclude).aria_label("Exclude tag"))
                        .child(Button::new("graph-exclude").label("+ Exclude").on_click(
                            cx.listener(move |v, _, window, cx| { if v.floating_mount_is_current(render_mount) && v.settings_edit_current(window, cx) { v.add_tag(false, window, cx); } }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .when(self.local, |controls| {
                            let mut controls = controls.child(Label::new("Depth"));
                            for depth in 1..=3 {
                                controls = controls.child(
                                    Button::new(format!("graph-depth-{depth}"))
                                        .label(if self.depth == depth { format!("{depth} ✓") } else { depth.to_string() })
                                        .on_click(cx.listener(move |v, _, window, cx| {
                                            if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                            if v.depth != depth {
                                                v.depth = depth;
                                                v.settings.local_graph_depth = depth;
                                                v.save(cx);
                                                cx.notify();
                                            }
                                        })),
                                );
                            }
                            controls
                        })
                        .child(
                            Button::new("graph-any")
                                .label(if self.include_all {
                                    "All tags"
                                } else {
                                    "Any tag"
                                })
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.include_all = !v.include_all;
                                    invalidate_graph_model(&mut v.engine);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-orphan")
                                .label(if self.orphan {
                                    "Orphans ✓"
                                } else {
                                    "Orphans"
                                })
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.orphan = !v.orphan;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-tagged")
                                .label(if self.tagged { "Tagged ✓" } else { "Tagged" })
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.tagged = !v.tagged;
                                    invalidate_graph_model(&mut v.engine);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-zoom-in")
                                .label("+")
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.camera.zoom_at(1.25, [0., 0.]);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-zoom-out")
                                .label("−")
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.camera.zoom_at(0.8, [0., 0.]);
                                    cx.notify();
                                })),
                        )
                        .child(Button::new("graph-details").label(if self.details { "Details ✓" } else { "Details" }).on_click(
                            cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                v.details = !v.details;
                                cx.notify();
                            }),
                        )),
                )
                .child(layout_controls);
        for (include, tags) in [
            (true, &self.settings.include_tags),
            (false, &self.settings.exclude_tags),
        ] {
            for (index, value) in tags.iter().enumerate() {
                let target = value.clone();
                panel = panel.child(
                    Button::new(format!("graph-tag-{include}-{index}-{value}"))
                        .label(format!(
                            "{}:{value} ×",
                            if include { "include" } else { "exclude" }
                        ))
                        .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                            let tags = if include {
                                &mut v.settings.include_tags
                            } else {
                                &mut v.settings.exclude_tags
                            };
                            tags.retain(|s| s != &target);
                            invalidate_graph_model(&mut v.engine);
                            v.save(cx);
                            cx.notify();
                        })),
                );
            }
        }
        let mut details = div()
            .id("note-graph-details-panel")
            .flex()
            .flex_col()
            .gap_1()
            .w(px(220.))
            .min_w(px(180.))
            .h(px(360.))
            .overflow_y_scroll()
            .child(Label::new("Details"));
        let visibility = NoteVisibility::new(&self.settings, self.include_all, self.tagged);
        if let Some(id) = self.selected.clone() {
            if let Some(note) = self.notes.iter().find(|n| n.slug == id && visibility.contains(n)) {
            let center_id = id.clone();
            let pin_id = id.clone();
            let pinned = self.engine.layout.nodes.get(&id).is_some_and(|n| n.pinned);
            let open_mount = self.mount.clone();
            let open_slug = id.clone();
            let open_version = self.version;
            details = details.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("graph-center")
                            .label("Center")
                            .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                if v.selected.as_ref() != Some(&center_id) { return; }
                                v.pending_center = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("graph-pin")
                            .label(if pinned { "Unpin" } else { "Pin" })
                            .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                if v.selected.as_ref() != Some(&pin_id) { return; }
                                if let Some(n) = v
                                    .selected
                                    .as_ref()
                                    .and_then(|id| v.engine.layout.nodes.get_mut(id))
                                {
                                    n.pinned = !n.pinned;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("graph-open")
                            .label("Open note")
                            .on_click(cx.listener(move |v, _, window, cx| {
                                if let Some(version) = open_version {
                                    v.request_open(&open_mount, &open_slug, version, window, cx);
                                }
                            })),
                    ),
            );
                    details = details.child(Label::new(format!("Title: {}", note.title)))
                        .child(Label::new(format!("Slug: {}", note.slug)));
                    if let Some(alias) = &note.alias {
                        details = details.child(Label::new(format!("Alias: {alias}")));
                    }
                    details = details.child(Label::new("Tags"))
                        .child(Label::new(if note.tags.is_empty() { "(none)".to_owned() } else { note.tags.join(", ") }))
                        .child(Label::new("Outgoing links"));
                    for (index, link) in note.links.iter().enumerate() {
                        let target = link.clone();
                        details = details.child(
                            Button::new(format!("graph-out-{index}-{link}"))
                                .label(format!("→ {link}"))
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.choose(target.clone(), true, cx)
                                })),
                        );
                    }
                    details = details.child(Label::new("Backlinks"));
                    for (index, back) in self.notes.iter().enumerate().filter(|(_, n)| n.links.contains(&id)) {
                        if !visibility.contains(back) { continue; }
                        let target = back.slug.clone();
                        details = details.child(
                            Button::new(format!("graph-back-{index}-{target}"))
                                .label(format!("{} [{}]", back.title, back.slug))
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    if !v.floating_mount_is_current(render_mount) || !v.settings_edit_current(window, cx) { return; }
                                    v.choose(target.clone(), true, cx)
                                })),
                        );
                    }
            } else {
                details = details.child(Label::new("Selected node not in filtered set."));
            }
        } else {
            details = details.child(Label::new("Select a node"));
        }
        panel = panel.child(
            div().flex().flex_wrap().gap_2().child(graph)
                .when(self.details, |body| body.child(details))
        );
        if let Some(error) = &self.error {
            panel = panel.child(Label::new(error.clone()));
        }
        let _ = window;
        panel
    }
}

impl RootWindow {
    pub(super) fn open_note_graph(
        &mut self,
        args: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notes_membership_pending() || self.restart_admission.is_fenced()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let request = arguments(args);
        if let Some(view) = self.note_graph_view.clone() {
            if view.read(cx).request == request {
                if !view.read(cx).open { view.update(cx, |view, cx| { view.reopen(window); cx.notify(); }); }
                let mount = view.read(cx).floating_mount_identity();
                if !self.floating_workspace.is_mounted(KEY, mount) {
                    self.floating_workspace.mount(KEY, mount);
                    self.seed_attached_utility_size(KEY, cx);
                }
                self.raise_floating_workspace_window(KEY, mount, window, cx);
                cx.notify();
                return;
            }
            self.floating_workspace.retire(KEY);
            view.update(cx, |view, cx| {
                view.apply_request(request);
                view.reopen(window);
                cx.notify();
            });
            let mount = view.read(cx).floating_mount_identity();
            self.floating_workspace.mount(KEY, mount);
            self.seed_attached_utility_size(KEY, cx);
            self.raise_floating_workspace_window(KEY, mount, window, cx);
            cx.notify();
            return;
        }
        let root = cx.weak_entity();
        let settings = self.note_graph_settings.clone();
        let view = cx.new(|cx| View::new(root, args, settings, window, cx));
        let mount = view.read(cx).floating_mount_identity();
        self.note_graph_view = Some(view);
        self.floating_workspace.mount(KEY, mount);
        self.seed_attached_utility_size(KEY, cx);
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        cx.notify();
    }
    pub(super) fn close_note_graph(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = &self.note_graph_view {
            view.update(cx, |view, cx| { view.shutdown(); cx.notify(); });
        }
        self.floating_workspace.retire(KEY);
        cx.notify();
    }

    pub(super) fn handle_note_graph_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.note_graph_view.clone() else { return false; };
        let (mount, owns_focus, dragging) = {
            let state = view.read(cx);
            (state.floating_mount_identity(), state.owns_focus(window, cx), state.drag.is_some())
        };
        if !owns_focus
            || !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || self.floating_workspace.focused_window() != Some(KEY)
            || self.restart_admission.is_fenced()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        { return false; }
        match graph_escape(held, dragging) {
            GraphEscape::Retain => {},
            GraphEscape::CancelDrag => {
                self.pane_escape_latched = true;
                view.update(cx, |view, cx| { view.cancel_drag(); cx.notify(); });
            }
            GraphEscape::Close => {
                self.pane_escape_latched = true;
                self.close_note_graph(cx);
                self.focus_focused_floating_window(window, cx);
            }
        }
        true
    }
}

fn fit_graph_frame(
    requested: floating_workspace::FloatingRect,
    client: AppliedWindowSize,
    body: AppliedWindowSize,
) -> floating_workspace::FittedFloatingRect {
    // Stock margins are relative to the full client. The body already excludes launcher chrome.
    floating_workspace::FittedFloatingRect::fit_capped(requested, frame_maximum(client, body), body)
}

pub(super) fn frame_maximum(client: AppliedWindowSize, body: AppliedWindowSize) -> AppliedWindowSize {
    AppliedWindowSize {
        width: (client.width - 48.).max(320.).min(body.width.max(1.)),
        height: (client.height - 96.).max(240.).min(body.height.max(1.)),
    }
}

pub(super) fn render_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    client: AppliedWindowSize,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let view = root.note_graph_view.as_ref()?;
    let state = view.read(cx);

    let mount = state.floating_mount_identity();
    if !state.floating_mount_is_current(mount) { return None; }
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let body_viewport = root.floating_move_viewport(key);
    let requested = root.floating_workspace.fitted_rect(key, preferred, body_viewport)?.requested;
    let fitted = fit_graph_frame(requested, client, body_viewport);
    let move_frame = fitted.drag_visible_size();
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "Note Graph";
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("note-graph-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("note-graph-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, move_frame, cx,
        ))
        .child(
            Button::new("note-graph-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_note_graph(cx);
                        root.focus_focused_floating_window(window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("note-graph-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("NoteGraphResize")
        .child(Label::new("↘"))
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
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "note-graph-frame".into(),
            title_text,
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .key_context("NoteGraphPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn graph_layout_fields_have_distinct_accessibility_identities() {
        let keys: BTreeSet<_> = LAYOUT_FIELDS.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys.len(), LAYOUT_FIELDS.len());
        assert_eq!(LAYOUT_FIELDS.len(), graph_settings_fields(&NoteGraphSettings::default()).len());
        assert!(LAYOUT_FIELDS.iter().all(|(key, label)| !key.is_empty() && !label.is_empty()));
    }

    #[::core::prelude::v1::test]
    fn graph_fit_caps_against_client_once_and_keeps_requested_geometry() {
        let requested = floating_workspace::FloatingRect { x: 90., y: 120., width: 1100., height: 900. };
        for ((cw, ch), (bw, bh), expected) in [
            ((1000., 800.), (980., 750.), (952., 704.)),
            ((1000., 800.), (900., 680.), (900., 680.)),
            ((340., 300.), (330., 250.), (320., 240.)),
            ((300., 220.), (280., 180.), (280., 180.)),
            ((1500., 1100.), (1400., 1000.), (1100., 900.)),
        ] {
            let frame = fit_graph_frame(
                requested,
                AppliedWindowSize { width: cw, height: ch },
                AppliedWindowSize { width: bw, height: bh },
            );
            assert_eq!(frame.requested, requested);
            let rect = frame.fitted;
            assert_eq!((rect.width, rect.height), expected);
            assert!(rect.x + rect.width <= bw && rect.y + rect.height <= bh);
        }
    }

    #[::core::prelude::v1::test]
    fn plain_graph_command_is_the_same_default_request_as_absent_arguments() {
        let plain = query_action("note graph").unwrap();
        assert!(arguments(plain.args.as_deref()) == arguments(None));
        assert!(arguments(None) != arguments(Some("#work alpha")));
        assert!(arguments(plain.args.as_deref()) == arguments(Some("{}")));
    }

    #[::core::prelude::v1::test]
    fn graph_escape_cancels_drag_and_never_closes_on_held_key() {
        assert_eq!(graph_escape(false, true), GraphEscape::CancelDrag);
        assert_eq!(graph_escape(false, false), GraphEscape::Close);
        assert_eq!(graph_escape(true, true), GraphEscape::Retain);
        assert_eq!(graph_escape(true, false), GraphEscape::Retain);
    }

    #[::core::prelude::v1::test]
    fn retained_graph_request_and_model_keep_camera_and_existing_pins() {
        let first = arguments(Some("#work alpha"));
        assert!(first == arguments(Some("#work alpha")));
        assert!(first != arguments(Some("#other beta")));
        let mut camera = Camera::default();
        camera.zoom_at(2., [30., 20.]);
        let retained_camera = camera;
        let mut engine = NoteGraphEngine::default();
        engine.layout.nodes.insert("alpha".into(), multi_launcher::graph::note_graph::NodePhysics {
            position: [12., 18.], velocity: [0., 0.], pinned: true,
        });
        let retained_layout = engine.layout.clone();
        invalidate_graph_model(&mut engine);
        assert_eq!(engine.layout, retained_layout);
        assert_eq!(camera, retained_camera);
        assert!(first.include.contains("work"));
    }

    #[::core::prelude::v1::test]
    fn layout_settings_clamp_and_preserve_unrelated_fields() {
        let mut base = NoteGraphSettings::default();
        base.include_tags = vec!["tag".into()];
        base.show_labels = false;
        assert_eq!(graph_settings_from_fields(&base, graph_settings_fields(&base)).unwrap(), base);
        let settings = graph_settings_from_fields(&base, ["9999", "0.01", "99", "1", "999"].map(str::to_owned)).unwrap();
        assert_eq!(settings.max_nodes, 1000);
        assert_eq!(settings.label_zoom_threshold, 0.2);
        assert_eq!(settings.layout_iterations_per_frame, 12);
        assert_eq!(settings.repulsion_strength, 100.);
        assert_eq!(settings.link_distance, 300.);
        let layout = graph_layout_config(&settings);
        assert_eq!(layout.iterations_per_frame, 12);
        assert_eq!(layout.repulsion_strength, 100.);
        assert_eq!(layout.link_distance, 300.);
        assert_eq!(settings.include_tags, base.include_tags);
        assert!(!settings.show_labels);
        assert!(graph_settings_from_fields(&base, ["20", "NaN", "1", "100", "10"].map(str::to_owned)).is_err());
        assert!(graph_settings_from_fields(&base, ["20", "1", "bad", "100", "10"].map(str::to_owned)).is_err());
    }

    #[::core::prelude::v1::test]
    fn configured_node_limit_projects_shared_layout_without_resetting_pins() {
        use multi_launcher::graph::note_graph::{GraphNode, LayoutState, NoteGraphModel};
        let mut model = NoteGraphModel::default();
        model.nodes = (0..25).map(|i| GraphNode { id: format!("n{i}"), label: format!("Node {i}"),
            tags: Vec::new(), degree: i, node_type: None }).collect();
        let mut layout = LayoutState::default();
        layout.sync_model(&model);
        layout.nodes.get_mut("n24").unwrap().pinned = true;
        let settings = graph_settings_from_fields(&NoteGraphSettings::default(), ["20", "1", "2", "200", "40"].map(str::to_owned)).unwrap();
        layout.step(&model, graph_layout_config(&settings));
        let projected = build_draw_primitives(&model, &layout, RenderSurface { center: [0., 0.], pan: [0., 0.], zoom: 1. }, settings.max_nodes);
        assert_eq!(projected.nodes.len(), 20);
        assert!(layout.nodes["n24"].pinned);
        assert_eq!(layout.nodes.len(), 25);
    }

    #[::core::prelude::v1::test]
    fn drag_pins_shared_physics_and_click_requires_a_current_unmoved_node() {
        let mut node = multi_launcher::graph::note_graph::NodePhysics { position: [1., 2.], velocity: [3., 4.], pinned: false };
        pin_dragged_node(&mut node, [8., 9.]);
        assert_eq!(node.position, [8., 9.]);
        assert_eq!(node.velocity, [0., 0.]);
        assert!(node.pinned);
        let drag = node_drag(Camera::default(), "node".into(), [0., 0.], [0., 0.]);
        assert_eq!(drag.clone().click_target(true, true).as_deref(), Some("node"));
        assert!(drag.clone().click_target(false, true).is_none());
        assert!(drag.clone().click_target(true, false).is_none());
        let GraphDrag::Node { id, offset, start, .. } = drag else { unreachable!() };
        assert!(GraphDrag::Node { id, offset, start, moved: true }.click_target(true, true).is_none());
        assert!(GraphDrag::Pan { previous: [0., 0.] }.click_target(true, true).is_none());
        assert!(drag_allowed(Some(MouseButton::Left), true));
        assert!(!drag_allowed(None, true));
        assert!(!drag_allowed(Some(MouseButton::Left), false));
    }

    #[::core::prelude::v1::test]
    fn node_drag_preserves_pointer_offset_in_world_space() {
        let camera = Camera { pan: [20., -10.], zoom: 2. };
        let position = [10., 15.];
        let pointer = [37., 16.];
        let GraphDrag::Node { offset, moved, .. } = node_drag(camera, "node".into(), position, pointer)
            else { panic!("expected node drag") };
        assert!(!moved);
        assert_eq!(dragged_position(camera, pointer, offset), position);
        assert_eq!(dragged_position(camera, [57., 6.], offset), [20., 10.]);
        let moved_camera = Camera { pan: [-5., 8.], zoom: 4. };
        let screen = moved_camera.screen_at(position);
        assert_eq!(moved_camera.world_at(screen), position);
    }
    #[::core::prelude::v1::test]
    fn open_click_rejects_changed_selection_or_mount() {
        assert!(selection_current(true, Some("alpha"), Some(4), "alpha", 4));
        assert!(!selection_current(
            false,
            Some("alpha"),
            Some(4),
            "alpha",
            4
        ));
        assert!(!selection_current(true, Some("beta"), Some(4), "alpha", 4));
        assert!(!selection_current(true, Some("alpha"), Some(5), "alpha", 4));
    }
    #[::core::prelude::v1::test]
    fn close_cannot_match_a_successor_mount() {
        let owner = utility_mount::MountOwner::default();
        let old = owner.attach();
        owner.retire();
        assert!(!old.is_current());
        let successor = owner.attach();
        assert!(successor.is_current());
        assert!(!old.matches(&successor));
        let other = utility_mount::MountOwner::default().attach();
        assert!(!old.matches(&other));
    }
    #[::core::prelude::v1::test]
    fn live_search_matches_unicode_aliases_orders_title_ties_and_limits_results() {
        let mut notes: Vec<_> = (0..10).map(|i| Note {
            title: format!("Zulu {i}"),
            slug: format!("slug-{i}"),
            alias: Some("東京".into()),
            path: PathBuf::from(format!("{i}.md")),
            content: String::new(),
            tags: Vec::new(),
            links: Vec::new(),
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        }).collect();
        notes[9].title = "alpha".into();
        assert_eq!(ranked_notes(" 東京 ", &notes, None), vec![9, 0, 1, 2, 3, 4, 5, 6]);
        assert!(ranked_notes("  ", &notes, None).is_empty());
        notes[9].alias = None;
        assert_eq!(ranked_notes("東京", &notes, None), (0..8).collect::<Vec<_>>());
        assert_eq!(ranked_notes("slug-9", &notes, None), vec![9]);
    }

    #[::core::prelude::v1::test]
    fn graph_search_respects_tag_filters_before_limiting_results() {
        let notes: Vec<_> = (0..10).map(|i| Note {
            title: format!("Note {i}"),
            slug: format!("note-{i}"),
            alias: None,
            path: PathBuf::from(format!("{i}.md")),
            content: String::new(),
            tags: if i == 9 { vec!["Work".into(), "Active".into()] }
                else { vec!["work".into(), "Archived".into()] },
            links: Vec::new(),
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        }).collect();
        let mut settings = NoteGraphSettings::default();
        settings.include_tags = vec!["#work".into(), "@active".into()];
        settings.exclude_tags = vec!["archived".into()];
        let any = NoteVisibility::new(&settings, false, false);
        let all = NoteVisibility::new(&settings, true, false);
        assert_eq!(ranked_notes("note", &notes, Some(&any)), vec![9]);
        assert_eq!(ranked_notes("note", &notes, Some(&all)), vec![9]);
        settings.exclude_tags.clear();
        let all = NoteVisibility::new(&settings, true, true);
        assert_eq!(ranked_notes("note", &notes, Some(&all)), vec![9]);
    }

    #[::core::prelude::v1::test]
    fn graph_double_click_requires_a_completed_first_click_on_the_same_node() {
        assert!(!second_click(1, Some("a"), "a"));
        assert!(!second_click(2, None, "a"));
        assert!(!second_click(2, Some("b"), "a"));
        assert!(second_click(2, Some("a"), "a"));
        assert!(!second_click(3, Some("a"), "a"));
    }

    #[::core::prelude::v1::test]
    fn open_requires_unique_visible_note_at_original_version() {
        let note = Note {
            title: "Alpha".into(),
            path: PathBuf::from("alpha.md"),
            content: String::new(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "alpha".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        };
        assert_eq!(
            exact_note(std::slice::from_ref(&note), "alpha", 4, 4, true),
            Some(note.clone())
        );
        assert!(exact_note(std::slice::from_ref(&note), "alpha", 4, 5, true).is_none());
        assert!(exact_note(std::slice::from_ref(&note), "alpha", 4, 4, false).is_none());
        assert!(exact_note(&[note.clone(), note], "alpha", 4, 4, true).is_none());
    }
    #[::core::prelude::v1::test]
    fn stock_route_and_raw_filters() {
        let action = query_action("notes graph #Work !#old alpha").unwrap();
        assert_eq!(action.action, "note:graph_dialog");
        assert_eq!(action.args.as_deref(), Some("#Work !#old alpha"));
        assert!(query_action("note graphical").is_none());
        let args = arguments(action.args.as_deref());
        assert!(args.include.contains("work"));
        assert!(args.exclude.contains("old"));
        assert_eq!(args.root.as_deref(), Some("alpha"));
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(!current_provider(
            "notes graph #Work !#old alpha",
            &forged,
            None,
            None
        ));
        assert!(!current_provider("note graph other", &action, None, None));
    }
    #[::core::prelude::v1::test]
    fn direct_arguments_clamp_depth_and_normalize_tags() {
        let args = arguments(Some(
            r##"{"include_tags":["#Work"],"root":"alpha","depth":99,"local_mode":true}"##,
        ));
        assert!(args.include.contains("work"));
        assert_eq!(args.depth, Some(3));
        assert!(args.local);
    }
    #[::core::prelude::v1::test]
    fn graph_wheel_uses_current_vertical_delta_and_canvas_relative_anchor() {
        let rect = gpui::Bounds::new(point(px(40.), px(60.)), size(px(300.), px(200.)));
        let pointer = point(px(210.), px(130.));
        let mut camera = Camera { pan: [14., -9.], zoom: 2. };
        let world = camera.world_at([20., -30.]);
        assert!(!wheel_zoom(&mut camera, &ScrollDelta::Lines(point(1., 0.)), pointer, rect));
        assert!(!wheel_zoom(&mut camera, &ScrollDelta::Lines(point(0., 1.)), point(px(20.), px(30.)), rect));
        assert_eq!(camera.zoom, 2.);
        assert!(wheel_zoom(&mut camera, &ScrollDelta::Pixels(point(px(0.), px(40.))), pointer, rect));
        assert_eq!(camera.zoom, 2.2);
        assert!(wheel_zoom(&mut camera, &ScrollDelta::Lines(point(0., -1.)), pointer, rect));
        assert!((camera.zoom - 1.98).abs() < 0.001);
        let screen = camera.screen_at(world);
        assert!((screen[0] - 20.).abs() < 0.001 && (screen[1] + 30.).abs() < 0.001);
    }

    #[::core::prelude::v1::test]
    fn camera_zoom_preserves_anchor_and_clamps() {
        let mut camera = Camera {
            pan: [10., -5.],
            zoom: 1.,
        };
        let anchor = [30., 20.];
        let world = [
            (anchor[0] - camera.pan[0]) / camera.zoom,
            (anchor[1] - camera.pan[1]) / camera.zoom,
        ];
        camera.zoom_at(100., anchor);
        assert_eq!(camera.zoom, 4.);
        for i in 0..2 {
            assert!((camera.pan[i] + world[i] * camera.zoom - anchor[i]).abs() < 0.001);
        }
        camera.zoom_at(0.001, anchor);
        assert_eq!(camera.zoom, 0.2);
    }
}
