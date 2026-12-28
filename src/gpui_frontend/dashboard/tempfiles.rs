use super::*;
use multi_launcher::actions::tempfiles::{ListedDashboardTempFile, ListedTempFile};
use multi_launcher::dashboard::widgets::TempfilesConfig;
use std::cell::OnceCell;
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

struct Row {
    focus: OnceCell<[FocusHandle; 2]>,
    open: ListedTempFile,
    remove: ListedTempFile,
    file_name: String,
    display_name: String,
}

impl From<ListedDashboardTempFile> for Row {
    fn from(row: ListedDashboardTempFile) -> Self {
        let (open, remove, file_name, display_name) = row.into_parts();
        Self {
            focus: OnceCell::new(),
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
    Open(Origin, Rc<Row>),
    Remove(Origin, Rc<Row>),
}

impl Event {
    fn origin(&self) -> &Origin {
        match self {
            Self::Refresh(origin)
            | Self::Add(origin)
            | Self::ClearAll(origin)
            | Self::Open(origin, _)
            | Self::Remove(origin, _) => origin,
        }
    }

    fn metadata(&self) -> Option<(&'static str, String, &'static str, usize)> {
        Some(match self {
            Self::Refresh(_) => ("header", "refresh".into(), "Refresh", 0),
            Self::Add(_) => ("body", "tempfile:add".into(), "Add", 0),
            Self::ClearAll(_) => ("body", "tempfile:clear-all".into(), "Clear all", 1),
            Self::Open(_, row) | Self::Remove(_, row) => {
                let path = row.open.action.action.strip_prefix("tempfile:open:")?;
                if matches!(self, Self::Open(..)) {
                    ("body", format!("tempfile:{path}:open"), "Open", 2)
                } else {
                    ("body", format!("tempfile:{path}:clear"), "Clear", 3)
                }
            }
        })
    }

    fn row_focus(&self, cx: &App) -> Option<FocusHandle> {
        let (row, index) = match self {
            Self::Open(_, row) => (row, 0),
            Self::Remove(_, row) => (row, 1),
            _ => return None,
        };
        Some(
            row.focus
                .get_or_init(|| [cx.focus_handle(), cx.focus_handle()])[index]
                .clone(),
        )
    }

    fn matches_card(&self, card: &CardState) -> bool {
        let origin = self.origin();
        card.generation == origin.generation
            && card.listing == origin.listing
            && match self {
                Self::Open(_, row) | Self::Remove(_, row) => {
                    card.rows.iter().any(|live| Rc::ptr_eq(live, row))
                }
                _ => true,
            }
    }

    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        let origin = self.origin();
        !root.external_launch.operation_pending()
            && !root.tempfile_clear.review_active()
            && root.dashboard_action_current(origin.generation, &origin.slot, origin.epoch, origin.revision, window, cx)
            && root.dashboard_ui.tempfiles.slots.get(&origin.slot).is_some_and(|card| {
                self.matches_card(card) && root.dashboard_source.claim(|snapshot| {
                    snapshot.generation == origin.generation && snapshot.slots.iter().any(|slot| {
                        slot.identity == origin.slot
                            && matches!(&slot.widget, Widget::Tempfiles(config) if config == &card.config)
                    })
                })
            })
    }
}

#[derive(Clone)]
pub(super) struct JumpTarget(Event);

impl JumpTarget {
    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        self.0.current(root, window, cx)
    }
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
    rows: Vec<Rc<Row>>,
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
    ) -> bool {
        self.scan = None;
        self.last_refresh = Instant::now();
        self.listing = self.listing.wrapping_add(1);
        self.cancel_pending();
        match result {
            Ok(rows) => {
                let mut rows: Vec<Row> = rows.into_iter().map(Row::from).collect();
                rows.sort_by_cached_key(|row| row.file_name.to_lowercase());
                rows.truncate(limit.max(1));
                // An auto-refresh is not a new focus target unless the underlying
                // checked file, storage root or operation actually changed.
                let refreshed: Vec<_> = rows
                    .into_iter()
                    .map(|row| {
                        self.rows
                            .iter()
                            .find(|old| {
                                old.open.same_listing_target(&row.open)
                                    && old.remove.same_listing_target(&row.remove)
                            })
                            .cloned()
                            .unwrap_or_else(|| Rc::new(row))
                    })
                    .collect();
                let changed = self.rows.len() != refreshed.len()
                    || self
                        .rows
                        .iter()
                        .zip(&refreshed)
                        .any(|(old, new)| !Rc::ptr_eq(old, new));
                self.rows = refreshed;
                self.status = None;
                changed
            }
            Err(error) => {
                let changed = !self.rows.is_empty();
                self.rows.clear();
                self.status = Some(format!("Failed to list temp files: {error}"));
                changed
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
        jump: Option<DashboardJumpDraft>,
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
        let pause_unfocused = self.dashboard_source.reduce_work_when_unfocused()
            && (!dashboard_visible || !window.is_window_active());
        let actions_enabled = !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !self.restart_admission.is_fenced()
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
        .render(&mut self.dashboard_ui.pinned_commands, jump, cx)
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
                    if state.replace_listing(result, limit) {
                        root.retire_dashboard_pinned_jump();
                    }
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
        let origin = event.origin().clone();
        if window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !event.current(self, window, cx)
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
                self.start_dashboard_tempfile_open(row.open.clone(), origin, guard, window, cx);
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
                self.start_dashboard_tempfile_remove(row.remove.clone(), origin, guard, window, cx);
            }
        }
    }
}

