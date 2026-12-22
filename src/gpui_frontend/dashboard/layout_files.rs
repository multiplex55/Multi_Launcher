//! Checked file selection and retained import/export review for Layouts.
use super::*;
use std::sync::atomic::AtomicU8;
use crate::gpui_frontend::layout_preview::EffectFlight;
use crate::gpui_restart::EffectPermit;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Import, Export }
const PICKING: u8 = 0;
const WORKING: u8 = 1;
const REVIEW: u8 = 2;

struct Ticket {
    source: Arc<Source>, slot: SlotIdentity, generation: u64, epoch: AtomicU64, revision: u64,
    native: NativeWindow, projection: Arc<Projection>, publication: Arc<AtomicBool>,
    draft: Option<(Arc<()>, u64, Layout)>, kind: Kind, live: Arc<AtomicBool>, claimed: AtomicBool,
    phase: AtomicU8, _flight: EffectFlight, _permit: EffectPermit,
    visibility: RootVisibility, admission: Arc<RestartAdmission>, command_epoch: Arc<AtomicU64>, expected_epoch: u64,
}
impl Ticket {
    fn current(&self) -> bool {
        self.live.load(Ordering::Acquire) && !self.admission.is_fenced()
            && self.command_epoch.load(Ordering::Acquire) == self.expected_epoch
            && self.publication.load(Ordering::Acquire)
            && layouts_storage::layouts_config_path() == self.projection.path
            && self.projection.version_current(layouts_storage::layouts_version())
            && json_utility::native_host_current(&self.visibility, self.revision, Some(self.native), false)
            && native_window_is_valid(self.native) && current_foreground_identity() == Some(self.native.identity)
            && self.source.claim(|s| s.generation == self.generation && s.slots.iter().any(|x|
                x.identity == self.slot && matches!(x.widget, Widget::Layouts { valid: true, .. })))
    }
    fn claim(&self) -> bool { self.claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() }
    fn current_ui(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        self.current() && Arc::ptr_eq(&self.source, &root.dashboard_source)
            && root.native_window == Some(self.native) && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && !root.root_menu_or_dialog_open(&window.context_stack())
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch.load(Ordering::Acquire), self.revision, window, cx)
            && root.dashboard_ui.layouts.displayed.get(&self.slot).is_some_and(|p| Arc::ptr_eq(&p.projection, &self.projection)
                && Arc::ptr_eq(&p.lease, &self.publication) && p.lease.load(Ordering::Acquire))
            && match (&self.draft, root.dashboard_ui.layouts.drafts.get(&self.slot)) {
                (Some((id, revision, _)), Some(d)) => Arc::ptr_eq(id, &d.id) && *revision == d.revision && !d.composing(cx),
                (None, None) => true, _ => false,
            }
    }
}

fn owned_picker_foreground(owner: NativeWindow) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindow, GW_OWNER};
        // The file dialog is a native owned dialog. Require its direct owner and
        // dialog class, and validate the owner's complete native identity.
        let foreground = unsafe { GetForegroundWindow() };
        let mut class = [0u16; 32];
        let len = unsafe { GetClassNameW(foreground, &mut class) }.max(0) as usize;
        let parent = unsafe { GetWindow(foreground, GW_OWNER) }.unwrap_or_default();
        len > 0 && String::from_utf16_lossy(&class[..len]) == "#32770"
            && native_identity(parent) == Some(owner.identity) && native_window_is_valid(owner)
    }
    #[cfg(not(windows))]
    { let _ = owner; false }
}

fn picker_departure_current(picking: bool, live: bool, owner_current: bool, visible: bool,
    source_current: bool, expected_foreground: bool) -> bool {
    picking && live && owner_current && visible && source_current && expected_foreground
}

fn replace_imported_draft(draft: &mut Draft, mut layout: Layout) {
    layout.name = draft.baseline.name.clone();
    draft.value = layout; draft.fields = None; draft.revision = draft.revision.wrapping_add(1);
}

