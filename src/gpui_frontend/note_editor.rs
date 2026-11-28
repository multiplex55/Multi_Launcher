//! Retained existing-note editor and checked canonical open/save.
#[path = "note_editor_find.rs"]
mod find;
use super::*;
use gpui_kit::EntityInputHandler;
use gpui_kit::component::text::{MarkdownExtensions, TextView, TextViewState};
use multi_launcher::notes_markdown::{MarkdownInlineFormat, PreparedMarkdownEdit, prepare_inline_format};
use multi_launcher::plugins::note::{self, CheckedNewNote, Note, QuickNoteDraft, QuickNoteWrite};
use multi_launcher::settings::{NoteSettings, NoteViewMode};
use std::collections::HashMap;

pub(super) const WAIT: &str = "Save or discard the Note Editor draft before closing.";
pub(super) const FLOATING_FACTORY_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 760.0,
    height: 620.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 460.0,
    height: 360.0,
};
pub(super) const FLOATING_MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 8192.0,
    height: 8192.0,
};

#[derive(Clone)]
pub(super) enum OpenOrigin {
    Search {
        generation: u64,
        index: usize,
        query: String,
        action: Action,
    },
    Omni {
        generation: u64,
        index: usize,
        query: String,
        action: Action,
    },
    Quick {
        mount: utility_mount::MountReceipt,
        version: u64,
        filter: String,
    },
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum Identity {
    Existing(String),
    NewDraft(String),
}

#[derive(Clone)]
struct Destination {
    note: Note,
    identity: Identity,
}

impl Destination {
    fn existing(note: Note) -> Self {
        let identity = existing_identity(&note);
        Self { note, identity }
    }
    fn resolved(prepared: &note::PreparedNewNote, result: CheckedNewNote) -> Self {
        match result {
            CheckedNewNote::Existing(note) => Self::existing(note),
            CheckedNewNote::Draft(note) => Self {
                note, identity: Identity::NewDraft(prepared.slug().to_owned()),
            },
        }
    }
}

#[derive(Clone)]
enum Decision { Close }
enum AfterSave {
    Stay,
    Close,
}

#[derive(Debug, PartialEq, Eq)]
enum ClosePolicy {
    Close,
    Save,
    Decide,
}
fn close_policy(dirty: bool, save_on_close: bool, confirm_discard: bool, is_new: bool) -> ClosePolicy {
    if save_on_close && (dirty || is_new) {
        ClosePolicy::Save
    } else if !dirty {
        ClosePolicy::Close
    } else if confirm_discard {
        ClosePolicy::Decide
    } else {
        ClosePolicy::Close
    }
}

fn preview_source(text: &str) -> &str {
    const LIMIT: usize = 128 * 1024;
    if text.len() <= LIMIT {
        return text;
    }
    let mut end = LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn preview_projection_current(rendered: &str, intended: &str) -> bool { rendered == intended }

fn preview_receipt_current(issued: u64, current: u64, issued_presentation: u64, current_presentation: u64, slug: &str, path: &std::path::Path, note: &Note) -> bool {
    issued == current && issued_presentation == current_presentation && note.slug == slug && note.path == path
}

fn same_note(left: &Note, right: &Note) -> bool {
    left.slug == right.slug && left.path == right.path
}

fn same_source(left: &Note, right: &Note) -> bool {
    same_note(left, right) && left.content == right.content
}

fn existing_identity(note: &Note) -> Identity {
    Identity::Existing(note.slug.clone())
}

fn same_identity(left: &Identity, right: &Identity) -> bool {
    left == right
}

fn identity_slug(identity: &Identity) -> &str {
    match identity {
        Identity::Existing(slug) | Identity::NewDraft(slug) => slug,
    }
}

fn promotion_receipt_for_save<'a>(
    identity: &Identity,
    saved_note: &'a Note,
    attempt: u64,
) -> Option<(&'a Note, u64)> {
    matches!(identity, Identity::NewDraft(_)).then_some((saved_note, attempt))
}

fn rekey_receipt_valid(
    from: &Identity,
    to: &Identity,
    receipt: Option<(&Note, u64)>,
) -> bool {
    if from == to {
        return receipt.is_none();
    }
    match (from, to, receipt) {
        (Identity::NewDraft(_), Identity::Existing(slug), Some((note, _))) => {
            note.slug == *slug
        }
        (Identity::Existing(_), Identity::NewDraft(_), None) => true,
        _ => false,
    }
}

#[cfg(test)]
fn rekey_window_identity<K: Copy>(
    keys: &mut HashMap<Identity, K>,
    from: &Identity,
    to: Identity,
) -> Option<K> {
    if from == &to {
        return keys.get(from).copied();
    }
    let key = keys.remove(from)?;
    keys.insert(to, key);
    Some(key)
}

#[cfg(test)]
fn same_destination(left: &Destination, right: &Destination) -> bool {
    same_identity(&left.identity, &right.identity)
        && same_source(&left.note, &right.note)
}

fn pending_draft_matches(identity: &Identity, pending: bool, slug: &str) -> bool {
    pending && matches!(identity, Identity::NewDraft(target) if target == slug)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SaveReservation {
    pub attempt: u64,
    pub slug: String,
    pub path: std::path::PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct EditorRegistryEntry {
    identity: Identity,
    save: Option<SaveReservation>,
}

pub(super) type SaveReservationRegistry = Arc<
    std::sync::Mutex<HashMap<floating_workspace::NoteEditorWindowId, EditorRegistryEntry>>,
>;

#[cfg(test)]
pub(super) fn save_registry_with_reservation_for_test(
    key: floating_workspace::NoteEditorWindowId,
    reservation: SaveReservation,
) -> SaveReservationRegistry {
    Arc::new(std::sync::Mutex::new(HashMap::from([(
        key,
        EditorRegistryEntry {
            identity: Identity::NewDraft("reservation-test-owner".into()),
            save: Some(reservation),
        },
    )])))
}

pub(super) fn reservation_blocks_note(
    registry: &SaveReservationRegistry,
    slug: &str,
    path: &std::path::Path,
) -> bool {
    registry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .values()
        .any(|entry| {
            entry.save.as_ref().is_some_and(|reservation| {
                reservation.slug == slug && reservation.path == path
            })
        })
}

fn reserve_save_destination(
    registry: &SaveReservationRegistry,
    key: floating_workspace::NoteEditorWindowId,
    reservation: SaveReservation,
) -> anyhow::Result<()> {
    let mut entries = registry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    anyhow::ensure!(
        entries.get(&key).is_some_and(|entry| {
            matches!(&entry.identity, Identity::NewDraft(_))
        }),
        "The new note editor no longer owns its draft identity"
    );
    let slug = reservation.slug.as_str();
    let another_owner = entries.iter().any(|(other_key, entry)| {
        *other_key != key
            && (identity_slug(&entry.identity) == slug
                || entry.save.as_ref().is_some_and(|save| save.slug.as_str() == slug))
    });
    anyhow::ensure!(
        !another_owner,
        "Another Note Editor already owns or reserves the canonical slug '{slug}'"
    );
    let Some(entry) = entries.get_mut(&key) else {
        anyhow::bail!("The new note editor no longer owns its draft identity");
    };
    entry.save = Some(reservation);
    Ok(())
}

fn clear_save_reservation(
    registry: &SaveReservationRegistry,
    key: floating_workspace::NoteEditorWindowId,
    attempt: u64,
) -> bool {
    let mut registry = registry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(entry) = registry.get_mut(&key)
        && entry.save.as_ref().is_some_and(|reservation| reservation.attempt == attempt)
    {
        entry.save = None;
        true
    } else {
        false
    }
}

fn canonical_source_conflicts(
    current_identity: &Identity,
    current: &Note,
    incoming_identity: &Identity,
    incoming: &Note,
) -> bool {
    matches!(
        (current_identity, incoming_identity),
        (Identity::Existing(left), Identity::Existing(right)) if left == right
    ) && current.path != incoming.path
}

fn canonical_content_changed(
    current_identity: &Identity,
    current: &Note,
    incoming_identity: &Identity,
    incoming: &Note,
) -> bool {
    matches!(
        (current_identity, incoming_identity),
        (Identity::Existing(left), Identity::Existing(right)) if left == right
    ) && current.path == incoming.path
        && current.content != incoming.content
}

fn editor_blocks_close(
    open: bool,
    mount_current: bool,
    pending: bool,
    has_decision: bool,
    dirty: bool,
    save_on_close: bool,
    is_new: bool,
) -> bool {
    open
        && mount_current
        && (pending || has_decision || dirty || (save_on_close && is_new))
}

fn open_attempt_current(epoch: &AtomicU64, attempt: u64) -> bool {
    epoch.load(Ordering::Acquire) == attempt
}

fn decision_receipt_current(epoch: &AtomicU64, revision: u64, mount: &utility_mount::MountReceipt) -> bool {
    epoch.load(Ordering::Acquire) == revision && mount.is_current()
}
fn issued_receipt_current(lease: &AtomicBool, issued_revision: u64, current_revision: u64) -> bool {
    lease.load(Ordering::Acquire) && issued_revision == current_revision
}

fn inline_selection_edit(source: &str, selection: std::ops::Range<usize>, format: MarkdownInlineFormat) -> Result<Option<(PreparedMarkdownEdit, std::ops::Range<usize>)>, multi_launcher::notes_markdown::MarkdownEditError> {
    if selection.is_empty() { return Ok(None); }
    let delimiter = match &format { MarkdownInlineFormat::Strong => 2, MarkdownInlineFormat::Emphasis => 1, _ => return Ok(None) };
    let edit = prepare_inline_format(source, selection.clone(), format)?;
    let inner = (selection.start + delimiter)..(selection.end + delimiter);
    Ok(Some((edit, inner)))
}

pub(super) struct NoteEditor {
    pub(super) open: bool,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    floating_key: floating_workspace::FloatingWindowKey,
    floating_mount: floating_workspace::MountIdentity,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    save_reservations: SaveReservationRegistry,
    save_attempt: u64,
    body: Entity<TextareaState>,
    find: find::FindOwner,
    preview: Entity<TextViewState>,
    preview_projection: Arc<str>,
    preview_ready: bool,
    _preview_observer: Subscription,
    link_revision: Arc<AtomicU64>,
    _subscription: Subscription,
    notes_wake: Arc<HashWakeSignal>,
    note: Note,
    identity: Identity,
    baseline: String,
    mode: NoteViewMode,
    presentation_epoch: u64,
    settings: NoteSettings,
    save_on_close: bool,
    confirm_discard: bool,
    pending: bool,
    decision: Option<Decision>,
    decision_epoch: Arc<AtomicU64>,
    focus_guard: Option<Subscription>,
    activation_guard: Option<Subscription>,
    message: Option<String>,
}

#[derive(Default)]
pub(super) struct Owner {
    editors: HashMap<Identity, Entity<NoteEditor>>,
    window_keys: HashMap<Identity, floating_workspace::NoteEditorWindowId>,
    save_reservations: SaveReservationRegistry,
    next_window_id: u64,
    next_mount_generation: u64,
}

impl Owner {
    fn editor(&self, identity: &Identity) -> Option<Entity<NoteEditor>> {
        self.editors.get(identity).cloned()
    }

    fn editor_for_destination(
        &self,
        destination: &Destination,
        cx: &App,
    ) -> Option<Entity<NoteEditor>> {
        if let Identity::Existing(slug) = &destination.identity {
            if let Some(editor) = self.editors.values().find(|editor| {
                editor
                    .read(cx)
                    .save_reservation()
                    .is_some_and(|reservation| reservation.slug == *slug)
            }) {
                return Some(editor.clone());
            }
        }
        if let Some(editor) = self.editor(&destination.identity) {
            return Some(editor);
        }
        if let Identity::Existing(slug) = &destination.identity {
            return self.editor(&Identity::NewDraft(slug.clone()));
        }
        None
    }

    fn insert(&mut self, identity: Identity, editor: Entity<NoteEditor>) {
        self.editors.insert(identity, editor);
    }

    pub(super) fn editor_by_window_key(
        &self,
        key: floating_workspace::FloatingWindowKey,
        cx: &App,
    ) -> Option<Entity<NoteEditor>> {
        self.editors
            .values()
            .find(|editor| editor.read(cx).floating_key == key)
            .cloned()
    }

    fn editor_by_entity_id(&self, id: gpui::EntityId) -> Option<Entity<NoteEditor>> {
        self.editors
            .values()
            .find(|editor| editor.entity_id() == id)
            .cloned()
    }

    pub(super) fn floating_views(
        &self,
        cx: &App,
    ) -> Vec<(floating_workspace::FloatingWindowKey, Entity<NoteEditor>)> {
        self.editors
            .values()
            .filter_map(|editor| {
                let view = editor.read(cx);
                view.open
                    .then_some((view.floating_key, editor.clone()))
            })
            .collect()
    }

    fn allocate_window_key(
        &mut self,
        identity: &Identity,
    ) -> floating_workspace::FloatingWindowKey {
        let id = *self.window_keys.entry(identity.clone()).or_insert_with(|| {
            self.next_window_id = self.next_window_id.wrapping_add(1).max(1);
            floating_workspace::NoteEditorWindowId(self.next_window_id)
        });
        floating_workspace::FloatingWindowKey::NoteEditor(id)
    }

    fn release_unmounted_window_key(
        &mut self,
        identity: &Identity,
        key: floating_workspace::NoteEditorWindowId,
    ) {
        if self.window_keys.get(identity) == Some(&key) {
            self.window_keys.remove(identity);
        }
    }

    fn register_identity(
        &self,
        key: floating_workspace::NoteEditorWindowId,
        identity: Identity,
    ) -> Result<(), floating_workspace::NoteEditorWindowId> {
        let mut entries = self
            .save_reservations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if entries.contains_key(&key) {
            return Err(key);
        }
        let target_slug = identity_slug(&identity);
        if let Some((owner, _)) = entries.iter().find(|(owner, entry)| {
            if **owner == key {
                return false;
            }
            identity_slug(&entry.identity) == target_slug
                || entry.save.as_ref().is_some_and(|save| save.slug.as_str() == target_slug)
        }) {
            return Err(*owner);
        }
        entries.insert(
            key,
            EditorRegistryEntry {
                identity,
                save: None,
            },
        );
        Ok(())
    }

    fn allocate_mount(&mut self) -> floating_workspace::MountIdentity {
        self.next_mount_generation = self.next_mount_generation.wrapping_add(1).max(1);
        floating_workspace::MountIdentity {
            generation: self.next_mount_generation,
            session_epoch: 0,
        }
    }

    fn remove_entity(&mut self, id: gpui::EntityId) -> Option<Identity> {
        let identity = self
            .editors
            .iter()
            .find_map(|(identity, editor)| (editor.entity_id() == id).then(|| identity.clone()))?;
        self.editors.remove(&identity);
        if let Some(window_key) = self.window_keys.remove(&identity) {
            self.save_reservations
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&window_key);
        }
        Some(identity)
    }

    fn rekey(
        &mut self,
        id: gpui::EntityId,
        from: &Identity,
        to: Identity,
        saved_note: Option<(&Note, u64)>,
    ) -> bool {
        if self.editors.get(&to).is_some_and(|editor| editor.entity_id() != id) {
            return false;
        }
        let Some(editor) = self.editors.get(from).filter(|editor| editor.entity_id() == id).cloned() else {
            return false;
        };
        let Some(key) = self.window_keys.get(from).copied() else {
            return false;
        };
        if self.window_keys.get(&to).is_some_and(|other| *other != key) {
            return false;
        }
        let mut entries = self
            .save_reservations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = entries.get(&key) else {
            return false;
        };
        if &entry.identity != from {
            return false;
        }
        if !rekey_receipt_valid(from, &to, saved_note) {
            return false;
        }
        if from == &to {
            return true;
        }
        match (saved_note, &to) {
            (Some((note, attempt)), Identity::Existing(slug)) => {
                if note.slug != *slug
                    || !entry.save.as_ref().is_some_and(|save| {
                        save.attempt == attempt && save.slug == note.slug && save.path == note.path
                    })
                    || entries.iter().any(|(other_key, other)| {
                        *other_key != key
                            && (identity_slug(&other.identity) == slug.as_str()
                                || other
                                    .save
                                    .as_ref()
                                    .is_some_and(|save| save.slug.as_str() == slug.as_str()))
                    })
                {
                    return false;
                }
            }
            (None, Identity::NewDraft(_)) => {}
            _ => return false,
        }
        let Some(entry) = entries.get_mut(&key) else {
            return false;
        };
        entry.identity = to.clone();
        entry.save = None;
        drop(entries);

        self.window_keys.remove(from);
        self.window_keys.insert(to.clone(), key);
        self.editors.remove(from);
        self.editors.insert(to, editor);
        true
    }

    fn can_rekey(&self, id: gpui::EntityId, from: &Identity, to: &Identity) -> bool {
        self.editors.get(from).is_some_and(|editor| editor.entity_id() == id)
            && self.editors.get(to).is_none_or(|editor| editor.entity_id() == id)
    }

    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        self.editors.values().any(|editor| editor.read(cx).blocks_close(cx))
    }

    pub(super) fn owned_removal_slugs(&self, cx: &App) -> Vec<String> {
        self.editors
            .values()
            .filter_map(|editor| editor.read(cx).removal_target_slug().map(str::to_owned))
            .collect()
    }

    pub(super) fn reservation_blocks_note(&self, note: &Note) -> bool {
        reservation_blocks_note(&self.save_reservations, &note.slug, &note.path)
    }

    pub(super) fn save_reservation_registry(&self) -> SaveReservationRegistry {
        self.save_reservations.clone()
    }

    pub(super) fn focused_editor(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<NoteEditor>> {
        self.editors
            .values()
            .find(|editor| editor.read(cx).owns_focus(window, cx))
            .cloned()
    }
}

impl NoteEditor {
    pub(super) fn floating_key(&self) -> floating_workspace::FloatingWindowKey {
        self.floating_key
    }

    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        self.floating_mount
    }

    fn save_reservation(&self) -> Option<SaveReservation> {
        let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else {
            return None;
        };
        self.save_reservations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            .and_then(|entry| entry.save.clone())
    }

    fn clear_save_reservation(&self, attempt: u64) -> bool {
        let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else {
            return false;
        };
        clear_save_reservation(&self.save_reservations, key, attempt)
    }

    fn save_reservation_matches(&self, attempt: u64, note: &Note) -> bool {
        self.save_reservation().is_some_and(|reservation| {
            reservation.attempt == attempt
                && reservation.slug == note.slug
                && reservation.path == note.path
        })
    }

    pub(super) fn title(&self) -> String {
        format!("Note: {}", self.note.title)
    }

    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.owns_focus(window, cx)
    }

    fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window)
    }

    pub(super) fn resize_focus_handle(&self) -> FocusHandle {
        self.resize_focus.clone()
    }

    pub(super) fn focus_resize_handle(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize_focus.focus(window, cx);
    }

    pub(super) fn resize_handle_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }

    pub(super) fn ensure_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    fn format_selection(&mut self, format: MarkdownInlineFormat, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split) || self.pending || self.decision.is_some() || !self.current(window, cx) { return; }
        let mut failure = None;
        self.body.update(cx, |body, cx| {
            if body.marked_text_range(window, cx).is_some() { return; }
            let source = body.value().to_string();
            let selection = body.selected_range();
            let reversed = body.is_selection_reversed();
            match inline_selection_edit(&source, selection, format) {
                Ok(Some((edit, inner))) => {
                    if edit.expected_source() != body.value().as_str() { return; }
                    body.set_selected_range_with_direction(edit.range(), reversed, cx);
                    body.replace(edit.replacement().to_owned(), window, cx);
                    body.set_selected_range_with_direction(inner, reversed, cx);
                    body.focus_handle(cx).focus(window, cx);
                }
                Ok(None) => {}
                Err(error) => failure = Some(error.to_string()),
            }
        });
        if let Some(error) = failure { self.message = Some(error); cx.notify(); }
    }
    pub(super) fn focus_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split) {
            self.body.focus_handle(cx).focus(window, cx);
        } else if self.settings.rich_preview_enabled() {
            self.preview
                .read(cx)
                .focus_handle()
                .clone()
                .focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
    }
    fn new(
        destination: Destination,
        settings: NoteSettings,
        save_on_close: bool,
        confirm_discard: bool,
        root: WeakEntity<RootWindow>,
        native: Option<NativeWindow>,
        visibility: RootVisibility,
        admission: Arc<RestartAdmission>,
        floating_key: floating_workspace::FloatingWindowKey,
        floating_mount: floating_workspace::MountIdentity,
        save_reservations: SaveReservationRegistry,
        notes_wake: Arc<HashWakeSignal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Destination { note, identity, .. } = destination;
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(8, 24));
        body.update(cx, |body, cx| {
            body.set_value(note.content.clone(), window, cx)
        });
        let initial_preview = multi_launcher::notes_markdown::links::project_wiki_links(preview_source(&note.content), &note.slug);
        let preview = cx.new(|cx| TextViewState::markdown(&initial_preview, cx));
        let preview_projection: Arc<str> = initial_preview.into();
        let preview_ready = preview_projection_current(preview.read(cx).rendered_text().source(), &preview_projection);
        let preview_observer = cx.observe(&preview, |view: &mut Self, preview, cx| {
            let ready = preview_projection_current(preview.read(cx).rendered_text().source(), &view.preview_projection);
            if ready != view.preview_ready { view.preview_ready = ready; cx.notify(); }
        });
        let link_revision = Arc::new(AtomicU64::new(0));
        let subscription = cx.subscribe(&body, |view: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.find.model.content_changed();
                view.link_revision.fetch_add(1, Ordering::AcqRel);
                let content = view.body.read(cx).value().to_string();
                let slug = view.note.slug.clone();
                let projected = multi_launcher::notes_markdown::links::project_wiki_links(preview_source(&content), &slug);
                view.preview.update(cx, |preview, cx| {
                    preview.set_text(&projected, cx)
                });
                view.preview_projection = projected.into();
                view.preview_ready = preview_projection_current(view.preview.read(cx).rendered_text().source(), &view.preview_projection);
                cx.notify();
            }
        });
        let find = find::FindOwner::new(window, cx);
        let baseline = note.content.clone();
        let mode = settings.effective_default_view_mode();
        Self {
            open: true,
            root,
            host: window.window_handle(),
            native,
            visibility,
            admission,
            floating_key,
            floating_mount,
            owner,
            mount,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            save_reservations,
            save_attempt: 0,
            body,
            find,
            preview,
            preview_projection,
            preview_ready,
            _preview_observer: preview_observer,
            link_revision,
            _subscription: subscription,
            notes_wake,
            note,
            identity,
            baseline,
            mode,
            presentation_epoch: 1,
            settings,
            save_on_close,
            confirm_discard,
            pending: false,
            decision: None,
            decision_epoch: Arc::new(AtomicU64::new(0)),
            focus_guard: None,
            activation_guard: None,
            message: None,
        }
    }
    fn dirty(&self, cx: &App) -> bool {
        self.body.read(cx).value().as_str() != self.baseline
    }
    fn set_decision(&mut self, decision: Option<Decision>) -> u64 {
        let revision = self.decision_epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.decision = decision;
        revision
    }
    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        editor_blocks_close(
            self.open,
            self.mount.is_current(),
            self.pending,
            self.decision.is_some(),
            self.dirty(cx),
            self.save_on_close,
            matches!(&self.identity, Identity::NewDraft(_)),
        )
    }
    fn removal_target_slug(&self) -> Option<&str> {
        (self.open && self.mount.is_current()).then(|| match &self.identity {
            Identity::Existing(current) => current.as_str(),
            Identity::NewDraft(target) => target.as_str(),
        })
    }
    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        if !self.owns_focus(window, cx) || !self.current(window, cx) {
            return false;
        }
        if !held {
            if self.decision.is_some() && !self.pending {
                self.set_decision(None);
                cx.notify();
            } else if self.find.model.is_open() && !self.pending {
                if self.find_composing(window, cx) { return false; }
                self.close_find(window, cx);
            } else {
                self.request_close(window, cx);
            }
        }
        true
    }
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open
            && self.mount.is_current()
            && !self.admission.is_fenced()
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.native.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &self.visibility,
                        self.visibility.request_revision.load(Ordering::Acquire),
                        Some(native),
                        false,
                    )
            })
            && self.root.upgrade().is_some_and(|root| {
                root.read(cx)
                    .external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }
    fn open_preview_link(&mut self, href: &str, revision: u64, presentation: u64, source_slug: &str, source_path: &std::path::Path, mount: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.decision.is_some() || !self.current(window, cx)
            || !matches!(self.mode, NoteViewMode::Preview | NoteViewMode::Split) || !self.settings.rich_preview_enabled()
            || !mount.is_current() || !mount.matches(&self.mount)
            || !preview_receipt_current(revision, self.link_revision.load(Ordering::Acquire), presentation, self.presentation_epoch, source_slug, source_path, &self.note) { return; }
        if !preview_projection_current(self.preview.read(cx).rendered_text().source(), &self.preview_projection)
            || self.body.update(cx, |body, cx| body.marked_text_range(window, cx).is_some()) { return; }
        let Ok(url) = url::Url::parse(href) else { return; };
        let Some(slug) = multi_launcher::notes_markdown::links::note_url_slug(&url).filter(|slug| !slug.is_empty()).map(str::to_owned) else { return; };
        if slug == self.note.slug { return; }
        let Some(native) = self.native else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let revoked = lease.clone();
        let guard = cx.on_blur(&focus, window, move |_, _, _| { revoked.store(false, Ordering::Release); });
        let attempt = self.link_revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let epoch = self.link_revision.clone();
        let worker_epoch = epoch.clone();
        let receipt = mount.clone();
        let worker_receipt = receipt.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let host_revision = visibility.request_revision.load(Ordering::Acquire);
        let worker_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || worker_lease.load(Ordering::Acquire) && worker_epoch.load(Ordering::Acquire) == attempt
                && worker_receipt.is_current() && !admission.is_fenced()
                && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&visibility, host_revision, Some(native), false);
            if !current() { return None; }
            let version = note::note_version();
            let loaded = note::read_note_exact_if(&slug, None, || current() && note::note_version() == version).ok()??;
            (current() && note::note_version() == version).then_some((version, loaded))
        });
        let host = self.host;
        let root = self.root.clone();
        let source_slug = source_slug.to_owned();
        let source_path = source_path.to_owned();
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _permit = permit;
            let _guard = guard;
            let _ = host.update(cx, |_, window, cx| {
                let source_is_current = weak.update(cx, |view, cx| {
                    if !lease.load(Ordering::Acquire) || epoch.load(Ordering::Acquire) != attempt
                        || !receipt.is_current() || !receipt.matches(&view.mount)
                        || !preview_receipt_current(attempt, epoch.load(Ordering::Acquire), presentation, view.presentation_epoch, &source_slug, &source_path, &view.note)
                        || !focus.is_focused(window) || !view.current(window, cx)
                        || view.pending || view.decision.is_some()
                        || view.visibility.request_revision.load(Ordering::Acquire) != host_revision { return false; }
                    preview_projection_current(view.preview.read(cx).rendered_text().source(), &view.preview_projection)
                        && !view.body.update(cx, |body, cx| body.marked_text_range(window, cx).is_some())
                }).unwrap_or(false);
                if !source_is_current { return; }
                match result {
                    Some((version, note)) if note::note_version() == version => {
                        let _ = root.update(cx, |root, cx| {
                            if root.native_window == Some(native)
                                && current_foreground_identity() == Some(native.identity)
                                && json_utility::native_host_current(&root.root_visibility, host_revision, Some(native), false)
                                && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                            {
                                root.mount_note_destination(Destination::existing(note), native, window, cx);
                            }
                        });
                    }
                    _ => {
                        let _ = weak.update(cx, |view, cx| {
                            view.message = Some("That note link is missing, ambiguous, or changed. Refresh and try again.".into());
                            cx.notify();
                        });
                    }
                }
            });
        }).detach();
        cx.notify();
    }
    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || self.pending {
            return;
        }
        match close_policy(self.dirty(cx), self.save_on_close, self.confirm_discard, matches!(&self.identity, Identity::NewDraft(_))) {
            ClosePolicy::Close => self.retire(window, cx),
            ClosePolicy::Save => self.save(AfterSave::Close, window, cx),
            ClosePolicy::Decide => {
                self.set_decision(Some(Decision::Close));
                cx.notify();
            }
        }
    }
    fn retire(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owns = self.owns_focus(window, cx);
        let root = self.root.clone();
        let entity = cx.entity_id();
        let key = self.floating_key;
        let native = self.native;
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        self.open = false;
        self.owner.retire();
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        self.set_decision(None);
        self.baseline = self.note.content.clone();
        self.body.update(cx, |body, cx| {
            body.set_value(self.baseline.clone(), window, cx)
        });
        let _ = root.update(cx, |root, cx| {
            root.note_editors.remove_entity(entity);
            root.floating_workspace.retire(key);
            if !owns {
                cx.notify();
                return;
            }
            let current = root.root_window.is_some_and(|host| {
                host.window_id() == window.window_handle().window_id()
            }) && native.is_some_and(|native| {
                root.native_window == Some(native)
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &root.root_visibility,
                        revision,
                        Some(native),
                        false,
                    )
            }) && window.is_window_active()
                && !window.has_active_dialog(cx)
                && root.action_sheet.is_none()
                && root.context_favorite_popup.is_none()
                && !context_stack_has_primary(&window.context_stack(), "PopupMenu");
            if current {
                match root.floating_workspace.focused_window() {
                    Some(key @ floating_workspace::FloatingWindowKey::NoteEditor(_)) => {
                        if let Some(view) = root.note_editors.editor_by_window_key(key, cx) {
                            view.update(cx, |view, cx| view.focus_content(window, cx));
                        }
                    }
                    Some(floating_workspace::FloatingWindowKey::HashGenerator) => {
                        if let Some(view) = root.hash_window.view().cloned() {
                            view.update(cx, |tool, cx| tool.focus_handle.focus(window, cx));
                        }
                    }
                    None => {
                        root.query.focus_handle(cx).focus(window, cx);
                        root.root_scroll.scroll_to_top_of_item(ROOT_SCROLL_SEARCH_ITEM);
                    }
                }
            }
            cx.notify();
        });
        cx.notify();
    }
    fn save(&mut self, after: AfterSave, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.current(window, cx) {
            return;
        }
        let floating_workspace::FloatingWindowKey::NoteEditor(reservation_key) = self.floating_key else {
            return;
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.focus_content(window, cx);
        let issuing_focus = if matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split) {
            self.body.focus_handle(cx)
        } else if self.settings.rich_preview_enabled() {
            self.preview.read(cx).focus_handle().clone()
        } else {
            self.focus.clone()
        };
        self.pending = true;
        self.body.update(cx, |body, cx| body.set_readonly(true, cx));
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release)
        }));
        let active = lease.clone();
        self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                active.store(false, Ordering::Release);
            }
        }));
        let completion_lease = lease.clone();
        let original = self.note.clone();
        let is_new = matches!(&self.identity, Identity::NewDraft(_));
        self.save_attempt = self.save_attempt.wrapping_add(1).max(1);
        let save_attempt = self.save_attempt;
        let reservation_registry = self.save_reservations.clone();
        let worker_reservation_registry = reservation_registry.clone();
        let content = self.body.read(cx).value().to_string();
        let saved_input = content.clone();
        let receipt = self.mount.clone();
        let worker_receipt = receipt.clone();
        let admission = self.admission.clone();
        let visibility = self.visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let native = self.native;
        let task = cx.background_executor().spawn(async move {
            let current = || {
                    worker_receipt.is_current()
                        && !admission.is_fenced()
                        && lease.load(Ordering::Acquire)
                        && json_utility::native_host_current(&visibility, revision, native, false)
                        && native.is_some_and(|native| {
                            current_foreground_identity() == Some(native.identity)
                        })
                };
            let result = if is_new {
                note::write_plain_new_note_if_with_reservation(
                    &original,
                    &content,
                    current,
                    |slug, path| {
                        reserve_save_destination(
                            &worker_reservation_registry,
                            reservation_key,
                            SaveReservation {
                                attempt: save_attempt,
                                slug: slug.to_owned(),
                                path: path.to_owned(),
                            },
                        )
                    },
                )
            } else {
                note::write_quick_note_if(QuickNoteDraft::Editor { original: &original, content: &content }, current)
            };
            (permit, result)
        });
        let host = self.host;
        let root = self.root.clone();
        let editor_id = cx.entity_id();
        let old_identity = self.identity.clone();
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let saved = match result {
                Ok(QuickNoteWrite::Published(note)) => Some((note, None)),
                Ok(QuickNoteWrite::Committed { note, cache_error }) => Some((
                    note,
                    Some(format!("Saved, but the notes list could not refresh: {cache_error:#}")),
                )),
                Err(error) => {
                    let _ = root.update(cx, |root, cx| {
                        if let Some(editor) = root.note_editors.editor_by_entity_id(editor_id) {
                            editor.update(cx, |view, cx| {
                                if receipt.is_current() && receipt.matches(&view.mount) {
                                    view.clear_save_reservation(save_attempt);
                                    view.pending = false;
                                    view.focus_guard = None;
                                    view.activation_guard = None;
                                    view.body.update(cx, |body, cx| body.set_readonly(false, cx));
                                    view.message = Some(format!("Could not save note: {error:#}"));
                                    cx.notify();
                                }
                            });
                        }
                    });
                    None
                }
            };
            let accepted = if let Some((saved_note, save_message)) = saved {
                root.update(cx, |root, cx| {
                    let Some(editor) = root.note_editors.editor_by_entity_id(editor_id) else {
                        return false;
                    };
                    if !editor.read(cx).open
                        || !receipt.is_current()
                        || !receipt.matches(&editor.read(cx).mount)
                    {
                        return false;
                    }
                    let new_identity = existing_identity(&saved_note);
                    if matches!(&old_identity, Identity::NewDraft(_))
                        && !editor
                            .read(cx)
                            .save_reservation_matches(save_attempt, &saved_note)
                    {
                        editor.update(cx, |view, cx| {
                            view.clear_save_reservation(save_attempt);
                            view.pending = false;
                            view.focus_guard = None;
                            view.activation_guard = None;
                            view.body.update(cx, |body, cx| body.set_readonly(false, cx));
                            view.message = Some("The note was saved, but its checked destination reservation no longer matches this editor. The draft was preserved; refresh Notes before reopening.".into());
                            cx.notify();
                        });
                        return false;
                    }
                    if !root.note_editors.can_rekey(editor_id, &old_identity, &new_identity) {
                        editor.update(cx, |view, cx| {
                            view.clear_save_reservation(save_attempt);
                            view.pending = false;
                            view.focus_guard = None;
                            view.activation_guard = None;
                            view.body.update(cx, |body, cx| body.set_readonly(false, cx));
                            view.message = Some("The note was saved, but another editor owns this slug from a different file. Its draft was preserved; resolve the source conflict before reopening.".into());
                            cx.notify();
                        });
                        return false;
                    }
                    let promotion_receipt = promotion_receipt_for_save(
                        &old_identity,
                        &saved_note,
                        save_attempt,
                    );
                    if !root.note_editors.rekey(
                        editor_id,
                        &old_identity,
                        new_identity.clone(),
                        promotion_receipt,
                    ) {
                        editor.update(cx, |view, cx| {
                            view.clear_save_reservation(save_attempt);
                            view.pending = false;
                            view.focus_guard = None;
                            view.activation_guard = None;
                            view.body.update(cx, |body, cx| body.set_readonly(false, cx));
                            view.message = Some("The note was saved, but its editor identity could not be promoted. The draft was preserved; refresh Notes before reopening.".into());
                            cx.notify();
                        });
                        return false;
                    }
                    let accepted = editor.update(cx, |view, cx| {
                        if !receipt.is_current() || !receipt.matches(&view.mount) {
                            return false;
                        }
                        view.pending = false;
                        view.focus_guard = None;
                        view.activation_guard = None;
                        view.body.update(cx, |body, cx| body.set_readonly(false, cx));
                        view.message = save_message;
                        view.notes_wake.notify();
                        if !same_identity(&view.identity, &new_identity) {
                            view.presentation_epoch = view.presentation_epoch.wrapping_add(1).max(1);
                        }
                        view.baseline = saved_input;
                        view.note = saved_note;
                        view.identity = new_identity.clone();
                        view.link_revision.fetch_add(1, Ordering::AcqRel);
                        let projected = multi_launcher::notes_markdown::links::project_wiki_links(preview_source(view.body.read(cx).value().as_str()), &view.note.slug);
                        view.preview.update(cx, |preview, cx| preview.set_text(&projected, cx));
                        view.preview_projection = projected.into();
                        view.preview_ready = preview_projection_current(view.preview.read(cx).rendered_text().source(), &view.preview_projection);
                        cx.notify();
                        true
                    });
                    if !accepted {
                        root.note_editors.rekey(
                            editor_id,
                            &new_identity,
                            old_identity.clone(),
                            None,
                        );
                    }
                    accepted
                }).unwrap_or(false)
            } else {
                false
            };
            if !accepted {
                clear_save_reservation(&reservation_registry, reservation_key, save_attempt);
            }
            if accepted {
                let _ = host.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if !receipt.is_current()
                            || !receipt.matches(&view.mount)
                            || !issued_receipt_current(&completion_lease, revision, view.visibility.request_revision.load(Ordering::Acquire))
                            || !json_utility::native_host_current(&view.visibility, revision, view.native, false)
                            || !view.current(window, cx)
                            || !issuing_focus.is_focused(window)
                        {
                            return;
                        }
                        match after {
                            AfterSave::Stay => view.focus_content(window, cx),
                            AfterSave::Close => view.retire(window, cx),
                        }
                        cx.notify();
                    });
                });
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }
}