struct Card {
    title: String,
    rows: Vec<Rc<Row>>,
    refresh_tooltip: String,
    status: Option<String>,
    actions_enabled: bool,
    origin: Origin,
    handler: Handler,
}

impl Card {
    #[inline(never)]
    fn render(
        self,
        state: &mut pinned_commands::UiState,
        jump: Option<DashboardJumpDraft>,
        cx: &App,
    ) -> AnyElement {
        let theme = appearance::current(cx);
        let metrics = theme.metrics;
        let small_button_height = px(metrics.line_height + metrics.button_padding_y);
        let button_height = px(metrics.row_min_height);
        let pitch = px(metrics.row_min_height + metrics.item_spacing_y);
        let gap_x = px(metrics.item_spacing_x);
        let gap_y = px(metrics.item_spacing_y);
        let mut control = |button: Button, event: Event| {
            let handler = self.handler.clone();
            let click = event.clone();
            let button = button
                .small()
                .tab_stop(true)
                .disabled(!self.actions_enabled)
                .on_click(move |_, window, app| handler(click.clone(), window, app));
            let Some(draft) = jump.clone().filter(|_| self.actions_enabled) else {
                return button.into_any_element();
            };
            let Some((layer, local, label, order)) = event.metadata() else {
                return button.into_any_element();
            };
            let name = pinned_commands::stock_target_name(&event.origin().slot, layer, &local);
            let focus = event.row_focus(cx);
            state.wrap_tempfile(
                button,
                name,
                label,
                order,
                JumpTarget(event),
                focus,
                draft,
                cx,
            )
        };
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
                    .child(control(
                        Button::new("dashboard-tempfiles-refresh")
                            .label("Refresh")
                            .h(small_button_height)
                            .tooltip(self.refresh_tooltip),
                        Event::Refresh(self.origin.clone()),
                    )),
            );

        if let Some(status) = self.status {
            card = card.child(
                div()
                    .text_color(appearance::to_hsla(theme.palette.warning))
                    .child(status),
            );
        }

        card = card.child(
            div()
                .flex()
                .items_center()
                .gap(gap_x)
                .child(control(
                    Button::new("dashboard-tempfiles-add")
                        .label("Add")
                        .h(button_height),
                    Event::Add(self.origin.clone()),
                ))
                .child(control(
                    Button::new("dashboard-tempfiles-clear-all")
                        .label("Clear all")
                        .h(button_height),
                    Event::ClearAll(self.origin.clone()),
                )),
        );

        if self.rows.is_empty() {
            return card
                .child(Label::new("No temp files found."))
                .into_any_element();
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

            item = item
                .child(control(
                    Button::new(SharedString::from(format!(
                        "dashboard-tempfile-open-{row_identity}"
                    )))
                    .label("Open")
                    .h(small_button_height)
                    .tooltip("Open file (not folder)"),
                    Event::Open(self.origin.clone(), row.clone()),
                ))
                .child(control(
                    Button::new(SharedString::from(format!(
                        "dashboard-tempfile-clear-{row_identity}"
                    )))
                    .label("Clear")
                    .h(small_button_height),
                    Event::Remove(self.origin.clone(), row),
                ));
            list = list.child(item);
        }
        card.child(list).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{CardState, Event, Origin, SlotIdentity, TempfilesConfig, pinned_commands};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, JumpTargetGeometry, PhysicalKeydown, scoped_jump,
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::actions::tempfiles::list_dashboard_checked_in;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{HintMap, TargetKind, TargetMetadata};
    use std::rc::Rc;

    fn origin(state: &CardState) -> Origin {
        Origin {
            slot: SlotIdentity::Id {
                id: "files".into(),
                widget: "tempfiles".into(),
                occurrence: 0,
            },
            generation: state.generation,
            listing: state.listing,
            epoch: 1,
            revision: 1,
        }
    }

    fn target(event: &Event) -> TargetMetadata {
        let (layer, local, label, order) = event.metadata().unwrap();
        let name = pinned_commands::stock_target_name(&event.origin().slot, layer, &local);
        TargetMetadata::new(
            scoped_jump::target_id("dashboard-pinned", 7, name),
            label,
            TargetKind::Button,
            order as u64,
        )
    }