enum Review {
    Import(Layout),
    Export { destination: layouts_storage::LayoutExportDestination, bytes: Vec<u8> },
}
#[derive(Default)]
pub(super) struct State { ticket: Option<Arc<Ticket>>, review: Option<Review>, focus_guard: Option<Subscription>, pub(super) message: Option<String> }
impl State {
    pub(super) fn pending(&self) -> bool { self.ticket.is_some() }
    pub(super) fn holds(&self, slot: &SlotIdentity) -> bool { self.ticket.as_ref().is_some_and(|t| &t.slot == slot) }
    pub(super) fn picker_owned(&self, source: &Arc<Source>, generation: Option<u64>, epoch: u64, native: Option<NativeWindow>,
        visibility: &RootVisibility, allow_owner: bool) -> bool {
        self.ticket.as_ref().is_some_and(|t| picker_departure_current(
            t.phase.load(Ordering::Acquire) == PICKING, t.live.load(Ordering::Acquire),
            Arc::ptr_eq(&t.source, source) && t.epoch.load(Ordering::Acquire) == epoch && native == Some(t.native)
                && native_window_is_valid(t.native),
            visibility.visible.load(Ordering::Acquire) && visibility.request_revision.load(Ordering::Acquire) == t.revision
                && native_window_is_visible(t.native).unwrap_or(false),
            generation == Some(t.generation) && t.publication.load(Ordering::Acquire)
                && t.projection.version_current(layouts_storage::layouts_version())
                && t.source.claim(|s| s.generation == t.generation && s.slots.iter().any(|x| x.identity == t.slot
                    && matches!(x.widget, Widget::Layouts { valid: true, .. }))),
            owned_picker_foreground(t.native) || allow_owner && current_foreground_identity() == Some(t.native.identity)))
    }
    pub(super) fn advance_picker_epoch(&self, epoch: u64) {
        if let Some(t) = &self.ticket { t.epoch.store(epoch, Ordering::Release); }
    }
    pub(super) fn retire(&mut self) {
        if let Some(ticket) = &self.ticket { ticket.live.store(false, Ordering::Release); }
        if self.review.take().is_some() { self.ticket = None; self.focus_guard = None; }
    }
    pub(super) fn revoke_effect(&mut self) {
        if let Some(ticket) = &self.ticket && ticket.phase.load(Ordering::Acquire) != PICKING {
            ticket.live.store(false, Ordering::Release);
        }
        if self.review.take().is_some() { self.ticket = None; self.focus_guard = None; }
    }
    pub(super) fn draft_changed(&mut self, slot: &SlotIdentity) {
        if let Some(ticket) = &self.ticket && &ticket.slot == slot { ticket.live.store(false, Ordering::Release); }
    }
    fn owns(&self, ticket: &Arc<Ticket>) -> bool { self.ticket.as_ref().is_some_and(|t| Arc::ptr_eq(t, ticket)) }
    fn finish(&mut self, ticket: &Arc<Ticket>, message: Option<String>) {
        if self.owns(ticket) { self.ticket = None; self.review = None; self.focus_guard = None; self.message = message; }
    }
}