impl Render for NoteEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let floating_suffix = match self.floating_key {
            floating_workspace::FloatingWindowKey::NoteEditor(id) => id.0,
            floating_workspace::FloatingWindowKey::HashGenerator => 0,
        };
        let mut panel = div()
            .id(SharedString::from(format!("note-editor-pane-{floating_suffix}")))
            .key_context("NoteEditorPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .h_full()
            .flex_1()
            .min_h(px(0.0))
            .p_3()
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Search, window, cx| {
                if view.open_find(window, cx) { cx.stop_propagation(); }
            }))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if view.find_enter(event, window, cx) { window.prevent_default(); cx.stop_propagation(); }
            }))
            .capture_action(
                cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if view.owns_focus(window, cx) {
                        let root = view.root.clone();
                        let latched = root
                            .update(cx, |root, _| {
                                let was = root.pane_escape_latched;
                                root.pane_escape_latched = true;
                                was
                            })
                            .unwrap_or(true);
                        if latched || view.handle_escape(window, cx, false) {
                            cx.stop_propagation();
                        }
                    }
                }),
            );
        let mut modes = div().flex().gap_2();
        for (label, mode) in [
            ("Edit", NoteViewMode::Edit),
            ("Render", NoteViewMode::Preview),
            ("Split", NoteViewMode::Split),
        ] {
            if mode == NoteViewMode::Split && !self.settings.can_use_split() {
                continue;
            }
            modes = modes.child(
                Button::new(SharedString::from(format!("note-mode-{label}")))
                    .label(label)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.current(window, cx) && !view.pending && view.decision.is_none() {
                            if view.mode != mode {
                                view.presentation_epoch = view.presentation_epoch.wrapping_add(1).max(1);
                                if mode == NoteViewMode::Preview { view.suspend_find(cx); }
                            }
                            view.mode = mode;
                            view.focus_content(window, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        panel = panel.child(modes);
        if matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split) {
            let mut tools = div().flex().gap_2();
            for (label, format) in [("Bold Selection", MarkdownInlineFormat::Strong), ("Italic Selection", MarkdownInlineFormat::Emphasis)] {
                let receipt = self.mount.clone();
                let mode = self.mode;
                let presentation_epoch = self.presentation_epoch;
                tools = tools.child(Button::new(SharedString::from(format!("note-format-{label}-{presentation_epoch}")))
                    .label(label)
                    .disabled(self.pending || self.decision.is_some())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if receipt.is_current() && receipt.matches(&view.mount) && view.presentation_epoch == presentation_epoch && view.mode == mode {
                            view.format_selection(format.clone(), window, cx);
                        }
                    })));
            }
            let receipt = self.mount.clone();
            let epoch = self.presentation_epoch;
            tools = tools.child(Button::new(SharedString::from(format!("note-open-find-{epoch}")))
                .label("Find").disabled(self.pending || self.decision.is_some())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if receipt.is_current() && receipt.matches(&view.mount) && view.presentation_epoch == epoch { view.open_find(window, cx); }
                })));
            panel = panel.child(tools);
        }
        if let Some(find) = self.find_panel(cx) { panel = panel.child(find); }
        let mut content = div().flex().flex_1().min_h(px(0.0)).min_w(px(0.0)).gap_2().w_full();
        if matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split) {
            content = content.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(Textarea::new(&self.body).readonly(self.pending).aria_label("Note Markdown")),
            );
        }
        if matches!(self.mode, NoteViewMode::Preview | NoteViewMode::Split) {
            if self.settings.rich_preview_enabled() {
                let weak = cx.entity().downgrade();
                let render_ready = preview_projection_current(self.preview.read(cx).rendered_text().source(), &self.preview_projection);
                let render_revision = self.link_revision.load(Ordering::Acquire);
                let render_presentation = self.presentation_epoch;
                let render_slug = self.note.slug.clone();
                let render_path = self.note.path.clone();
                let render_mount = self.mount.clone();
                let text = TextView::new(&self.preview)
                    .selectable(true)
                    .markdown_extensions(MarkdownExtensions::default().raw_html(false))
                    .on_link_click(move |href, event, window, cx| {
                        let allowed = match event {
                            ClickEvent::Mouse(click) => matches!(click.up.button, MouseButton::Left | MouseButton::Middle),
                            ClickEvent::Keyboard(_) => true,
                            ClickEvent::Touch(click) => !click.long_press,
                        };
                        if !allowed || !render_ready { return; }
                        let href = href.to_string();
                        let _ = weak.update(cx, |view, cx| view.open_preview_link(&href, render_revision, render_presentation, &render_slug, &render_path, &render_mount, window, cx));
                    })
                    .image_source(|_| gpui_kit::ImageSource::Custom(Arc::new(|_, _| None)));
                content = content.child(
                    div()
                        .id(SharedString::from(format!("note-render-scroll-{floating_suffix}")))
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(400.0))
                        .overflow_y_scroll()
                        .child(text),
                );
            } else {
                content = content.child(
                    div()
                        .id(SharedString::from(format!("note-plain-scroll-{floating_suffix}")))
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(400.0))
                        .overflow_y_scroll()
                        .child(Label::new(
                            preview_source(self.body.read(cx).value().as_str()).to_owned(),
                        )),
                );
            }
        }
        panel = panel.child(content);
        if self.body.read(cx).value().len() > 128 * 1024 {
            panel = panel.child(Label::new("Preview shows the beginning of this note."));
        }
        if let Some(message) = &self.message {
            panel = panel.child(Label::new(message.clone()));
        }
        if self.decision.is_some() {
            let decision_revision = self.decision_epoch.load(Ordering::Acquire);
            let save_receipt = self.mount.clone();
            let discard_receipt = self.mount.clone();
            let keep_receipt = self.mount.clone();
            panel = panel
                .child(Label::new("Save changes before continuing?"))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("note-decision-save")
                                .label("Save")
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if !decision_receipt_current(&view.decision_epoch, decision_revision, &save_receipt) || !save_receipt.matches(&view.mount) || !view.current(window, cx) {
                                        return;
                                    }
                                    let after = match view.decision.clone() {
                                        Some(Decision::Close) => AfterSave::Close,
                                        None => return,
                                    };
                                    view.save(after, window, cx);
                                })),
                        )
                        .child(
                            Button::new("note-decision-discard")
                                .label("Discard")
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if !decision_receipt_current(&view.decision_epoch, decision_revision, &discard_receipt) || !discard_receipt.matches(&view.mount) || !view.current(window, cx) || view.pending {
                                        return;
                                    }
                                    match view.decision.clone() {
                                        Some(Decision::Close) => view.retire(window, cx),
                                        None => {}
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("note-decision-keep")
                                .label("Keep Editing")
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if decision_receipt_current(&view.decision_epoch, decision_revision, &keep_receipt) && keep_receipt.matches(&view.mount) && view.current(window, cx) && !view.pending {
                                        view.set_decision(None);
                                        view.focus.focus(window, cx);
                                        cx.notify();
                                    }
                                })),
                        ),
                );
        } else {
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("note-save")
                            .label("Save")
                            .disabled(self.pending)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.save(AfterSave::Stay, window, cx)
                            })),
                    )
                    .child(
                        Button::new("note-close")
                            .label("Close")
                            .disabled(self.pending)
                            .on_click(
                                cx.listener(|view, _, window, cx| view.request_close(window, cx)),
                            ),
                    ),
            );
        }
        panel
    }
}

