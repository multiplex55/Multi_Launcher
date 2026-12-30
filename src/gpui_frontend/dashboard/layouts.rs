//! Saved layout projections and checked restore receipts.
use super::*;
use multi_launcher::common::persistence::LoadState;
use multi_launcher::dashboard::widgets::{layout_health_counts, LayoutsConfig, RefreshMode};
use multi_launcher::plugins::layout::{dashboard_restore_receipt, dashboard_dry_run_receipt, dashboard_remove_receipt,
    dashboard_edit_receipt, LayoutCommandReceipt};
use multi_launcher::plugins::layouts_storage::{self, CheckedLayoutEdit, Layout, LayoutMatch, LayoutStore};
use multi_launcher::windows_layout::{collect_layout_windows, LayoutWindowOptions};
use std::{path::PathBuf, time::{Duration, Instant}};
#[path = "layout_files.rs"]
mod files;

struct Row {
    name: String, created: Option<String>, notes: Option<String>,
    health: Option<(usize, usize)>, restore: Option<(Action, LayoutCommandReceipt)>,
    dry_run: Option<(Action, LayoutCommandReceipt)>, remove: Option<(Action, LayoutCommandReceipt)>,
}
struct Projection {
    path: PathBuf, resolved: Option<PathBuf>, store: LayoutStore, rows: Vec<Row>, exists: bool, source_version: u64,
    edit: (Action, LayoutCommandReceipt), load_error: Option<String>, bytes: Option<Vec<u8>>,
}
impl Projection {
    fn version_current(&self, version: u64) -> bool { self.source_version == version }
    fn same_basis(&self, other: &Self) -> bool {
        self.source_version == other.source_version && self.path == other.path
            && self.resolved == other.resolved && self.store == other.store && self.bytes == other.bytes
    }
}
struct Publication { projection: Arc<Projection>, lease: Arc<AtomicBool>, claims: Vec<Arc<AtomicBool>> }
impl Publication {
    fn matches_receipt(&self, generation: Option<u64>, expected: u64, projection: &Arc<Projection>,
        lease: &Arc<AtomicBool>, claim_index: usize, claimed: &Arc<AtomicBool>) -> bool {
        generation == Some(expected) && Arc::ptr_eq(&self.projection, projection) && Arc::ptr_eq(&self.lease, lease)
            && self.claims.get(claim_index).is_some_and(|claim| Arc::ptr_eq(claim, claimed))
    }
}
struct Clock { last: Instant, requested: bool }
struct DraftFields {
    notes: Entity<InputState>, rename: Entity<InputState>, _events: Vec<Subscription>,
}
struct Draft {
    id: Arc<()>, path: PathBuf, resolved: PathBuf, baseline: Layout, value: Layout,
    revision: u64, fields: Option<DraftFields>, rename_text: String,
}
impl Draft {
    fn dirty(&self) -> bool { self.baseline != self.value || self.rename_text.trim() != self.baseline.name }
    fn composing(&self, cx: &App) -> bool {
        self.fields.as_ref().is_some_and(|f| f.notes.read(cx).has_active_composition() || f.rename.read(cx).has_active_composition())
    }
    fn matches(&self, projection: &Projection) -> bool {
        self.path == projection.path && projection.resolved.as_ref() == Some(&self.resolved)
            && unique_layout(&projection.store, &self.baseline.name) == Some(&self.baseline)
    }
    fn from_projection(projection: &Projection, name: &str) -> Option<Self> {
        let baseline = unique_layout(&projection.store, name)?.clone();
        Some(Self { id: Arc::new(()), path: projection.path.clone(), resolved: projection.resolved.clone()?,
            value: baseline.clone(), rename_text: baseline.name.clone(), baseline, revision: 0, fields: None })
    }
}
fn unique_layout<'a>(store: &'a LayoutStore, name: &str) -> Option<&'a Layout> {
    let mut matching = store.layouts.iter().filter(|l| l.name == name);
    let layout = matching.next()?;
    matching.next().is_none().then_some(layout)
}
struct WriteFlight { id: Arc<()>, lease: Arc<AtomicBool>, _guard: Subscription }
#[derive(Clone, Copy)]
enum EditKind { Update, Duplicate, Rename }
fn rebase_draft(draft: &mut Draft, revision: u64, kind: EditKind, saved: &Layout, submitted_rename: Option<&str>) -> bool {
    if draft.revision == revision {
        match kind {
            EditKind::Rename => {
                draft.value.name = saved.name.clone();
                draft.baseline = saved.clone();
                draft.rename_text = saved.name.clone();
            }
            _ => {
                let rename_pending = matches!(kind, EditKind::Update) && draft.rename_text != draft.baseline.name;
                draft.value = saved.clone(); draft.baseline = saved.clone();
                if !rename_pending { draft.rename_text = saved.name.clone(); }
            }
        }
        draft.fields = None;
        draft.revision = draft.revision.wrapping_add(1);
        true
    } else {
        // A newer edit must survive a completed write. A duplicate leaves the
        // original draft selected while a rename/update advances its baseline.
        match kind {
            EditKind::Update => draft.baseline = saved.clone(),
            EditKind::Rename => {
                draft.baseline = saved.clone(); draft.value.name = saved.name.clone();
                if submitted_rename == Some(draft.rename_text.as_str()) { draft.rename_text = saved.name.clone(); }
            }
            EditKind::Duplicate => {}
        }
        false
    }
}
#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>, clocks: HashMap<SlotIdentity, Clock>, displayed: HashMap<SlotIdentity, Publication>,
    selected: HashMap<SlotIdentity, String>, pending: Option<Arc<AtomicBool>>, error: Option<String>,
    observed_version: Option<u64>,
    drafts: HashMap<SlotIdentity, Draft>, write: Option<WriteFlight>,
    files: files::State,
}
impl State {
    pub(super) fn retire(&mut self) {
        self.files.retire();
        if let Some(write) = &self.write { write.lease.store(false, Ordering::Release); }
        for draft in self.drafts.values_mut() { draft.fields = None; }
        if let Some(pending) = &self.pending { pending.store(false, Ordering::Release); }
        for publication in self.displayed.values() { publication.lease.store(false, Ordering::Release); }
        self.displayed.clear(); self.clocks.clear(); self.generation = None; self.observed_version = None;
    }
    pub(super) fn heartbeat(&self, slots: &[Slot], generation: u64, visible: bool, now: Instant) -> Option<Duration> {
        if !visible { return None; }
        if self.files.pending() { return Some(Duration::from_secs(1)); }
        if self.pending.is_some() { return Some(Duration::from_millis(100)); }
        let scheduled = slots.iter().filter_map(|slot| match &slot.widget {
            Widget::Layouts { config, valid: true } => Some(self.clocks.get(&slot.identity)
                .filter(|_| self.generation == Some(generation)).map_or(Some(Duration::ZERO), |clock| wait(config, clock, now))),
            _ => None,
        }).flatten().min();
        // The version signal has no wake channel. Check it on the existing
        // Dashboard heartbeat, including Manual cards, without reading the store.
        let version_check = slots.iter().any(|s| matches!(s.widget, Widget::Layouts { valid: true, .. }))
            .then_some(Duration::from_secs(1));
        scheduled.into_iter().chain(version_check).min()
    }
}
fn create_slot_current(snapshot: &Snapshot, generation: u64, id: &SlotIdentity) -> bool {
    snapshot.generation == generation && snapshot.slots.iter().any(|slot| {
        &slot.identity == id && matches!(&slot.widget, Widget::Layouts { valid: true, .. })
    })
}

