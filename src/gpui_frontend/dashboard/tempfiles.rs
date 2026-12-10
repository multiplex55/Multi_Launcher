use super::*;
use multi_launcher::actions::tempfiles::{ListedDashboardTempFile, ListedTempFile};
use multi_launcher::dashboard::widgets::TempfilesConfig;
use std::rc::Rc;
use std::time::Instant;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(in crate::gpui_frontend) struct Origin {
    pub slot: SlotIdentity,
    pub generation: u64,
    pub epoch: u64,
    pub revision: u64,
    pub listing: u64,
}

#[derive(Clone)]
struct Row {
    open: ListedTempFile,
    remove: ListedTempFile,
    file_name: String,
    display_name: String,
}

impl From<ListedDashboardTempFile> for Row {
    fn from(row: ListedDashboardTempFile) -> Self {
        let (open, remove, file_name, display_name) = row.into_parts();
        Self {
            open,
            remove,
            file_name,
            display_name,
        }
    }
}

#[derive(Clone)]
enum Event {
    Refresh(Origin),
    Add(Origin),
    ClearAll(Origin),
    Open(Origin, ListedTempFile),
    Remove(Origin, ListedTempFile),
}

type Handler = Rc<dyn Fn(Event, &mut Window, &mut App)>;

#[derive(Default)]
pub(super) struct UiState {
    slots: HashMap<SlotIdentity, CardState>,
}

impl UiState {
    pub(super) fn retain(&mut self, live: &HashSet<SlotIdentity>) {
        self.slots.retain(|slot, _| live.contains(slot));
    }

    pub(super) fn cancel_pending(&mut self) {
        for state in self.slots.values_mut() {
            state.cancel_pending();
        }
    }

    pub(super) fn needs_tick(&self, snapshot: &Snapshot) -> bool {
        snapshot.slots.iter().any(|slot| {
            let Widget::Tempfiles(config) = &slot.widget else {
                return false;
            };
            let requested = self
                .slots
                .get(&slot.identity)
                .is_some_and(|state| state.refresh_requested);
            config.refresh_wait(Duration::ZERO, requested).is_some()
        })
    }
}

struct CardState {
    config: TempfilesConfig,
    generation: u64,
    listing: u64,
    authority: Arc<AtomicBool>,
    rows: Vec<Row>,
    last_refresh: Instant,
    refresh_requested: bool,
    scan: Option<Arc<AtomicBool>>,
    status: Option<String>,
}

impl CardState {
    fn new(generation: u64, config: &TempfilesConfig) -> Self {
        let now = Instant::now();
        Self {
            config: config.clone(),
            generation,
            listing: 0,
            authority: Arc::new(AtomicBool::new(true)),
            rows: Vec::new(),
            last_refresh: now.checked_sub(config.refresh_interval()).unwrap_or(now),
            refresh_requested: false,
            scan: None,
            status: None,
        }
    }

    fn apply_layout(&mut self, generation: u64, config: &TempfilesConfig) {
        if self.generation == generation {
            return;
        }
        self.cancel_pending();
        self.generation = generation;
        if &self.config != config {
            self.config = config.clone();
            self.rows.truncate(config.limit.max(1));
            let now = Instant::now();
            self.last_refresh = now.checked_sub(config.refresh_interval()).unwrap_or(now);
            self.refresh_requested = true;
        }
    }

    fn cancel_pending(&mut self) {
        self.authority.store(false, Ordering::Release);
        self.authority = Arc::new(AtomicBool::new(true));
        if let Some(scan) = self.scan.take() {
            scan.store(false, Ordering::Release);
            self.refresh_requested = true;
        }
    }