impl RootWindow {
    fn raise_note_destination_in_editor(
        &mut self,
        view: Entity<NoteEditor>,
        destination: &Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = view.read(cx).floating_key;
        view.update(cx, |view, cx| {
            if canonical_source_conflicts(
                &view.identity,
                &view.note,
                &destination.identity,
                &destination.note,
            ) {
                view.message = Some("This note slug now resolves to a different file. The open editor and its draft were preserved; resolve the source conflict before reopening.".into());
            } else if canonical_content_changed(
                &view.identity,
                &view.note,
                &destination.identity,
                &destination.note,
            ) {
                view.message = Some("This note changed since the editor was opened. Its current draft was preserved; refresh after resolving the source change.".into());
            } else if let (Identity::Existing(existing_slug), Some(reservation)) =
                (&destination.identity, view.save_reservation())
                && reservation.slug == *existing_slug
            {
                view.message = Some(if reservation.path == destination.note.path {
                    "This note is being saved. Its checked save receipt will update this same editor.".into()
                } else {
                    "This slug is reserved for a different pending save destination. The editor draft was preserved; resolve the source conflict before reopening.".into()
                });
            } else if let (Identity::NewDraft(draft_slug), Identity::Existing(existing_slug)) =
                (&view.identity, &destination.identity)
                && draft_slug == existing_slug
            {
                view.message = Some(if pending_draft_matches(
                    &view.identity,
                    view.pending,
                    existing_slug,
                ) {
                    "This note is being saved. Its checked save receipt will update this same editor.".into()
                } else {
                    "A note with this slug now exists. This new draft was preserved in this editor; resolve the source conflict before reopening.".into()
                });
            } else if !same_identity(&view.identity, &destination.identity)
                || !same_source(&view.note, &destination.note)
            {
                view.message = None;
            }
            view.open = true;
            view.focus_content(window, cx);
            cx.notify();
        });
        self.floating_workspace.raise(key);
        cx.notify();
    }