fn new_layout_outcome() -> CommandOutcome {
    CommandOutcome::query("layout save ".to_owned())
}

fn wait(config: &LayoutsConfig, clock: &Clock, now: Instant) -> Option<Duration> {
    let secs = |v: f32, min: f32| Duration::from_secs_f32(if v.is_finite() { v.clamp(min, 31_536_000.0) } else { min });
    let interval = secs(config.refresh_interval_secs, 1.0);
    let throttle = secs(config.refresh_throttle_secs, 0.0);
    let delay = match (clock.requested, config.refresh_mode) {
        (true, RefreshMode::Throttled) => throttle,
        (true, _) => Duration::ZERO,
        (false, RefreshMode::Manual) => return None,
        (false, RefreshMode::Auto) => interval,
        (false, RefreshMode::Throttled) => interval.max(throttle),
    };
    Some(delay.saturating_sub(now.saturating_duration_since(clock.last)))
}
fn project(path: PathBuf, health: bool, source_version: u64) -> Result<Projection, String> {
    project_with(path, health, source_version, || collect_layout_windows(LayoutWindowOptions::default()).unwrap_or_default()
        .into_iter().map(|window| window.matcher).collect())
}
fn project_with(path: PathBuf, health: bool, source_version: u64, collect: impl FnOnce() -> Vec<LayoutMatch>) -> Result<Projection, String> {
    let bytes = layouts_storage::read_layouts_bytes(&path).map_err(|e| format!("Failed to load layouts: {e}"))?;
    let exists = bytes.is_some();
    let (store, load_error) = match bytes.as_deref().map(|b| layouts_storage::decode_layouts_bytes(&path, b)) {
        None | Some(Ok(LoadState::Missing | LoadState::Empty)) => (LayoutStore::default(), None),
        Some(Ok(LoadState::Loaded(store))) => (store, None),
        Some(Err(e)) => (LayoutStore::default(), Some(e.to_string())),
    };
    let resolved = if exists { Some(std::fs::canonicalize(&path).map_err(|e| e.to_string())?) } else { None };
    let candidates = if health && !store.layouts.is_empty() {
        collect()
    } else { Vec::new() };
    let rows = store.layouts.iter().enumerate().map(|(index, layout)| Row {
        name: layout.name.clone(), created: layout.created_at.clone(),
        notes: (!layout.notes.trim().is_empty()).then(|| layout.notes.trim().to_owned()),
        health: if health { layout_health_counts(layout, &candidates) } else { None },
        restore: resolved.as_ref().and_then(|resolved| dashboard_restore_receipt(&path, resolved, &store, index)),
        dry_run: resolved.as_ref().and_then(|resolved| dashboard_dry_run_receipt(&path, resolved, &store, index)),
        remove: resolved.as_ref().and_then(|resolved| dashboard_remove_receipt(&path, resolved, &store, index)),
    }).collect();
    let edit = dashboard_edit_receipt(&path, resolved.as_deref(), bytes.as_deref(), store.version);
    Ok(Projection { path, resolved, store, rows, exists, source_version, edit, load_error, bytes })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation { Restore, DryRun, Remove, Edit }
#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    source: Arc<Source>, slot: SlotIdentity, generation: u64, epoch: u64, revision: u64,
    projection: Arc<Projection>, index: usize, operation: Operation, claim_index: usize,
    lease: Arc<AtomicBool>, claimed: Arc<AtomicBool>, confirmed: Arc<AtomicBool>,
}
impl Origin {
    fn new(source: Arc<Source>, slot: SlotIdentity, generation: u64, epoch: u64, revision: u64,
        publication: &Publication, index: usize, operation: Operation) -> Self {
        let claim_index = match operation {
            Operation::Restore => index * 3, Operation::DryRun => index * 3 + 1,
            Operation::Remove => index * 3 + 2, Operation::Edit => publication.projection.rows.len() * 3,
        };
        Self { source, slot, generation, epoch, revision, projection: publication.projection.clone(), index,
            operation, claim_index, lease: publication.lease.clone(), claimed: publication.claims[claim_index].clone(),
            confirmed: Arc::new(AtomicBool::new(false)) }
    }
    fn pair(&self) -> Option<&(Action, LayoutCommandReceipt)> {
        match self.operation {
            Operation::Restore => self.projection.rows.get(self.index)?.restore.as_ref(),
            Operation::DryRun => self.projection.rows.get(self.index)?.dry_run.as_ref(),
            Operation::Remove => self.projection.rows.get(self.index)?.remove.as_ref(),
            Operation::Edit => Some(&self.projection.edit),
        }
    }
    pub(in crate::gpui_frontend) fn action(&self) -> Action { self.pair().unwrap().0.clone() }
    pub(in crate::gpui_frontend) fn receipt(&self) -> Option<&LayoutCommandReceipt> {
        self.pair().map(|(_, receipt)| receipt)
    }
    pub(in crate::gpui_frontend) fn settlement_source_current(&self) -> bool {
        self.source.claim(|snapshot| snapshot.generation == self.generation
            && snapshot.slots.iter().any(|slot| slot.identity == self.slot && matches!(slot.widget, Widget::Layouts { valid: true, .. })))
    }
    pub(in crate::gpui_frontend) fn source_current(&self) -> bool {
        self.projection.version_current(layouts_storage::layouts_version())
            && self.receipt().is_some() && self.source.claim(|snapshot| snapshot.generation == self.generation
            && snapshot.slots.iter().any(|slot| slot.identity == self.slot && matches!(slot.widget, Widget::Layouts { valid: true, .. })))
    }
    pub(in crate::gpui_frontend) fn current(&self) -> bool { self.lease.load(Ordering::Acquire) && self.source_current() }
    pub(in crate::gpui_frontend) fn claim(&self) -> bool {
        self.current() && self.claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
    pub(in crate::gpui_frontend) fn current_ui(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source) && self.current()
            && !root.dashboard_ui.layouts.files.pending()
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && !window.has_active_dialog(cx) && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
            && root.dashboard_ui.layouts.displayed.get(&self.slot).is_some_and(|p|
                Arc::ptr_eq(&p.projection, &self.projection) && Arc::ptr_eq(&p.lease, &self.lease)
                    && p.claims.get(self.claim_index).is_some_and(|claim| Arc::ptr_eq(claim, &self.claimed)))
            && (self.operation != Operation::Remove || !root.dashboard_ui.layouts.drafts.values().any(|d|
                d.path == self.projection.path && self.receipt().is_some_and(|r| r.name_for_dashboard() == d.baseline.name)
                    && (d.dirty() || d.fields.is_some())))
    }
    pub(in crate::gpui_frontend) fn confirmed(&self) -> bool { self.operation != Operation::Remove || self.confirmed.load(Ordering::Acquire) }
    pub(in crate::gpui_frontend) fn settle(&self, root: &mut RootWindow, success: bool) {
        self.claimed.store(true, Ordering::Release);
        let state = &mut root.dashboard_ui.layouts;
        if !Arc::ptr_eq(&self.source, &root.dashboard_source) { return; }
        let Some(p) = state.displayed.get_mut(&self.slot) else { return; };
        if p.matches_receipt(state.generation, self.generation, &self.projection, &self.lease, self.claim_index, &self.claimed) {
            if success && matches!(self.operation, Operation::Remove | Operation::Edit) {
                p.lease.store(false, Ordering::Release);
                if let Some(clock) = state.clocks.get_mut(&self.slot) { clock.requested = true; }
            }
            p.claims[self.claim_index] = Arc::new(AtomicBool::new(false));
        }
    }
}
impl RootWindow {
    fn dashboard_layout_picker_owned(&self, allow_owner: bool) -> bool {
        let state = &self.dashboard_ui.layouts;
        state.files.picker_owned(&self.dashboard_source, state.generation, self.dashboard_epoch,
            self.native_window, &self.root_visibility, allow_owner)
    }