impl RootWindow {
    fn begin_dashboard_layout_file(&mut self, kind: Kind, slot: SlotIdentity, generation: u64, epoch: u64,
        revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard_ui.layouts.files.pending() || self.dashboard_ui.layouts.pending.is_some() || self.dashboard_ui.layouts.write.is_some()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack())
            || !self.dashboard_action_current(generation, &slot, epoch, revision, window, cx) { return; }
        let Some(publication) = self.dashboard_ui.layouts.displayed.get(&slot) else { return; };
        if !publication.lease.load(Ordering::Acquire) || !publication.projection.version_current(layouts_storage::layouts_version())
            || publication.projection.load_error.is_some() { return; }
        let draft = self.dashboard_ui.layouts.drafts.get(&slot);
        if draft.is_some_and(|d| d.composing(cx) || !d.matches(&publication.projection))
            || kind == Kind::Export && draft.is_none() { return; }
        let owner = match checked_active_dialog_owner(window) {
            Ok(Some(owner)) if self.native_window == Some(owner) => owner, _ => return,
        };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(flight) = self.search_catalog.providers.layout.lifetime.try_effect_flight() else { return; };
        let ticket = Arc::new(Ticket { source: self.dashboard_source.clone(), slot: slot.clone(), generation, epoch: AtomicU64::new(epoch), revision,
            native: owner, projection: publication.projection.clone(), publication: publication.lease.clone(),
            draft: draft.map(|d| (d.id.clone(), d.revision, d.value.clone())), kind, live: Arc::new(AtomicBool::new(true)),
            claimed: AtomicBool::new(false), phase: AtomicU8::new(PICKING), _flight: flight, _permit: permit,
            visibility: self.root_visibility.clone(), admission: self.restart_admission.clone(),
            command_epoch: self.search_command_epoch_signal.clone(), expected_epoch: self.search_command_epoch_signal.load(Ordering::Acquire) });
        self.dashboard_ui.layouts.files.ticket = Some(ticket.clone());
        self.dashboard_ui.layouts.files.message = None;
        let picker = rfd::FileDialog::new().set_parent(&*window).add_filter("Layout JSON", &["json"]);
        let picker = if kind == Kind::Export {
            let name = ticket.draft.as_ref().map(|(_, _, l)| l.name.as_str()).unwrap_or("layout");
            let safe: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
            picker.set_file_name(format!("{safe}.json"))
        } else { picker };
        let work = ticket.clone();
        let task = cx.background_executor().spawn(async move {
            if !work.current() { return None; }
            Some(match work.kind { Kind::Import => picker.pick_file(), Kind::Export => picker.save_file() })
        });
        cx.spawn(async move |root, cx| {
            let selected = task.await.flatten();
            let _ = root.update_in(cx, |root, window, cx| {
                if !root.dashboard_ui.layouts.files.owns(&ticket) { return; }
                let Some(path) = selected else { root.dashboard_ui.layouts.files.finish(&ticket, None); cx.notify(); return; };
                if checked_active_dialog_owner(window).ok().flatten() != Some(ticket.native) || !ticket.current_ui(root, window, cx) {
                    root.dashboard_ui.layouts.files.finish(&ticket, Some("Layout file selection was superseded.".into())); cx.notify(); return;
                }
                let live = ticket.live.clone();
                root.dashboard_ui.layouts.files.focus_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
                    if !window.is_window_active() { live.store(false, Ordering::Release); }
                }));
                root.read_dashboard_layout_file(ticket.clone(), path, cx);
            });
        }).detach();
        cx.notify();
    }

    fn read_dashboard_layout_file(&mut self, ticket: Arc<Ticket>, path: PathBuf, cx: &mut Context<Self>) {
        ticket.phase.store(WORKING, Ordering::Release);
        let work = ticket.clone();
        let task = cx.background_executor().spawn(async move {
            anyhow::ensure!(work.current(), "Layout file request was superseded.");
            match work.kind {
                Kind::Import => {
                    let bytes = layouts_storage::read_layout_file_bounded(&path)?.ok_or_else(|| anyhow::anyhow!("Import file not found."))?;
                    Ok(Review::Import(layouts_storage::parse_import_layout(&bytes)?))
                }
                Kind::Export => {
                    let destination = layouts_storage::review_layout_export_destination(&path, &work.projection.path)?;
                    let bytes = serde_json::to_vec_pretty(&work.draft.as_ref().unwrap().2)?;
                    Ok(Review::Export { destination, bytes })
                }
            }
        });
        cx.spawn(async move |root, cx| {
            let result: anyhow::Result<Review> = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                if !root.dashboard_ui.layouts.files.owns(&ticket) { return; }
                if !ticket.current_ui(root, window, cx) {
                    root.dashboard_ui.layouts.files.finish(&ticket, Some("Layout file request was superseded.".into())); cx.notify(); return;
                }
                match result {
                    Ok(review) => {
                        ticket.phase.store(REVIEW, Ordering::Release);
                        root.dashboard_ui.layouts.files.review = Some(review);
                    }
                    Err(error) => root.dashboard_ui.layouts.files.finish(&ticket, Some(error.to_string())),
                }
                cx.notify();
            });
        }).detach();
    }

    fn finish_dashboard_layout_review(&mut self, ticket: Arc<Ticket>, choice: u8, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dashboard_ui.layouts.files.owns(&ticket) { return; }
        if choice == 0 {
            self.dashboard_ui.layouts.files.finish(&ticket, None); cx.notify(); return;
        }
        if !ticket.current_ui(self, window, cx) {
            self.dashboard_ui.layouts.files.finish(&ticket, Some("Layout file request was superseded.".into())); cx.notify(); return;
        }
        let Some(review) = self.dashboard_ui.layouts.files.review.take() else { return; };
        match review {
            Review::Import(layout) if choice == 1 => {
                let Some((id, revision, _)) = &ticket.draft else {
                    self.dashboard_ui.layouts.files.finish(&ticket, Some("Select a layout to replace.".into())); cx.notify(); return;
                };
                let Some(draft) = self.dashboard_ui.layouts.drafts.get_mut(&ticket.slot) else { return; };
                if !Arc::ptr_eq(&draft.id, id) || draft.revision != *revision || draft.composing(cx) { return; }
                replace_imported_draft(draft, layout);
                let next_revision = draft.revision; let id = draft.id.clone(); let slot = ticket.slot.clone();
                let autosave = self.dashboard_source.claim(|s| s.generation == ticket.generation && s.slots.iter().any(|x|
                    x.identity == slot && matches!(&x.widget, Widget::Layouts { config, valid: true } if config.autosave_on_change)));
                self.dashboard_ui.layouts.files.finish(&ticket, Some("Layout replaced in draft.".into()));
                if autosave {
                    self.start_dashboard_layout_edit_in_flight(&slot, ticket.generation, ticket.epoch.load(Ordering::Acquire), ticket.revision,
                        &id, next_revision, EditKind::Update, Some(ticket._flight.clone()), window, cx);
                }
                cx.notify();
            }
            Review::Import(layout) if choice == 2 => {
                if self.dashboard_ui.layouts.drafts.get(&ticket.slot).is_some_and(Draft::dirty) {
                    self.dashboard_ui.layouts.files.finish(&ticket, Some("Resolve the current draft before importing as new.".into())); cx.notify(); return;
                }
                self.run_dashboard_layout_file_write(ticket, Some(layout), None, window, cx);
            }
            Review::Export { destination, bytes } if choice == 1 => {
                self.run_dashboard_layout_file_write(ticket, None, Some((destination, bytes)), window, cx);
            }
            _ => { self.dashboard_ui.layouts.files.finish(&ticket, Some("Invalid layout file action.".into())); cx.notify(); }
        }
    }

    fn run_dashboard_layout_file_write(&mut self, ticket: Arc<Ticket>, import: Option<Layout>,
        export: Option<(layouts_storage::LayoutExportDestination, Vec<u8>)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(focus) = window.focused(cx) else {
            self.dashboard_ui.layouts.files.finish(&ticket, Some("Layout file action lost focus.".into())); cx.notify(); return;
        };
        let blur = ticket.live.clone(); let inactive = ticket.live.clone();
        self.dashboard_ui.layouts.files.focus_guard = Some(Subscription::join(
            cx.on_blur(&focus, window, move |_, _, _| { blur.store(false, Ordering::Release); }),
            cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { inactive.store(false, Ordering::Release); } })));
        ticket.phase.store(WORKING, Ordering::Release);
        let work = ticket.clone();
        let task = cx.background_executor().spawn(async move {
            match (import, export) {
                (Some(layout), None) => {
                    let path = &work.projection.path;
                    anyhow::ensure!(layouts_storage::layouts_config_path() == *path && work.current(), "Layout import was superseded.");
                    let (_, saved) = layouts_storage::import_layout_new_checked(path, work.projection.resolved.as_deref(),
                        work.projection.bytes.as_deref(), layout, || work.current() && layouts_storage::layouts_config_path() == *path,
                        || work.claim())?;
                    Ok(Some(saved.name))
                }
                (None, Some((destination, bytes))) => {
                    layouts_storage::save_layout_export_checked(&destination, &layouts_storage::layouts_config_path(), &bytes,
                        || work.current(), || work.claim())?;
                    Ok(None)
                }
                _ => anyhow::bail!("Invalid layout file action."),
            }
        });
        cx.spawn(async move |root, cx| {
            let result: anyhow::Result<Option<String>> = task.await;
            let _ = root.update(cx, |root, cx| {
                let state = &mut root.dashboard_ui.layouts;
                if !state.files.owns(&ticket) { return; }
                let exact = Arc::ptr_eq(&ticket.source, &root.dashboard_source) && state.generation == Some(ticket.generation)
                    && ticket.source.claim(|s| s.generation == ticket.generation && s.slots.iter().any(|x|
                        x.identity == ticket.slot && matches!(x.widget, Widget::Layouts { valid: true, .. })))
                    && state.displayed.get(&ticket.slot).is_some_and(|p| Arc::ptr_eq(&p.projection, &ticket.projection)
                        && Arc::ptr_eq(&p.lease, &ticket.publication))
                    && match (&ticket.draft, state.drafts.get(&ticket.slot)) {
                        (Some((id, revision, _)), Some(d)) => Arc::ptr_eq(id, &d.id) && *revision == d.revision,
                        (None, None) => true, _ => false,
                    };
                match result {
                    Ok(Some(name)) => {
                        if exact && state.drafts.get(&ticket.slot).is_none_or(|d| !d.dirty()) {
                            state.drafts.remove(&ticket.slot); state.selected.insert(ticket.slot.clone(), name);
                            if let Some(p) = state.displayed.get(&ticket.slot) { p.lease.store(false, Ordering::Release); }
                            if let Some(clock) = state.clocks.get_mut(&ticket.slot) { clock.requested = true; }
                        }
                        state.files.finish(&ticket, Some("Layout imported.".into()));
                    }
                    Ok(None) => state.files.finish(&ticket, Some("Layout exported.".into())),
                    Err(error) => state.files.finish(&ticket, Some(error.to_string())),
                }
                root.dashboard_tick(cx); cx.notify();
            });
        }).detach();
    }

    pub(super) fn render_dashboard_layout_files(&self, slot: &SlotIdentity, generation: u64, epoch: u64, revision: u64,
        cx: &Context<Self>) -> AnyElement {
        let state = &self.dashboard_ui.layouts.files;
        let mut panel = div().flex().flex_col().gap_1();
        let available = !state.pending() && self.dashboard_ui.layouts.write.is_none();
        for (kind, label) in [(Kind::Import, "Import layout"), (Kind::Export, "Export layout")] {
            let target = slot.clone();
            panel = panel.child(Button::new(SharedString::from(format!("layouts-{label}-{slot:?}"))).small().label(label)
                .disabled(!available || kind == Kind::Export && !self.dashboard_ui.layouts.drafts.contains_key(slot))
                .on_click(cx.listener(move |root, _, window, cx| root.begin_dashboard_layout_file(kind, target.clone(), generation, epoch, revision, window, cx))));
        }
        if let Some(ticket) = state.ticket.as_ref().filter(|t| &t.slot == slot) {
            if let Some(review) = &state.review {
                let (label, choices): (String, Vec<(u8, &str)>) = match review {
                    Review::Import(layout) => (format!("Import layout '{}'", layout.name), vec![(1, "Replace current"), (2, "Import as new")]),
                    Review::Export { destination, .. } => (format!("{} {}?", if destination.exists() { "Overwrite" } else { "Export to" }, destination.path().display()), vec![(1, "Export")]),
                };
                panel = panel.child(Label::new(label));
                for (choice, label) in choices.into_iter().chain([(0, "Cancel")]) {
                    let ticket = ticket.clone();
                    panel = panel.child(Button::new(SharedString::from(format!("layouts-review-{label}-{slot:?}"))).small().label(label)
                        .on_click(cx.listener(move |root, _, window, cx| root.finish_dashboard_layout_review(ticket.clone(), choice, window, cx))));
                }
            } else { panel = panel.child(Label::new("Layout file operation in progress…")); }
        }
        if let Some(message) = &state.message { panel = panel.child(Label::new(message.clone())); }
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn only_exact_owned_picker_departure_preserves_ticket() {
        assert!(picker_departure_current(true, true, true, true, true, true));
        for i in 0..6 {
            let mut checks = [true; 6]; checks[i] = false;
            assert!(!picker_departure_current(checks[0], checks[1], checks[2], checks[3], checks[4], checks[5]));
        }
    }

    #[::core::prelude::v1::test]
    fn replace_preserves_imported_contents_and_leaves_saved_baseline_dirty() {
        let baseline: Layout = serde_json::from_str(r#"{"name":"Current","notes":"old"}"#).unwrap();
        let imported: Layout = serde_json::from_str(r#"{"name":"Imported","notes":"new","created_at":"then","options":{"launch_missing":true}}"#).unwrap();
        let mut draft = Draft { id: Arc::new(()), path: PathBuf::new(), resolved: PathBuf::new(),
            value: baseline.clone(), baseline: baseline.clone(), revision: 4, fields: None, rename_text: "Current".into() };
        replace_imported_draft(&mut draft, imported);
        assert_eq!(draft.value.name, "Current"); assert_eq!(draft.value.notes, "new");
        assert_eq!(draft.value.created_at.as_deref(), Some("then")); assert!(draft.value.options.launch_missing);
        assert_eq!(draft.baseline, baseline); assert_eq!(draft.revision, 5); assert!(draft.dirty());
    }
}