    fn replace_listing(
        &mut self,
        result: anyhow::Result<Vec<ListedDashboardTempFile>>,
        limit: usize,
    ) {
        self.scan = None;
        self.last_refresh = Instant::now();
        self.listing = self.listing.wrapping_add(1);
        self.cancel_pending();
        match result {
            Ok(rows) => {
                let mut rows: Vec<Row> = rows.into_iter().map(Row::from).collect();
                rows.sort_by_cached_key(|row| row.file_name.to_lowercase());
                rows.truncate(limit.max(1));
                self.rows = rows;
                self.status = None;
            }
            Err(error) => {
                self.rows.clear();
                self.status = Some(format!("Failed to list temp files: {error}"));
            }
        }
    }
}

impl Drop for CardState {
    fn drop(&mut self) {
        self.authority.store(false, Ordering::Release);
        if let Some(scan) = self.scan.take() {
            scan.store(false, Ordering::Release);
        }
    }
}

impl RootWindow {
    pub(super) fn dashboard_tempfile_tile(
        &mut self,
        slot: &Slot,
        config: &TempfilesConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.dashboard_ui
            .tempfiles
            .slots
            .entry(slot.identity.clone())
            .or_insert_with(|| CardState::new(generation, config))
            .apply_layout(generation, config);
        let dashboard_visible = self.root_visibility.visible.load(Ordering::Acquire);
        let pause_unfocused = self.dashboard_source.reduce_work_when_unfocused
            && (!dashboard_visible || !window.is_window_active());
        let actions_enabled = !window.has_active_dialog(cx)
            && !self.external_launch.operation_pending()
            && !self.tempfile_clear.review_active();
        if pause_unfocused {
            // The stock cache restarts its clock when Dashboard paints before
            // its launcher is visible and focused.
            if let Some(state) = self.dashboard_ui.tempfiles.slots.get_mut(&slot.identity) {
                state.last_refresh = Instant::now();
            }
        } else if actions_enabled {
            self.refresh_dashboard_tempfile_slot(&slot.identity, generation, config, cx);
        }
        let state = &self.dashboard_ui.tempfiles.slots[&slot.identity];
        let origin = Origin {
            slot: slot.identity.clone(),
            generation,
            epoch,
            revision,
            listing: state.listing,
        };
        let root = cx.weak_entity();
        Card {
            title: match &slot.identity {
                SlotIdentity::Id { id, .. } => id.clone(),
                _ => format!("tempfiles ({}, {})", slot.row, slot.col),
            },
            rows: state.rows.clone(),
            refresh_tooltip: config.refresh_tooltip(),
            status: state.status.clone(),
            actions_enabled,
            origin,
            handler: Rc::new(move |event, window, app| {
                let _ = root.update(app, |root, cx| {
                    root.handle_dashboard_tempfile_event(event, window, cx)
                });
            }),
        }
        .into_any_element()
    }

    fn refresh_dashboard_tempfile_slot(
        &mut self,
        slot: &SlotIdentity,
        generation: u64,
        config: &TempfilesConfig,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.dashboard_ui.tempfiles.slots.get_mut(slot) else {
            return;
        };
        if state.generation != generation
            || state.scan.is_some()
            || !config.refresh_due(state.last_refresh.elapsed(), state.refresh_requested)
        {
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        state.refresh_requested = false;
        state.scan = Some(lease.clone());
        state.last_refresh = Instant::now();
        let storage = multi_launcher::plugins::tempfile::storage_dir();
        let worker_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            multi_launcher::actions::tempfiles::list_dashboard_checked_in(&storage, || {
                worker_lease.load(Ordering::Acquire)
            })
        });
        let slot = slot.clone();
        let limit = config.limit;
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let Some(state) = root.dashboard_ui.tempfiles.slots.get_mut(&slot) else {
                    return;
                };
                if state.generation == generation
                    && state
                        .scan
                        .as_ref()
                        .is_some_and(|active| Arc::ptr_eq(active, &lease))
                    && lease.load(Ordering::Acquire)
                {
                    state.replace_listing(result, limit);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::gpui_frontend) fn dashboard_tempfile_origin_current(
        &self,
        origin: &Origin,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.dashboard_scope_current(
            origin.generation,
            &origin.slot,
            origin.epoch,
            origin.revision,
            window,
            cx,
        ) && self
            .dashboard_ui
            .tempfiles
            .slots
            .get(&origin.slot)
            .is_some_and(|state| {
                state.generation == origin.generation && state.listing == origin.listing
            })
    }