    fn mount_note_destination(&mut self, destination: Destination, native: NativeWindow, window: &mut Window, cx: &mut Context<Self>) {
        let target_slug = match &destination.identity {
            Identity::Existing(slug) | Identity::NewDraft(slug) => slug.as_str(),
        };
        self.note_remove.revoke_if_slug(target_slug);
        if let Some(view) = self.note_editors.editor_for_destination(&destination, cx) {
            self.raise_note_destination_in_editor(view, &destination, window, cx);
            return;
        }

        let identity = destination.identity.clone();
        let floating_key = self.note_editors.allocate_window_key(&identity);
        let floating_workspace::FloatingWindowKey::NoteEditor(window_key) = floating_key else {
            return;
        };
        if let Err(conflicting_key) = self.note_editors.register_identity(window_key, identity.clone()) {
            self.note_editors.release_unmounted_window_key(&identity, window_key);
            let conflicting_floating_key =
                floating_workspace::FloatingWindowKey::NoteEditor(conflicting_key);
            if let Some(view) = self
                .note_editors
                .editor_by_window_key(conflicting_floating_key, cx)
                .or_else(|| self.note_editors.editor_for_destination(&destination, cx))
            {
                self.raise_note_destination_in_editor(view, &destination, window, cx);
            } else {
                self.launcher_search_error = Some(
                    "This note slug is already owned by another Note Editor. Its draft was preserved; retry after that editor settles.".into(),
                );
                cx.notify();
            }
            return;
        }
        let floating_mount = self.note_editors.allocate_mount();
        let save_reservations = self.note_editors.save_reservation_registry();
        self.floating_workspace.mount(floating_key, floating_mount);
        let owner = cx.entity().downgrade();
        let settings = self.search_catalog.note_settings.clone();
        let save = self.search_catalog.note_save_on_close;
        let confirm = self.search_catalog.note_confirm_discard;
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let notes_wake = self.search_catalog.providers.notes_wake.clone();
        let view = cx.new(|cx| NoteEditor::new(
            destination,
            settings,
            save,
            confirm,
            owner,
            Some(native),
            visibility,
            admission,
            floating_key,
            floating_mount,
            save_reservations,
            notes_wake,
            window,
            cx,
        ));
        view.update(cx, |view, cx| view.focus_content(window, cx));
        self.note_editors.insert(identity, view);
        cx.notify();
    }
    fn note_origin_enabled(&self, origin: &OpenOrigin, expected: &Note, version: u64) -> bool {
        match origin {
            OpenOrigin::Omni { query, action, .. } => {
                super::omni_search::notes_enabled(
                    self.enabled_plugins.as_ref(),
                    self.enabled_capabilities.as_ref(),
                    self.search_catalog.providers.omni.settings().include_notes,
                ) && self
                    .search_catalog
                    .providers
                    .omni
                    .projection(query)
                    .is_some_and(|projection| {
                        projection.source_for(action)
                            == Some(multi_launcher::plugins::omni_search::OmniSource::Note)
                            && projection.note_for(action).is_some_and(|(current, note)| {
                                current == version && note.as_ref() == expected
                            })
                    })
            }
            OpenOrigin::Search { .. } | OpenOrigin::Quick { .. } => {
                self.enabled_plugins
                    .as_ref()
                    .is_none_or(|enabled| enabled.contains("notes"))
                    && multi_launcher::settings::provider_search_capability_enabled(
                        self.enabled_capabilities.as_ref(),
                        "notes",
                    )
            }
        }
    }
    pub(super) fn open_checked_new_note(&mut self, version: u64, generation: u64, index: usize, query: String, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(Command::Note(multi_launcher::commands::NoteCommand::New { slug, template })) = parse_action(&action) else { return; };
        let effective = multi_launcher::common::query::split_action_filters(&query).0;
        let today = effective.trim().eq_ignore_ascii_case("note today")
            || effective.trim().eq_ignore_ascii_case("notes today");
        if !action.action.starts_with("note:new:") || (!today && (template.is_some() || action.args.is_some()))
            || self.enabled_plugins.as_ref().is_some_and(|enabled| !enabled.contains("notes"))
            || !multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "notes")
            || self.search_catalog.providers.note_new_source(&effective, &action) != Some(version)
            || self.restart_admission.is_fenced() || !window.is_window_active() || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let template_body = template.as_deref().and_then(note::get_template);
        let prepared = Arc::new(note::prepare_new_note(
            &slug, template_body.as_deref(), chrono::Local::now(),
        ));
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| { blur.store(false, Ordering::Release); });
        let active = lease.clone();
        let activation_guard = cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { active.store(false, Ordering::Release); } });
        let open_epoch = self.note_open_epoch.clone();
        let attempt = open_epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let worker_epoch = open_epoch.clone(); let worker_lease = lease.clone();
        let visibility = self.root_visibility.clone(); let admission = self.restart_admission.clone();
        let worker_prepared = prepared.clone();
        let host = window.window_handle();
        let task = cx.background_executor().spawn(async move {
            let result = note::resolve_prepared_new_note_if(&worker_prepared, || open_attempt_current(&worker_epoch, attempt)
                && worker_lease.load(Ordering::Acquire) && note::note_version() == version && !admission.is_fenced()
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && current_foreground_identity() == Some(native.identity));
            (permit, result)
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (_permit, result) = task.await;
            let _guards = (focus_guard, activation_guard);
            let _ = host.update(cx, |_, window, app| { let _ = root.update(app, |root, cx| {
                let effective = multi_launcher::common::query::split_action_filters(&query).0;
                if !open_attempt_current(&open_epoch, attempt) || !lease.load(Ordering::Acquire)
                    || !focus.is_focused(window) || !window.is_window_active() || window.has_active_dialog(cx)
                    || root.restart_admission.is_fenced() || root.native_window != Some(native)
                    || current_foreground_identity() != Some(native.identity)
                    || !json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                    || !root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                    || root.enabled_plugins.as_ref().is_some_and(|enabled| !enabled.contains("notes"))
                    || !multi_launcher::settings::provider_search_capability_enabled(root.enabled_capabilities.as_ref(), "notes")
                    || root.query.read(cx).value().as_str() != query
                    || root.search_catalog.providers.note_new_source(&effective, &action) != Some(version)
                    || root.launcher_results.resolve_result(generation, index, &query).is_none_or(|row| row.action != action || row.origin != LauncherResultOrigin::NoteNew { version }) { return; }
                match result {
                    Ok(resolved) => { root.launcher_search_error = None; root.mount_note_destination(Destination::resolved(&prepared, resolved), native, window, cx); }
                    Err(error) => root.launcher_search_error = Some(format!("Could not open note: {error:#}")),
                }
                cx.notify();
            }); });
        }).detach();
    }
    pub(super) fn open_checked_note(
        &mut self,
        expected: Note,
        version: u64,
        origin: OpenOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.note_origin_enabled(&origin, &expected, version)
        {
            return;
        }
        let Some(native) = self
            .native_window
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return;
        };
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let Some(focus) = window.focused(cx) else {
            return;
        };
        let open_epoch = self.note_open_epoch.clone();
        let attempt = open_epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let worker_epoch = open_epoch.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let expected_worker = expected.clone();
        let host = window.window_handle();
        let task = cx.background_executor().spawn(async move {
            note::read_note_exact_if(&expected_worker.slug, Some(&expected_worker.path), || {
                open_attempt_current(&worker_epoch, attempt)
                    && note::note_version() == version
                    && !admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
                    && current_foreground_identity() == Some(native.identity)
            })
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = host.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| {
                    if !open_attempt_current(&open_epoch, attempt)
                        || !focus.is_focused(window)
                        || !window.is_window_active()
                        || window.has_active_dialog(cx)
                        || root.restart_admission.is_fenced()
                        || root.native_window != Some(native)
                        || current_foreground_identity() != Some(native.identity)
                        || !json_utility::native_host_current(
                            &root.root_visibility,
                            revision,
                            Some(native),
                            false,
                        )
                        || !root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                        || !root.note_origin_enabled(&origin, &expected, version)
                    {
                        return;
                    }
                    let origin_current = match &origin {
                        OpenOrigin::Omni {
                            generation,
                            index,
                            query,
                            action,
                        } => {
                            root.launcher_results
                                .resolve_result(*generation, *index, query)
                                .is_some_and(|row| {
                                    row.action == *action
                                        && row.origin
                                            == LauncherResultOrigin::OmniNote {
                                                version,
                                                note: Arc::new(expected.clone()),
                                            }
                                })
                                && root.query.read(cx).value().as_str() == query
                        }
                        OpenOrigin::Search {
                            generation,
                            index,
                            query,
                            action,
                        } => {
                            root.launcher_results
                                .resolve_result(*generation, *index, query)
                                .is_some_and(|row| {
                                    row.action == *action
                                        && row.origin
                                            == LauncherResultOrigin::Note {
                                                version,
                                                note: Arc::new(expected.clone()),
                                            }
                                })
                                && root.query.read(cx).value().as_str() == query
                        }
                        OpenOrigin::Quick {
                            mount,
                            version,
                            filter,
                        } => root.quick_notes_view.as_ref().is_some_and(|view| {
                            view.read(cx)
                                .open_receipt_current(mount, *version, filter, &expected, cx)
                        }),
                    };
                    if !origin_current {
                        return;
                    }
                    if note::note_version() != version {
                        root.launcher_search_error = Some(
                            "That note changed or is unavailable. Refresh and try again.".into(),
                        );
                        cx.notify();
                        return;
                    }
                    let note = match result {
                        Ok(Some(note)) if same_source(&note, &expected) => note,
                        _ => {
                            root.launcher_search_error = Some(
                                "That note changed or is unavailable. Refresh and try again."
                                    .into(),
                            );
                            cx.notify();
                            return;
                        }
                    };
                    let destination = Destination::existing(note);
                    root.mount_note_destination(destination, native, window, cx);
                    cx.notify();
                });
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ClosePolicy, Destination, Identity, close_policy, decision_receipt_current,
        editor_blocks_close, existing_identity, inline_selection_edit, issued_receipt_current,
        open_attempt_current, pending_draft_matches, preview_source, same_destination,
        same_identity, same_note, same_source, canonical_source_conflicts,
        rekey_window_identity,
    };
    #[test]
    fn inline_selection_adapter_preserves_unicode_crlf_and_exact_source() {
        use multi_launcher::notes_markdown::MarkdownInlineFormat;
        let source = "a\r\né🙂z";
        let (edit, inner) = inline_selection_edit(source, 3..9, MarkdownInlineFormat::Strong).unwrap().unwrap();
        let applied = edit.apply(source).unwrap();
        assert_eq!(applied.source, "a\r\n**é🙂**z");
        assert_eq!(&applied.source[inner], "é🙂");
        assert!(edit.apply("changed").is_err());
        let (italic, inner) = inline_selection_edit(source, 3..5, MarkdownInlineFormat::Emphasis).unwrap().unwrap();
        let applied = italic.apply(source).unwrap();
        assert_eq!(applied.source, "a\r\n*é*🙂z");
        assert_eq!(&applied.source[inner], "é");
        assert!(inline_selection_edit(source, 3..3, MarkdownInlineFormat::Strong).unwrap().is_none());
        assert!(inline_selection_edit(source, 4..5, MarkdownInlineFormat::Strong).is_err());
    }
    use multi_launcher::plugins::note::{self, CheckedNewNote, Note};

    fn note(slug: &str, path: &str) -> Note {
        Note {
            title: "Title".into(),
            path: path.into(),
            content: "# Title".into(),
            tags: vec![],
            links: vec![],
            slug: slug.into(),
            alias: None,
            aliases: vec![],
            entity_refs: vec![],
        }
    }

    #[test]
    fn preview_link_receipt_rejects_old_source_and_projection() {
        let source = note("alpha", "alpha.md");
        assert!(super::preview_projection_current("new", "new"));
        assert!(!super::preview_projection_current("old", "new"));
        let path = source.path.as_path();
        assert!(super::preview_receipt_current(1, 1, 2, 2, "alpha", path, &source));
        assert!(!super::preview_receipt_current(1, 2, 2, 2, "alpha", path, &source));
        assert!(!super::preview_receipt_current(1, 1, 2, 3, "alpha", path, &source));
        assert!(!super::preview_receipt_current(1, 1, 2, 2, "beta", path, &source));
        assert!(!super::preview_receipt_current(1, 1, 2, 2, "alpha", std::path::Path::new("other.md"), &source));
    }

    #[test]
    fn editor_identity_and_preview_boundaries_preserve_unicode() {
        let original = note("alpha", "alpha.md");
        assert!(same_note(&original, &note("alpha", "alpha.md")));
        assert!(!same_note(&original, &note("alpha", "other.md")));
        assert!(!same_note(&original, &note("beta", "alpha.md")));
        let text = format!("{}é後", "a".repeat(128 * 1024 - 1));
        let preview = preview_source(&text);
        assert_eq!(preview.len(), 128 * 1024 - 1);
        assert!(text.starts_with(preview));
    }

    #[test]
    fn editor_close_policy_honors_save_and_discard_preferences() {
        assert_eq!(close_policy(false, true, true, false), ClosePolicy::Close);
        assert_eq!(close_policy(false, true, true, true), ClosePolicy::Save);
        assert_eq!(close_policy(false, false, true, true), ClosePolicy::Close);
        assert_eq!(close_policy(true, true, true, false), ClosePolicy::Save);
        assert_eq!(close_policy(true, false, true, false), ClosePolicy::Decide);
        assert_eq!(close_policy(true, false, false, false), ClosePolicy::Close);
    }

    #[test]
    fn canonical_slug_reopen_uses_one_editor_and_preserves_path_conflicts() {
        let original = note("alpha", "old/alpha.md");
        let reopened = note("alpha", "new/alpha.md");
        let original_identity = existing_identity(&original);
        let reopened_identity = existing_identity(&reopened);
        assert_eq!(original_identity, reopened_identity);
        assert!(canonical_source_conflicts(
            &original_identity,
            &original,
            &reopened_identity,
            &reopened,
        ));
        assert!(!canonical_source_conflicts(
            &original_identity,
            &original,
            &existing_identity(&note("beta", "beta.md")),
            &note("beta", "beta.md"),
        ));
        let changed_content = Note {
            content: "# Updated".into(),
            ..original.clone()
        };
        assert!(super::canonical_content_changed(
            &original_identity,
            &original,
            &existing_identity(&changed_content),
            &changed_content,
        ));
    }

    #[test]
    fn first_save_reservation_tracks_exact_target_until_matching_ack() {
        let owner = super::Owner::default();
        let key = super::floating_workspace::NoteEditorWindowId(41);
        let target = note("renamed-1", "notes/renamed-1.md");
        assert!(owner
            .register_identity(key, Identity::NewDraft("initial".into()))
            .is_ok());
        assert!(super::reserve_save_destination(
            &owner.save_reservations,
            key,
            super::SaveReservation {
                attempt: 7,
                slug: target.slug.clone(),
                path: target.path.clone(),
            },
        )
        .is_ok());
        assert!(super::reservation_blocks_note(
            &owner.save_reservations,
            &target.slug,
            &target.path,
        ));
        assert!(!super::reservation_blocks_note(
            &owner.save_reservations,
            &target.slug,
            std::path::Path::new("notes/other.md"),
        ));
        assert!(!super::clear_save_reservation(&owner.save_reservations, key, 6));
        assert!(super::reservation_blocks_note(
            &owner.save_reservations,
            &target.slug,
            &target.path,
        ));
        assert!(super::clear_save_reservation(&owner.save_reservations, key, 7));
        assert!(!super::reservation_blocks_note(
            &owner.save_reservations,
            &target.slug,
            &target.path,
        ));
    }

    #[test]
    fn existing_save_ack_reuses_its_identity_without_first_save_reservation() {
        let saved_note = note("alpha", "notes/alpha.md");
        let existing = existing_identity(&saved_note);
        let owner = super::Owner::default();
        let key = super::floating_workspace::NoteEditorWindowId(44);
        assert!(owner.register_identity(key, existing.clone()).is_ok());
        {
            let entries = owner
                .save_reservations
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert!(entries[&key].save.is_none());
        }

        let existing_receipt = super::promotion_receipt_for_save(&existing, &saved_note, 12);
        assert!(existing_receipt.is_none());
        assert!(super::rekey_receipt_valid(
            &existing,
            &existing,
            existing_receipt,
        ));
        assert!(!super::rekey_receipt_valid(
            &existing,
            &existing,
            Some((&saved_note, 12)),
        ));

        let draft = Identity::NewDraft("alpha".into());
        let promotion_receipt = super::promotion_receipt_for_save(&draft, &saved_note, 13);
        assert!(promotion_receipt.is_some());
        assert!(super::rekey_receipt_valid(&draft, &existing, promotion_receipt));
        assert!(!super::rekey_receipt_valid(&draft, &existing, None));
    }

    #[test]
    fn first_save_rejects_slug_owned_by_open_editor_even_after_file_removal() {
        let directory = tempfile::tempdir().unwrap();
        let beta_path = directory.path().join("beta.md");
        std::fs::write(&beta_path, b"# Beta\n\nexisting draft").unwrap();
        std::fs::remove_file(&beta_path).unwrap();
        assert!(!beta_path.exists());

        let owner = super::Owner::default();
        let beta_key = super::floating_workspace::NoteEditorWindowId(51);
        let alpha_key = super::floating_workspace::NoteEditorWindowId(52);
        assert!(owner
            .register_identity(beta_key, Identity::Existing("beta".into()))
            .is_ok());
        assert!(owner
            .register_identity(alpha_key, Identity::NewDraft("alpha".into()))
            .is_ok());

        let attempted = super::reserve_save_destination(
            &owner.save_reservations,
            alpha_key,
            super::SaveReservation {
                attempt: 9,
                slug: "beta".into(),
                path: beta_path.clone(),
            },
        );
        assert!(attempted.is_err());
        assert!(!beta_path.exists());
        let entries = owner
            .save_reservations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(entries[&beta_key].identity, Identity::Existing("beta".into()));
        assert!(entries[&beta_key].save.is_none());
        assert_eq!(entries[&alpha_key].identity, Identity::NewDraft("alpha".into()));
        assert!(entries[&alpha_key].save.is_none());
    }

    #[test]
    fn reserved_first_save_slug_rejects_intervening_existing_mount() {
        let owner = super::Owner::default();
        let alpha_key = super::floating_workspace::NoteEditorWindowId(61);
        let beta_key = super::floating_workspace::NoteEditorWindowId(62);
        assert!(owner
            .register_identity(alpha_key, Identity::NewDraft("alpha".into()))
            .is_ok());
        assert!(super::reserve_save_destination(
            &owner.save_reservations,
            alpha_key,
            super::SaveReservation {
                attempt: 11,
                slug: "beta".into(),
                path: "notes/beta.md".into(),
            },
        )
        .is_ok());

        assert_eq!(
            owner.register_identity(beta_key, Identity::Existing("beta".into())),
            Err(alpha_key),
        );
        let entries = owner
            .save_reservations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(!entries.contains_key(&beta_key));
        assert_eq!(entries[&alpha_key].identity, Identity::NewDraft("alpha".into()));
        assert_eq!(entries[&alpha_key].save.as_ref().unwrap().slug, "beta");
    }

    #[test]
    fn new_drafts_are_distinct_and_first_save_promotes_the_same_canonical_key() {
        use std::collections::HashMap;
        let draft = note("", "");
        let new_alpha = Identity::NewDraft("alpha".into());
        let new_beta = Identity::NewDraft("beta".into());
        let saved = existing_identity(&note("alpha", "alpha.md"));
        assert!(same_identity(&new_alpha, &Identity::NewDraft("alpha".into())));
        assert!(!same_identity(&new_alpha, &new_beta));
        assert!(!same_identity(&new_alpha, &saved));
        assert!(pending_draft_matches(&new_alpha, true, "alpha"));
        assert!(!pending_draft_matches(&new_alpha, false, "alpha"));
        assert!(!pending_draft_matches(&new_beta, true, "alpha"));
        let mut window_keys = HashMap::from([(new_alpha.clone(), 73_u64)]);
        assert_eq!(rekey_window_identity(&mut window_keys, &new_alpha, saved.clone()), Some(73));
        assert_eq!(window_keys.get(&saved), Some(&73));
        assert!(!window_keys.contains_key(&new_alpha));
        let destination = Destination { note: draft.clone(), identity: new_alpha };
        let existing = Destination::existing(note("alpha", "alpha.md"));
        assert!(!same_destination(&destination, &existing));
        assert!(same_destination(&destination, &destination.clone()));
    }

    #[test]
    fn editor_close_decisions_and_save_leases_are_independent() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        let dirty_editor_blocks = editor_blocks_close(true, true, false, false, true, false, false);
        let clean_editor_blocks = editor_blocks_close(true, true, false, false, false, false, false);
        assert!(dirty_editor_blocks);
        assert!(!clean_editor_blocks);
        assert!(editor_blocks_close(true, true, false, true, false, false, false));
        let owner = super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        let epoch = AtomicU64::new(1);
        assert!(decision_receipt_current(&epoch, 1, &mount));
        epoch.fetch_add(1, Ordering::AcqRel);
        assert!(!decision_receipt_current(&epoch, 1, &mount));
        assert!(decision_receipt_current(&epoch, 2, &mount));
        owner.retire();
        assert!(!decision_receipt_current(&epoch, 2, &mount));
        let lease = AtomicBool::new(true);
        assert!(issued_receipt_current(&lease, 7, 7));
        assert!(!issued_receipt_current(&lease, 7, 8));
        lease.store(false, Ordering::Release);
        assert!(!issued_receipt_current(&lease, 7, 7));
    }

    #[test]
    fn checked_today_destination_preserves_its_prepared_template_body() {
        let prepared = note::prepare_new_note(
            "2026-06-24", Some("# Daily\n\noriginal {{date}}"), chrono::Local::now(),
        );
        let first = Destination::resolved(&prepared, CheckedNewNote::Draft(prepared.draft().clone()));
        assert_eq!(first.note.content, prepared.draft().content);
        let newer = note::prepare_new_note(
            "2026-06-24", Some("# Daily\n\nchanged"), chrono::Local::now(),
        );
        let changed = Destination::resolved(&newer, CheckedNewNote::Draft(newer.draft().clone()));
        assert!(!same_destination(&first, &changed));
    }

    #[test]
    fn latest_open_attempt_supersedes_previous_and_retirement() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let epoch = AtomicU64::new(1);
        assert!(open_attempt_current(&epoch, 1));
        epoch.fetch_add(1, Ordering::AcqRel);
        assert!(!open_attempt_current(&epoch, 1));
        assert!(open_attempt_current(&epoch, 2));
        epoch.fetch_add(1, Ordering::AcqRel);
        assert!(!open_attempt_current(&epoch, 2));
    }

    #[test]
    fn linked_cached_note_matches_canonical_source_not_derived_links() {
        let dir = tempfile::tempdir().unwrap();
        let previous = std::env::var_os("ML_NOTES_DIR");
        unsafe {
            std::env::set_var("ML_NOTES_DIR", dir.path());
        }
        std::fs::write(dir.path().join("alpha.md"), "# Alpha\n\n[[Alternate]]").unwrap();
        std::fs::write(dir.path().join("beta.md"), "# Beta\nAlias: Alternate\n").unwrap();
        multi_launcher::plugins::note::refresh_cache().unwrap();
        let (_, notes) = multi_launcher::plugins::note::note_cache_snapshot_with_version().unwrap();
        let cached = notes.iter().find(|note| note.slug == "alpha").unwrap();
        let mut raw =
            multi_launcher::plugins::note::read_note_exact_if("alpha", Some(&cached.path), || true)
                .unwrap()
                .unwrap();
        assert_ne!(cached.links, raw.links);
        assert!(same_source(cached, &raw));
        raw.content.push('!');
        assert!(!same_source(cached, &raw));
        if let Some(previous) = previous {
            unsafe {
                std::env::set_var("ML_NOTES_DIR", previous);
            }
        } else {
            unsafe {
                std::env::remove_var("ML_NOTES_DIR");
            }
        }
    }
}
