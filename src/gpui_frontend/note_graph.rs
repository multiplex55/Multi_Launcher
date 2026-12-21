//! Note Graph uses the shared graph model and layout.
use super::*;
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

#[derive(Default)]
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

pub(super) struct View {
    pub(super) open: bool,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    host: WindowId,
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
    drag: Option<[f32; 2]>,
    bounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    search: Entity<InputState>,
    include: Entity<InputState>,
    exclude: Entity<InputState>,
    settle_frames: u16,
    search_results: Vec<String>,
    pending_center: bool,
    error: Option<String>,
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
        if args.root.is_some() || !args.include.is_empty() || !args.exclude.is_empty() || args.local
        {
            settings.include_tags = args.include.into_iter().collect();
            settings.exclude_tags = args.exclude.into_iter().collect();
        }
        let depth = args.depth.unwrap_or(settings.local_graph_depth).clamp(1, 3);
        Self {
            open: true,
            owner,
            mount,
            host: window.window_handle().window_id(),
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
            bounds: Rc::new(Cell::new(None)),
            search: cx.new(|cx| InputState::new(window, cx)),
            include: cx.new(|cx| InputState::new(window, cx)),
            exclude: cx.new(|cx| InputState::new(window, cx)),
            settle_frames: 120,
            search_results: Vec::new(),
            pending_center: true,
            error: None,
        }
    }
    fn current(&self, mount: &utility_mount::MountReceipt) -> bool {
        self.open && self.mount.matches(mount) && mount.is_current()
    }
    pub(super) fn shutdown(&mut self) {
        self.open = false;
        self.owner.retire();
        self.drag = None;
    }
    fn refresh(&mut self) {
        let version = note::note_version();
        if self.version != Some(version) {
            match note::note_cache_snapshot_with_version() {
                Ok((version, notes)) => {
                    self.version = Some(version);
                    self.notes = notes;
                    self.error = None;
                }
                Err(error) => {
                    self.error = Some(error.to_string());
                    return;
                }
            }
        }
        let includes: BTreeSet<_> = self.settings.include_tags.iter().map(|s| tag(s)).collect();
        let excludes: BTreeSet<_> = self.settings.exclude_tags.iter().map(|s| tag(s)).collect();
        let notes: Vec<_> = self
            .notes
            .iter()
            .filter(|n| {
                let tags: BTreeSet<_> = n.tags.iter().map(|s| tag(s)).collect();
                (!self.tagged || !tags.is_empty())
                    && (includes.is_empty()
                        || if self.include_all {
                            includes.is_subset(&tags)
                        } else {
                            !includes.is_disjoint(&tags)
                        })
                    && excludes.is_disjoint(&tags)
            })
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
        self.engine = NoteGraphEngine::default();
        self.save(cx);
        cx.notify();
    }
    fn choose(&mut self, id: String, center: bool, cx: &mut Context<Self>) {
        self.select(id, center);
        if self.local {
            self.engine = NoteGraphEngine::default();
        }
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
            self.current(mount),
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
        window.defer(cx, move |_, app| {
            let _ = root.update(app, |root, cx| {
                if root.note_graph_view.as_ref().is_some_and(|current| {
                    view.upgrade()
                        .is_some_and(|old| old.entity_id() == current.entity_id())
                        && current.read(cx).mount.matches(&mount)
                }) {
                    root.close_note_graph(cx);
                }
            });
        });
    }
}

fn screen_point(p: gpui::Point<Pixels>) -> [f32; 2] {
    [p.x.as_f32(), p.y.as_f32()]
}