    fn handle_dashboard_tempfile_event(
        &mut self,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let origin = match &event {
            Event::Refresh(origin)
            | Event::Add(origin)
            | Event::ClearAll(origin)
            | Event::Open(origin, _)
            | Event::Remove(origin, _) => origin,
        }
        .clone();
        if window.has_active_dialog(cx)
            || self.external_launch.operation_pending()
            || self.tempfile_clear.review_active()
            || !self.dashboard_tempfile_origin_current(&origin, window, cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.dashboard_source.claim(|snapshot| {
                snapshot.generation == origin.generation
                    && snapshot.slots.iter().any(|slot| {
                        slot.identity == origin.slot && matches!(&slot.widget, Widget::Tempfiles(_))
                    })
            })
        {
            return;
        }
        let Some(state) = self.dashboard_ui.tempfiles.slots.get_mut(&origin.slot) else {
            return;
        };
        // Retire an in-flight refresh before taking a painted action. It can
        // retry later, but must not retire the selected receipt mid-command.
        if let Some(scan) = state.scan.take() {
            scan.store(false, Ordering::Release);
            state.refresh_requested = true;
        }
        let authority = state.authority.clone();
        match event {
            Event::Refresh(_) => {
                state.refresh_requested = true;
                cx.notify();
            }
            Event::Add(_) => {
                if let Some(permit) = self.restart_admission.admit()
                    && self
                        .apply_query_set_outcome(
                            CommandOutcome::query("Create temp file".to_owned()),
                            permit,
                            window,
                            cx,
                        )
                        .is_ok()
                {
                    self.open_tempfile(window, cx);
                }
            }
            Event::ClearAll(origin) => {
                self.start_dashboard_tempfile_clear(origin, authority, window, cx)
            }
            Event::Open(_, row) => {
                let Some(native) = self.native_window else {
                    return;
                };
                let guard = external_launch::OmniGuard {
                    catalog: authority,
                    lease: Arc::new(AtomicBool::new(true)),
                    effect_gate: Arc::new(external_launch::EffectGate::default()),
                    visibility: self.root_visibility.clone(),
                    revision: origin.revision,
                    native,
                    admission: self.restart_admission.clone(),
                };
                self.start_dashboard_tempfile_open(row, origin, guard, window, cx);
            }
            Event::Remove(_, row) => {
                let Some(native) = self.native_window else {
                    return;
                };
                let guard = external_launch::OmniGuard {
                    catalog: authority,
                    lease: Arc::new(AtomicBool::new(true)),
                    effect_gate: Arc::new(external_launch::EffectGate::default()),
                    visibility: self.root_visibility.clone(),
                    revision: origin.revision,
                    native,
                    admission: self.restart_admission.clone(),
                };
                self.start_dashboard_tempfile_remove(row, origin, guard, window, cx);
            }
        }
    }
}

#[derive(IntoElement)]
struct Card {
    title: String,
    rows: Vec<Row>,
    refresh_tooltip: String,
    status: Option<String>,
    actions_enabled: bool,
    origin: Origin,
    handler: Handler,
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = appearance::current(cx);
        let metrics = theme.metrics;
        let small_button_height = px(metrics.line_height + metrics.button_padding_y);
        let button_height = px(metrics.row_min_height);
        let pitch = px(metrics.row_min_height + metrics.item_spacing_y);
        let gap_x = px(metrics.item_spacing_x);
        let gap_y = px(metrics.item_spacing_y);
        let refresh_handler = self.handler.clone();
        let refresh_origin = self.origin.clone();
        let mut card = div()
            .id("dashboard-tempfiles")
            .flex()
            .flex_col()
            .gap(gap_y)
            .min_h(px(0.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(gap_x)
                    .child(Label::new(self.title).text_size(px(metrics.heading_text_size)))
                    .child(
                        Button::new("dashboard-tempfiles-refresh")
                            .label("Refresh")
                            .small()
                            .h(small_button_height)
                            .tab_stop(true)
                            .tooltip(self.refresh_tooltip)
                            .disabled(!self.actions_enabled)
                            .on_click(move |_, window, app| {
                                refresh_handler(
                                    Event::Refresh(refresh_origin.clone()),
                                    window,
                                    app,
                                );
                            }),
                    ),
            );

        if let Some(status) = self.status {
            card = card.child(
                div().text_color(appearance::to_hsla(theme.palette.warning)).child(status),
            );
        }

        card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(gap_x)
                    .child(
                        Button::new("dashboard-tempfiles-add")
                            .label("Add")
                            .small()
                            .h(button_height)
                            .tab_stop(true)
                            .disabled(!self.actions_enabled)
                            .on_click({
                                let handler = self.handler.clone();
                                let origin = self.origin.clone();
                                move |_, window, app| {
                                    handler(Event::Add(origin.clone()), window, app);
                                }
                            }),
                    )
                    .child(
                        Button::new("dashboard-tempfiles-clear-all")
                            .label("Clear all")
                            .small()
                            .h(button_height)
                            .tab_stop(true)
                            .disabled(!self.actions_enabled)
                            .on_click({
                                let handler = self.handler.clone();
                                let origin = self.origin.clone();
                                move |_, window, app| {
                                    handler(Event::ClearAll(origin.clone()), window, app);
                                }
                            }),
                    ),
            );