    #[test]
    fn dashboard_tempfiles_order_and_clipping_keep_identical_aliases_distinct() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["temp_same_2.txt", "temp_same_1.txt"] {
            std::fs::write(dir.path().join(file), file).unwrap();
        }
        let mut state = CardState::new(2, &TempfilesConfig::default());
        assert!(state.replace_listing(list_dashboard_checked_in(dir.path(), || true), 2));
        let current = origin(&state);
        let [first, second] = state.rows.as_slice() else {
            panic!("expected both files")
        };
        assert_eq!(first.display_name, second.display_name);
        let open = target(&Event::Open(current.clone(), first.clone()));
        let other = target(&Event::Open(current.clone(), second.clone()));
        assert_ne!(open.id(), other.id());
        let mut duplicate_slot = current.clone();
        if let SlotIdentity::Id { occurrence, .. } = &mut duplicate_slot.slot {
            *occurrence = 1;
        }
        assert_ne!(
            open.id(),
            target(&Event::Open(duplicate_slot, first.clone())).id()
        );
        let controls = [
            target(&Event::Refresh(current.clone())),
            target(&Event::ClearAll(current.clone())),
            target(&Event::Add(current.clone())),
            target(&Event::Remove(current.clone(), second.clone())),
            other.clone(),
            target(&Event::Remove(current.clone(), first.clone())),
            open.clone(),
        ];
        let hints = HintMap::assign_with_alphabet(controls.clone(), &Default::default()).unwrap();
        assert_eq!(
            hints
                .assignments()
                .iter()
                .map(|a| a.target().label())
                .collect::<Vec<_>>(),
            [
                "Add",
                "Refresh",
                "Clear all",
                "Open",
                "Open",
                "Clear",
                "Clear"
            ]
        );
        let mut draft = JumpGeometryDraft::new(7);
        for metadata in controls {
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(80.), px(32.)));
            let mut visible_bounds = bounds;
            if metadata.id() == other.id() {
                visible_bounds.size.height = px(1.);
            }
            draft.targets.push(JumpTargetGeometry {
                metadata,
                bounds,
                visible_bounds,
            });
        }
        let mut controller = JumpModeController::new(true, Default::default(), Default::default());
        let frame = draft.finish(
            None,
            &[],
            &controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert!(!frame.has_target(other.id()));
        assert!(controller.start(&frame));
        let key = PhysicalKeydown {
            hwnd: 1,
            virtual_key: b'D'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let result = controller.process_key_down(key, Some(&frame), 7);
        assert_eq!(result.selected_target.as_ref(), Some(open.id()));
        let held =
            controller.process_key_down(PhysicalKeydown { held: true, ..key }, Some(&frame), 7);
        assert!(held.consumed && held.selected_target.is_none());
        for virtual_key in [0x0d, 0x20] {
            let fresh = controller.process_key_down(
                PhysicalKeydown { virtual_key, ..key },
                Some(&frame),
                7,
            );
            assert!(!fresh.consumed && fresh.selected_target.is_none());
        }
        assert!(dir.path().join("temp_same_1.txt").exists());
    }

    #[test]
    fn dashboard_tempfiles_refresh_retains_only_the_same_file_and_retires_stale_events() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = CardState::new(2, &TempfilesConfig::default());
        let scan = || list_dashboard_checked_in(dir.path(), || true);
        assert!(!state.replace_listing(scan(), 3));
        for event in [
            Event::Refresh(origin(&state)),
            Event::Add(origin(&state)),
            Event::ClearAll(origin(&state)),
        ] {
            assert!(event.matches_card(&state));
            assert!(event.metadata().is_some());
        }
        let path = dir.path().join("temp_same.txt");
        std::fs::write(&path, "original").unwrap();
        assert!(state.replace_listing(scan(), 3));
        let old = state.rows[0].clone();
        let event = Event::Remove(origin(&state), old.clone());
        assert!(event.matches_card(&state));
        assert!(!state.replace_listing(scan(), 3));
        assert!(Rc::ptr_eq(&old, &state.rows[0]));
        assert!(!event.matches_card(&state));
        std::fs::rename(&path, dir.path().join("witness.txt")).unwrap();
        std::fs::write(&path, "replacement").unwrap();
        assert!(state.replace_listing(scan(), 3));
        assert!(!Rc::ptr_eq(&old, &state.rows[0]));
        assert!(!Event::Open(origin(&state), old.clone()).matches_card(&state));
        assert!(!Event::Remove(origin(&state), old).matches_card(&state));
        assert_eq!(std::fs::read(&path).unwrap(), b"replacement");
        assert!(state.replace_listing(Err(anyhow::anyhow!("scan unavailable")), 3));
        assert!(state.rows.is_empty() && state.status.is_some());
        assert!(Event::Add(origin(&state)).matches_card(&state));
        assert!(Event::ClearAll(origin(&state)).matches_card(&state));
    }
}