fn paint_graph(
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
        self.refresh();
        if !self.paused
            && self.open
            && self.settle_frames > 0
            && !self.engine.model.nodes.is_empty()
        {
            self.settle_frames -= 1;
            self.engine.layout.step(
                &self.engine.model,
                LayoutConfig {
                    iterations_per_frame: self.settings.layout_iterations_per_frame.clamp(1, 12),
                    repulsion_strength: self.settings.repulsion_strength.clamp(100., 10000.),
                    link_distance: self.settings.link_distance.clamp(10., 300.),
                    ..Default::default()
                },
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
        let canvas = gpui::canvas(
            |_, _, _| (),
            move |rect, _, window, app| {
                paint_bounds.set(Some(rect));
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
        let down_bounds = bounds.clone();
        let mut graph = div()
            .id("note-graph-canvas")
            .w_full()
            .h(px(360.))
            .child(canvas)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    let Some(rect) = down_bounds.get() else {
                        return;
                    };
                    let p = screen_point(event.position - rect.origin);
                    let p = [
                        p[0] - rect.size.width.as_f32() / 2.,
                        p[1] - rect.size.height.as_f32() / 2.,
                    ];
                    let hit = hit_nodes
                        .nodes
                        .iter()
                        .filter_map(|n| {
                            let d = (n.screen[0] - p[0]).hypot(n.screen[1] - p[1]);
                            (d <= 12.).then_some((d, n.id.clone()))
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0));
                    if let Some((_, id)) = hit {
                        view.choose(id, false, cx);
                    } else {
                        view.selected = None;
                        view.drag = Some(screen_point(event.position));
                        cx.notify();
                    }
                }),
            );
        graph = graph
            .on_mouse_move(cx.listener(|view, event: &gpui::MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    view.drag = None;
                    return;
                }
                if let Some(previous) = view.drag {
                    let now = screen_point(event.position);
                    view.camera.pan[0] += now[0] - previous[0];
                    view.camera.pan[1] += now[1] - previous[1];
                    view.drag = Some(now);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.drag = None),
            );
        let mut panel =
            div()
                .id("note-graph")
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .w_full()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(Label::new("Note Graph"))
                        .child(
                            Button::new("graph-global")
                                .label("Global")
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.local = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-local")
                                .label("Local")
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.local = true;
                                    v.pending_center = true;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-pause")
                                .label(if self.paused { "Resume" } else { "Pause" })
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.paused = !v.paused;
                                    v.settle_frames = 120;
                                    cx.notify();
                                })),
                        )
                        .child(Button::new("graph-reset").label("Reset layout").on_click(
                            cx.listener(|v, _, _, cx| {
                                for node in v.engine.layout.nodes.values_mut() {
                                    node.velocity = [0., 0.];
                                    node.pinned = false;
                                }
                                v.settle_frames = 120;
                                cx.notify();
                            }),
                        ))
                        .child(
                            Button::new("graph-close")
                                .label("Close")
                                .on_click(cx.listener(|v, _, window, cx| v.close(window, cx))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Input::new(&self.search).aria_label("Search graph notes"))
                        .child(
                            Button::new("graph-find")
                                .label("Search")
                                .on_click(cx.listener(|v, _, _, cx| {
                                    let query = v.search.read(cx).value().to_string();
                                    if !query.trim().is_empty() {
                                        use fuzzy_matcher::FuzzyMatcher as _;
                                        let matcher = fuzzy_matcher::skim::SkimMatcherV2::default();
                                        let mut results: Vec<_> = v
                                            .notes
                                            .iter()
                                            .filter_map(|n| {
                                                [&n.title, &n.slug]
                                                    .into_iter()
                                                    .chain(n.alias.iter())
                                                    .filter_map(|s| {
                                                        matcher.fuzzy_match(s, query.trim())
                                                    })
                                                    .max()
                                                    .map(|score| (score, n.slug.clone()))
                                            })
                                            .collect();
                                        results.sort_by(|a, b| {
                                            b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1))
                                        });
                                        v.search_results =
                                            results.into_iter().take(8).map(|(_, id)| id).collect();
                                        cx.notify();
                                    } else {
                                        v.search_results.clear();
                                        cx.notify();
                                    }
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Input::new(&self.include).aria_label("Include tag"))
                        .child(
                            Button::new("graph-include").label("+ Include").on_click(
                                cx.listener(|v, _, window, cx| v.add_tag(true, window, cx)),
                            ),
                        )
                        .child(Input::new(&self.exclude).aria_label("Exclude tag"))
                        .child(Button::new("graph-exclude").label("+ Exclude").on_click(
                            cx.listener(|v, _, window, cx| v.add_tag(false, window, cx)),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("graph-depth")
                                .label(format!("Depth {}", self.depth))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.depth = v.depth % 3 + 1;
                                    v.settings.local_graph_depth = v.depth;
                                    v.save(cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-any")
                                .label(if self.include_all {
                                    "All tags"
                                } else {
                                    "Any tag"
                                })
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.include_all = !v.include_all;
                                    v.engine = NoteGraphEngine::default();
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
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.orphan = !v.orphan;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-tagged")
                                .label(if self.tagged { "Tagged ✓" } else { "Tagged" })
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.tagged = !v.tagged;
                                    v.engine = NoteGraphEngine::default();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-zoom-in")
                                .label("+")
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.camera.zoom_at(1.25, [0., 0.]);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("graph-zoom-out")
                                .label("−")
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.camera.zoom_at(0.8, [0., 0.]);
                                    cx.notify();
                                })),
                        )
                        .child(Button::new("graph-details").label("Details").on_click(
                            cx.listener(|v, _, _, cx| {
                                v.details = !v.details;
                                cx.notify();
                            }),
                        )),
                )
                .child(graph);
        for id in &self.search_results {
            if let Some(note) = self.notes.iter().find(|n| &n.slug == id) {
                let target = id.clone();
                panel = panel.child(
                    Button::new(format!("graph-result-{id}"))
                        .label(format!("{} [{id}]", note.title))
                        .on_click(
                            cx.listener(move |v, _, _, cx| v.choose(target.clone(), true, cx)),
                        ),
                );
            }
        }
        for (include, tags) in [
            (true, &self.settings.include_tags),
            (false, &self.settings.exclude_tags),
        ] {
            for value in tags {
                let target = value.clone();
                panel = panel.child(
                    Button::new(format!("graph-tag-{include}-{value}"))
                        .label(format!(
                            "{}:{value} ×",
                            if include { "include" } else { "exclude" }
                        ))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let tags = if include {
                                &mut v.settings.include_tags
                            } else {
                                &mut v.settings.exclude_tags
                            };
                            tags.retain(|s| s != &target);
                            v.engine = NoteGraphEngine::default();
                            v.save(cx);
                            cx.notify();
                        })),
                );
            }
        }
        if let Some(id) = self.selected.clone() {
            let pinned = self.engine.layout.nodes.get(&id).is_some_and(|n| n.pinned);
            let open_mount = self.mount.clone();
            let open_slug = id.clone();
            let open_version = self.version;
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("graph-center")
                            .label("Center")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.pending_center = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("graph-pin")
                            .label(if pinned { "Unpin" } else { "Pin" })
                            .on_click(cx.listener(|v, _, _, cx| {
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
            if self.details {
                if let Some(note) = self.notes.iter().find(|n| n.slug == id) {
                    panel = panel.child(Label::new(format!(
                        "{} [{}] · {}",
                        note.title,
                        note.slug,
                        note.tags.join(", ")
                    )));
                    for link in &note.links {
                        let target = link.clone();
                        panel = panel.child(
                            Button::new(format!("graph-out-{link}"))
                                .label(format!("→ {link}"))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.choose(target.clone(), true, cx)
                                })),
                        );
                    }
                    for back in self.notes.iter().filter(|n| n.links.contains(&id)) {
                        let target = back.slug.clone();
                        panel = panel.child(
                            Button::new(format!("graph-back-{target}"))
                                .label(format!("← {}", back.title))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.choose(target.clone(), true, cx)
                                })),
                        );
                    }
                }
            }
        }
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
        if self.restart_admission.is_fenced()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        if let Some(view) = self.note_graph_view.take() {
            view.update(cx, |view, _| view.shutdown());
        }
        let root = cx.weak_entity();
        let settings = self.note_graph_settings.clone();
        self.note_graph_view = Some(cx.new(|cx| View::new(root, args, settings, window, cx)));
        cx.notify();
    }
    pub(super) fn close_note_graph(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.note_graph_view.take() {
            view.update(cx, |view, _| view.shutdown());
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let successor = owner.attach();
        assert!(!old.matches(&successor));
        let other = utility_mount::MountOwner::default().attach();
        assert!(!old.matches(&other));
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