        if self.rows.is_empty() {
            return card.child(Label::new("No temp files found."));
        }

        let mut list = div()
            .id("dashboard-tempfile-list")
            .overflow_x_scroll()
            .flex()
            .flex_col();
        for row in self.rows {
            let display_name = row.display_name.clone();
            let row_identity = row.open.action.action.clone();
            let mut item = div()
                .id(SharedString::from(format!(
                    "dashboard-tempfile-{row_identity}"
                )))
                .flex()
                .items_center()
                .gap(gap_x)
                .min_h(pitch)
                .min_w(px(0.0))
                .child(
                    Label::new(display_name.clone())
                        .id("dashboard-tempfile-name")
                        .text_size(px(metrics.body_text_size))
                        .flex_shrink_0(),
                );

            if row.display_name != row.file_name {
                item = item.child(
                    Label::new(format!("({})", row.file_name))
                        .id("dashboard-tempfile-filename")
                        .text_size(px(metrics.small_text_size))
                        .flex_shrink_0(),
                );
            }

            let open_handler = self.handler.clone();
            let open_origin = self.origin.clone();
            let open_row = row.open.clone();
            item = item.child(
                Button::new(SharedString::from(format!(
                    "dashboard-tempfile-open-{row_identity}"
                )))
                .label("Open")
                .small()
                .h(small_button_height)
                .tab_stop(true)
                .disabled(!self.actions_enabled)
                .tooltip("Open file (not folder)")
                .on_click(move |_, window, app| {
                    open_handler(
                        Event::Open(open_origin.clone(), open_row.clone()),
                        window,
                        app,
                    );
                }),
            );

            let remove_handler = self.handler.clone();
            let remove_origin = self.origin.clone();
            let remove_row = row.remove;
            item = item.child(
                Button::new(SharedString::from(format!(
                    "dashboard-tempfile-clear-{row_identity}"
                )))
                .label("Clear")
                .small()
                .h(small_button_height)
                .tab_stop(true)
                .disabled(!self.actions_enabled)
                .on_click(move |_, window, app| {
                    remove_handler(
                        Event::Remove(remove_origin.clone(), remove_row.clone()),
                        window,
                        app,
                    );
                }),
            );

            list = list.child(item);
        }

        card.child(list)
    }
}