    pub(super) fn preserve_dashboard_layout_picker_on_deactivation(&mut self) -> bool {
        if !self.dashboard_layout_picker_owned(false) { return false; }
        let state = &mut self.dashboard_ui.layouts;
        state.files.advance_picker_epoch(self.dashboard_epoch.wrapping_add(1));
        for draft in state.drafts.values_mut() { draft.fields = None; }
        if let Some(pending) = &state.pending { pending.store(false, Ordering::Release); }
        for (slot, publication) in &state.displayed {
            if !state.files.holds(slot) { publication.lease.store(false, Ordering::Release); }
        }
        let files = &state.files;
        state.displayed.retain(|slot, _| files.holds(slot));
        state.clocks.retain(|slot, _| files.holds(slot));
        true
    }
    fn request_dashboard_layout(&mut self, origin: Origin, window: &mut Window, cx: &mut Context<Self>) {
        if !origin.current_ui(self, window, cx) { return; }
        if origin.operation != Operation::Remove || !self.require_confirm_destructive {
            self.start_dashboard_layout(origin, window, cx); return;
        }
        let root = cx.entity().downgrade();
        let cancel_focus = cx.focus_handle(); let owner = cx.focus_handle();
        let first = std::cell::Cell::new(true); let live = Arc::new(AtomicBool::new(true));
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) { cancel_focus.focus(window, cx); }
            let valid = root.upgrade().is_some_and(|r| origin.current() && !r.read(cx).restart_admission.is_fenced());
            let cancel = live.clone(); let confirm = live.clone(); let escape = live.clone();
            let accept = root.clone(); let chosen = origin.clone(); let key_owner = owner.clone();
            dialog.title("Remove layout?").keyboard(false).close_button(false).overlay_closable(false)
                .child(div().flex().flex_col().gap_2().track_focus(&owner)
                    .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                        if !key_owner.contains_focused(window, cx) || event.keystroke.modifiers != Modifiers::default() { return; }
                        if event.keystroke.key == "escape" || event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            window.prevent_default(); cx.stop_propagation();
                            if event.keystroke.key == "escape" && !event.is_held && escape.swap(false, Ordering::AcqRel) { window.close_dialog(cx); }
                        }
                    })
                    .child(Label::new(format!("{}?", origin.action().label)))
                    .child(div().flex().gap_2()
                        .child(Button::new("dashboard-layout-remove-cancel").label("Cancel").track_focus(&cancel_focus)
                            .on_click(move |_, window, cx| { if cancel.swap(false, Ordering::AcqRel) { window.close_dialog(cx); } }))
                        .child(Button::new("dashboard-layout-remove-confirm").label("Remove").danger().disabled(!valid)
                            .on_click(move |_, window, cx| {
                                if !chosen.current() || !confirm.swap(false, Ordering::AcqRel) { return; }
                                chosen.confirmed.store(true, Ordering::Release);
                                window.close_dialog(cx);
                                let weak = accept.clone(); let origin = chosen.clone();
                                window.defer(cx, move |window, cx| { let _ = weak.update(cx, |root, cx| root.start_dashboard_layout(origin, window, cx)); });
                            }))))
        });
    }
    pub(in crate::gpui_frontend) fn dashboard_layouts_blocks_close(&self, cx: &App) -> bool {
        self.dashboard_ui.layouts.write.is_some() || self.dashboard_ui.layouts.files.pending()
            || self.dashboard_ui.layouts.drafts.values().any(|d| d.dirty() || d.composing(cx))
    }

    pub(in crate::gpui_frontend) fn revoke_dashboard_layout_edits(&mut self) {
        if let Some(write) = &self.dashboard_ui.layouts.write { write.lease.store(false, Ordering::Release); }
        self.dashboard_ui.layouts.files.revoke_effect();
    }

    /// Retired drafts remain recoverable when their card is no longer presented.
    pub(in crate::gpui_frontend) fn dashboard_layouts_recovery(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let snapshot = self.dashboard_source.snapshot();
        let body_owned = self.dashboard_body_owned(cx);
        let state = &self.dashboard_ui.layouts;
        let mut panel = div().flex().flex_col().gap_1();
        let mut count = 0;
        for (slot, draft) in &state.drafts {
            let presented = body_owned && snapshot.as_ref().is_some_and(|s| s.slots.iter().any(|x|
                x.identity == *slot && matches!(x.widget, Widget::Layouts { valid: true, .. })));
            if !draft.dirty() || presented { continue; }
            count += 1;
            let row_id = SharedString::from(format!("layout-recovery-row-{slot:?}"));
            let id = draft.id.clone(); let revision = draft.revision; let slot = slot.clone();
            let row = div().id(row_id).flex().flex_col().child(Label::new(format!("Unsaved layout draft: {} ({})", draft.baseline.name, draft.path.display())))
                .child(Button::new(SharedString::from(format!("layout-recovery-discard-{slot:?}"))).small().label("Discard draft")
                    .disabled(state.write.is_some()).on_click(cx.listener(move |root, _, window, cx| {
                        if window.has_active_dialog(cx) || window.has_active_prompt() || !window.is_window_active()
                            || root.restart_admission.is_fenced() || root.dashboard_ui.layouts.write.is_some()
                            || !root.native_window.is_some_and(|n| current_foreground_identity() == Some(n.identity)) { return; }
                        if root.dashboard_body_owned(cx) && root.dashboard_source.claim(|s| s.slots.iter().any(|x|
                            x.identity == slot && matches!(x.widget, Widget::Layouts { valid: true, .. }))) { return; }
                        if root.dashboard_ui.layouts.drafts.get(&slot).is_some_and(|d| Arc::ptr_eq(&d.id, &id) && d.revision == revision && !d.composing(cx)) {
                            root.dashboard_ui.layouts.drafts.remove(&slot);
                            root.dashboard_ui.layouts.selected.remove(&slot);
                            cx.notify();
                        }
                    })));
            panel = panel.child(row);
        }
        (count > 0).then(|| panel.into_any_element())
    }

    fn bind_dashboard_layout_draft(&mut self, slot: &SlotIdentity, generation: u64, epoch: u64, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.dashboard_ui.layouts.drafts.get(slot) else { return; };
        if draft.fields.is_some() { return; }
        let id = draft.id.clone();
        let Some(native) = self.native_window else { return; };
        let window_id = window.window_handle().window_id();
        let source_owner = self.dashboard_source.clone();
        let notes = cx.new(|cx| InputState::new(window, cx).default_value(draft.value.notes.clone()));
        let rename = cx.new(|cx| InputState::new(window, cx).default_value(draft.rename_text.clone()));
        let mut events = Vec::new();
        for (field, is_rename) in [(notes.clone(), false), (rename.clone(), true)] {
            let slot = slot.clone(); let id = id.clone(); let source_owner = source_owner.clone();
            events.push(cx.subscribe_in(&field, window, move |root, source, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) || root.restart_admission.is_fenced()
                    || !Arc::ptr_eq(&source_owner, &root.dashboard_source)
                    || window.window_handle().window_id() != window_id
                    || !root.native_window.is_some_and(|n| n.identity == native.identity)
                    || !json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                    || !native_window_is_valid(native) || current_foreground_identity() != Some(native.identity)
                    || window.has_active_dialog(cx) || window.has_active_prompt() || root.root_menu_or_dialog_open(&window.context_stack())
                    || !root.dashboard_action_current(generation, &slot, epoch, revision, window, cx)
                    || !source.focus_handle(cx).is_focused(window) || source.read(cx).has_active_composition() { return; }
                let value = source.read(cx).value().to_string();
                let Some(draft) = root.dashboard_ui.layouts.drafts.get_mut(&slot) else { return; };
                if !Arc::ptr_eq(&draft.id, &id) || !draft.fields.as_ref().is_some_and(|f|
                    if is_rename { f.rename == *source } else { f.notes == *source }) { return; }
                let target = if is_rename { &mut draft.rename_text } else { &mut draft.value.notes };
                if *target != value {
                    *target = value; draft.revision = draft.revision.wrapping_add(1);
                    root.dashboard_ui.layouts.files.draft_changed(&slot); cx.notify();
                }
            }));
        }
        if let Some(draft) = self.dashboard_ui.layouts.drafts.get_mut(slot) && Arc::ptr_eq(&draft.id, &id) {
            draft.fields = Some(DraftFields { notes, rename, _events: events });
        }
    }

    fn start_dashboard_layout_edit(&mut self, slot: &SlotIdentity, generation: u64, epoch: u64, revision: u64,
        draft_id: &Arc<()>, draft_revision: u64, kind: EditKind, window: &mut Window, cx: &mut Context<Self>) {
        self.start_dashboard_layout_edit_in_flight(slot, generation, epoch, revision, draft_id, draft_revision, kind, None, window, cx);
    }

    fn start_dashboard_layout_edit_in_flight(&mut self, slot: &SlotIdentity, generation: u64, epoch: u64, revision: u64,
        draft_id: &Arc<()>, draft_revision: u64, kind: EditKind, inherited: Option<crate::gpui_frontend::layout_preview::EffectFlight>,
        window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())
            || !self.dashboard_action_current(generation, slot, epoch, revision, window, cx)
            || self.dashboard_ui.layouts.write.is_some() || self.dashboard_ui.layouts.files.pending() { return; }
        let state = &self.dashboard_ui.layouts;
        let Some(draft) = state.drafts.get(slot) else { return; };
        let Some(publication) = state.displayed.get(slot) else { return; };
        if !Arc::ptr_eq(&draft.id, draft_id) || draft.revision != draft_revision || !draft.matches(&publication.projection)
            || !publication.lease.load(Ordering::Acquire) || !publication.projection.version_current(layouts_storage::layouts_version())
            || draft.fields.as_ref().is_some_and(|f| f.notes.read(cx).has_active_composition() || f.rename.read(cx).has_active_composition()) { return; }
        let edit = match kind {
            EditKind::Update => CheckedLayoutEdit::Update(draft.value.clone()),
            EditKind::Duplicate => CheckedLayoutEdit::Duplicate(draft.value.clone()),
            EditKind::Rename => {
                let name = draft.rename_text.trim();
                if name.is_empty() || name == draft.baseline.name { return; }
                CheckedLayoutEdit::Rename(name.to_owned())
            }
        };
        let submitted_rename = matches!(kind, EditKind::Rename).then(|| draft.rename_text.clone());
        let path = draft.path.clone(); let resolved = draft.resolved.clone(); let original = draft.baseline.clone();
        let id = draft.id.clone(); let draft_revision = draft.revision; let publication_lease = publication.lease.clone();
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(flight) = inherited.or_else(|| self.search_catalog.providers.layout.lifetime.try_effect_flight()) else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone(); let inactive = lease.clone();
        let guard = Subscription::join(cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)),
            cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { inactive.store(false, Ordering::Release); } }));
        let write_id = Arc::new(());
        self.dashboard_ui.layouts.write = Some(WriteFlight { id: write_id.clone(), lease: lease.clone(), _guard: guard });
        let source = self.dashboard_source.clone(); let target = slot.clone(); let completed = target.clone();
        let visibility = self.root_visibility.clone(); let admission = self.restart_admission.clone();
        let command_epoch = self.search_command_epoch_signal.clone(); let expected_epoch = command_epoch.load(Ordering::Acquire);
        let worker_flight = flight.clone(); let worker_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit; let _flight = worker_flight;
            layouts_storage::edit_layout_checked(&path, &resolved, &original, edit, || {
                worker_lease.load(Ordering::Acquire) && publication_lease.load(Ordering::Acquire) && !admission.is_fenced()
                    && layouts_storage::layouts_config_path() == path
                    && command_epoch.load(Ordering::Acquire) == expected_epoch
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
                    && native_window_is_valid(native) && current_foreground_identity() == Some(native.identity)
                    && source.claim(|s| s.generation == generation && s.slots.iter().any(|x| x.identity == target
                        && matches!(x.widget, Widget::Layouts { valid: true, .. })))
            }).map_err(|e| e.to_string())
        });
        cx.spawn(async move |root, cx| {
            let outcome = task.await; let _flight = flight;
            let _ = root.update_in(cx, |root, window, cx| {
                let state = &mut root.dashboard_ui.layouts;
                if !state.write.as_ref().is_some_and(|w| Arc::ptr_eq(&w.id, &write_id)) { return; }
                state.write = None;
                match outcome {
                    Ok((_, saved)) => {
                        if let Some(draft) = state.drafts.get_mut(&completed) && Arc::ptr_eq(&draft.id, &id) {
                            // Composition can begin after submission without a Change event.
                            // Keep its input entity alive until the user commits it.
                            if draft.fields.as_ref().is_some_and(|f| f.notes.read(cx).has_active_composition()
                                || f.rename.read(cx).has_active_composition()) {
                                draft.revision = draft.revision.wrapping_add(1);
                            }
                            let sync_rename = matches!(kind, EditKind::Rename)
                                && submitted_rename.as_deref() == Some(draft.rename_text.as_str());
                            let unchanged = rebase_draft(draft, draft_revision, kind, &saved, submitted_rename.as_deref());
                            if sync_rename && let Some(fields) = &draft.fields
                                && !fields.rename.read(cx).has_active_composition()
                                && submitted_rename.as_deref() == Some(fields.rename.read(cx).value().as_str()) {
                                fields.rename.update(cx, |field, cx| field.set_value(saved.name.clone(), window, cx));
                            }
                            if matches!(kind, EditKind::Duplicate) && unchanged {
                                state.selected.insert(completed.clone(), saved.name.clone());
                            } else if matches!(kind, EditKind::Rename) {
                                state.selected.insert(completed.clone(), saved.name.clone());
                            }
                        }
                        state.error = None;
                        if let Some(clock) = state.clocks.get_mut(&completed) { clock.requested = true; }
                        // Re-read the committed store before binding the next draft.
                        if let Some(p) = state.displayed.get(&completed) { p.lease.store(false, Ordering::Release); }
                    }
                    Err(error) => { state.error = Some(error); }
                }
                if let Some(snapshot) = root.dashboard_source.snapshot() { root.drive_dashboard_layouts(&snapshot, root.dashboard_body_owned(cx), cx); }
                root.dashboard_tick(cx); cx.notify();
            });
        }).detach();
    }
    pub(super) fn drive_dashboard_layouts(&mut self, snapshot: &Snapshot, visible: bool, cx: &mut Context<Self>) {
        if !visible && self.dashboard_layout_picker_owned(true) { return; }
        let state = &mut self.dashboard_ui.layouts;
        if !visible { state.retire(); return; }
        if state.generation != Some(snapshot.generation) {
            state.retire(); state.generation = Some(snapshot.generation);
        }
        let version = layouts_storage::layouts_version();
        if state.observed_version.is_some_and(|previous| previous != version) {
            for publication in state.displayed.values() { publication.lease.store(false, Ordering::Release); }
            if let Some(pending) = &state.pending { pending.store(false, Ordering::Release); }
            for slot in &snapshot.slots {
                if let Widget::Layouts { config, valid: true } = &slot.widget
                    && config.refresh_mode != RefreshMode::Manual
                    && let Some(clock) = state.clocks.get_mut(&slot.identity) {
                    clock.requested = true;
                }
            }
        }
        state.observed_version = Some(version);
        if state.pending.is_some() { return; }
        let now = Instant::now();
        let mut requested = Vec::new();
        let mut health = false;
        for slot in &snapshot.slots {
            let Widget::Layouts { config, valid: true } = &slot.widget else { continue; };
            if state.files.holds(&slot.identity) { continue; }
            let interval = Duration::try_from_secs_f32(config.refresh_interval_secs.max(1.0)).unwrap_or(Duration::from_secs(30));
            let clock = state.clocks.entry(slot.identity.clone()).or_insert(Clock {
                last: now.checked_sub(interval).unwrap_or(now), requested: false,
            });
            if wait(config, clock, now).is_some_and(|d| d.is_zero()) {
                requested.push(slot.identity.clone()); health |= config.show_health_indicator;
                clock.last = now; clock.requested = false;
                if let Some(p) = state.displayed.get(&slot.identity) { p.lease.store(false, Ordering::Release); }
            }
        }
        if requested.is_empty() { return; }
        let pending = Arc::new(AtomicBool::new(true));
        state.pending = Some(pending.clone()); state.error = None;
        let source = self.dashboard_source.clone();
        let generation = snapshot.generation;
        let work = pending.clone();
        let task = cx.background_executor().spawn(async move {
            if !work.load(Ordering::Acquire) || !source.claim(|s| s.generation == generation) {
                return Err("Layout refresh was superseded.".to_owned());
            }
            let result = project(layouts_storage::layouts_config_path(), health, version);
            if layouts_storage::layouts_version() != version {
                Err("Layouts changed. Refresh Dashboard.".into())
            } else { result }
        });
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let state = &mut root.dashboard_ui.layouts;
                if !state.pending.as_ref().is_some_and(|p| Arc::ptr_eq(p, &pending)) { return; }
                state.pending = None;
                if pending.load(Ordering::Acquire) && layouts_storage::layouts_version() == version
                    && root.dashboard_source.claim(|s| s.generation == generation) {
                    match result {
                        Ok(projection) => {
                            let projection = Arc::new(projection);
                            for p in state.displayed.values() {
                            if !p.projection.same_basis(&projection) {
                                    p.lease.store(false, Ordering::Release);
                                }
                            }
                            for id in requested {
                                // Preserve dirty drafts across refreshes, including a changed path or
                                // removed target. They cannot be saved against a different basis.
                                let keep = state.drafts.get(&id).is_some_and(|d| d.dirty() || d.matches(&projection));
                                if !keep {
                                    let selected = state.selected.get(&id).filter(|name| unique_layout(&projection.store, name).is_some()).cloned()
                                        .or_else(|| projection.store.layouts.iter().find(|l| unique_layout(&projection.store, &l.name).is_some()).map(|l| l.name.clone()));
                                    if let Some(name) = selected {
                                        if let Some(draft) = Draft::from_projection(&projection, &name) {
                                            state.drafts.insert(id.clone(), draft);
                                        }
                                        state.selected.insert(id.clone(), name);
                                    } else { state.drafts.remove(&id); state.selected.remove(&id); }
                                }
                                if let Some(old) = state.displayed.insert(id, Publication { claims: (0..projection.rows.len() * 3 + 1).map(|_| Arc::new(AtomicBool::new(false))).collect(),
                                    projection: projection.clone(), lease: Arc::new(AtomicBool::new(true)) }) { old.lease.store(false, Ordering::Release); }
                            }
                        }
                        Err(error) => {
                            for p in state.displayed.values() { p.lease.store(false, Ordering::Release); }
                            state.error = Some(error);
                        }
                    }
                } else if state.generation == Some(generation) {
                    for id in requested {
                        let retry = layouts_storage::layouts_version() == version
                            || root.dashboard_source.claim(|s| s.slots.iter().any(|slot| slot.identity == id
                                && matches!(&slot.widget, Widget::Layouts { config, valid: true } if config.refresh_mode != RefreshMode::Manual)));
                        if retry && let Some(clock) = state.clocks.get_mut(&id) { clock.requested = true; }
                    }
                }
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn dashboard_layouts_tile(&self, slot: &Slot, generation: u64, epoch: u64, revision: u64, cx: &Context<Self>) -> AnyElement {
        let mut tile = div().id(SharedString::from(format!("dashboard-layouts-{:?}", slot.identity))).flex().flex_col().gap_1()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)));
        let Widget::Layouts { config, valid } = &slot.widget else { return tile.into_any_element(); };
        if !valid { return tile.child(Label::new("Invalid Layouts settings.")).into_any_element(); }
        let id = slot.identity.clone(); let refresh = id.clone();
        let refresh_button = Button::new(SharedString::from(format!("layouts-refresh-{id:?}"))).small().label("Refresh")
            .on_click(cx.listener(move |root, _, window, cx| {
                if !window.has_active_dialog(cx) && !window.has_active_prompt() && root.dashboard_action_current(generation, &refresh, epoch, revision, window, cx) {
                    if let Some(clock) = root.dashboard_ui.layouts.clocks.get_mut(&refresh) { clock.requested = true; }
                    if let Some(p) = root.dashboard_ui.layouts.displayed.get(&refresh) { p.lease.store(false, Ordering::Release); }
                    if let Some(snapshot) = root.dashboard_source.snapshot() { root.drive_dashboard_layouts(&snapshot, true, cx); }
                    root.dashboard_tick(cx); cx.notify();
                }
            }));
        let create = id.clone();
        let source = self.dashboard_source.clone();
        let create_button = Button::new(SharedString::from(format!("layouts-create-{id:?}")))
            .small().tab_stop(true).label("Create new")
            .disabled(self.dashboard_ui.layouts.write.is_some() || self.dashboard_ui.layouts.files.pending())
            .on_click(cx.listener(move |root, _, window, cx| {
                if window.has_active_dialog(cx) || window.has_active_prompt()
                    || !Arc::ptr_eq(&source, &root.dashboard_source)
                    || !root.dashboard_action_current(generation, &create, epoch, revision, window, cx)
                    || root.dashboard_ui.layouts.write.is_some() || root.dashboard_ui.layouts.files.pending()
                    || root.dashboard_ui.layouts.drafts.values().any(|draft| draft.composing(cx))
                    || !source.claim(|snapshot| create_slot_current(snapshot, generation, &create))
                { return; }
                let Some(permit) = root.restart_admission.admit() else { return; };
                if let Err(error) = root.apply_query_set_outcome(new_layout_outcome(), permit, window, cx) {
                    root.launcher_search_error = Some(error);
                    cx.notify();
                }
            }));
        tile = tile.child(div().flex().flex_wrap().items_center().gap_1().child(refresh_button).child(create_button));
        if let Some(draft) = self.dashboard_ui.layouts.drafts.get(&id) {
            let draft_id = draft.id.clone(); let draft_revision = draft.revision;
            let slot_id = id.clone();
            let current = self.dashboard_ui.layouts.displayed.get(&id).is_some_and(|p|
                p.lease.load(Ordering::Acquire) && p.projection.version_current(layouts_storage::layouts_version()) && draft.matches(&p.projection));
            let busy = self.dashboard_ui.layouts.write.is_some();
            tile = tile.child(Label::new(format!("Active layout · {}{}", draft.baseline.name, if draft.dirty() { " · Unsaved changes" } else { "" })));
            if let Some(fields) = &draft.fields {
                tile = tile.child(Label::new("Notes")).child(Input::new(&fields.notes))
                    .child(Label::new("Rename to")).child(Input::new(&fields.rename));
                let finish_slot = id.clone(); let finish_id = draft.id.clone(); let finish_revision = draft.revision;
                tile = tile.child(Button::new(SharedString::from(format!("layouts-finish-edit-{id:?}"))).small().label("Finish editing")
                    .disabled(draft.dirty() || draft.composing(cx)).on_click(cx.listener(move |root, _, window, cx| {
                        if window.has_active_dialog(cx) || window.has_active_prompt()
                            || !root.dashboard_action_current(generation, &finish_slot, epoch, revision, window, cx) { return; }
                        if let Some(d) = root.dashboard_ui.layouts.drafts.get_mut(&finish_slot)
                            && Arc::ptr_eq(&d.id, &finish_id) && d.revision == finish_revision && !d.dirty() && !d.composing(cx) {
                            d.fields = None; cx.notify();
                        }
                    })));
            } else {
                tile = tile.child(Button::new(SharedString::from(format!("layouts-edit-{id:?}"))).small().label("Edit draft")
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if !window.has_active_dialog(cx) && !window.has_active_prompt()
                            && root.dashboard_action_current(generation, &slot_id, epoch, revision, window, cx) {
                            root.bind_dashboard_layout_draft(&slot_id, generation, epoch, revision, window, cx); cx.notify();
                        }
                    })));
            }
            for (kind, label, enabled) in [
                (EditKind::Update, "Update layout", draft.value != draft.baseline),
                (EditKind::Duplicate, "Duplicate layout", true),
                (EditKind::Rename, "Rename layout", !draft.rename_text.trim().is_empty() && draft.rename_text.trim() != draft.baseline.name),
            ] {
                let slot_id = id.clone(); let draft_id = draft_id.clone();
                tile = tile.child(Button::new(SharedString::from(format!("layouts-{label}-{id:?}"))).small().label(label)
                    .disabled(!current || busy || !enabled).on_click(cx.listener(move |root, _, window, cx| {
                        root.start_dashboard_layout_edit(&slot_id, generation, epoch, revision, &draft_id, draft_revision, kind, window, cx);
                    })));
            }
            let revert_slot = id.clone();
            tile = tile.child(Button::new(SharedString::from(format!("layouts-revert-{id:?}"))).small().label("Revert draft")
                .disabled(!draft.dirty() || busy || draft.composing(cx)).on_click(cx.listener(move |root, _, window, cx| {
                    let id = &revert_slot;
                    if window.has_active_dialog(cx) || window.has_active_prompt() || !root.dashboard_action_current(generation, id, epoch, revision, window, cx)
                        || root.dashboard_ui.layouts.write.is_some() { return; }
                    let state = &mut root.dashboard_ui.layouts;
                    if !state.drafts.get(id).is_some_and(|d| Arc::ptr_eq(&d.id, &draft_id) && d.revision == draft_revision && !d.composing(cx)) { return; }
                    let replacement = state.displayed.get(id).filter(|p| p.lease.load(Ordering::Acquire)
                        && p.projection.version_current(layouts_storage::layouts_version()))
                        .and_then(|p| Draft::from_projection(&p.projection, &state.drafts[id].baseline.name));
                    if let Some(draft) = replacement { state.drafts.insert(id.clone(), draft); }
                    else { state.drafts.remove(id); state.selected.remove(id); }
                    cx.notify();
                })));
        }
        let Some(p) = self.dashboard_ui.layouts.displayed.get(&id) else {
            let empty = if config.refresh_mode == RefreshMode::Manual { "Refresh to load layouts." } else { "Loading layouts…" };
            return tile.child(Label::new(self.dashboard_ui.layouts.error.as_deref().unwrap_or(empty).to_owned())).into_any_element();
        };
        if let Some(error) = &self.dashboard_ui.layouts.error { tile = tile.child(Label::new(error.clone())); }
        let current_version = p.projection.version_current(layouts_storage::layouts_version());
        let edit_origin = Origin::new(self.dashboard_source.clone(), id.clone(), generation, epoch, revision, p, 0, Operation::Edit);
        tile = tile.child(Button::new(SharedString::from(format!("layouts-config-{id:?}"))).small()
            .label(if p.projection.exists { "Edit layouts.json" } else { "Create layouts.json" })
            .disabled(!current_version || !p.lease.load(Ordering::Acquire) || edit_origin.claimed.load(Ordering::Acquire))
            .on_click(cx.listener(move |root, _, window, cx| root.request_dashboard_layout(edit_origin.clone(), window, cx))));
        if let Some(error) = &p.projection.load_error { return tile.child(Label::new(error.clone())).into_any_element(); }
        tile = tile.child(self.render_dashboard_layout_files(&id, generation, epoch, revision, cx));
        if !current_version || !p.lease.load(Ordering::Acquire) {
            tile = tile.child(Label::new("Layouts changed. Refresh required."));
        }
        if !p.projection.exists { return tile.child(Label::new("Layouts file not found.")).into_any_element(); }
        if p.projection.rows.is_empty() { return tile.child(Label::new("No layouts saved.")).into_any_element(); }
        for (index, row) in p.projection.rows.iter().enumerate() {
            let mut entry = div().id(("dashboard-layout-row", index)).flex().flex_col().gap_1()
                .child(Label::new(row.name.clone()));
            let mut meta = Vec::new();
            if let Some(created) = &row.created { meta.push(format!("Created {created}")); }
            if let Some(notes) = &row.notes { meta.push(notes.clone()); }
            if config.show_health_indicator && let Some((matched, expected)) = row.health { meta.push(format!("{matched}/{expected}")); }
            if !meta.is_empty() { entry = entry.child(Label::new(meta.join(" · "))); }
            if unique_layout(&p.projection.store, &row.name).is_some() {
                let selected = self.dashboard_ui.layouts.selected.get(&id) == Some(&row.name);
                let selected_name = row.name.clone();
                let selected_slot = id.clone();
                let lease = p.lease.clone();
                let source_version = p.projection.source_version;
                entry = entry.child(Button::new(SharedString::from(format!("layouts-select-{id:?}-{index}"))).small()
                    .label(if selected { "Selected" } else { "Select" }).disabled(selected || !current_version || !lease.load(Ordering::Acquire)
                        || self.dashboard_ui.layouts.write.is_some() || self.dashboard_ui.layouts.drafts.get(&id).is_some_and(|d| d.dirty() || d.composing(cx)))
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if lease.load(Ordering::Acquire) && layouts_storage::layouts_version() == source_version
                            && !window.has_active_dialog(cx) && !window.has_active_prompt()
                            && root.dashboard_action_current(generation, &selected_slot, epoch, revision, window, cx)
                            && root.dashboard_ui.layouts.write.is_none()
                            && !root.dashboard_ui.layouts.drafts.get(&selected_slot).is_some_and(|d| d.dirty() || d.composing(cx))
                            && root.dashboard_ui.layouts.displayed.get(&selected_slot).is_some_and(|p| Arc::ptr_eq(&p.lease, &lease)) {
                            if let Some(draft) = root.dashboard_ui.layouts.displayed.get(&selected_slot)
                                .and_then(|p| Draft::from_projection(&p.projection, &selected_name)) {
                                root.dashboard_ui.layouts.drafts.insert(selected_slot.clone(), draft);
                                root.dashboard_ui.layouts.selected.insert(selected_slot.clone(), selected_name.clone());
                                root.bind_dashboard_layout_draft(&selected_slot, generation, epoch, revision, window, cx);
                            }
                            cx.notify();
                        }
                    })));
            }
            if row.restore.is_some() {
                let origin = Origin::new(self.dashboard_source.clone(), id.clone(), generation, epoch, revision, p, index, Operation::Restore);
                entry = entry.child(Button::new(SharedString::from(format!("layouts-restore-{id:?}-{index}"))).small().label("Restore")
                    .disabled(!current_version || !p.lease.load(Ordering::Acquire) || origin.claimed.load(Ordering::Acquire))
                    .on_click(cx.listener(move |root, _, window, cx| root.request_dashboard_layout(origin.clone(), window, cx))));
            }
            for (operation, label, exists) in [(Operation::DryRun, "Dry run", row.dry_run.is_some()),
                (Operation::Remove, "Delete", row.remove.is_some())] {
                if !exists { continue; }
                let origin = Origin::new(self.dashboard_source.clone(), id.clone(), generation, epoch, revision, p, index, operation);
                let editing = operation == Operation::Remove && self.dashboard_ui.layouts.drafts.values().any(|d|
                    d.path == p.projection.path && d.baseline.name == row.name && (d.dirty() || d.fields.is_some()));
                entry = entry.child(Button::new(SharedString::from(format!("layouts-{label}-{id:?}-{index}"))).small().label(label)
                    .disabled(!current_version || !p.lease.load(Ordering::Acquire) || origin.claimed.load(Ordering::Acquire) || editing)
                    .on_click(cx.listener(move |root, _, window, cx| root.request_dashboard_layout(origin.clone(), window, cx))));
            }
            tile = tile.child(entry);
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[::core::prelude::v1::test]
    fn create_new_needs_no_manual_refresh_and_only_prefills_search() {
        let id = |occurrence| SlotIdentity::Id {
            id: "layouts".into(), widget: "layouts".into(), occurrence,
        };
        let config = multi_launcher::dashboard::config::DashboardConfig::default();
        let (slots, warnings) = multi_launcher::dashboard::layout::normalize_slots(
            &config, &WidgetRegistry::with_defaults(),
        );
        let mut snapshot = Snapshot {
            generation: 4,
            layout: DashboardLayout { config, slots, warnings },
            slots: vec![Slot {
                identity: id(0),
                widget: Widget::Layouts {
                    config: LayoutsConfig { refresh_mode: RefreshMode::Manual, ..Default::default() },
                    valid: true,
                },
                overflow: OverflowMode::Clip, row: 0, col: 0, col_span: 1, row_span: 1,
            }],
            pinned_favorites: None, pinned_favorites_stamp: None,
        };
        assert!(create_slot_current(&snapshot, 4, &id(0)));
        assert!(!create_slot_current(&snapshot, 3, &id(0)));
        assert!(!create_slot_current(&snapshot, 4, &id(1)));
        snapshot.slots.clear();
        assert!(!create_slot_current(&snapshot, 4, &id(0)));
        let outcome = new_layout_outcome();
        assert_eq!(query_set_outcome_text(&outcome), Some("layout save "));
        assert!(outcome.focus && outcome.move_cursor_end && outcome.activate_first_result.is_none());
    }

    #[::core::prelude::v1::test]
    fn leaving_empty_layouts_for_search_preserves_dirty_draft_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let projection = project_with(path.clone(), false, 0, || vec![]).unwrap();
        assert!(projection.rows.is_empty());
        let id = SlotIdentity::Id { id: "layouts".into(), widget: "layouts".into(), occurrence: 0 };
        let baseline: Layout = serde_json::from_str(r#"{"name":"Work"}"#).unwrap();
        let mut state = State::default();
        state.drafts.insert(id.clone(), Draft {
            id: Arc::new(()), path: path.clone(), resolved: path.clone(),
            value: baseline.clone(), baseline, revision: 1, fields: None, rename_text: "Pending".into(),
        });
        assert_eq!(query_set_outcome_text(&new_layout_outcome()), Some("layout save "));
        state.retire();
        assert!(state.drafts[&id].dirty());
        assert_eq!(state.drafts[&id].rename_text, "Pending");
        assert!(state.write.is_none() && !path.exists());
    }

    #[::core::prelude::v1::test]
    fn old_settlement_cannot_retire_replacement_publication() {
        let dir = tempfile::tempdir().unwrap();
        let projection = Arc::new(project_with(dir.path().join("layouts.json"), false, 0, || vec![]).unwrap());
        let lease = Arc::new(AtomicBool::new(true));
        let claimed = Arc::new(AtomicBool::new(false));
        let publication = Publication { projection: projection.clone(), lease: lease.clone(), claims: vec![claimed.clone()] };
        assert!(publication.matches_receipt(Some(7), 7, &projection, &lease, 0, &claimed));
        assert!(!publication.matches_receipt(Some(8), 7, &projection, &lease, 0, &claimed));
        let replacement = Publication { projection: projection.clone(), lease: Arc::new(AtomicBool::new(true)),
            claims: vec![Arc::new(AtomicBool::new(false))] };
        assert!(!replacement.matches_receipt(Some(7), 7, &projection, &lease, 0, &claimed));
        assert!(replacement.lease.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn checked_edits_preserve_siblings_and_normalize_legacy_only_on_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        std::fs::write(&path, br#"{"version":0,"layouts":[{"name":"Work","notes":"old"},{"name":"Other"},{"name":"Work (copy)"}]}"#).unwrap();
        let projection = project_with(path.clone(), false, 0, || vec![]).unwrap();
        let resolved = projection.resolved.as_ref().unwrap();
        let original = unique_layout(&projection.store, "Work").unwrap().clone();
        let mut draft = original.clone(); draft.notes = "draft".into();
        // An unrelated change made since the projection is retained.
        std::fs::write(&path, br#"{"version":0,"layouts":[{"name":"Work","notes":"old"},{"name":"Other","notes":"new"},{"name":"Work (copy)"}]}"#).unwrap();
        let (store, copy) = layouts_storage::edit_layout_checked(resolved, resolved, &original,
            CheckedLayoutEdit::Duplicate(draft.clone()), || true).unwrap();
        assert_eq!(store.version, 1);
        assert_eq!(store.layouts[1].notes, "new");
        assert_eq!(copy.name, "Work (copy) 2");
        assert_eq!(copy.notes, "draft");
        assert!(copy.created_at.is_some());
        let (store, updated) = layouts_storage::edit_layout_checked(resolved, resolved, &original,
            CheckedLayoutEdit::Update(draft), || true).unwrap();
        assert_eq!(store.layouts[0], updated);
        assert_eq!(updated.notes, "draft");
        let (_, renamed) = layouts_storage::edit_layout_checked(resolved, resolved, &updated,
            CheckedLayoutEdit::Rename("  New name  ".into()), || true).unwrap();
        assert_eq!(renamed.name, "New name");
    }

    #[::core::prelude::v1::test]
    fn checked_edits_reject_stale_ambiguous_colliding_and_revoked_targets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let raw = br#"{"version":1,"layouts":[{"name":"Work"},{"name":"Other"}]}"#;
        std::fs::write(&path, raw).unwrap();
        let projection = project_with(path.clone(), false, 0, || vec![]).unwrap();
        let resolved = projection.resolved.as_ref().unwrap();
        let original = unique_layout(&projection.store, "Work").unwrap();
        assert!(layouts_storage::edit_layout_checked(&path, resolved, original,
            CheckedLayoutEdit::Rename("Other".into()), || true).is_err());
        assert!(layouts_storage::edit_layout_checked(&path, resolved, original,
            CheckedLayoutEdit::Rename("New".into()), || false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        std::fs::write(&path, br#"{"version":1,"layouts":[{"name":"Work","notes":"changed"}]}"#).unwrap();
        assert!(layouts_storage::edit_layout_checked(&path, resolved, original,
            CheckedLayoutEdit::Rename("New".into()), || true).is_err());
        std::fs::write(&path, br#"{"version":1,"layouts":[{"name":"Work"},{"name":"Work"}]}"#).unwrap();
        assert!(layouts_storage::edit_layout_checked(&path, resolved, original,
            CheckedLayoutEdit::Rename("New".into()), || true).is_err());
        std::fs::write(&path, b"{bad").unwrap();
        assert!(layouts_storage::edit_layout_checked(&path, resolved, original,
            CheckedLayoutEdit::Rename("New".into()), || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{bad");
    }

    #[::core::prelude::v1::test]
    fn completed_edit_rebases_without_overwriting_newer_draft() {
        let baseline: Layout = serde_json::from_str(r#"{"name":"Work","notes":"old"}"#).unwrap();
        let mut saved = baseline.clone(); saved.notes = "submitted".into();
        let mut value = saved.clone(); value.notes = "newer".into();
        let mut draft = Draft { id: Arc::new(()), path: PathBuf::new(), resolved: PathBuf::new(),
            baseline, value, revision: 2, fields: None, rename_text: "Work".into() };
        assert!(!rebase_draft(&mut draft, 1, EditKind::Update, &saved, None));
        assert_eq!(draft.baseline.notes, "submitted");
        assert_eq!(draft.value.notes, "newer");
        assert!(draft.dirty());
        let mut renamed = saved.clone(); renamed.name = "New".into();
        draft.rename_text = "  New  ".into();
        assert!(!rebase_draft(&mut draft, 1, EditKind::Rename, &renamed, Some("  New  ")));
        assert_eq!(draft.value.name, "New");
        assert_eq!(draft.value.notes, "newer");
        assert_eq!(draft.rename_text, "New");
        draft.rename_text = "Newer rename".into();
        assert!(!rebase_draft(&mut draft, 1, EditKind::Rename, &renamed, Some("  New  ")));
        assert_eq!(draft.rename_text, "Newer rename");
    }

    #[::core::prelude::v1::test]
    fn store_projection_is_bounded_and_rejects_ambiguous_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let missing = project_with(path.clone(), false, 7, || panic!("no health requested")).unwrap();
        assert!(!missing.exists && missing.rows.is_empty());
        std::fs::write(&path, br#"{"version":1,"layouts":[
            {"name":"Work","notes":"  useful  ","created_at":"today"},
            {"name":"Duplicate"},{"name":"Duplicate"},{"name":"Bad|dry_run"},{"name":"--dry-run"}
        ]}"#).unwrap();
        let calls = Cell::new(0);
        let projected = project_with(path.clone(), true, 7, || { calls.set(calls.get() + 1); vec![] }).unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(projected.rows[0].notes.as_deref(), Some("useful"));
        assert_eq!(projected.rows[0].created.as_deref(), Some("today"));
        assert!(projected.rows[0].restore.is_some());
        assert!(projected.rows[0].dry_run.is_some() && projected.rows[0].remove.is_some());
        assert!(projected.rows[1..].iter().all(|row| row.restore.is_none()));
        let same = project_with(path.clone(), false, 7, || panic!("no health requested")).unwrap();
        assert!(projected.same_basis(&same));
        std::fs::write(&path, br#"{"version":2,"layouts":[{"name":"Work"}]}"#).unwrap();
        let changed = project_with(path.clone(), false, 7, || vec![]).unwrap();
        assert!(!projected.same_basis(&changed));
        std::fs::write(&path, b"{malformed").unwrap();
        let malformed = project_with(path, false, 7, || vec![]).unwrap();
        assert!(malformed.load_error.is_some() && malformed.rows.is_empty());
        assert!(malformed.edit.1.is_dashboard_action(&malformed.edit.0));
    }

    #[::core::prelude::v1::test]
    fn manual_and_throttled_schedule_preserve_stock_cache_age() {
        let now = Instant::now();
        let mut config = LayoutsConfig { refresh_mode: RefreshMode::Manual, ..Default::default() };
        let mut clock = Clock { last: now - Duration::from_secs(30), requested: false };
        assert_eq!(wait(&config, &clock, now), None);
        clock.requested = true;
        assert_eq!(wait(&config, &clock, now), Some(Duration::ZERO));
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_throttle_secs = 45.0;
        clock.requested = false;
        assert_eq!(wait(&config, &clock, now), Some(Duration::from_secs(15)));
    }

    #[::core::prelude::v1::test]
    fn legacy_store_is_normalized_without_writing_and_version_retires_actions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let legacy = br#"{"version":0,"layouts":[{"name":"Work"}]}"#;
        std::fs::write(&path, legacy).unwrap();
        let projection = project_with(path.clone(), false, 42, || panic!("no health requested")).unwrap();
        assert_eq!(projection.store.version, 1);
        assert!(projection.rows[0].restore.is_some());
        assert!(projection.version_current(42));
        assert!(!projection.version_current(43));
        assert_eq!(std::fs::read(path).unwrap(), legacy);
    }
}
