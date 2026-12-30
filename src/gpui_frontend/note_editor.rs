//! Retained existing-note editor and checked canonical open/save.
#[path = "note_editor_find.rs"]
mod find;
#[path = "note_editor_jump.rs"]
mod jump;
#[path = "note_editor_fence.rs"]
mod fence;
#[path = "note_editor_sections.rs"]
mod sections;
#[path = "note_editor_outline.rs"]
mod outline;
#[path = "note_editor_details.rs"]
mod details;
#[path = "note_editor_backlinks.rs"]
pub(super) mod backlinks;
#[path = "note_editor_aliases.rs"]
mod aliases;
#[path = "note_editor_tasks.rs"]
mod tasks;
#[path = "note_editor_insert_link.rs"]
mod insert_link;
#[path = "note_editor_image.rs"]
mod image_upload;
#[path = "note_editor_plain_links.rs"]
mod plain_links;
#[path = "note_editor_prompt.rs"]
mod prompt;
#[path = "note_editor_save_conflict.rs"]
mod save_conflict;
#[path = "note_editor_export.rs"]
mod note_export;
#[path = "note_editor_print.rs"]
pub(super) mod note_print;
#[path = "note_editor_child_form.rs"]
pub(super) mod child_form;
#[path = "note_editor_number_drag.rs"]
pub(super) mod number_drag;
#[path = "note_editor_tags.rs"]
mod tags;
use super::*;
use gpui_kit::base::Selectable;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::EntityInputHandler;
use note_print::PreviewParent;
use gpui_kit::base::text::{ImageInteraction, MarkdownExtensions, SourceQuoteCard, TextView, TextViewState, TextViewStyle};
use multi_launcher::plugins::todo::{TODO_FILE, TodoEntry, load_todos_or_last_good};
use multi_launcher::notes_markdown::tables::{TableEditOperation, prepare_table_edit, table_cell_at_byte};
use multi_launcher::notes_markdown::{
    MarkdownBlockSnippet, MarkdownInlineFormat, PreparedMarkdownEdit, prepare_block_snippet,
    prepare_inline_format,
};
use multi_launcher::plugins::note::{self, CheckedNewNote, Note, NoteExternalOpen, QuickNoteDraft, QuickNoteWrite};
use multi_launcher::settings::{NoteSettings, NoteViewMode};
use std::collections::HashMap;

pub(super) const WAIT: &str = "Save or discard the Note Editor draft before closing.";
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 200.0,
    height: 150.0,
};
pub(super) const FLOATING_MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 8192.0,
    height: 8192.0,
};

const NOTE_SOURCE_FONT: &str = "Hack";

struct NoteSourceFontRegistered;
impl gpui::Global for NoteSourceFontRegistered {}

pub(super) fn register_source_font(cx: &mut App) {
    use std::borrow::Cow;

    match cx.text_system().add_fonts(vec![Cow::Borrowed(epaint_default_fonts::HACK_REGULAR)]) {
        Ok(()) => cx.set_global(NoteSourceFontRegistered),
        Err(error) => tracing::warn!(%error, "could not register the Note source font"),
    }
}

const ATTACHED_TITLE_HEIGHT: f32 = 42.0;
const NOTE_PANEL_SPACING: f32 = 4.0;

fn toolbar_button(id: impl Into<gpui_kit::ElementId>) -> Button {
    Button::new(id).h(px(28.0)).px(px(7.0)).flex_shrink_0()
}

// Stock action rows are 32px apart at the default scale. Kit supplies the
// 2px gap, selection, disabled styling, activation and dismissal. Give the
// custom content a label role so the enclosing MenuItem keeps its name.
pub(super) fn context_menu_item(label: impl Into<SharedString>) -> PopupMenuItem {
    let label = label.into();
    PopupMenuItem::element(move |_, _| {
        div()
            .id("note-menu-action-label")
            .role(Role::Label)
            .aria_value(label.clone())
            .flex()
            .items_center()
            .min_h(gpui::rems(1.875))
            .line_height(gpui::relative(1.25))
            .child(label.clone())
    })
}

/// Keep the stock row minimum while allowing long labels to wrap to their menu width.
pub(super) fn context_menu_item_wrapping(label: impl Into<SharedString>) -> PopupMenuItem {
    let label = label.into();
    PopupMenuItem::element(move |window, _| {
        let menu_width = context_menu_width_limit(window);
        // PopupMenu's list and item horizontal padding consume 24px.
        let label_width = (menu_width - px(24.0)).max(px(40.0));
        let content = div()
            .id("note-menu-action-label")
            .role(Role::Label)
            .aria_value(label.clone())
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .max_w(label_width)
            .items_center()
            .min_h(gpui::rems(1.875))
            .child(
                div()
                    .w_full()
                    .max_w(label_width)
                    .min_w(px(0.0))
                    .line_height(gpui::relative(1.25))
                    .whitespace_normal()
                    .child(label.clone()),
            );
        #[cfg(test)]
        let content = content.debug_selector({
            let accessible_name = label.to_string();
            move || accessible_name.clone()
        });
        content
    })
}

pub(super) fn context_menu_width_limit(window: &Window) -> Pixels {
    (window.viewport_size().width - px(16.0))
        .max(px(40.0))
        .min(gpui::rems(31.25).to_pixels(window.rem_size()))
}

pub(super) fn context_menu_rows(menu: Entity<PopupMenu>) -> Div {
    // Submenu triggers retain Kit's own arrow, anchor and keyboard behavior.
    // Their height follows the inherited text line above Kit's minimum.
    div().line_height(gpui::rems(1.875)).child(menu)
}

pub(super) fn fit_context_menu(menu: PopupMenu, window: &Window) -> PopupMenu {
    let height = (window.viewport_size().height - px(16.)).max(px(40.));
    menu.max_h(height).scrollable(true)
}

fn toolbar_separator(cx: &App) -> Div {
    div().w(px(1.0)).h(px(20.0)).flex_shrink_0().bg(cx.theme().border)
}

pub(super) fn transfer_error_feedback(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => "Finish the active text composition before changing Note Editor windows.".to_owned(),
        TextareaTransferError::NonPlainTextContent => "The Note Editor contains a protected input that cannot move between windows.".to_owned(),
        TextareaTransferError::TextMismatch => "Note Editor text changed while preparing the new window. Try again.".to_owned(),
        TextareaTransferError::StaleReceipt => "The Note Editor changed while preparing the new window. Try again.".to_owned(),
    }
}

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
    GestureOmni {
        receipt: Arc<super::gesture_query::GestureOmniReceipt>,
    },
    GestureSearch {
        receipt: Arc<super::gesture_query::GestureNoteReceipt>,
        presentation: Option<GestureNotePresentation>,
    },
    Link {
        generation: u64,
        index: usize,
        query: String,
        receipt: Arc<super::link_search::NoteReceipt>,
    },
    TodoLink {
        generation: u64,
        index: usize,
        receipt: Arc<super::todo_links::Receipt>,
    },
    Quick {
        mount: utility_mount::MountReceipt,
        version: u64,
        filter: String,
    },
    QuickNative {
        source: super::quick_notes_host::NativeNoteOpenReceipt,
    },
    Dashboard {
        source: super::dashboard::RecentNoteOrigin,
    },
    PinnedDashboard {
        source: super::dashboard::PinnedResultOrigin,
    },
    Graph {
        source: super::note_graph::OpenReceipt,
    },
}

#[derive(Clone)]
pub(super) struct GestureNotePresentation {
    editor: EntityId,
    mount: utility_mount::MountReceipt,
    transition: u64,
    presentation: u64,
    host: WindowId,
    native: Option<NativeWindow>,
}

impl GestureNotePresentation {
    fn capture(editor: &Entity<NoteEditor>, cx: &App) -> Option<Self> {
        let view = editor.read(cx);
        (view.open && view.mount.is_current() && !view.transition_pending && view.decision.is_none()).then(|| Self {
            editor: editor.entity_id(), mount: view.mount.clone(), transition: view.transition,
            presentation: view.presentation_epoch, host: view.host.window_id(), native: view.native,
        })
    }
    fn current(&self, editor: &Entity<NoteEditor>, cx: &App) -> bool {
        Self::capture(editor, cx).is_some_and(|live| live.editor == self.editor
            && self.mount.is_current() && self.mount.matches(&live.mount) && live.transition == self.transition
            && live.presentation == self.presentation && live.host == self.host && live.native == self.native)
    }
}

#[derive(Clone)]
enum NativeNoteParent {
    QuickNotes(super::quick_notes_host::NativeNoteOpenReceipt),
    TodoView { source: todo_view::TodoNoteOpenReceipt, attempt: u64 },
}

impl NativeNoteParent {
    fn label(&self) -> &'static str {
        match self {
            Self::QuickNotes(_) => "Quick Notes",
            Self::TodoView { .. } => "View Todos",
        }
    }

    fn native(&self) -> NativeWindow {
        match self {
            Self::QuickNotes(source) => source.native,
            Self::TodoView { source, .. } => source.native(),
        }
    }

    fn attempt(&self) -> u64 {
        match self {
            Self::QuickNotes(source) => source.open_attempt,
            Self::TodoView { attempt, .. } => *attempt,
        }
    }

    #[cfg(windows)]
    fn activation_current(
        &self,
        quick_authority: &super::quick_notes_host::HostAuthority,
        epoch: &AtomicU64,
        admission: &RestartAdmission,
    ) -> bool {
        match self {
            Self::QuickNotes(source) => quick_parent_activation_current(source, quick_authority, epoch, admission),
            Self::TodoView { source, attempt } => {
                open_attempt_current(epoch, *attempt)
                    && source.background_current()
                    && source.focus_lease_current()
                    && current_foreground_identity() == Some(source.native().identity)
                    && !admission.is_fenced()
            }
        }
    }

    #[cfg(windows)]
    async fn durable_current(
        parent: Option<&Self>,
        epoch: &Arc<AtomicU64>,
        admission: &Arc<RestartAdmission>,
        cx: &AsyncApp,
    ) -> bool {
        let Some(Self::TodoView { source, attempt }) = parent else { return true; };
        let source = source.clone();
        let attempt = *attempt;
        let epoch = epoch.clone();
        let admission = admission.clone();
        cx.background_executor().spawn(async move {
            source.durable_current(|| {
                open_attempt_current(&epoch, attempt)
                    && source.background_current()
                    && source.focus_lease_current()
                    && current_foreground_identity() == Some(source.native().identity)
                    && !admission.is_fenced()
            }).unwrap_or(false)
        }).await
    }
}

fn todo_note_anchor_warning(note: &Note, anchor: Option<&str>, check_anchor: bool) -> Option<String> {
    let anchor = anchor.filter(|_| check_anchor)?;
    (!note.content.to_lowercase().contains(&anchor.to_lowercase())).then(|| {
        format!("Anchor '{anchor}' not found in note '{}'; opened note top.", note.title)
    })
}

fn opened_note_feedback(note: &Note, enabled: bool) -> Option<String> {
    enabled.then(|| {
        let words = note.content.split_whitespace().count();
        format!("Opened note ({words} words) – press Esc or Ctrl+W to close")
    })
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum Identity {
    Existing(String),
    NewDraft(String),
}

enum NoteLinkTarget {
    ExactSlug(String),
    DetailsQuery(String),
}

enum NoteLinkOrigin {
    Preview,
    Details(details::DetailsReceipt),
    Backlink(backlinks::RowReceipt),
}

enum NoteLinkDestination {
    ExactSlug(String),
    OpenOrPrepare { slug: String, notice: String },
}

fn resolve_details_note_link(query: &str, resolved: note::NoteTarget) -> anyhow::Result<NoteLinkDestination> {
    match resolved {
        note::NoteTarget::Resolved(slug) => Ok(NoteLinkDestination::ExactSlug(slug)),
        note::NoteTarget::Ambiguous(slugs) => anyhow::bail!(
            "Ambiguous link [[{query}]]; use [[slug:<slug>]] or [[path:<file.md>]]. Candidates: {}",
            slugs.join(", ")
        ),
        note::NoteTarget::Broken => Ok(NoteLinkDestination::OpenOrPrepare {
            slug: multi_launcher::common::slug::slugify(query),
            notice: format!("Broken note link: [[{query}]]"),
        }),
    }
}

impl NoteLinkTarget {
    fn resolve(self, current: impl Fn() -> bool) -> anyhow::Result<(Destination, Option<String>)> {
        anyhow::ensure!(current(), "Note link is no longer current.");
        let target = match self {
            Self::ExactSlug(slug) => NoteLinkDestination::ExactSlug(slug),
            Self::DetailsQuery(query) => resolve_details_note_link(&query, note::resolve_note_query(&query))?,
        };
        match target {
            NoteLinkDestination::ExactSlug(slug) => note::read_note_exact_if(&slug, None, current)?
                .map(|note| (Destination::existing(note), None))
                .ok_or_else(|| anyhow::anyhow!("That note link is missing or changed. Refresh and try again.")),
            NoteLinkDestination::OpenOrPrepare { slug, notice } => {
                let prepared = note::prepare_new_note(&slug, None, chrono::Local::now());
                let result = note::resolve_prepared_new_note_if(&prepared, current)?;
                Ok((Destination::resolved(&prepared, result), Some(notice)))
            }
        }
    }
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

/// Only acknowledged fields change. An admitted save already owns its choice
/// and after-save action, including any dialog awaiting an explicit decision.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SavePolicyUpdate {
    pub(super) save_on_close: Option<bool>,
    pub(super) confirm_discard: Option<bool>,
    pub(super) always_overwrite: Option<bool>,
}

impl SavePolicyUpdate {
    pub(super) fn apply(self, save: &mut bool, confirm: &mut bool, overwrite: &mut bool) {
        if let Some(value) = self.save_on_close { *save = value; }
        if let Some(value) = self.confirm_discard { *confirm = value; }
        if let Some(value) = self.always_overwrite { *overwrite = value; }
    }
}

enum Decision {
    Close {
        controls: [FocusHandle; 3],
        jump: scoped_jump::ScopedJump,
        _keys: Subscription,
    },
}

const CLOSE_JUMP_SURFACE: &str = "note-close-decision";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseChoice { Save, Discard, KeepEditing }

impl CloseChoice {
    const ALL: [Self; 3] = [Self::Save, Self::Discard, Self::KeepEditing];

    fn metadata(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Save => ("save", "Save Changes", "note-decision-save"),
            Self::Discard => ("discard", "Discard Changes", "note-decision-discard"),
            Self::KeepEditing => ("keep", "Keep Editing", "note-decision-keep"),
        }
    }

    fn from_target(id: &TargetId, generation: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| {
            *id == scoped_jump::target_id(CLOSE_JUMP_SURFACE, generation, choice.metadata().0)
        })
    }
}

#[derive(Clone, Copy)]
enum AfterSave {
    Stay,
    Close,
    OpenExternal(NoteExternalOpen),
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct ExternalOpenPreference {
    choice: NoteExternalOpen,
    revision: u64,
}

impl ExternalOpenPreference {
    fn update(&mut self, choice: NoteExternalOpen) -> bool {
        if self.choice == choice { return false; }
        self.choice = choice;
        self.revision = self.revision.wrapping_add(1);
        true
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NativeParentEditorOwnership {
    FreshStaged,
    Existing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum QuickParentExistingAction {
    PromoteAttached,
    RaiseNative,
}

enum SaveCommitAck {
    Rejected,
    Settled,
    Promoted(Option<SavedExternalOpen>),
    WrapReady,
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

fn supported_view_mode(settings: &NoteSettings, mode: NoteViewMode) -> NoteViewMode {
    if !settings.rich_preview_enabled() {
        return NoteViewMode::Edit;
    }
    match mode {
        NoteViewMode::Split if !settings.can_use_split() => NoteViewMode::Preview,
        mode => mode,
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

fn radial_note_source(observed: u64, expected: u64, notes: Vec<Note>, slug: &str) -> Option<Note> {
    if observed != expected { return None; }
    let mut matches = notes.into_iter().filter(|note| note.slug == slug);
    let note = matches.next()?;
    if matches.next().is_some() { return None; }
    Some(note)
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SaveHostReceipt {
    key: floating_workspace::NoteEditorWindowId,
    mount: floating_workspace::MountIdentity,
    presentation: note_editor_host::Presentation,
    window: WindowId,
    native: NativeWindow,
    native_host: Option<note_editor_host::HostReceipt>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SaveHostLiveness {
    Live,
    Lost,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SaveHostOwner {
    Attached {
        window: WindowId,
        native: NativeWindow,
    },
    Popout {
        receipt: note_editor_host::HostReceipt,
        window: WindowId,
        native: NativeWindow,
        liveness: SaveHostLiveness,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SaveAttemptReceipt {
    editor: gpui::EntityId,
    identity: Identity,
    host: SaveHostReceipt,
    attempt: u64,
}

struct SavedExternalOpen {
    receipt: SaveAttemptReceipt,
    path: PathBuf,
    choice: NoteExternalOpen,
}

#[derive(Debug, PartialEq, Eq)]
enum SavedExternalOpenOutcome {
    Stale,
    Skipped,
    Launched,
}

impl SavedExternalOpen {
    fn from_publication(after: AfterSave, published: bool, promoted: bool, issued: &SaveAttemptReceipt, note: &Note) -> Option<Self> {
        let AfterSave::OpenExternal(choice) = after else { return None; };
        if !published || !promoted || choice == NoteExternalOpen::Neither { return None; }
        let receipt = SaveAttemptReceipt { identity: existing_identity(note), ..issued.clone() };
        Some(Self { receipt, path: note.path.clone(), choice })
    }

    fn launch_if_current(
        self, current: Option<&SaveAttemptReceipt>, current_path: &std::path::Path,
        admitted: bool, launch: impl FnOnce(&std::path::Path, NoteExternalOpen) -> std::io::Result<()>,
    ) -> std::io::Result<SavedExternalOpenOutcome> {
        if current != Some(&self.receipt) || current_path != self.path {
            return Ok(SavedExternalOpenOutcome::Stale);
        }
        if !admitted {
            return Ok(SavedExternalOpenOutcome::Skipped);
        }
        launch(&self.path, self.choice)?;
        Ok(SavedExternalOpenOutcome::Launched)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CommittedQuickNotesWrap {
    content: String,
    receipt: SaveAttemptReceipt,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct QuickNotesWrapDestination {
    pub(super) editor: gpui::EntityId,
    pub(super) key: floating_workspace::NoteEditorWindowId,
    pub(super) mount: floating_workspace::MountIdentity,
    pub(super) presentation: note_editor_host::Presentation,
    pub(super) window: WindowId,
    pub(super) native: NativeWindow,
    pub(super) native_host: Option<note_editor_host::HostReceipt>,
    pub(super) transition: u64,
    pub(super) presentation_epoch: u64,
    receipt: SaveAttemptReceipt,
}

fn save_host_owner_matches(issued: SaveHostReceipt, owner: SaveHostOwner) -> bool {
    match (issued.presentation, issued.native_host, owner) {
        (
            note_editor_host::Presentation::Docked,
            None,
            SaveHostOwner::Attached { window, native },
        ) => issued.window == window && issued.native == native,
        (
            note_editor_host::Presentation::Popout,
            Some(receipt),
            SaveHostOwner::Popout {
                receipt: owner_receipt,
                window,
                native,
                liveness: SaveHostLiveness::Live | SaveHostLiveness::Lost,
            },
        ) => {
            receipt == owner_receipt
                && receipt.key == issued.key
                && receipt.mount == issued.mount
                && receipt.window == issued.window
                && window == issued.window
                && native == issued.native
        }
        _ => false,
    }
}

fn save_attempt_receipt_current(
    issued: &SaveAttemptReceipt,
    current: Option<&SaveAttemptReceipt>,
    mount_current: bool,
    pending: bool,
    owner_current: bool,
    host_owner: Option<SaveHostOwner>,
) -> bool {
    mount_current
        && pending
        && owner_current
        && current == Some(issued)
        && host_owner.is_some_and(|owner| save_host_owner_matches(issued.host, owner))
}

fn save_worker_authority_current(
    destination_live: bool,
    direct_target_authority: bool,
    quick_notes_source_authority: Option<bool>,
) -> bool {
    destination_live && quick_notes_source_authority.unwrap_or(direct_target_authority)
}

fn committed_wrap_identity_current(
    committed: &SaveAttemptReceipt,
    current: &SaveAttemptReceipt,
) -> bool {
    committed.editor == current.editor
        && committed.identity == current.identity
        && committed.host.key == current.host.key
        && committed.host.mount == current.host.mount
        && committed.attempt == current.attempt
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
    anyhow::ensure!(!another_owner, note::EditorDestinationOccupied(slug.to_owned()));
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

fn quick_parent_existing_target_matches(
    current_identity: &Identity,
    current: &Note,
    incoming_identity: &Identity,
    incoming: &Note,
) -> bool {
    matches!(
        (current_identity, incoming_identity),
        (Identity::Existing(current), Identity::Existing(incoming)) if current == incoming
    ) && current.path == incoming.path
        && !canonical_source_conflicts(current_identity, current, incoming_identity, incoming)
        && !canonical_content_changed(current_identity, current, incoming_identity, incoming)
}

fn staged_quick_parent_attempt_matches(staged: Option<u64>, attempt: u64) -> bool {
    attempt != 0 && staged == Some(attempt)
}

fn staged_quick_parent_superseded(
    staged: Option<u64>,
    incoming_quick_attempt: Option<u64>,
    inherited_source: bool,
    current_open_attempt: u64,
) -> bool {
    let Some(staged) = staged.filter(|attempt| *attempt != 0) else {
        return false;
    };
    inherited_source
        || incoming_quick_attempt.map_or(current_open_attempt != staged, |attempt| attempt != staged)
}

fn quick_parent_existing_action(
    presentation: note_editor_host::Presentation,
) -> QuickParentExistingAction {
    match presentation {
        note_editor_host::Presentation::Docked => QuickParentExistingAction::PromoteAttached,
        note_editor_host::Presentation::Popout => QuickParentExistingAction::RaiseNative,
    }
}

fn fresh_note_child_uses_popout(
    inherited_source: bool,
    native_parent: bool,
    remembered_popout: bool,
) -> bool {
    inherited_source || native_parent || remembered_popout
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

#[cfg(windows)]
fn quick_parent_activation_current(
    receipt: &super::quick_notes_host::NativeNoteOpenReceipt,
    host_authority: &super::quick_notes_host::HostAuthority,
    epoch: &AtomicU64,
    admission: &RestartAdmission,
) -> bool {
    receipt.open_attempt != 0
        && super::quick_notes_host::native_note_open_generations_current(
            receipt.open_attempt,
            epoch.load(Ordering::Acquire),
            receipt.issued_projection_generation,
            receipt.projection_generation.load(Ordering::Acquire),
        )
        && receipt.mount.is_current()
        && receipt.host.mount.matches(&receipt.mount)
        && receipt.host.window == receipt.window.window_id()
        && host_authority.current(&receipt.host, receipt.host.window)
        && receipt.focus_lease.load(Ordering::Acquire)
        && note::note_version() == receipt.version
        && native_window_is_valid(receipt.native)
        && current_foreground_identity() == Some(receipt.native.identity)
        && !admission.is_fenced()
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum EditorFocus {
    Body,
    FindQuery,
    FindReplacement,
    FindControl(usize),
    OutlineInput(usize),
    OutlinePane,
    AliasInput(usize),
    DetailsPane,
    Preview,
    Resize,
    Pane,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FontSizeStep {
    Decrease,
    Increase,
}

impl FontSizeStep {
    fn from_shortcut(key: &str, modifiers: Modifiers) -> Option<Self> {
        if !modifiers.control {
            return None;
        }
        match key {
            "=" => Some(Self::Increase),
            // Windows GPUI reports the shifted glyph. Stock egui falls back
            // to the physical Minus key when it cannot parse that glyph.
            "-" | "−" | "_" => Some(Self::Decrease),
            _ => None,
        }
    }
}

pub(super) struct NoteFontSize(f32);

impl Default for NoteFontSize {
    fn default() -> Self {
        Self(16.0)
    }
}

impl NoteFontSize {
    fn step(&mut self, step: FontSizeStep) -> bool {
        let size = match step {
            FontSizeStep::Decrease => (self.0 - 1.0).max(8.0),
            FontSizeStep::Increase => self.0 + 1.0,
        };
        let changed = size != self.0;
        self.0 = size;
        changed
    }

    fn effective(&self, body_text_size: f32) -> Pixels {
        px(self.0 * (body_text_size / 14.0))
    }
}

fn note_heading_font_size(body: Pixels, level: u8) -> Pixels {
    let ratio = match level {
        1 => 1.45,
        2 => 1.30,
        3 => 1.15,
        _ => 1.0,
    };
    body * ratio
}

fn visible_editor_focus(mode: NoteViewMode, requested: Option<EditorFocus>) -> EditorFocus {
    match (mode, requested) {
        (NoteViewMode::Preview, None | Some(EditorFocus::Body)) => EditorFocus::Preview,
        (NoteViewMode::Edit, Some(EditorFocus::Preview)) | (_, None) => EditorFocus::Body,
        (_, Some(focus)) => focus,
    }
}

fn visible_outline_focus(requested: Option<EditorFocus>, outline_open: bool) -> Option<EditorFocus> {
    requested.filter(|focus| outline_open || !matches!(focus, EditorFocus::OutlineInput(_) | EditorFocus::OutlinePane))
}

fn visible_details_focus(requested: Option<EditorFocus>, details_open: bool) -> Option<EditorFocus> {
    requested.filter(|focus| details_open || *focus != EditorFocus::DetailsPane)
}

struct PreparedPresentation {
    target_window: WindowId,
    target_host: AnyWindowHandle,
    body: Entity<TextareaState>,
    body_receipt: Option<TextareaTransferReceipt>,
    body_subscription: Subscription,
    find: find::PreparedInputs,
    outline: outline::PreparedInputs,
    aliases: aliases::PreparedAliases,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    recovery_warning: Option<String>,
}

const STALE_TODO_LINK: &str = "The selected todo changed. Reopen Link todo and select it again.";

#[derive(Clone)]
enum MarkdownInsertion {
    Checkbox,
    Timestamp,
    InsertLink,
    ConvertPlainLinks,
    Export(multi_launcher::notes_markdown::MarkdownExportFormat),
    PrintPreview,
    Inline(MarkdownInlineFormat),
    Block(MarkdownBlockSnippet),
    Table(TableEditOperation),
    CustomTable,
    InsertCallout(&'static str),
    WrapCallout,
    InsertTag(String),
    InsertImage(String),
    UploadImage,
    CaptureImage,
    InsertNoteLink(note::LinkMenuResult),
    LinkNewNote,
    LinkTodo(TodoEntry),
}

#[derive(Clone, Copy)]
enum MarkdownMenuOrigin {
    Source,
    Toolbar,
}

fn note_close_shortcut(key: &str, modifiers: Modifiers) -> bool {
    key == "w" && modifiers == (Modifiers { control: true, ..Modifiers::default() })
}

fn markdown_source_menu_shortcut(key: &str, modifiers: Modifiers, held: bool) -> bool {
    if held {
        return false;
    }
    if key == "f10" {
        return modifiers.shift
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.platform;
    }
    key == "."
        && modifiers.control
        && !modifiers.shift
        && !modifiers.alt
        && !modifiers.platform
        && !modifiers.function
}

struct MarkdownMenu {
    position: Point<Pixels>,
    menu: Entity<PopupMenu>,
    mount: utility_mount::MountReceipt,
    preview_image: Option<image_upload::ImageMenuJump>,
    _dismiss: Subscription,
    _input: Option<(Subscription, Subscription)>,
    _drag_activation: Option<Subscription>,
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
    presentation: note_editor_host::Presentation,
    transition: u64,
    transition_guard: Arc<AtomicU64>,
    transition_pending: bool,
    native_host_transition: u64,
    native_host_presentation: u64,
    native_host_liveness: Option<(note_editor_host::HostReceipt, Arc<AtomicBool>)>,
    pending_presentation: Option<PreparedPresentation>,
    staged_quick_parent_attempt: Option<u64>,
    pending_open_feedback: Option<String>,
    gesture_open: Option<Arc<super::gesture_query::GestureNoteReceipt>>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    external_open_focus: FocusHandle,
    attached_title_focus: FocusHandle,
    attached_collapsed: bool,
    collapse_return_focus: Option<EditorFocus>,
    collapse_press: Option<AttachedCollapsePress>,
    external_open: ExternalOpenPreference,
    save_reservations: SaveReservationRegistry,
    save_attempt: u64,
    body: Entity<TextareaState>,
    markdown_menu: Option<MarkdownMenu>,
    font_size: Entity<NoteFontSize>,
    _font_size_observer: Subscription,
    tag_query: Rc<std::cell::RefCell<SharedString>>,
    image_query: Rc<std::cell::RefCell<SharedString>>,
    note_link_query: Rc<std::cell::RefCell<SharedString>>,
    export_in_progress: bool,
    image_upload_in_progress: bool,
    find: find::FindOwner,
    sections: sections::Sections,
    details: details::Details,
    details_focus: FocusHandle,
    backlinks: backlinks::Backlinks,
    backlink_todos: backlinks::TodoFeed,
    preview_todos: Arc<backlinks::PreviewTodos>,
    aliases: aliases::Aliases,
    outline: outline::Outline,
    preview: Entity<TextViewState>,
    preview_scroll: ScrollHandle,
    preview_projection: Arc<str>,
    preview_source: SharedString,
    preview_source_map: image_upload::PreviewSourceMap,
    preview_tasks: Arc<tasks::TaskMarkers>,
    diagram_cards: fence::Cards,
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
    print_preview: Option<note_print::PreviewHost>,
    child_forms: child_form::FormHosts,
    images_as_links: bool,
    save_on_close: bool,
    always_overwrite: bool,
    confirm_discard: bool,
    pending: bool,
    committed_quick_notes_wrap: Option<CommittedQuickNotesWrap>,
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
    details_writes: details::DetailsWrites,
    open_flights: Arc<AtomicU64>,
}

struct NoteOpenFlight(Arc<AtomicU64>);

impl Drop for NoteOpenFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Owner {
    fn begin_open_flight(&self) -> NoteOpenFlight {
        self.open_flights.fetch_add(1, Ordering::AcqRel);
        NoteOpenFlight(self.open_flights.clone())
    }

    pub(super) fn blocks_membership_change(&self, cx: &App) -> bool {
        self.open_flights.load(Ordering::Acquire) != 0
            || self.details_writes.pending()
            || self.save_reservations.lock().map_or(true, |entries| entries.values().any(|entry| entry.save.is_some()))
            || self.editors.values().any(|editor| {
                let editor = editor.read(cx);
                editor.open || editor.transition_pending || editor.pending || editor.decision.is_some()
                    || editor.blocks_close(cx)
            })
    }
    pub(super) fn refresh_preview_todos(&self, feed: &backlinks::TodoFeed, cx: &mut App) {
        if self.editors.is_empty() { return; }
        let latest = backlinks::PreviewTodos::capture(feed);
        for editor in self.editors.values() {
            editor.update(cx, |view, cx| {
                if !view.open || view.preview_todos.matches(&latest) { return; }
                view.preview_todos = latest.clone();
                if view.preview_source.contains("@todo:") {
                    view.link_revision.fetch_add(1, Ordering::AcqRel);
                    view.update_projected_preview(cx);
                    cx.notify();
                }
            });
        }
    }

    pub(super) fn refresh_backlinks(&self, cx: &mut App) {
        for editor in self.editors.values() {
            editor.update(cx, |view, cx| view.refresh_backlinks(cx));
        }
    }

    pub(super) fn print_preview_owner(&self, id: gpui::EntityId, cx: &App) -> Option<Entity<NoteEditor>> {
        self.editors.values().find(|editor| {
            editor.read(cx).print_preview.as_ref().is_some_and(|host| host.view.entity_id() == id)
        }).cloned()
    }

    pub(super) fn print_dock_destination(
        &self, receipt: &utility_mount::MountReceipt, window: WindowId, cx: &App,
    ) -> Option<Entity<note_print::PrintPreview>> {
        self.editors.values().find_map(|editor| {
            let note = editor.read(cx);
            let host = note.print_preview.as_ref()?;
            (note.open && note.mount.is_current() && !note.transition_pending
                && host.dock_matches(receipt, window)).then(|| host.view.clone())
        })
    }

    pub(super) fn print_preview_windows(&self, cx: &App) -> Vec<AnyWindowHandle> {
        self.editors.values().filter_map(|editor| editor.read(cx).print_preview.as_ref().and_then(|host| host.native_window())).collect()
    }

    pub(super) fn take_print_preview_windows(&self, cx: &mut App) -> Vec<AnyWindowHandle> {
        self.editors.values().filter_map(|editor| editor.update(cx, |view, cx| view.take_print_preview(cx))).collect()
    }

    pub(super) fn set_images_as_links(&self, enabled: bool, cx: &mut App) {
        for editor in self.editors.values() {
            editor.update(cx, |view, cx| {
                if view.images_as_links == enabled { return; }
                view.images_as_links = enabled;
                view.markdown_menu = None;
                view.link_revision.fetch_add(1, Ordering::AcqRel);
                view.update_projected_preview(cx);
                cx.notify();
            });
        }
    }

    pub(super) fn apply_save_policy(&self, policy: SavePolicyUpdate, cx: &mut App) {
        for editor in self.editors.values() {
            editor.update(cx, |view, cx| {
                policy.apply(&mut view.save_on_close, &mut view.confirm_discard, &mut view.always_overwrite);
                cx.notify();
            });
        }
    }

    pub(super) fn apply_view_settings(&self, settings: &NoteSettings, cx: &mut App) {
        for editor in self.editors.values() {
            editor.update(cx, |view, cx| view.apply_view_settings(settings, cx));
        }
    }

    pub(super) fn set_external_open(&self, choice: NoteExternalOpen, cx: &mut App) {
        for editor in self.editors.values() {
            editor.update(cx, |view, cx| {
                if view.external_open.update(choice) { cx.notify(); }
            });
        }
    }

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

    fn save_attempt_owner_current(&self, receipt: &SaveAttemptReceipt) -> bool {
        let key = receipt.host.key;
        self.editors
            .get(&receipt.identity)
            .is_some_and(|editor| editor.entity_id() == receipt.editor)
            && self.window_keys.get(&receipt.identity) == Some(&key)
            && self
                .save_reservations
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&key)
                .is_some_and(|entry| {
                    entry.identity == receipt.identity
                        && entry
                            .save
                            .as_ref()
                            .is_none_or(|reservation| reservation.attempt == receipt.attempt)
                })
    }

    pub(super) fn quick_notes_wrap_destination_current(
        &self,
        editor: &Entity<NoteEditor>,
        destination: &QuickNotesWrapDestination,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(owner) = self.editors.get(&destination.receipt.identity) else {
            return false;
        };
        let window_id = window.window_handle().window_id();
        let active_dialog = window.has_active_dialog(cx);
        owner.entity_id() == destination.editor
            && editor.entity_id() == destination.editor
            && self.window_keys.get(&destination.receipt.identity) == Some(&destination.key)
            && self.save_attempt_owner_current(&destination.receipt)
            && editor.read(cx).quick_notes_wrap_destination_current(
                destination,
                window_id,
                active_dialog,
            )
    }

    fn committed_quick_notes_wrap_current(
        &self,
        editor: &Entity<NoteEditor>,
        receipt: &SaveAttemptReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(owner) = self.editors.get(&receipt.identity) else {
            return false;
        };
        let window_id = window.window_handle().window_id();
        let active_dialog = window.has_active_dialog(cx);
        owner.entity_id() == receipt.editor
            && editor.entity_id() == receipt.editor
            && self.window_keys.get(&receipt.identity) == Some(&receipt.host.key)
            && self.save_attempt_owner_current(receipt)
            && editor.read(cx).committed_quick_notes_wrap_current(receipt, window_id, active_dialog)
    }

    pub(super) fn floating_views(
        &self,
        cx: &App,
    ) -> Vec<(floating_workspace::FloatingWindowKey, Entity<NoteEditor>)> {
        self.editors
            .values()
            .filter_map(|editor| {
                let view = editor.read(cx);
                (view.open && view.presentation == note_editor_host::Presentation::Docked)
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

    pub(super) fn live_editor_for_note(&self, note: &Note, cx: &App) -> Option<Entity<NoteEditor>> {
        self.editor(&existing_identity(note)).filter(|editor| {
            let editor = editor.read(cx);
            editor.removal_target_slug() == Some(note.slug.as_str()) && editor.note.path == note.path
        })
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

    pub(super) fn presentation(&self) -> note_editor_host::Presentation {
        self.presentation
    }

    pub(super) fn native_geometry_current(&self, host: note_editor_host::HostReceipt) -> bool {
        self.open && self.mount.is_current() && !self.transition_pending && self.host_receipt() == Some(host)
    }

    pub(super) fn host_window(&self) -> AnyWindowHandle { self.host }

    pub(super) fn native_window(&self) -> Option<NativeWindow> { self.native }

    pub(super) fn attached_focus_target_current(
        &self,
        key: floating_workspace::NoteEditorWindowId,
        mount: floating_workspace::MountIdentity,
        transition: u64,
        presentation_epoch: u64,
        host: WindowId,
        native: NativeWindow,
    ) -> bool {
        self.open
            && self.floating_key == floating_workspace::FloatingWindowKey::NoteEditor(key)
            && self.floating_mount == mount
            && self.transition == transition
            && self.presentation_epoch == presentation_epoch
            && self.presentation == note_editor_host::Presentation::Docked
            && !self.transition_pending
            && !self.pending
            && self.host.window_id() == host
            && self.native == Some(native)
    }

    pub(super) fn exact_editor_focus_is_current(&self, window: &Window, cx: &App) -> bool {
        self.capture_focus(window, cx).is_some()
    }

    fn native_host_presentation(&self) -> u64 { self.native_host_presentation }

    fn native_host_transition(&self) -> u64 { self.native_host_transition }

    fn host_receipt(&self) -> Option<note_editor_host::HostReceipt> {
        if self.presentation != note_editor_host::Presentation::Popout { return None; }
        let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else { return None; };
        Some(note_editor_host::HostReceipt {
            key,
            mount: self.floating_mount,
            transition: self.native_host_transition,
            presentation: self.native_host_presentation,
            window: self.host.window_id(),
        })
    }

    fn save_attempt_receipt(&self, editor: gpui::EntityId) -> Option<SaveAttemptReceipt> {
        if !self.open {
            return None;
        }
        let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else {
            return None;
        };
        let native = self.native?;
        let native_host = self.host_receipt();
        match (self.presentation, native_host) {
            (note_editor_host::Presentation::Docked, None) => {}
            (note_editor_host::Presentation::Popout, Some(receipt))
                if receipt.key == key
                    && receipt.mount == self.floating_mount
                    && receipt.window == self.host.window_id() => {}
            _ => return None,
        }
        Some(SaveAttemptReceipt {
            editor,
            identity: self.identity.clone(),
            host: SaveHostReceipt {
                key,
                mount: self.floating_mount,
                presentation: self.presentation,
                window: self.host.window_id(),
                native,
                native_host,
            },
            attempt: self.save_attempt,
        })
    }

    pub(super) fn quick_notes_wrap_destination(
        &self,
        editor: gpui::EntityId,
    ) -> Option<QuickNotesWrapDestination> {
        if self.pending
            || self.committed_quick_notes_wrap.is_some()
            || self.decision.is_some()
            || self.transition_pending
        {
            return None;
        }
        let receipt = self.save_attempt_receipt(editor)?;
        Some(QuickNotesWrapDestination {
            editor,
            key: receipt.host.key,
            mount: receipt.host.mount,
            presentation: receipt.host.presentation,
            window: receipt.host.window,
            native: receipt.host.native,
            native_host: receipt.host.native_host,
            transition: self.transition,
            presentation_epoch: self.presentation_epoch,
            receipt,
        })
    }

    fn quick_notes_wrap_destination_current(
        &self,
        destination: &QuickNotesWrapDestination,
        window_id: WindowId,
        active_dialog: bool,
    ) -> bool {
        self.open
            && !self.pending
            && self.decision.is_none()
            && !self.transition_pending
            && !self.admission.is_fenced()
            && self.transition == destination.transition
            && self.presentation_epoch == destination.presentation_epoch
            && self.presentation == destination.presentation
            && self.floating_mount == destination.mount
            && self.host.window_id() == destination.window
            && window_id == destination.window
            && self.native == Some(destination.native)
            && native_window_is_valid(destination.native)
            && !active_dialog
            && self.save_attempt_receipt(destination.editor).as_ref() == Some(&destination.receipt)
            && match (destination.presentation, destination.native_host) {
                (note_editor_host::Presentation::Docked, None) => true,
                (note_editor_host::Presentation::Popout, Some(receipt)) => {
                    self.native_host_liveness.as_ref().is_some_and(|(issued, live)| {
                        *issued == receipt && live.load(Ordering::Acquire)
                    })
                }
                _ => false,
            }
    }

    fn committed_quick_notes_wrap_current(
        &self,
        receipt: &SaveAttemptReceipt,
        window_id: WindowId,
        active_dialog: bool,
    ) -> bool {
        let Some(committed) = self.committed_quick_notes_wrap.as_ref() else {
            return false;
        };
        let Some(current) = self.save_attempt_receipt(receipt.editor) else {
            return false;
        };
        self.open
            && !self.pending
            && committed.receipt == *receipt
            && committed_wrap_identity_current(&committed.receipt, &current)
            && self.decision.is_none()
            && !self.transition_pending
            && !self.admission.is_fenced()
            && self.mount.is_current()
            && self.host.window_id() == window_id
            && self.native == Some(current.host.native)
            && native_window_is_valid(current.host.native)
            && !active_dialog
            && match (current.host.presentation, current.host.native_host) {
                (note_editor_host::Presentation::Docked, None) => true,
                (note_editor_host::Presentation::Popout, Some(receipt)) => {
                    self.native_host_liveness.as_ref().is_some_and(|(issued, live)| {
                        *issued == receipt && live.load(Ordering::Acquire)
                    })
                }
                _ => false,
            }
    }

    fn apply_pending_quick_notes_wrap(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let window_id = window.window_handle().window_id();
        let active_dialog = window.has_active_dialog(cx);
        let Some(receipt) = self.committed_quick_notes_wrap.as_ref().map(|pending| pending.receipt.clone()) else {
            return false;
        };
        if !self.committed_quick_notes_wrap_current(&receipt, window_id, active_dialog) {
            return false;
        }
        let Some(committed) = self.committed_quick_notes_wrap.take() else {
            return false;
        };
        let replacement = committed.content;
        self.body.update(cx, |body, cx| {
            body.set_readonly(false, cx);
            let end = body.value().len();
            body.set_selected_range_with_direction(0..end, false, cx);
            body.replace(replacement.clone(), window, cx);
        });
        self.baseline = replacement;
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        self.update_projected_preview(cx);
        cx.notify();
        true
    }

    pub(super) fn presentation_epoch(&self) -> u64 { self.presentation_epoch }

    pub(super) fn transition_id(&self) -> u64 { self.transition }

    pub(super) fn transition_guard(&self) -> Arc<AtomicU64> { Arc::clone(&self.transition_guard) }

    fn capture_focus(&self, window: &Window, cx: &App) -> Option<EditorFocus> {
        if self.body.focus_handle(cx).is_focused(window) { Some(EditorFocus::Body) }
        else if self.find.query.focus_handle(cx).is_focused(window) { Some(EditorFocus::FindQuery) }
        else if self.find.replacement.focus_handle(cx).is_focused(window) { Some(EditorFocus::FindReplacement) }
        else if let Some(index) = self.find.controls.iter().position(|focus| focus.is_focused(window)) { Some(EditorFocus::FindControl(index)) }
        else if let Some(index) = self.outline.focused_input(window, cx) { Some(EditorFocus::OutlineInput(index)) }
        else if self.outline.owns_focus(window, cx) { Some(EditorFocus::OutlinePane) }
        else if let Some(index) = self.aliases.focused_input(window, cx) { Some(EditorFocus::AliasInput(index)) }
        else if (self.details_focus.is_focused(window) || self.details.control_focused(window)
            || self.backlinks.control_focused(window))
            && self.details_pane_is_visible() { Some(EditorFocus::DetailsPane) }
        else if self.preview.read(cx).focus_handle().is_focused(window) { Some(EditorFocus::Preview) }
        else if self.resize_focus.is_focused(window) { Some(EditorFocus::Resize) }
        else if self.focus.is_focused(window) || self.attached_title_has_focus(window, cx)
            || matches!(&self.decision, Some(Decision::Close { controls, .. }) if controls.iter().any(|control| control.is_focused(window)))
        { Some(EditorFocus::Pane) }
        else { None }
    }

    fn visible_auxiliary_focus(&self, requested: Option<EditorFocus>) -> Option<EditorFocus> {
        let requested = visible_outline_focus(requested, self.outline.is_open());
        visible_details_focus(
            requested,
            requested != Some(EditorFocus::DetailsPane) || self.details_pane_is_visible(),
        )
    }

    fn focus_handle_for(&self, focus: EditorFocus, cx: &App) -> Option<FocusHandle> {
        match visible_editor_focus(self.mode, self.visible_auxiliary_focus(Some(focus))) {
            EditorFocus::Body => Some(self.body.focus_handle(cx)),
            EditorFocus::FindQuery => Some(self.find.query.focus_handle(cx)),
            EditorFocus::FindReplacement => Some(self.find.replacement.focus_handle(cx)),
            EditorFocus::FindControl(index) => self.find.controls.get(index).cloned(),
            EditorFocus::OutlineInput(index) => self.outline.input_focus(index, cx),
            EditorFocus::OutlinePane => Some(self.outline.pane_focus()),
            EditorFocus::AliasInput(index) => self.aliases.input_focus(index, cx),
            EditorFocus::DetailsPane => Some(self.details_focus.clone()),
            EditorFocus::Preview => Some(self.preview.read(cx).focus_handle().clone()),
            EditorFocus::Resize => Some(self.resize_focus.clone()),
            EditorFocus::Pane => Some(self.focus.clone()),
        }
    }

    pub(super) fn focus_existing(
        &self,
        focus: Option<EditorFocus>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.attached_collapsed {
            self.attached_title_focus.focus(window, cx);
        } else if let Some(handle) = focus.and_then(|focus| self.focus_handle_for(focus, cx)) {
            handle.focus(window, cx);
        } else {
            self.focus_content(window, cx);
        }
    }

    fn pending_focus_handle(&self, focus: Option<EditorFocus>, cx: &App) -> Option<FocusHandle> {
        self.pending_focus_handle_for(visible_editor_focus(self.mode, self.visible_auxiliary_focus(focus)), cx)
    }

    fn pending_focus_handle_for(&self, focus: EditorFocus, cx: &App) -> Option<FocusHandle> {
        let prepared = self.pending_presentation.as_ref()?;
        Some(match focus {
            EditorFocus::Body => prepared.body.focus_handle(cx),
            EditorFocus::FindQuery => prepared.find.query.focus_handle(cx),
            EditorFocus::FindReplacement => prepared.find.replacement.focus_handle(cx),
            EditorFocus::FindControl(index) => prepared.find.controls.get(index)?.clone(),
            EditorFocus::OutlineInput(index) => prepared.outline.input_focus(index, cx)?,
            EditorFocus::OutlinePane => self.outline.pane_focus(),
            EditorFocus::AliasInput(index) => prepared.aliases.input_focus(index, cx)?,
            EditorFocus::DetailsPane => self.details_focus.clone(),
            EditorFocus::Preview => self.preview.read(cx).focus_handle().clone(),
            EditorFocus::Resize => prepared.resize_focus.clone(),
            EditorFocus::Pane => prepared.focus.clone(),
        })
    }

    pub(super) fn pending_transition_current(
        &self,
        receipt: note_editor_host::TransitionReceipt,
        window: WindowId,
    ) -> bool {
        let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else { return false; };
        self.open && self.transition_pending && self.transition == receipt.transition
            && self.presentation_epoch == receipt.source_presentation
            && self.floating_mount == receipt.mount
            && self.host.window_id() == receipt.source_window
            && self.pending_presentation.as_ref().is_some_and(|prepared| {
                prepared.target_window == window && prepared.target_host.window_id() == window
                    && receipt.destination_window == window && receipt.key == key
            })
    }

    pub(super) fn transition_source_current(
        &self,
        receipt: note_editor_host::TransitionReceipt,
    ) -> bool {
        let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else { return false; };
        self.open && self.transition_pending && self.transition == receipt.transition
            && self.presentation_epoch == receipt.source_presentation
            && self.floating_mount == receipt.mount
            && self.host.window_id() == receipt.source_window
            && receipt.key == key
    }

    pub(super) fn focus_pending_destination(
        &self,
        receipt: note_editor_host::TransitionReceipt,
        focus: Option<EditorFocus>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.pending_transition_current(receipt, window.window_handle().window_id()) { return false; }
        let Some(handle) = self.pending_focus_handle(focus, cx) else { return false; };
        handle.focus(window, cx);
        self.pending_focus_is_exact(receipt, focus, window, cx)
    }

    fn pending_focus_is_exact(
        &self,
        receipt: note_editor_host::TransitionReceipt,
        focus: Option<EditorFocus>,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.pending_transition_current(receipt, window.window_handle().window_id())
            && self.pending_focus_handle(focus, cx).is_some_and(|handle| handle.is_focused(window))
    }

    pub(super) fn reconcile_pending_focus(
        &self,
        receipt: note_editor_host::TransitionReceipt,
        focus: Option<EditorFocus>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending_focus_is_exact(receipt, focus, window, cx) { return true; }
        if let Some(hidden) = focus.filter(|focus| self.visible_auxiliary_focus(Some(*focus)).is_none()) {
            return self.pending_focus_handle_for(hidden, cx).is_some_and(|handle| handle.is_focused(window))
                && self.focus_pending_destination(receipt, focus, window, cx);
        }
        let hidden = match self.mode {
            NoteViewMode::Edit => EditorFocus::Preview,
            NoteViewMode::Preview => EditorFocus::Body,
            NoteViewMode::Split => return false,
        };
        // The initial focus delivery may have preceded a checked settings save.
        // Repair it only while that exact prepared content still owns focus.
        focus.is_none_or(|focus| focus == hidden)
            && self.pending_focus_handle_for(hidden, cx).is_some_and(|handle| handle.is_focused(window))
            && self.focus_pending_destination(receipt, focus, window, cx)
    }

    fn begin_transition(
        &mut self,
        target: note_editor_host::Presentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<note_editor_host::TransitionReceipt, String> {
        if self.transition_pending || self.pending || self.decision.is_some() || !self.current(window, cx) {
            return Err("This Note Editor cannot change hosts while it is busy.".to_owned());
        }
        if self.presentation == target { return Err("This Note Editor already uses that presentation.".to_owned()); }
        if self.find_composing(window, cx) || self.aliases.composing(window, cx) {
            return Err("Finish the active text composition before changing the Note Editor window.".to_owned());
        }
        let receipt = self.issue_transition(target, window)?;
        cx.notify();
        Ok(receipt)
    }

    fn begin_inherited_popout(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<note_editor_host::TransitionReceipt, String> {
        if self.transition_pending || self.pending || self.decision.is_some()
            || self.presentation != note_editor_host::Presentation::Docked
        {
            return Err("The linked Note Editor is not ready for a separate native window.".to_owned());
        }
        if self.host.window_id() != window.window_handle().window_id() || self.find_composing(window, cx) || self.aliases.composing(window, cx) {
            return Err("Finish the active text composition before opening this linked note.".to_owned());
        }
        let receipt = self.issue_transition(note_editor_host::Presentation::Popout, window)?;
        cx.notify();
        Ok(receipt)
    }

    fn issue_transition(
        &mut self,
        target: note_editor_host::Presentation,
        window: &Window,
    ) -> Result<note_editor_host::TransitionReceipt, String> {
        let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else {
            return Err("The Note Editor has no retained workspace identity.".to_owned());
        };
        let source_window = window.window_handle().window_id();
        self.transition = self.transition.wrapping_add(1).max(1);
        self.transition_guard.store(self.transition, Ordering::Release);
        self.transition_pending = true;
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        self.message = Some(if target == note_editor_host::Presentation::Popout {
            "Preparing a separate Note Editor window…".into()
        } else {
            "Preparing to dock the Note Editor…".into()
        });
        Ok(note_editor_host::TransitionReceipt {
            key,
            mount: self.floating_mount,
            transition: self.transition,
            source_presentation: self.presentation_epoch,
            source_window,
            destination_window: WindowId::from(0),
        })
    }

    fn begin_closed_host_recovery(
        &mut self,
        host: note_editor_host::HostReceipt,
        destination_window: WindowId,
    ) -> Result<note_editor_host::TransitionReceipt, String> {
        let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else {
            return Err("The closed Note Editor host no longer owns its retained workspace identity.".to_owned());
        };
        let lost_host_current = self.native_host_liveness.as_ref().is_some_and(|(issued, lease)| {
            note_editor_host::closed_host_recovery_current(
                *issued,
                host,
                self.host.window_id(),
                self.floating_mount,
                self.presentation,
                self.transition_pending,
                lease.load(Ordering::Acquire),
            )
        });
        if key != host.key
            || !self.open
            || self.pending
            || !lost_host_current
        {
            return Err("The closed Note Editor host was superseded before draft recovery.".to_owned());
        }
        self.transition = self.transition.wrapping_add(1).max(1);
        self.transition_guard.store(self.transition, Ordering::Release);
        self.transition_pending = true;
        self.pending_presentation = None;
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        self.message = Some("Recovering the retained Note Editor draft into the launcher window…".into());
        Ok(note_editor_host::TransitionReceipt {
            key,
            mount: self.floating_mount,
            transition: self.transition,
            source_presentation: self.presentation_epoch,
            source_window: host.window,
            destination_window,
        })
    }

    fn closed_host_recovery_source_current(
        &self,
        receipt: note_editor_host::TransitionReceipt,
        host: note_editor_host::HostReceipt,
    ) -> bool {
        self.open
            && self.transition_pending
            && self.transition == receipt.transition
            && self.presentation_epoch == receipt.source_presentation
            && self.floating_mount == receipt.mount
            && self.host.window_id() == host.window
            && self.host_receipt() == Some(host)
            && receipt.key == host.key
            && receipt.destination_window != receipt.source_window
    }

    fn prepare_transition_destination(
        &mut self,
        receipt: note_editor_host::TransitionReceipt,
        target_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.prepare_destination(receipt, target_window, cx, false, true, None)
    }

    fn prepare_closed_host_recovery_destination(
        &mut self,
        receipt: note_editor_host::TransitionReceipt,
        host: note_editor_host::HostReceipt,
        target_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match self.prepare_destination(receipt, target_window, cx, true, true, None) {
            Ok(()) => Ok(()),
            Err(transfer_error) => {
                if !self.closed_host_recovery_source_current(receipt, host) || self.pending {
                    return Err(transfer_error);
                }
                self.prepare_destination(
                    receipt,
                    target_window,
                    cx,
                    true,
                    false,
                    Some(format!(
                        "The Note Editor draft was recovered, but native text history, selection, caret, or scroll could not transfer: {transfer_error}"
                    )),
                )
            }
        }
    }

    fn prepare_destination(
        &mut self,
        receipt: note_editor_host::TransitionReceipt,
        target_window: &mut Window,
        cx: &mut Context<Self>,
        allow_decision: bool,
        transfer_state: bool,
        recovery_warning: Option<String>,
    ) -> Result<(), String> {
        let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else {
            return Err("The Note Editor no longer owns its workspace identity.".to_owned());
        };
        if !self.transition_pending || self.transition != receipt.transition
            || self.presentation_epoch != receipt.source_presentation
            || key != receipt.key
            || self.floating_mount != receipt.mount
            || self.host.window_id() != receipt.source_window
            || target_window.window_handle().window_id() != receipt.destination_window
        {
            return Err("The Note Editor changed while its destination was being prepared.".to_owned());
        }
        if self.pending || (self.decision.is_some() && !allow_decision) {
            return Err("Finish the active Note Editor operation before changing windows.".to_owned());
        }
        let content = self.body.read(cx).value().to_string();
        let body = cx.new(|cx| TextareaState::new(target_window, cx).prefer_word_breaks(cx).context_menu(false).default_value(content).auto_grow(8, 24));
        if self.committed_quick_notes_wrap.is_some() {
            body.update(cx, |body, cx| body.set_readonly(true, cx));
        }
        let body_receipt = if transfer_state {
            Some(self.body.read(cx).preflight_transfer_to(&body.read(cx)).map_err(transfer_error_feedback)?)
        } else {
            None
        };
        let body_subscription = Self::subscribe_body_changes(&body, target_window, cx);
        let find = self.find.prepare_inputs(target_window, cx, transfer_state)?;
        let outline = self.outline.prepare_inputs(target_window, cx, transfer_state)?;
        let aliases = self.aliases.prepare(target_window, cx, transfer_state)?;
        self.pending_presentation = Some(PreparedPresentation {
            target_window: receipt.destination_window,
            target_host: target_window.window_handle(),
            body,
            body_receipt,
            body_subscription,
            find,
            outline,
            aliases,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            recovery_warning,
        });
        Ok(())
    }

    pub(super) fn cancel_transition(&mut self, transition: u64, message: Option<String>, cx: &mut Context<Self>) {
        if !self.transition_pending || self.transition != transition { return; }
        self.gesture_open = None;
        self.transition_guard.fetch_add(1, Ordering::AcqRel);
        self.transition_pending = false;
        self.pending_presentation = None;
        self.message = message;
        cx.notify();
    }

    fn retire_staged_quick_parent(&mut self, attempt: u64) -> bool {
        if !staged_quick_parent_attempt_matches(self.staged_quick_parent_attempt, attempt) {
            return false;
        }
        self.staged_quick_parent_attempt = None;
        self.open = false;
        self.transition_guard.fetch_add(1, Ordering::AcqRel);
        self.transition_pending = false;
        self.pending_presentation = None;
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        self.owner.retire();
        true
    }

    fn abandon_uncommitted_inherited(&mut self) {
        self.open = false;
        self.transition_pending = false;
        self.pending_presentation = None;
        self.transition_guard.fetch_add(1, Ordering::AcqRel);
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        self.owner.retire();
    }

    pub(super) fn commit_transition(
        &mut self,
        receipt: note_editor_host::TransitionReceipt,
        target: note_editor_host::Presentation,
        host: AnyWindowHandle,
        native: NativeWindow,
        host_liveness: Option<(note_editor_host::HostReceipt, Arc<AtomicBool>)>,
        floating_mount: Option<floating_workspace::MountIdentity>,
        source_host_current: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let floating_workspace::FloatingWindowKey::NoteEditor(current_key) = self.floating_key else {
            return Err("The Note Editor no longer owns its workspace identity.".to_owned());
        };
        let Some(prepared) = self.pending_presentation.take() else {
            return Err("The Note Editor destination was not prepared.".to_owned());
        };
        if !note_editor_host::switch_commit_current(
            receipt,
            current_key,
            self.transition,
            self.presentation_epoch,
            self.host.window_id(),
            host.window_id(),
            Some(prepared.target_window),
            self.floating_mount,
            source_host_current,
            prepared.target_host.window_id() == receipt.destination_window,
        ) {
            return Err("The Note Editor transition was superseded before its host switch.".to_owned());
        }
        let PreparedPresentation {
            target_window: _,
            target_host: _,
            body,
            body_receipt,
            body_subscription,
            mut find,
            mut outline,
            mut aliases,
            focus,
            resize_focus,
            recovery_warning,
        } = prepared;
        let outline_transfers = self.outline.validate_inputs(&mut outline, cx)?;
        let alias_transfers = self.aliases.validate(&mut aliases, cx)?;
        match (body_receipt, find.transfer_receipts.take()) {
            (Some(body_receipt), Some((query_receipt, replacement_receipt))) => {
                let body_transfer = self.body.read(cx).validate_transfer_to(&body.read(cx), body_receipt).map_err(transfer_error_feedback)?;
                let query_transfer = self.find.query.read(cx).validate_transfer_to(&find.query.read(cx), query_receipt).map_err(transfer_error_feedback)?;
                let replacement_transfer = self.find.replacement.read(cx).validate_transfer_to(&find.replacement.read(cx), replacement_receipt).map_err(transfer_error_feedback)?;

                let source_body = self.body.clone();
                let destination_body = body.clone();
                source_body.update(cx, |source, cx| destination_body.update(cx, |destination, cx| {
                    destination.apply_prevalidated_transfer_from(source, body_transfer, cx)
                })).map_err(transfer_error_feedback)?;
                let source_query = self.find.query.clone();
                let destination_query = find.query.clone();
                source_query.update(cx, |source, cx| destination_query.update(cx, |destination, cx| {
                    destination.apply_prevalidated_transfer_from(source, query_transfer, cx)
                })).map_err(transfer_error_feedback)?;
                let source_replacement = self.find.replacement.clone();
                let destination_replacement = find.replacement.clone();
                source_replacement.update(cx, |source, cx| destination_replacement.update(cx, |destination, cx| {
                    destination.apply_prevalidated_transfer_from(source, replacement_transfer, cx)
                })).map_err(transfer_error_feedback)?;
            }
            (None, None) => {}
            _ => return Err("The prepared Note Editor contains incomplete native editor transfer receipts.".to_owned()),
        }
        self.outline.install_inputs(outline, outline_transfers, cx)?;
        self.aliases.install(aliases, alias_transfers, cx)?;

        self.body = body;
        self._subscription = body_subscription;
        self.find.install_inputs(find);
        self.focus = focus;
        self.resize_focus = resize_focus;
        self.host = host;
        self.native = Some(native);
        self.native_host_liveness = host_liveness;
        self.presentation = target;
        if target == note_editor_host::Presentation::Popout {
            self.staged_quick_parent_attempt = None;
            self.attached_collapsed = false;
            self.collapse_return_focus = None;
        }
        if let Some(mount) = floating_mount { self.floating_mount = mount; }
        self.transition_pending = false;
        self.transition_guard.fetch_add(1, Ordering::AcqRel);
        self.presentation_epoch = self.presentation_epoch.wrapping_add(1).max(1);
        // A closed native host may recover its decision into an attached Note.
        // Its old window's hints and painted geometry cannot follow it.
        if let Some(Decision::Close { jump, .. }) = &mut self.decision {
            *jump = scoped_jump::ScopedJump::new(CLOSE_JUMP_SURFACE, jump.controller.fresh());
        }
        self.native_host_transition = if target == note_editor_host::Presentation::Popout {
            receipt.transition
        } else {
            0
        };
        self.native_host_presentation = if target == note_editor_host::Presentation::Popout {
            self.presentation_epoch
        } else {
            0
        };
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        self.sync_preview_sections(cx);
        self.refresh_find_presentation(cx);
        if let Some(host) = &self.print_preview {
            host.view.update(cx, |preview, cx| {
                preview.invalidate_output();
                cx.notify();
            });
        }
        self.message = recovery_warning;
        cx.notify();
        Ok(())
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
        self.note.title.clone()
    }

    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.owns_focus(window, cx)
    }

    fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window)
            || self.attached_title_has_focus(window, cx)
    }

    fn attached_title_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.presentation == note_editor_host::Presentation::Docked
            && self.attached_title_focus.contains_focused(window, cx)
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
            if self.attached_collapsed {
                self.attached_title_focus.focus(window, cx);
            } else {
                self.focus.focus(window, cx);
            }
        }
    }

    pub(super) fn focus_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.attached_collapsed {
            self.attached_title_focus.focus(window, cx);
        } else if matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split) {
            self.body.focus_handle(cx).focus(window, cx);
        } else {
            self.preview
                .read(cx)
                .focus_handle()
                .clone()
                .focus(window, cx);
        }
    }
    pub(super) fn focus_attached_window(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Decision::Close { controls, .. }) = &self.decision && !self.pending {
            controls[2].focus(window, cx);
        } else {
            self.focus_content(window, cx);
        }
    }
    fn new(
        destination: Destination,
        settings: NoteSettings,
        note_ui_state_path: PathBuf,
        images_as_links: bool,
        external_open: NoteExternalOpen,
        show_details: bool,
        more_limit: usize,
        save_on_close: bool,
        always_overwrite: bool,
        confirm_discard: bool,
        root: WeakEntity<RootWindow>,
        font_size: Entity<NoteFontSize>,
        backlink_todos: backlinks::TodoFeed,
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
        let body = cx.new(|cx| TextareaState::new(window, cx).prefer_word_breaks(cx).context_menu(false).auto_grow(8, 24));
        body.update(cx, |body, cx| {
            body.set_value(note.content.clone(), window, cx)
        });
        let preview_source = body.read(cx).value();
        let (sections, message) = sections::Sections::new(
            note_ui_state_path, &preview_source, &note.slug,
            settings.collapsible_sections_enabled && settings.collapsed_sections_persist
                && matches!(identity, Identity::Existing(_)),
        );
        let preview_todos = backlinks::PreviewTodos::capture(&backlink_todos);
        let literal_headings = if settings.collapsible_sections_enabled {
            sections.entries()
        } else {
            &[]
        };
        let (initial_preview, preview_source_map) = image_upload::project_rich_note_preview_with_todos(
            &preview_source, &note.slug, images_as_links, settings.task_lists_enabled, settings.callouts_enabled,
            &preview_todos.labels, literal_headings,
        );
        let preview_tasks = Arc::new(if settings.task_lists_enabled {
            tasks::TaskMarkers::new(&preview_source, &initial_preview, &preview_source_map)
        } else { tasks::TaskMarkers::default() });
        let preview = cx.new(|cx| TextViewState::markdown(&initial_preview, cx));
        let preview_projection: Arc<str> = initial_preview.into();
        let preview_ready = preview_projection_current(preview.read(cx).rendered_text().source(), &preview_projection);
        let mut observed_parse = preview.read(cx).committed_parse_revision();
        let preview_observer = cx.observe(&preview, move |view: &mut Self, preview, cx| {
            let ready = preview_projection_current(preview.read(cx).rendered_text().source(), &view.preview_projection);
            let parse = preview.read(cx).committed_parse_revision();
            if ready != view.preview_ready || parse != observed_parse {
                view.preview_ready = ready;
                observed_parse = parse;
                cx.notify();
            }
            view.sync_preview_sections(cx);
            view.sync_find_preview(cx);
        });
        let font_size_observer = cx.observe(&font_size, |_, _, cx| cx.notify());
        let link_revision = Arc::new(AtomicU64::new(0));
        let subscription = Self::subscribe_body_changes(&body, window, cx);
        let find = find::FindOwner::new(window, cx);
        let outline = outline::Outline::new(&settings, window, cx);
        let baseline = note.content.clone();
        let mode = supported_view_mode(&settings, settings.default_view_mode);
        let mut editor = Self {
            open: true,
            root,
            host: window.window_handle(),
            native,
            visibility,
            admission,
            floating_key,
            floating_mount,
            presentation: note_editor_host::Presentation::Docked,
            transition: 0,
            transition_guard: Arc::new(AtomicU64::new(0)),
            transition_pending: false,
            native_host_transition: 0,
            native_host_presentation: 0,
            native_host_liveness: None,
            pending_presentation: None,
            staged_quick_parent_attempt: None,
            pending_open_feedback: None,
            gesture_open: None,
            owner,
            mount,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            external_open_focus: cx.focus_handle(),
            attached_title_focus: cx.focus_handle(),
            attached_collapsed: false,
            collapse_return_focus: None,
            collapse_press: None,
            external_open: ExternalOpenPreference { choice: external_open, revision: 0 },
            save_reservations,
            save_attempt: 0,
            body,
            font_size,
            _font_size_observer: font_size_observer,
            find,
            sections,
            details: details::Details::new(show_details, more_limit),
            details_focus: cx.focus_handle(),
            backlinks: backlinks::Backlinks::default(),
            backlink_todos,
            preview_todos,
            aliases: aliases::Aliases::new(&note.aliases, window, cx),
            outline,
            preview,
            preview_scroll: ScrollHandle::new(),
            preview_projection,
            preview_source,
            preview_source_map,
            preview_tasks,
            diagram_cards: fence::Cards::default(),
            preview_ready,
            _preview_observer: preview_observer,
            link_revision,
            _subscription: subscription,
            notes_wake,
            note,
            identity,
            baseline,
            mode,
            markdown_menu: None,
            tag_query: Default::default(),
            image_query: Default::default(),
            note_link_query: Default::default(),
            export_in_progress: false,
            image_upload_in_progress: false,
            presentation_epoch: 1,
            settings,
            print_preview: None,
            child_forms: child_form::FormHosts::default(),
            images_as_links,
            save_on_close,
            always_overwrite,
            confirm_discard,
            pending: false,
            committed_quick_notes_wrap: None,
            decision: None,
            decision_epoch: Arc::new(AtomicU64::new(0)),
            focus_guard: None,
            activation_guard: None,
            message,
        };
        editor.sync_preview_sections(cx);
        editor.refresh_backlinks(cx);
        editor
    }

    fn subscribe_body_changes(
        body: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(body, window, |view: &mut Self, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                view.find.model.content_changed();
                view.link_revision.fetch_add(1, Ordering::AcqRel);
                view.update_projected_preview(cx);
                view.refresh_backlinks_after_edit(cx);
                view.settle_outline_move(cx);
                if let Some(host) = &view.print_preview {
                    let content = view.preview_source.clone();
                    host.view.update(cx, |preview, cx| preview.replace_source(content, cx));
                }
                cx.notify();
            }
        })
    }
    #[inline(never)]
    fn preview_quote_cards(&self, text: TextView, ready: bool, cx: &App) -> TextView {
        if !ready || self.preview_source_map.callouts.is_empty() { return text; }
        let cards = self.preview_source_map.callouts.clone();
        let palette = super::appearance::current(cx).palette;
        let fill = super::appearance::to_hsla(palette.panel_surface);
        let stroke = super::appearance::to_hsla(palette.control_border);
        text.source_quote_cards(move |quote| {
            let index = cards.binary_search_by_key(&quote.start, |card| card.quote.start).ok()?;
            let card = &cards[index];
            (card.quote == quote).then_some(SourceQuoteCard { fill, stroke })
        })
    }

    fn update_projected_preview(&mut self, cx: &mut Context<Self>) {
        self.clear_find_preview(cx);
        let source = self.body.read(cx).value();
        if source != self.preview_source { self.details.invalidate_source(); }
        self.sections.update_projection((source != self.preview_source).then_some(source.as_str()));
        self.preview_source = source;
        let literal_headings = if self.settings.collapsible_sections_enabled {
            self.sections.entries()
        } else {
            &[]
        };
        let (projected, map) = image_upload::project_rich_note_preview_with_todos(
            &self.preview_source, &self.note.slug, self.images_as_links, self.settings.task_lists_enabled,
            self.settings.callouts_enabled, &self.preview_todos.labels, literal_headings,
        );
        self.preview_tasks = Arc::new(if self.settings.task_lists_enabled {
            tasks::TaskMarkers::new(&self.preview_source, &projected, &map)
        } else { tasks::TaskMarkers::default() });
        self.preview.update(cx, |preview, cx| preview.set_text(&projected, cx));
        self.preview_projection = projected.into();
        self.preview_source_map = map;
        self.preview_ready = preview_projection_current(
            self.preview.read(cx).rendered_text().source(), &self.preview_projection,
        );
        self.sync_preview_sections(cx);
        self.sync_find_preview(cx);
    }

    fn apply_view_settings(&mut self, settings: &NoteSettings, cx: &mut Context<Self>) {
        let tasks_were_interactive = self.settings.can_render_interactive_tasks();
        let sections_were_enabled = self.settings.collapsible_sections_enabled;
        let sections_changed = sections_were_enabled != settings.collapsible_sections_enabled;
        let task_lists_changed = self.settings.task_lists_enabled != settings.task_lists_enabled;
        let callouts_changed = self.settings.callouts_enabled != settings.callouts_enabled;
        if self.settings.backlinks_enabled != settings.backlinks_enabled {
            self.settings.backlinks_enabled = settings.backlinks_enabled;
            self.refresh_backlinks(cx);
        }
        self.settings.rich_markdown_enabled = settings.rich_markdown_enabled;
        self.settings.split_view_enabled = settings.split_view_enabled;
        self.settings.task_lists_enabled = settings.task_lists_enabled;
        self.settings.interactive_checkboxes_enabled = settings.interactive_checkboxes_enabled;
        self.settings.collapsible_sections_enabled = settings.collapsible_sections_enabled;
        self.settings.collapsed_sections_persist = settings.collapsed_sections_persist;
        self.settings.callouts_enabled = settings.callouts_enabled;
        self.settings.aliases_enabled = settings.aliases_enabled;
        self.settings.templates_enabled = settings.templates_enabled;
        let tasks_are_interactive = self.settings.can_render_interactive_tasks();
        if task_lists_changed || callouts_changed || sections_changed || tasks_were_interactive != tasks_are_interactive {
            self.link_revision.fetch_add(1, Ordering::AcqRel);
        }
        if sections_were_enabled && !self.settings.collapsible_sections_enabled {
            self.sections.clear_when_disabled();
        }
        let mode = supported_view_mode(&self.settings, self.mode);
        let disappearing_focus = if mode != self.mode {
            let disappearing_focus = if mode == NoteViewMode::Edit {
                self.preview.read(cx).focus_handle().clone()
            } else {
                self.body.focus_handle(cx)
            };
            self.mode = mode;
            self.link_revision.fetch_add(1, Ordering::AcqRel);
            if self.markdown_menu.as_ref().is_some_and(|menu| menu.preview_image.is_some()) {
                self.markdown_menu = None;
            }
            Some(disappearing_focus)
        } else { None };
        if task_lists_changed || callouts_changed || sections_changed {
            self.update_projected_preview(cx);
        } else {
            self.sync_preview_sections(cx);
        }
        self.apply_outline_preferences(settings, cx);
        if let Some(disappearing_focus) = disappearing_focus {
            self.refresh_find_presentation(cx);
            let revision = self.link_revision.load(Ordering::Acquire);

            let editor = cx.entity().downgrade();
            let host = self.host;
            let mount = self.mount.clone();
            cx.defer(move |app| {
                let _ = host.update(app, |_, window, app| {
                    let Some(editor) = editor.upgrade() else { return; };
                    if window.has_active_dialog(app) { return; }
                    let should_refocus = {
                        let view = editor.read(app);
                        mount.is_current() && mount.matches(&view.mount)
                            && view.link_revision.load(Ordering::Acquire) == revision
                            && view.mode == mode
                            && disappearing_focus.contains_focused(window, app)
                            && view.view_settings_focus_host_current(editor.entity_id(), window, app)
                    };
                    if should_refocus {
                        // This updates GPUI's local focus without activating the native host.
                        editor.update(app, |view, cx| view.focus_content(window, cx));
                    }
                });
            });
        } else {
            self.sync_find_preview(cx);
        }
        cx.notify();
    }

    fn view_settings_focus_host_current(&self, editor: EntityId, window: &Window, cx: &App) -> bool {
        if !self.open || self.transition_pending || self.pending || self.decision.is_some()
            || self.admission.is_fenced() || self.host.window_id() != window.window_handle().window_id()
        { return false; }
        let Some(native) = self.native.filter(|native| native_window_is_valid(*native)) else { return false; };
        let Some(root) = self.root.upgrade() else { return false; };
        let root = root.read(cx);
        if root.note_editors.editor_by_entity_id(editor).is_none() { return false; }
        if let Some(host) = self.host_receipt() {
            self.native_host_liveness.as_ref().is_some_and(|(issued, live)| {
                *issued == host && live.load(Ordering::Acquire)
            }) && root.inherited_note_host_current(note_editor_host::InheritedSource {
                key: host.key, native, host,
            }, cx)
        } else {
            self.presentation == note_editor_host::Presentation::Docked
                && root.native_window == Some(native)
                && root.root_window.is_some_and(|host| host.window_id() == self.host.window_id())
                && root.floating_workspace.is_mounted(self.floating_key, self.floating_mount)
        }
    }
    fn dirty(&self, cx: &App) -> bool {
        self.committed_quick_notes_wrap.is_none()
            && self.body.read(cx).value().as_str() != self.baseline
    }
    fn set_decision(&mut self, decision: Option<Decision>) -> u64 {
        let revision = self.decision_epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.decision = decision;
        revision
    }

    fn close_decision_current(&self, revision: u64, mount: &utility_mount::MountReceipt) -> bool {
        matches!(&self.decision, Some(Decision::Close { .. }))
            && decision_receipt_current(&self.decision_epoch, revision, mount)
            && mount.matches(&self.mount)
    }
    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        editor_blocks_close(
            self.open,
            self.mount.is_current(),
            self.pending,
            self.decision.is_some(),
            self.dirty(cx),
            self.save_on_close,
            matches!(&self.identity, Identity::NewDraft(_))
                && self.committed_quick_notes_wrap.is_none(),
        )
            || (self.open && self.transition_pending)
    }
    fn removal_target_slug(&self) -> Option<&str> {
        (self.open && self.mount.is_current()).then(|| match &self.identity {
            Identity::Existing(current) => current.as_str(),
            Identity::NewDraft(target) => target.as_str(),
        })
    }
    fn markdown_menu_available(&self) -> bool {
        self.open && !self.pending && !self.transition_pending && self.decision.is_none()
            && matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split)
    }

    fn open_markdown_menu(&mut self, position: Point<Pixels>, origin: MarkdownMenuOrigin, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.markdown_menu_available() || self.markdown_menu.is_some() || !self.current(window, cx) {
            return false;
        }
        let body = self.body.clone();
        let input = body.read(cx);
        let source = input.value();
        let selection = input.selected_range();
        let table_context = table_cell_at_byte(&source, selection.start).ok()
            .map(|(table, row, _)| (row > 0, table.alignments().len() > 1));
        let source_too_large = source.len() > multi_launcher::notes_markdown::MAX_MARKDOWN_SOURCE_BYTES;
        let export_disabled = source_too_large || self.export_in_progress;
        let has_selection = !selection.is_empty();
        let reversed = input.is_selection_reversed();
        let mount = self.mount.clone();
        let action = Rc::new(std::cell::Cell::new(None));
        let picked = action.clone();
        let tag_action = action.clone();
        let image_action = action.clone();
        let image_query = self.image_query.clone();
        let todo_action = action.clone();
        let tag_query = self.tag_query.clone();
        let note_link_query = self.note_link_query.clone();
        let note_link_action = action.clone();
        let source_slug = self.note.slug.clone();
        let presentation_epoch = self.presentation_epoch;
        let return_focus = body.focus_handle(cx);
        let action_context = return_focus.clone();
        let tag_return_focus = return_focus.clone();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            let menu = if matches!(origin, MarkdownMenuOrigin::Source) { menu.min_w(px(108.0)).max_w(px(114.0)) } else { menu };
            let item = move |label: &'static str, insertion: MarkdownInsertion| {
                let picked = picked.clone();
                context_menu_item(label).on_click(move |_, _, _| {
                    picked.set(Some(insertion.clone()));
                })
            };
            let authoring_items = move |menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>| {
                let blocks = item.clone();
                let tables = item.clone();
                use multi_launcher::notes_markdown::MarkdownExportFormat;
                menu.item(item("Add Checkbox", MarkdownInsertion::Checkbox))
                    .item(item("Insert Timestamp", MarkdownInsertion::Timestamp))
                    .item(item("Insert Link...", MarkdownInsertion::InsertLink))
                    .item(item("Convert plain links", MarkdownInsertion::ConvertPlainLinks))
                    .separator()
                    .when(source_too_large, |menu| menu.label("Markdown exports are limited to 1 MiB."))
                    .item(item("Export Markdown…", MarkdownInsertion::Export(MarkdownExportFormat::Markdown)).disabled(export_disabled))
                    .item(item("Export HTML…", MarkdownInsertion::Export(MarkdownExportFormat::Html)).disabled(export_disabled))
                    .item(item("Export / Print…", MarkdownInsertion::PrintPreview).disabled(export_disabled))
                    .item(item("Bold Selection", MarkdownInsertion::Inline(MarkdownInlineFormat::Strong)))
                    .item(item("Italic Selection", MarkdownInsertion::Inline(MarkdownInlineFormat::Emphasis)))
                    .item(item("Strikethrough Selection", MarkdownInsertion::Inline(MarkdownInlineFormat::Strike)))
                    .item(item("Inline Code", MarkdownInsertion::Inline(MarkdownInlineFormat::Code)))
                    .submenu("Block snippet", window, cx, move |menu, window, _| {
                        let menu = fit_context_menu(menu, window);
                        let block = |label, snippet| blocks(label, MarkdownInsertion::Block(snippet));
                        menu.item(block("Heading 1", MarkdownBlockSnippet::Heading { level: 1 }))
                            .item(block("Heading 2", MarkdownBlockSnippet::Heading { level: 2 }))
                            .item(block("Heading 3", MarkdownBlockSnippet::Heading { level: 3 }))
                            .separator()
                            .item(block("Quote", MarkdownBlockSnippet::Quote))
                            .item(block("Bullet list", MarkdownBlockSnippet::Bullet))
                            .item(block("Task item", MarkdownBlockSnippet::Task { checked: false }))
                            .item(block("Code fence", MarkdownBlockSnippet::CodeFence { language: "text".into() }))
                            .item(block("Wiki link", MarkdownBlockSnippet::WikiLink))
                    })
                    .submenu("Table", window, cx, move |menu, window, _| {
                        let menu = fit_context_menu(menu, window);
                        use TableEditOperation::*;
                        let table_item = |label, operation| tables(label, MarkdownInsertion::Table(operation));
                        let menu = menu
                            .item(table_item("Insert 2-column table", InsertTable))
                            .item(tables("Insert custom table…", MarkdownInsertion::CustomTable));
                        if let Some((remove_row, remove_column)) = table_context {
                            menu.separator()
                                .item(table_item("Insert row below", InsertRowBelow))
                                .item(table_item("Remove row", RemoveRow).disabled(!remove_row))
                                .item(table_item("Insert column right", InsertColumnRight))
                                .item(table_item("Remove column", RemoveColumn).disabled(!remove_column))
                                .item(table_item("Set current cell from selection", ReplaceCellWithSelection).disabled(!has_selection))
                        } else {
                            menu
                        }
                    })
                    .separator()
                    .item(item("Insert NOTE callout", MarkdownInsertion::InsertCallout("note")))
                    .item(item("Insert WARNING callout", MarkdownInsertion::InsertCallout("warning")))
                    .item(item("Insert TODO callout", MarkdownInsertion::InsertCallout("todo")))
                    .item(item("Wrap selection in callout", MarkdownInsertion::WrapCallout))
            };
            let menu = menu.action_context(action_context);
            match origin {
                MarkdownMenuOrigin::Source => {
                    let root_menu = cx.weak_entity();
                    let link_menu = root_menu.clone();
                    let image_menu = root_menu.clone();
                    let image_focus = tag_return_focus.clone();
                    let link_focus = tag_return_focus.clone();
                    menu.submenu("Markdown", window, cx, move |menu, window, cx| {
                        authoring_items(fit_context_menu(menu, window), window, cx)
                    })
                        .separator()
                        .submenu("Insert link", window, cx, move |menu, window, cx| {
                            tags::add_reference_picker(menu, link_menu.clone(), note_link_action.clone(),
                                link_focus.clone(), note_link_query.clone(),
                                tags::ReferenceCatalog::Notes(source_slug.clone()), window, cx)
                        })
                        .submenu("Insert image", window, cx, move |menu, window, cx| {
                            tags::add_reference_picker(menu, image_menu.clone(), image_action.clone(),
                                image_focus.clone(), image_query.clone(),
                                tags::ReferenceCatalog::Images, window, cx)
                        })
                        .submenu("Link todo", window, cx, move |menu, window, _| {
                            load_todos_or_last_good(TODO_FILE).into_iter().take(12).fold(
                                fit_context_menu(menu, window).label("Select existing todo"),
                                |menu, todo| {
                                    let label = format!("@todo:{} {}", todo.note_reference_id(), todo.text);
                                    let action = todo_action.clone();
                                    menu.item(context_menu_item(label).on_click(move |_, _, _| {
                                        action.set(Some(MarkdownInsertion::LinkTodo(todo.clone())));
                                    }))
                                },
                            )
                        })
                        .submenu("Insert tag", window, cx, move |menu, window, cx| {
                            tags::add_reference_picker(menu, root_menu.clone(), tag_action.clone(),
                                tag_return_focus.clone(), tag_query.clone(), tags::ReferenceCatalog::Tags, window, cx)
                        })
                }
                MarkdownMenuOrigin::Toolbar => {
                    let height = (window.viewport_size().height - px(70.)).max(px(40.));
                    authoring_items(menu.max_h(height).scrollable(true), window, cx)
                }
            }
        });
        let popup_focus = menu.focus_handle(cx);
        let owner = cx.weak_entity();
        let source_mount = mount.clone();
        let dismiss = window.subscribe(&menu, cx, move |dismissed, _: &DismissEvent, window, app| {
            let _ = owner.update(app, |view, cx| {
                if !view.markdown_menu.as_ref().is_some_and(|open| open.menu == dismissed) {
                    return;
                }
                view.markdown_menu = None;
                cx.notify();
                let owner = cx.weak_entity();
                let action = action.take();
                let body = body.clone();
                let source = source.clone();
                let selection = selection.clone();
                let return_focus = return_focus.clone();
                let popup_focus = popup_focus.clone();
                let mount = source_mount.clone();
                window.defer(cx, move |window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if !view.markdown_menu_available() || view.markdown_menu.is_some()
                            || view.presentation_epoch != presentation_epoch
                            || !mount.matches(&view.mount) || !mount.is_current()
                            || !window.is_window_active() || view.body != body
                            || window.focused(cx).is_some_and(|focus| focus != return_focus && !popup_focus.contains(&focus, window))
                        {
                            return;
                        }
                        return_focus.focus(window, cx);
                        let Some(action) = action else { return; };
                        if !view.current(window, cx) { return; }
                        if matches!(action, MarkdownInsertion::LinkNewNote) {
                            view.open_child_form(child_form::ChildKind::LinkNew, source, selection, window, cx);
                            return;
                        }
                        if matches!(action, MarkdownInsertion::InsertLink) {
                            view.open_child_form(child_form::ChildKind::InsertLink, source, selection, window, cx);
                            return;
                        }
                        if matches!(action, MarkdownInsertion::CustomTable) {
                            view.open_custom_table(source, selection, window, cx);
                            return;
                        }
                        if matches!(action, MarkdownInsertion::ConvertPlainLinks) {
                            if body.read(cx).value() == source {
                                view.review_plain_links(window, cx);
                            }
                            return;
                        }
                        if matches!(action, MarkdownInsertion::UploadImage | MarkdownInsertion::CaptureImage) {
                            let origin = if matches!(action, MarkdownInsertion::CaptureImage) {
                                image_upload::ImageOrigin::Screenshot
                            } else {
                                image_upload::ImageOrigin::Upload
                            };
                            view.start_image_insert(origin, source, selection, reversed, window, cx);
                            return;
                        }
                        if let MarkdownInsertion::Export(format) = action {
                            view.start_note_export(format, source, window, cx);
                            return;
                        }
                        if matches!(action, MarkdownInsertion::PrintPreview) {
                            view.open_print_preview(source, window, cx);
                            return;
                        }
                        let mut linked_todo = false;
                        let failure = body.update(cx, |input, cx| {
                            if input.value() != source || input.selected_range() != selection || input.marked_text_range(window, cx).is_some()
                                || !source.is_char_boundary(selection.start) || !source.is_char_boundary(selection.end)
                            {
                                return None;
                            }
                            let (range, text) = match action {
                                MarkdownInsertion::Checkbox => {
                                    let caret = if reversed { selection.start } else { selection.end };
                                    (caret..caret, "- [ ] ".to_owned())
                                }
                                MarkdownInsertion::InsertCallout(kind) => {
                                    let caret = if reversed { selection.start } else { selection.end };
                                    (caret..caret, multi_launcher::notes_markdown::mutations::note_callout_template(kind))
                                }
                                MarkdownInsertion::WrapCallout => {
                                    if selection.is_empty() {
                                        return None;
                                    }
                                    let (text, body) = multi_launcher::notes_markdown::mutations::note_callout_wrap(
                                        &source[selection.clone()], "note",
                                    );
                                    let selected = selection.start + body.start..selection.start + body.end;
                                    input.set_selected_range_with_direction(selection, reversed, cx);
                                    input.replace(text, window, cx);
                                    input.set_selected_range_with_direction(selected, false, cx);
                                    return None;
                                }
                                MarkdownInsertion::LinkTodo(todo) => {
                                    if !load_todos_or_last_good(TODO_FILE).contains(&todo) {
                                        return Some(STALE_TODO_LINK.into());
                                    }
                                    linked_todo = true;
                                    let caret = if reversed { selection.start } else { selection.end };
                                    let preceding = source[..caret].chars().next_back();
                                    (caret..caret, todo.note_reference_after(preceding))
                                }
                                MarkdownInsertion::InsertNoteLink(target) => {
                                    let still_current = note::note_link_menu_targets_snapshot().into_iter()
                                        .any(|current| current.slug == target.slug && current.display_title() == target.display_title);
                                    if !still_current {
                                        return Some("The selected note changed. Reopen Insert link and select it again.".into());
                                    }
                                    (selection, format!("[[{}]]", target.display_title))
                                }
                                MarkdownInsertion::InsertImage(image) => {
                                    if !note::assets_dir().join(&image).is_file() {
                                        return Some("The selected image is no longer available. Reopen Insert image and try again.".into());
                                    }
                                    (selection, format!("![{image}](assets/{image})"))
                                }
                                MarkdownInsertion::InsertTag(tag) => (selection, tag),
                                MarkdownInsertion::Timestamp => (
                                    selection,
                                    chrono::Local::now().format("%Y%m%d-%H%M%S%.3f").to_string(),
                                ),
                                MarkdownInsertion::Inline(format @ (MarkdownInlineFormat::Strong | MarkdownInlineFormat::Emphasis)) => {
                                    return match inline_selection_edit(&source, selection, format) {
                                        Ok(Some((edit, inner))) => {
                                            input.set_selected_range_with_direction(edit.range(), reversed, cx);
                                            input.replace(edit.replacement().to_owned(), window, cx);
                                            input.set_selected_range_with_direction(inner, reversed, cx);
                                            None
                                        }
                                        Ok(None) => None,
                                        Err(error) => Some(error.to_string()),
                                    };
                                }
                                MarkdownInsertion::Inline(format) => {
                                    match prepare_inline_format(&source, selection, format) {
                                        Ok(edit) => (edit.range(), edit.replacement().to_owned()),
                                        Err(error) => return Some(error.to_string()),
                                    }
                                }
                                MarkdownInsertion::Table(operation) => {
                                    match prepare_table_edit(&source, selection, operation) {
                                        Ok(edit) => (edit.range(), edit.replacement().to_owned()),
                                        Err(error) => return Some(error.to_string()),
                                    }
                                }
                                MarkdownInsertion::Block(snippet) => {
                                    match prepare_block_snippet(&source, selection, snippet) {
                                        Ok(edit) => (edit.range(), edit.replacement().to_owned()),
                                        Err(error) => return Some(error.to_string()),
                                    }
                                }
                                MarkdownInsertion::InsertLink | MarkdownInsertion::LinkNewNote | MarkdownInsertion::UploadImage | MarkdownInsertion::CaptureImage | MarkdownInsertion::CustomTable | MarkdownInsertion::ConvertPlainLinks | MarkdownInsertion::Export(_) | MarkdownInsertion::PrintPreview => return None,
                            };
                            input.set_selected_range_with_direction(range, reversed, cx);
                            input.replace(text, window, cx);
                            None
                        });
                        if let Some(error) = failure {
                            view.message = Some(error);
                            cx.notify();
                        } else if linked_todo && view.message.as_deref() == Some(STALE_TODO_LINK) {
                            view.message = None;
                            cx.notify();
                        }
                    });
                });
            });
        });
        self.markdown_menu = Some(MarkdownMenu { position, menu: menu.clone(), mount, preview_image: None, _dismiss: dismiss, _input: None, _drag_activation: None });
        menu.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    fn note_font_size(&self, cx: &App) -> Pixels {
        self.font_size.read(cx).effective(appearance::current(cx).metrics.body_text_size)
    }

    fn change_note_font_size(
        &mut self,
        step: FontSizeStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending || self.decision.is_some() || self.markdown_menu.is_some()
            || !self.current(window, cx) || self.find_composing(window, cx)
            || self.aliases.composing(window, cx) || self.outline.composing(window, cx)
        {
            return false;
        }
        self.font_size.update(cx, |size, cx| {
            if size.step(step) {
                cx.notify();
            }
        });
        true
    }

    #[inline(never)]
    fn markdown_source(&self, cx: &mut Context<Self>) -> AnyElement {
        let font_size = self.note_font_size(cx);
        let family = if cx.has_global::<NoteSourceFontRegistered>() {
            NOTE_SOURCE_FONT.into()
        } else {
            cx.theme().mono_font_family.clone()
        };
        div().id("note-editor-markdown-source").flex_1().min_w(px(0.0)).min_h(px(0.0)).overflow_hidden()
            .child(Textarea::new(&self.body).xsmall().h(relative(1.0)).min_h(px(0.0))
                .bg(cx.theme().background)
                .font_family(family).text_size(font_size)
                .line_height(font_size * 1.45)
                .readonly(self.pending || self.transition_pending).aria_label("Note Markdown"))
            .on_mouse_down(MouseButton::Right, cx.listener(|view, event: &MouseDownEvent, window, cx| {
                if view.open_markdown_menu(event.position, MarkdownMenuOrigin::Source, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let modifiers = event.keystroke.modifiers;
                if markdown_source_menu_shortcut(event.keystroke.key.as_str(), modifiers, event.is_held)
                    && view.body.focus_handle(cx).is_focused(window)
                {
                    let position = view.body.read(cx).input_bounds().origin;
                    if view.open_markdown_menu(position, MarkdownMenuOrigin::Source, window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }
            })).into_any_element()
    }

    #[inline(never)]
    fn render_markdown_menu(&mut self) -> Option<AnyElement> {
        let menu = self.markdown_menu.as_ref()?;
        let available = if let Some(image) = &menu.preview_image {
            image.presentation == self.presentation_epoch && self.preview_image_menu_available()
        } else {
            self.markdown_menu_available()
        };
        if !available || !menu.mount.matches(&self.mount) || !menu.mount.is_current() {
            self.markdown_menu = None;
            return None;
        }
        let popup = if menu.preview_image.is_some() {
            menu.menu.clone().into_any_element()
        } else {
            context_menu_rows(menu.menu.clone()).into_any_element()
        };
        Some(deferred(anchored().position(menu.position).snap_to_window_with_margin(px(8.0))
            .anchor(Anchor::TopLeft).child(popup))
            .with_priority(gpui_kit::base::POPUP_PRIORITY).into_any_element())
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
                self.keep_editing(window, cx);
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
        self.host_current(window, cx)
            && self.root.upgrade().is_some_and(|root| {
                root.read(cx)
                    .external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }

    fn host_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open
            && self.mount.is_current()
            && !self.transition_pending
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
                        self.presentation == note_editor_host::Presentation::Popout,
                    )
                    && self.host_receipt().is_none_or(|receipt| {
                        self.native_host_liveness.as_ref().is_some_and(|(issued, live)| {
                            *issued == receipt && live.load(Ordering::Acquire)
                        })
                    })
            })
    }
    fn open_preview_link(&mut self, href: &str, revision: u64, presentation: u64, source_slug: &str, source_path: &std::path::Path, mount: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.decision.is_some() || !self.current(window, cx)
            || !matches!(self.mode, NoteViewMode::Preview | NoteViewMode::Split) || !self.settings.rich_preview_enabled()
            || !mount.is_current() || !mount.matches(&self.mount)
            || !preview_receipt_current(revision, self.link_revision.load(Ordering::Acquire), presentation, self.presentation_epoch, source_slug, source_path, &self.note) { return; }
        if !preview_projection_current(self.preview.read(cx).rendered_text().source(), &self.preview_projection)
            || self.body.update(cx, |body, cx| body.marked_text_range(window, cx).is_some()) { return; }
        if self.preview_source_map.todo_occurrence(href).is_some() {
            self.open_preview_todo(href, window, cx);
            return;
        }
        if let Some(target) = self.preview_source_map.task_wiki_target(href).map(str::to_owned) {
            self.open_checked_note_link(NoteLinkTarget::DetailsQuery(target), NoteLinkOrigin::Preview, presentation, source_slug, source_path, mount, window, cx);
            return;
        }
        if self.images_as_links && let Some(span) = image_upload::image_preview_link_range(href) {
            self.open_preview_image_link(span, window, cx);
            return;
        }
        let Ok(url) = url::Url::parse(href) else { return; };
        if matches!(url.scheme(), "http" | "https") {
            self.open_checked_external_link(details::ExternalNoteLink::Web(href.to_owned()), None, mount, window, cx);
            return;
        }
        if url.scheme() == "file" {
            self.open_checked_external_link(details::ExternalNoteLink::File(url), None, mount, window, cx);
            return;
        }
        let Some(slug) = multi_launcher::notes_markdown::links::note_url_slug(&url).filter(|slug| !slug.is_empty()).map(str::to_owned) else { return; };
        if slug == self.note.slug { return; }
        self.open_checked_note_link(NoteLinkTarget::ExactSlug(slug), NoteLinkOrigin::Preview, presentation, source_slug, source_path, mount, window, cx);
    }

    #[inline(never)]
    fn open_checked_note_link(&mut self, target: NoteLinkTarget, origin: NoteLinkOrigin, presentation: u64, source_slug: &str, source_path: &std::path::Path, mount: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) {
        let details_origin = matches!(&origin, NoteLinkOrigin::Details(_));
        let Some(native) = self.native else { return; };
        let source_presentation = self.presentation;
        let inherited_source = if source_presentation == note_editor_host::Presentation::Popout {
            let floating_workspace::FloatingWindowKey::NoteEditor(key) = self.floating_key else { return; };
            let Some(source) = self.root.upgrade().and_then(|root| {
                root.read(cx).note_native_hosts.get(key).map(|host| note_editor_host::InheritedSource {
                    key,
                    native: host.native,
                    host: host.receipt,
                })
            }) else { return; };
            if source.native != native
                || source.host.window != window.window_handle().window_id()
                || current_foreground_identity() != Some(native.identity)
            { return; }
            Some(source)
        } else {
            None
        };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let revoked = lease.clone();
        let guard = cx.on_blur(&focus, window, move |_, _, _| { revoked.store(false, Ordering::Release); });
        let attempt = self.link_revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        cx.notify();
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
                && json_utility::native_host_current(
                    &visibility,
                    host_revision,
                    Some(native),
                    source_presentation == note_editor_host::Presentation::Popout,
                );
            if !current() { return None; }
            let version = note::note_version();
            let destination = target.resolve(|| current() && note::note_version() == version);
            (current() && note::note_version() == version).then_some((version, destination))
        });
        let host = self.host;
        let source_window = host.window_id();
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
                        || view.presentation != source_presentation
                        || view.host.window_id() != source_window
                        || !focus.is_focused(window) || !view.current(window, cx)
                        || view.pending || view.decision.is_some()
                        || (source_presentation == note_editor_host::Presentation::Docked
                            && view.visibility.request_revision.load(Ordering::Acquire) != host_revision) { return false; }
                    let source_current = match &origin {
                        NoteLinkOrigin::Details(details) => view.details_link_source_current(*details, &receipt, window, cx),
                        NoteLinkOrigin::Preview => preview_projection_current(view.preview.read(cx).rendered_text().source(), &view.preview_projection),
                        NoteLinkOrigin::Backlink(row) => view.backlink_row_current(row, window, cx),
                    };
                    source_current
                        && !view.body.update(cx, |body, cx| body.marked_text_range(window, cx).is_some())
                }).unwrap_or(false);
                if !source_is_current { return; }
                let Some((version, destination)) = result.filter(|(version, _)| note::note_version() == *version) else {
                    let _ = weak.update(cx, |view, cx| {
                        view.message = Some("That note link is missing, ambiguous, or changed. Refresh and try again.".into());
                        cx.notify();
                    });
                    return;
                };
                let (destination, notice) = match destination {
                    Ok(settled) => settled,
                    Err(error) => {
                        let _ = weak.update(cx, |view, cx| {
                            view.message = Some(if details_origin {
                                error.to_string()
                            } else {
                                "That note link is missing, ambiguous, or changed. Refresh and try again.".into()
                            });
                            cx.notify();
                        });
                        return;
                    }
                };
                let Some(root_entity) = root.upgrade() else { return; };
                if let Some(notice) = notice {
                    let preferences = &root_entity.read(cx).external_launch_preferences;
                    let toast = preferences.enable_toasts && preferences.show_error_toasts;
                    let inline = preferences.show_inline_errors;
                    let _ = weak.update(cx, |view, cx| {
                        view.report_broken_details_link(notice, inline, toast, window, cx);
                    });
                }
                if source_presentation == note_editor_host::Presentation::Docked {
                    let _ = root_entity.update(cx, |root, cx| {
                        if note::note_version() == version
                            && root.native_window == Some(native)
                            && current_foreground_identity() == Some(native.identity)
                            && json_utility::native_host_current(&root.root_visibility, host_revision, Some(native), false)
                            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                        {
                            root.mount_note_destination(destination, native, window, cx, None, None, None);
                        }
                    });
                } else if let Some(inherited_source) = inherited_source {
                    let source_current = root_entity.update(cx, |root, cx| {
                        root.inherited_note_host_current(inherited_source, cx)
                            && root.native_window.is_some_and(native_window_is_valid)
                            && current_foreground_identity() == Some(native.identity)
                            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                    });
                    if !source_current { return; }
                    let root_window_and_native = root_entity.update(cx, |root, _| {
                        Some((root.root_window?, root.native_window?))
                    });
                    let Some((root_window, root_native)) = root_window_and_native else { return; };
                    let _ = update_kit_window_content(root_window, &root_entity, cx, |root, root_window, cx| {
                        if note::note_version() == version
                            && root.inherited_note_host_current(inherited_source, cx)
                            && root.native_window == Some(root_native)
                            && current_foreground_identity() == Some(native.identity)
                            && native_window_is_valid(native)
                            && !root.restart_admission.is_fenced()
                        {
                            root.mount_note_destination(
                                destination,
                                root_native,
                                root_window,
                                cx,
                                Some(inherited_source),
                                None,
                                None,
                            );
                        }
                    });
                }
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || self.pending {
            return;
        }
        let committed_wrap = self.committed_quick_notes_wrap.is_some();
        if committed_wrap && !self.apply_pending_quick_notes_wrap(window, cx) {
            return;
        }
        match close_policy(
            self.dirty(cx),
            self.save_on_close,
            self.confirm_discard,
            matches!(&self.identity, Identity::NewDraft(_))
                && !committed_wrap,
        ) {
            ClosePolicy::Close => self.retire(window, cx),
            ClosePolicy::Save => {
                self.expand_attached_editor(window, cx);
                self.save(AfterSave::Close, window, cx);
            }
            ClosePolicy::Decide => {
                let Some(root) = self.root.upgrade() else { return };
                let jump = scoped_jump::ScopedJump::new(CLOSE_JUMP_SURFACE, root.read(cx).search_jump_mode.fresh());
                self.expand_attached_editor(window, cx);
                let controls = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
                controls[2].focus(window, cx);
                let keys = self.close_decision_keys(controls[2].clone(), cx);
                self.set_decision(Some(Decision::Close { controls, jump, _keys: keys }));
                cx.notify();
            }
        }
    }

    pub(super) fn handle_close_decision_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending || window.has_active_prompt() || !self.current(window, cx)
            || !scoped_jump::host_matches(
                self.native,
                self.host.window_id() == window.window_handle().window_id(),
                self.presentation == note_editor_host::Presentation::Popout
                    || (self.visibility.active.load(Ordering::Acquire) && self.visibility.visible.load(Ordering::Acquire)),
                window.is_window_active(),
                receipt,
            )
        {
            return false;
        }
        let Some(Decision::Close { controls, jump, .. }) = &mut self.decision else { return false };
        if !controls.iter().any(|control| control.is_focused(window))
            || !jump.controller.should_process_key_down(receipt)
        {
            return false;
        }
        let frame = jump.frame.borrow();
        let retired = jump.controller.reconcile_frame(frame.as_ref());
        let outcome = jump.controller.process_key_down(receipt, frame.as_ref(), jump.generation);
        if let Some(id) = outcome.selected_target
            && frame.as_ref().is_some_and(|frame| frame.has_target(&id))
            && let Some(choice) = CloseChoice::from_target(&id, jump.generation)
        {
            // Only an explicit subsequent button activation may save or discard.
            controls[choice as usize].focus(window, cx);
        }
        if retired || outcome.repaint { cx.notify(); }
        outcome.consumed
    }

    fn close_decision_keys(&self, keep: FocusHandle, cx: &mut Context<Self>) -> Subscription {
        // Kit's Root Tab actions run before raw key capture. Save also moves
        // focus to the issuing content, beyond a prompt-only focus trap.
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        cx.intercept_keystrokes(move |event, window, app| {
            let key = event.keystroke.key.as_str();
            let modifiers = event.keystroke.modifiers;
            if window.default_prevented() || !matches!(key, "tab" | "enter" | "space")
                || modifiers.control || modifiers.alt || modifiers.platform || modifiers.function
            {
                return;
            }
            let handled = owner.update(app, |view, cx| {
                let Some(Decision::Close { controls, .. }) = &view.decision else { return false };
                if controls[2] != keep || !mount.matches(&view.mount) || !mount.is_current()
                    || !view.owns_focus(window, cx) || !view.current(window, cx)
                {
                    return false;
                }
                if view.pending { return true; }
                if key != "tab" { return false; }
                let next = controls.iter().position(|control| control.is_focused(window))
                    .map(|index| (index + if modifiers.shift { 2 } else { 1 }) % controls.len())
                    .unwrap_or(2);
                controls[next].focus(window, cx);
                true
            }).unwrap_or(false);
            if handled {
                window.prevent_default();
                app.stop_propagation();
            }
        })
    }

    fn keep_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_decision(None);
        self.focus_content(window, cx);
        cx.notify();
    }

    fn expand_attached_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.attached_collapsed {
            return;
        }
        self.attached_collapsed = false;
        let focus = self.collapse_return_focus.take();
        self.focus_existing(focus, window, cx);
        cx.notify();
    }

    fn toggle_attached_editor(
        &mut self,
        previous_focus: Option<Option<EditorFocus>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending || self.decision.is_some() || self.markdown_menu.is_some()
            || self.find_composing(window, cx) || self.aliases.composing(window, cx)
            || self.outline.composing(window, cx)
        {
            return;
        }
        if self.attached_collapsed {
            self.expand_attached_editor(window, cx);
        } else {
            self.collapse_return_focus = previous_focus
                .unwrap_or_else(|| self.capture_focus(window, cx))
                .filter(|focus| *focus != EditorFocus::Pane);
            self.attached_collapsed = true;
            self.attached_title_focus.focus(window, cx);
            cx.notify();
        }
    }
    fn retire(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_print_preview(cx);
        self.close_child_forms(cx);
        let owns = self.owns_focus(window, cx);
        let root = self.root.clone();
        let entity = cx.entity_id();
        let key = self.floating_key;
        let native = self.native;
        let presentation = self.presentation;
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        self.open = false;
        self.owner.retire();
        self.backlinks.clear();
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        self.set_decision(None);
        self.baseline = self.note.content.clone();
        self.body.update(cx, |body, cx| {
            body.set_value(self.baseline.clone(), window, cx)
        });
        let mut retiring_native = None;
        let _ = root.update(cx, |root, cx| {
            root.note_editors.remove_entity(entity);
            root.floating_workspace.retire(key);
            if let floating_workspace::FloatingWindowKey::NoteEditor(window_key) = key
                && let Some(receipt) = root.note_native_hosts.get(window_key).map(|host| host.receipt)
                && let Some(host) = root.retire_note_editor_host(receipt, cx)
            {
                host.view.update(cx, |host, _| host.set_editor(None));
                let retiring = note_editor_host::RetiringWindow {
                    window: host.window,
                    native: host.native,
                };
                retiring_native = Some(retiring);
                root.note_retiring_windows.push(retiring);
            }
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
                root.focus_focused_floating_window(window, cx);
            }
            cx.notify();
        });
        if presentation == note_editor_host::Presentation::Popout {
            let _ = window.remove_window();
            if let Some(retiring) = retiring_native {
                let root = root.clone();
                cx.spawn(async move |_, cx| {
                    while native_window_is_valid(retiring.native) {
                        cx.background_executor().timer(Duration::from_millis(40)).await;
                    }
                    if let Some(root) = root.upgrade() {
                        let _ = root.update(cx, |root, cx| {
                            root.note_retiring_windows.retain(|window| window.window.window_id() != retiring.window.window_id());
                            cx.notify();
                        });
                    }
                }).detach();
            }
        }
        cx.notify();
    }
    pub(super) fn wrap_links_from_quick_notes(
        &mut self,
        source: super::quick_notes::BrowseNoteActionSource,
        destination: QuickNotesWrapDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let window_id = window.window_handle().window_id();
        let active_dialog = window.has_active_dialog(cx);
        if self.pending
            || self.decision.is_some()
            || !source.source_is_current()
            || !self.quick_notes_wrap_destination_current(&destination, window_id, active_dialog)
            || self.body.update(cx, |body, cx| body.marked_text_range(window, cx).is_some())
        {
            return false;
        }
        let report = multi_launcher::notes_markdown::links::wrap_plain_urls(self.body.read(cx).value().as_str());
        if report.wrapped == 0 {
            self.message = Some("No unwrapped links found.".to_owned());
            cx.notify();
            return true;
        }
        self.save_from_quick_notes(source, destination, report.content, window, cx);
        true
    }

    fn save(&mut self, after: AfterSave, window: &mut Window, cx: &mut Context<Self>) {
        self.save_with_origin(after, None, None, window, cx);
    }

    fn save_from_quick_notes(
        &mut self,
        source: super::quick_notes::BrowseNoteActionSource,
        destination: QuickNotesWrapDestination,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_with_origin(AfterSave::Stay, Some((source, destination, content)), None, window, cx);
    }

    fn save_with_origin(
        &mut self,
        after: AfterSave,
        quick_notes_origin: Option<(
            super::quick_notes::BrowseNoteActionSource,
            QuickNotesWrapDestination,
            String,
        )>,
        alias_edit: Option<aliases::AliasEdit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_with_choice(after, quick_notes_origin, alias_edit, None, window, cx);
    }

    fn save_with_choice(
        &mut self,
        after: AfterSave,
        quick_notes_origin: Option<(
            super::quick_notes::BrowseNoteActionSource,
            QuickNotesWrapDestination,
            String,
        )>,
        alias_edit: Option<aliases::AliasEdit>,
        retry: Option<(note::EditorSaveChoice, Option<aliases::AliasInputReset>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if alias_edit.as_ref().is_some_and(|edit| {
            !self.aliases_visible() || !edit.matches_source(&self.body.read(cx).value())
                || self.committed_quick_notes_wrap.is_some()
        }) {
            return;
        }
        if quick_notes_origin.is_none() && self.committed_quick_notes_wrap.is_some() {
            if !self.current(window, cx) || !self.apply_pending_quick_notes_wrap(window, cx) {
                return;
            }
        }
        let window_id = window.window_handle().window_id();
        let active_dialog = window.has_active_dialog(cx);
        let destination_ready = quick_notes_origin.as_ref().is_none_or(|(_, destination, _)| {
            self.quick_notes_wrap_destination_current(destination, window_id, active_dialog)
        });
        let origin_ready = quick_notes_origin.as_ref().is_none_or(|(source, _, _)| {
            source.source_is_current()
        });
        if self.pending
            || !destination_ready
            || !origin_ready
            || (quick_notes_origin.is_none() && !self.current(window, cx))
        {
            return;
        }
        let floating_workspace::FloatingWindowKey::NoteEditor(reservation_key) = self.floating_key else {
            return;
        };
        let presentation = self.presentation;
        let host_receipt = self.host_receipt();
        let source_window = self.host.window_id();
        let Some(native) = self.native else { return; };
        let source_host = SaveHostReceipt {
            key: reservation_key,
            mount: self.floating_mount,
            presentation,
            window: source_window,
            native,
            native_host: host_receipt,
        };
        if !matches!(
            (presentation, host_receipt),
            (note_editor_host::Presentation::Docked, None)
                | (note_editor_host::Presentation::Popout, Some(_))
        ) {
            return;
        }
        let host_liveness = host_receipt.and_then(|receipt| {
            self.native_host_liveness.as_ref()
                .filter(|(issued, lease)| *issued == receipt && lease.load(Ordering::Acquire))
                .map(|(_, lease)| Arc::clone(lease))
        });
        if host_receipt.is_some() && host_liveness.is_none() {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        if let Some(edit) = &alias_edit {
            self.apply_admitted_alias_edit(edit, window, cx);
        }
        if quick_notes_origin.is_none() {
            self.focus_content(window, cx);
        }
        let close_decision = (matches!(after, AfterSave::Close) && self.decision.is_some())
            .then(|| self.decision_epoch.load(Ordering::Acquire));
        let issuing_focus = quick_notes_origin.is_none().then(|| {
            if matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split) {
                self.body.focus_handle(cx)
            } else if self.settings.rich_preview_enabled() {
                self.preview.read(cx).focus_handle().clone()
            } else {
                self.focus.clone()
            }
        });
        self.pending = true;
        self.body.update(cx, |body, cx| body.set_readonly(true, cx));
        let lease = Arc::new(AtomicBool::new(true));
        if quick_notes_origin.is_none() {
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
        }
        let completion_lease = lease.clone();
        let original = self.note.clone();
        let is_new = matches!(&self.identity, Identity::NewDraft(_));
        let old_identity = self.identity.clone();
        self.save_attempt = self.save_attempt.wrapping_add(1).max(1);
        let save_attempt = self.save_attempt;
        let editor_id = cx.entity_id();
        let issued_receipt = SaveAttemptReceipt {
            editor: editor_id,
            identity: old_identity.clone(),
            host: source_host,
            attempt: save_attempt,
        };
        let reservation_registry = self.save_reservations.clone();
        let worker_reservation_registry = reservation_registry.clone();
        let content = quick_notes_origin.as_ref().map_or_else(
            || self.body.read(cx).value().to_string(),
            |(_, _, content)| content.clone(),
        );
        let saved_input = content.clone();
        let input_revision = self.link_revision.load(Ordering::Acquire);
        let (choice, alias_input_reset) = retry.unwrap_or_else(|| {
            let policy = if self.always_overwrite {
                note::EditorSaveChoice::AlwaysOverwrite
            } else {
                note::EditorSaveChoice::Ask
            };
            (policy, alias_edit.and_then(|edit| edit.input_reset))
        });
        let retry_review = match &choice {
            note::EditorSaveChoice::Overwrite(review) | note::EditorSaveChoice::SaveAsNew(review) => Some(review.clone()),
            _ => None,
        };
        let quick_notes_source = quick_notes_origin
            .as_ref()
            .map(|(source, _, _)| source.clone());
        let receipt = self.mount.clone();
        let worker_receipt = receipt.clone();
        let admission = self.admission.clone();
        let visibility = self.visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let worker_host_liveness = host_liveness.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                let destination_visibility_current =
                    presentation == note_editor_host::Presentation::Popout
                        || visibility.is_current(
                            revision,
                            visibility.visible.load(Ordering::Acquire),
                        );
                let destination_live = native_window_is_valid(native)
                    && destination_visibility_current
                    && worker_host_liveness.as_ref().is_none_or(|host| host.load(Ordering::Acquire));
                let direct_target_authority = json_utility::native_host_current(
                    &visibility,
                    revision,
                    Some(native),
                    presentation == note_editor_host::Presentation::Popout,
                ) && current_foreground_identity() == Some(native.identity);
                let source_authority = quick_notes_source
                    .as_ref()
                    .map(super::quick_notes::BrowseNoteActionSource::source_is_current);
                worker_receipt.is_current()
                    && !admission.is_fenced()
                    && lease.load(Ordering::Acquire)
                    && save_worker_authority_current(
                        destination_live,
                        direct_target_authority,
                        source_authority,
                    )
            };
            let reserve = |slug: &str, path: &std::path::Path| {
                reserve_save_destination(
                    &worker_reservation_registry,
                    reservation_key,
                    SaveReservation {
                        attempt: save_attempt,
                        slug: slug.to_owned(),
                        path: path.to_owned(),
                    },
                )
            };
            let result = if is_new && quick_notes_source.is_none() {
                note::write_editor_first_note_if(&original, &content, choice, current, reserve)
            } else if is_new {
                note::write_plain_new_note_if_with_reservation(&original, &content, current, reserve)
                    .map(note::EditorFirstSave::Written)
            } else {
                note::write_quick_note_if(QuickNoteDraft::Editor { original: &original, content: &content }, current)
                    .map(note::EditorFirstSave::Written)
            };
            (permit, result)
        });
        let host = self.host;
        let root = self.root.clone();
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let outcome = match result {
                Ok(note::EditorFirstSave::Written(saved)) => Ok((saved, None)),
                Ok(note::EditorFirstSave::BackupWarning { saved, warning }) => Ok((saved, Some(warning))),
                Ok(note::EditorFirstSave::Conflict(review)) => Err((Some(review), None)),
                Err(error) => {
                    let retry = retry_review.filter(|_| !error.is::<note::RefreshNoteConflict>());
                    Err((retry, Some(format!("Could not save note: {error:#}"))))
                }
            };
            let (saved, backup_warning) = match outcome {
                Ok(saved) => saved,
                Err((review, message)) => {
                    let settled = root.update(cx, |root, cx| {
                        let Some(editor) = root.note_editors.editor_by_entity_id(editor_id) else {
                            return false;
                        };
                        let (current_receipt, mount_current, pending) = {
                            let view = editor.read(cx);
                            (
                                view.save_attempt_receipt(editor_id),
                                receipt.is_current() && receipt.matches(&view.mount),
                                view.pending,
                            )
                        };
                        if !save_attempt_receipt_current(
                            &issued_receipt,
                            current_receipt.as_ref(),
                            mount_current,
                            pending,
                            root.note_editors.save_attempt_owner_current(&issued_receipt),
                            root.note_save_host_owner(issued_receipt.host),
                        ) {
                            return false;
                        }
                        editor.update(cx, |view, cx| {
                            view.clear_save_reservation(save_attempt);
                            view.pending = false;
                            view.focus_guard = None;
                            view.activation_guard = None;
                            view.body.update(cx, |body, cx| body.set_readonly(false, cx));
                            view.message = message.clone().or_else(|| Some("Note exists. Save again to review the conflict.".into()));
                            cx.notify();
                        });
                        cx.notify();
                        true
                    });
                    clear_save_reservation(&reservation_registry, reservation_key, save_attempt);
                    if settled.unwrap_or(false) && (review.is_some() || close_decision.is_some()) {
                        let _ = host.update(cx, |_, window, cx| {
                            let _ = weak.update(cx, |view, cx| {
                                if !receipt.is_current() || !receipt.matches(&view.mount)
                                    || !completion_lease.load(Ordering::Acquire)
                                    || (presentation == note_editor_host::Presentation::Docked
                                        && revision != view.visibility.request_revision.load(Ordering::Acquire))
                                    || !issuing_focus.as_ref().is_some_and(|focus| focus.is_focused(window))
                                    || !view.current(window, cx)
                                    || view.save_attempt_receipt(editor_id).as_ref() != Some(&issued_receipt)
                                    || view.link_revision.load(Ordering::Acquire) != input_revision
                                    || view.body.read(cx).value().as_str() != saved_input
                                {
                                    return;
                                }
                                if let Some(review) = review {
                                    view.show_save_conflict(
                                        issued_receipt, review, after, alias_input_reset, message, window, cx,
                                    );
                                } else if close_decision.is_some_and(|epoch| view.close_decision_current(epoch, &receipt))
                                    && let Some(Decision::Close { controls, .. }) = &view.decision
                                {
                                    controls[2].focus(window, cx);
                                }
                            });
                        });
                    }
                    return;
                }
            };
            let (saved_note, mut save_message) = match saved {
                QuickNoteWrite::Published(note) => (note, None),
                QuickNoteWrite::Committed { note, cache_error } => (
                    note, Some(format!("Saved, but the notes list could not refresh: {cache_error:#}")),
                ),
            };
            let keep_open = backup_warning.is_some();
            if let Some(warning) = backup_warning {
                save_message = Some(format!("{}. {warning:#}", save_message.as_deref().unwrap_or("Saved")));
            }
            let acknowledgement = {
                root.update(cx, |root, cx| {
                    let Some(editor) = root.note_editors.editor_by_entity_id(editor_id) else {
                        return SaveCommitAck::Rejected;
                    };
                    let (current_receipt, mount_current, pending) = {
                        let view = editor.read(cx);
                        (
                            view.save_attempt_receipt(editor_id),
                            receipt.is_current() && receipt.matches(&view.mount),
                            view.pending,
                        )
                    };
                    if !save_attempt_receipt_current(
                        &issued_receipt,
                        current_receipt.as_ref(),
                        mount_current,
                        pending,
                        root.note_editors.save_attempt_owner_current(&issued_receipt),
                        root.note_save_host_owner(issued_receipt.host),
                    ) {
                        return SaveCommitAck::Rejected;
                    }
                    let new_identity = existing_identity(&saved_note);
                    let reservation_matches = !matches!(&old_identity, Identity::NewDraft(_))
                        || editor.read(cx).save_reservation_matches(save_attempt, &saved_note);
                    let identity_can_rekey =
                        root.note_editors.can_rekey(editor_id, &old_identity, &new_identity);
                    let promoted = reservation_matches
                        && identity_can_rekey
                        && root.note_editors.rekey(
                            editor_id,
                            &old_identity,
                            new_identity.clone(),
                            promotion_receipt_for_save(&old_identity, &saved_note, save_attempt),
                        );
                    let promotion_error = if promoted {
                        None
                    } else if !reservation_matches {
                        Some("The note was saved, but its destination reservation no longer matches this editor. The saved destination remains reserved while this draft is retained.")
                    } else if !identity_can_rekey {
                        Some("The note was saved, but another editor owns this slug from a different file. Its destination remains reserved while this draft is retained.")
                    } else {
                        Some("The note was saved, but its editor identity could not be promoted. Its destination remains reserved while this draft is retained.")
                    };
                    let published = save_message.is_none();
                    let external = SavedExternalOpen::from_publication(after, published, promoted, &issued_receipt, &saved_note);
                    let quick_notes_wrap = quick_notes_origin.is_some();
                    let wrap_settled = editor.update(cx, |view, cx| {
                        view.focus_guard = None;
                        view.activation_guard = None;
                        view.message = match promotion_error {
                            Some(error) => Some(match save_message {
                                Some(saved_message) => format!("{saved_message}. {error}"),
                                None => error.to_owned(),
                            }),
                            None => save_message,
                        };
                        view.notes_wake.notify();
                        if promoted && !same_identity(&view.identity, &new_identity) {
                            view.presentation_epoch = view.presentation_epoch.wrapping_add(1).max(1);
                        }
                        let canonicalized_draft = promoted && matches!(view.identity, Identity::NewDraft(_));
                        if promoted { view.sections.rekey(&view.note.slug, &saved_note.slug); }
                        view.note = saved_note;
                        if promoted {
                            view.identity = new_identity.clone();
                        }
                        view.refresh_backlinks(cx);
                        if canonicalized_draft && view.has_folded_sections() { view.persist_section_state(); }
                        if quick_notes_wrap {
                            let Some(receipt) = view.save_attempt_receipt(editor_id) else {
                                return false;
                            };
                            if receipt.host != issued_receipt.host
                                || receipt.attempt != issued_receipt.attempt
                            {
                                return false;
                            }
                            view.committed_quick_notes_wrap = Some(CommittedQuickNotesWrap {
                                content: saved_input.clone(),
                                receipt,
                            });
                            view.pending = false;
                        } else {
                            view.pending = false;
                            // The write settles its close prompt even if promotion
                            // fails or focus moved. Retiring the editor separately
                            // requires promotion and the issuing host/focus lease.
                            if close_decision.is_some_and(|epoch| view.close_decision_current(epoch, &receipt)) {
                                view.set_decision(None);
                            }
                            view.body.update(cx, |body, cx| body.set_readonly(false, cx));
                            view.baseline = saved_input;
                            view.link_revision.fetch_add(1, Ordering::AcqRel);
                            view.update_projected_preview(cx);
                        }
                        cx.notify();
                        true
                    });
                    if !wrap_settled {
                        SaveCommitAck::Rejected
                    } else if quick_notes_origin.is_some() {
                        SaveCommitAck::WrapReady
                    } else if promoted {
                        SaveCommitAck::Promoted(external)
                    } else {
                        SaveCommitAck::Settled
                    }
                }).unwrap_or(SaveCommitAck::Rejected)
            };
            if let SaveCommitAck::Promoted(external) = acknowledgement {
                let _ = host.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if let Some(reset) = alias_input_reset
                            && receipt.is_current() && receipt.matches(&view.mount)
                            && view.save_attempt == save_attempt
                            && view.host.window_id() == window.window_handle().window_id()
                            && reset.input.read(cx).value() == reset.original
                        {
                            reset.input.update(cx, |input, cx| input.set_value(reset.replacement, window, cx));
                        }
                        if let Some(external) = external {
                            if receipt.is_current() && receipt.matches(&view.mount) {
                                view.launch_saved_external(external, window, cx);
                            }
                            return;
                        }
                        let focus_lease_current = if presentation == note_editor_host::Presentation::Docked {
                            issued_receipt_current(
                                &completion_lease,
                                revision,
                                view.visibility.request_revision.load(Ordering::Acquire),
                            )
                        } else {
                            completion_lease.load(Ordering::Acquire)
                        };
                        if !receipt.is_current()
                            || !receipt.matches(&view.mount)
                            || !focus_lease_current
                            || view.presentation != presentation
                            || view.host.window_id() != source_window
                            || view.host_receipt() != host_receipt
                            || !json_utility::native_host_current(
                                &view.visibility,
                                revision,
                                view.native,
                                presentation == note_editor_host::Presentation::Popout,
                            )
                            || !view.current(window, cx)
                            || !issuing_focus.as_ref().is_some_and(|focus| focus.is_focused(window))
                        {
                            return;
                        }
                        match after {
                            AfterSave::Close if !keep_open => view.retire(window, cx),
                            AfterSave::Stay | AfterSave::Close => view.focus_content(window, cx),
                            AfterSave::OpenExternal(_) => {}
                        }
                        cx.notify();
                    });
                });
            } else if matches!(acknowledgement, SaveCommitAck::WrapReady) {
                let committed_receipt = root
                    .update(cx, |root, cx| {
                        root.note_editors
                            .editor_by_entity_id(editor_id)
                            .and_then(|editor| {
                                editor
                                    .read(cx)
                                    .committed_quick_notes_wrap
                                    .as_ref()
                                    .map(|committed| committed.receipt.clone())
                            })
                    })
                    .ok()
                    .flatten();
                if let Some(committed_receipt) = committed_receipt {
                    let _ = host.update(cx, |_, window, cx| {
                        let _ = root.update(cx, |root, cx| {
                            root.settle_quick_notes_wrap(
                                editor_id,
                                &committed_receipt,
                                window,
                                cx,
                            )
                        });
                    });
                }
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    #[inline(never)]
    fn launch_saved_external(&mut self, external: SavedExternalOpen, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.save_attempt_receipt(cx.entity_id());
        let admitted = !self.pending && self.current(window, cx) && current.as_ref().is_some_and(|receipt| {
            self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.note_editors.save_attempt_owner_current(receipt)
                    && root.note_save_host_owner(receipt.host).is_some_and(|owner| save_host_owner_matches(receipt.host, owner))
            })
        });
        match external.launch_if_current(current.as_ref(), &self.note.path, admitted, note::spawn_external) {
            Ok(SavedExternalOpenOutcome::Stale | SavedExternalOpenOutcome::Launched) => {}
            Ok(SavedExternalOpenOutcome::Skipped) => {
                self.message = Some("Saved, but the note was not opened externally because this editor is no longer active.".to_owned());
                cx.notify();
            }
            Err(error) => {
                self.message = Some(format!("Failed to open note externally: {error}"));
                cx.notify();
            }
        }
    }
}

pub(super) fn attached_frame(
    root: WeakEntity<RootWindow>,
    view: Entity<NoteEditor>,
    key: floating_workspace::FloatingWindowKey,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
) -> AnyElement {
    AttachedFrame { root, view, key, palette, metrics }.into_any_element()
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<NoteEditor>,
    key: floating_workspace::FloatingWindowKey,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
}

#[derive(Clone)]
struct AttachedTitleAction {
    editor: WeakEntity<NoteEditor>,
    mount: utility_mount::MountReceipt,
    presentation: u64,
}

struct AttachedCollapsePress {
    mount: utility_mount::MountReceipt,
    presentation: u64,
    down: MouseDownEvent,
    focus: Option<EditorFocus>,
}

impl AttachedTitleAction {
    fn current(&self, view: &NoteEditor, window: &mut Window, cx: &mut Context<NoteEditor>) -> bool {
        view.presentation == note_editor_host::Presentation::Docked
            && view.presentation_epoch == self.presentation
            && self.mount.matches(&view.mount)
            && view.current(window, cx)
    }

    fn capture_collapse(&self, down: &MouseDownEvent, window: &mut Window, cx: &mut App) {
        if down.button != MouseButton::Left {
            return;
        }
        let _ = self.editor.update(cx, |view, cx| {
            view.collapse_press = self.current(view, window, cx).then(|| AttachedCollapsePress {
                mount: self.mount.clone(),
                presentation: self.presentation,
                down: down.clone(),
                focus: view.capture_focus(window, cx),
            });
        });
    }

    fn dispatch(&self, close: bool, down: Option<MouseDownEvent>, window: &mut Window, cx: &mut App) {
        let action = self.clone();
        window.defer(cx, move |window, cx| {
            let _ = action.editor.update(cx, |view, cx| {
                if !action.current(view, window, cx) {
                    return;
                }
                if close {
                    view.ensure_focus(window, cx);
                    view.request_close(window, cx);
                } else {
                    let press = view.collapse_press.take();
                    let focus = down.and_then(|down| {
                        press.filter(|press| {
                            press.mount.matches(&action.mount)
                                && press.presentation == action.presentation
                                && press.down.button == down.button
                                && press.down.position == down.position
                                && press.down.click_count == down.click_count
                                && press.down.modifiers == down.modifiers
                        }).map(|press| press.focus)
                    });
                    view.toggle_attached_editor(focus, window, cx);
                }
            });
        });
    }
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.clone()
            .update(app, |root, cx| self.frame(root, window, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    #[inline(never)]
    fn frame(
        self,
        root: &mut RootWindow,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> Option<AnyElement> {
        let Self { ref view, ref key, palette, metrics, .. } = self;
        let editor = view.read(cx);
        let mount = editor.floating_mount_identity();
        let title = editor.title();
        let title_focus = editor.attached_title_focus.clone();
        let collapsed = editor.attached_collapsed;
        let controls_disabled = editor.pending || editor.transition_pending || editor.decision.is_some();
        let action = AttachedTitleAction {
            editor: view.downgrade(),
            mount: editor.mount.clone(),
            presentation: editor.presentation_epoch,
        };
        let note_key = editor.floating_key();
        if note_key != *key || !root.floating_workspace.is_mounted(*key, mount) {
            return None;
        }
        let viewport = root.floating_workspace.client_viewport_for(*key)?;
        let mut content_size = root.note_editor_factory_size();
        if !collapsed && !root.floating_workspace.has_explicit_size(*key) {
            let available_width = (viewport.width - 32.0).max(content_size.width);
            let aliases_width = editor.details_aliases_width(available_width - 18.0, window, cx);
            let heading_width = editor.attached_heading_width(available_width - 18.0, window, cx);
            content_size.width = content_size.width.max(aliases_width.max(heading_width) + 18.0);
            content_size.height = content_size.height.max(editor.attached_content_height());
        }
        let Some(fitted) = root.floating_workspace.fit_content_sized_client_window(
            *key,
            content_size,
            collapsed.then_some(ATTACHED_TITLE_HEIGHT),
        ) else {
            return None;
        };
        let title_height = ATTACHED_TITLE_HEIGHT;
        let floating_workspace::FloatingWindowKey::NoteEditor(window_id) = *key else {
            return None;
        };
        let window_key = *key;
        let resize_focus = editor.resize_focus_handle();
        let suffix = window_id.0;
        let Some(title_capture) = root.floating_workspace.reserve_capture(
            *key,
            mount,
            floating_workspace::PointerKind::Move,
        ) else {
            return None;
        };
        let title_payload = FloatingWorkspacePointerPayload {
            capture: title_capture,
            resize: None,
            geometry: if collapsed { fitted.drag_visible_size() } else { fitted },
        };
        let title_mouse_down = title_payload.clone();
        let title_drag = title_payload.clone();
        let title_double_click = action.clone();
        let title_drag_region = div()
            .id("note-editor-title-drag")
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        title_double_click.dispatch(false, None, window, cx);
                    } else {
                        root.begin_floating_workspace_pointer_capture(
                            &title_mouse_down, event.position, window, cx,
                        );
                    }
                    cx.stop_propagation();
                }),
            )
            .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
            .child(Label::new(title.clone()).text_size(px(metrics.heading_text_size)).truncate());
        let collapse_action = action.clone();
        let collapse_capture = action.clone();
        let title_bar = div()
            .id(SharedString::from(format!("note-editor-titlebar-{suffix}")))
            .role(Role::Group)
            .aria_label(title)
            .key_context("NoteEditorPane")
            .track_focus(&title_focus)
            .flex()
            .flex_shrink_0()
            .items_center()
            .w_full()
            .h(px(title_height))
            .px(px(metrics.panel_padding))
            .bg(appearance::to_hsla(if root.floating_workspace.focused_window() == Some(*key) {
                palette.control_active_fill
            } else {
                palette.panel_surface
            }))
            .text_color(appearance::to_hsla(palette.primary_text))
            .child(Button::new("note-editor-collapse")
                .label(if collapsed { "▶" } else { "▼" })
                .accessibility_label(if collapsed { "Expand Note Editor" } else { "Collapse Note Editor" })
                .small().ghost().text_size(px(metrics.body_text_size)).w(px(28.0)).tab_stop(true).disabled(controls_disabled)
                .capture_any_mouse_down(move |event, window, cx| collapse_capture.capture_collapse(event, window, cx))
                .on_click(move |event, window, cx| {
                    let down = match event {
                        ClickEvent::Mouse(click) if click.up.button == MouseButton::Left => Some(click.down.clone()),
                        ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => None,
                        _ => return,
                    };
                    collapse_action.dispatch(false, down, window, cx);
                }))
            .child(title_drag_region)
            .child(Button::new("note-editor-title-close")
                .label("×").accessibility_label("Close Note Editor")
                .small().ghost().text_size(px(metrics.body_text_size)).w(px(28.0)).tab_stop(true).disabled(controls_disabled)
                .on_click(move |_, window, cx| action.dispatch(true, None, window, cx)));
        let resize_handle = (!collapsed).then(|| {
            let capture = root.floating_workspace.reserve_capture(
                *key, mount, floating_workspace::PointerKind::Resize,
            )?;
            let resize_payload = FloatingWorkspacePointerPayload { capture, resize: None, geometry: fitted };
            let resize_mouse_down = resize_payload.clone();
            Some(div()
            .id(SharedString::from(format!("note-editor-resize-handle-{suffix}")))
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(26.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Note Editor window")
            .key_context("NoteEditorWindow")
            .track_focus(&resize_focus)
            .tab_index(0)
            .bg(appearance::to_hsla(palette.window_surface))
            .text_color(appearance::to_hsla(palette.accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.begin_floating_workspace_pointer_capture(
                        &resize_mouse_down,
                        event.position,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_drag(resize_payload, |_, _, _, cx| cx.new(|_| Empty))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(window_key, mount, event.keystroke.key.as_str(), window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .child(Label::new("↘").text_size(px(metrics.heading_text_size))))
        }).flatten();
        let focused = view.read(cx).is_focused(window, cx);
        Some(floating_workspace::floating_frame(
            SharedString::from(format!("note-editor-floating-frame-{suffix}")),
            SharedString::from("Note Editor floating window"),
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.window_surface),
            appearance::to_hsla(if focused {
                palette.focus
            } else {
                palette.control_border
            }),
            metrics.corner_radius,
            title_bar.into_any_element(),
            div()
                .id(SharedString::from(format!("note-editor-content-{suffix}")))
                .relative()
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .when(!collapsed, |body| body.child(view.clone()))
                .children(resize_handle),
        )
        .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
            root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
        }))
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_workspace_window(window_key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    window_key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element())
    }
}

impl NoteEditor {
    fn request_external_open(&mut self, choice: NoteExternalOpen, window: &mut Window, cx: &mut Context<Self>) {
        if choice == NoteExternalOpen::Neither || self.pending || self.decision.is_some()
            || !self.owns_focus(window, cx) || !self.current(window, cx) || self.find_composing(window, cx)
        { return; }
        self.external_open_focus.focus(window, cx);
        self.save(AfterSave::OpenExternal(choice), window, cx);
    }

    #[inline(never)]
    fn render_open_external(&self, cx: &Context<Self>) -> AnyElement {
        let epoch = self.presentation_epoch;
        let preference = self.external_open;
        let disabled = self.pending || self.transition_pending || self.decision.is_some();
        let mount = self.mount.clone();
        let button = toolbar_button(SharedString::from(format!("note-open-external-{epoch}-{}", preference.revision))).label("Open Externally")
            .tab_stop(true).track_focus(&self.external_open_focus).disabled(disabled);
        if preference.choice != NoteExternalOpen::Neither {
            return button.on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() && mount.matches(&view.mount) && epoch == view.presentation_epoch
                    && preference == view.external_open {
                    view.request_external_open(preference.choice, window, cx);
                }
            })).into_any_element();
        }

        let owner = cx.weak_entity();
        let focus = self.external_open_focus.clone();
        button.dropdown_menu(move |mut menu, _, _| {
            menu = menu.action_context(focus.clone());
            for (label, choice) in [
                ("Powershell", NoteExternalOpen::Powershell),
                ("WezTerm", NoteExternalOpen::Wezterm),
                ("Notepad", NoteExternalOpen::Notepad),
            ] {
                let owner = owner.clone();
                let mount = mount.clone();
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, app| {
                    let owner = owner.clone();
                    let mount = mount.clone();
                    window.defer(app, move |window, app| {
                        let _ = owner.update(app, |view, cx| {
                            if mount.is_current() && mount.matches(&view.mount) && epoch == view.presentation_epoch
                                && preference == view.external_open {
                                view.request_external_open(choice, window, cx);
                            }
                        });
                    });
                }));
            }
            menu
        }).into_any_element()
    }

    #[inline(never)]
    fn render_header(
        &mut self,
        mut panel: Stateful<Div>,
        frame: &mut details::DetailsFrame,
        floating_suffix: u64,
        header_top: Option<Rc<Cell<Option<Pixels>>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut toolbar = div().flex().flex_shrink_0().flex_wrap().items_center().gap(px(6.0));
        #[cfg(windows)]
        {
            let target = match self.presentation {
                note_editor_host::Presentation::Docked => note_editor_host::Presentation::Popout,
                note_editor_host::Presentation::Popout => note_editor_host::Presentation::Docked,
            };
            let label = if target == note_editor_host::Presentation::Popout { "Pop Out" } else { "Dock" };
            let captured_focus = self.capture_focus(window, cx);
            toolbar = toolbar.child(frame.toolbar(
                toolbar_button(SharedString::from(format!("note-editor-presentation-{floating_suffix}-{}", self.presentation_epoch)))
                    .label(label)
                    .disabled(self.pending || self.transition_pending || self.decision.is_some())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let target = target;
                        match view.begin_transition(target, window, cx) {
                            Ok(receipt) => {
                                let root = view.root.clone();
                                let editor = cx.entity().clone();
                                window.defer(cx, move |_, cx| {
                                    let _ = root.update(cx, |root, cx| {
                                        root.start_note_rehost(editor, receipt, target, captured_focus, None, None, None, None, cx)
                                    });
                                });
                            }
                            Err(error) => { view.message = Some(error); cx.notify(); }
                        }
                    })),
                "presentation", label, cx,
            ));
        }
        if self.decision.is_none() {
            toolbar = toolbar.child(frame.toolbar(
                toolbar_button("note-save")
                    .label("Save")
                    .disabled(self.pending)
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.save(AfterSave::Stay, window, cx)
                    })),
                "save", "Save note", cx,
            ));
        }
        {
            let receipt = self.mount.clone();
            let epoch = self.presentation_epoch;
            let disabled = self.pending || self.transition_pending || self.decision.is_some();
            toolbar = toolbar.child(frame.toolbar(toolbar_button(SharedString::from(format!("note-open-find-{epoch}")))
                .label("Find").disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if receipt.is_current() && receipt.matches(&view.mount) && view.presentation_epoch == epoch {
                        view.open_find(window, cx);
                    }
                })), "find", "Find in note", cx));

        }
        if matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split) {
            let epoch = self.presentation_epoch;
            let disabled = self.pending || self.transition_pending || self.decision.is_some();
            let anchor = Rc::new(std::cell::Cell::new(None));
            let measured = anchor.clone();
            let receipt = self.mount.clone();
            toolbar = toolbar.child(
                div().relative()
                    .child(frame.toolbar(toolbar_button(("note-markdown-toolbar", epoch))
                        .label("Markdown").disabled(disabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if receipt.is_current() && receipt.matches(&view.mount)
                                && view.presentation_epoch == epoch
                                && let Some(position) = anchor.get()
                            {
                                view.open_markdown_menu(position, MarkdownMenuOrigin::Toolbar, window, cx);
                            }
                        })), "markdown", "Markdown", cx))
                    .child(canvas(
                        move |bounds, _, _| measured.set(Some(bounds.origin + point(px(0.), bounds.size.height))),
                        |_, _, _, _| {},
                    ).absolute().top_0().left_0().w_full().h_full()),
            );
        }
        toolbar = toolbar.child(frame.external(self.render_open_external(cx), self.external_open_focus.clone(), cx));
        for (label, mode) in [
            ("Edit", NoteViewMode::Edit),
            ("Render", NoteViewMode::Preview),
            ("Split", NoteViewMode::Split),
        ] {
            if mode == self.mode || mode == NoteViewMode::Split && !self.settings.can_use_split() {
                continue;
            }
            toolbar = toolbar.child(frame.toolbar(
                toolbar_button(SharedString::from(format!("note-mode-{label}")))
                    .label(label)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.current(window, cx) && !view.pending && view.decision.is_none()
                            && supported_view_mode(&view.settings, mode) == mode
                        {
                            if view.mode != mode {
                                view.presentation_epoch = view.presentation_epoch.wrapping_add(1).max(1);
                            }
                            view.mode = mode;
                            view.sync_preview_sections(cx);
                            view.sync_find_mode(window, cx);
                            view.focus_content(window, cx);
                            cx.notify();
                        }
                    })),
                label, label, cx,
            ));
        }
        let details_label = if self.details.is_visible() { "Hide Details" } else { "Show Details" };
        toolbar = toolbar.child(frame.toolbar(self.render_details_toggle(cx), "details", details_label, cx))
            .child(toolbar_separator(cx));
        for (label, id, description, step) in [
            ("A-", "note-font-decrease", "Decrease note font", FontSizeStep::Decrease),
            ("A+", "note-font-increase", "Increase note font", FontSizeStep::Increase),
        ] {
            toolbar = toolbar.child(frame.toolbar(toolbar_button(id).label(label).accessibility_label(description).on_click(
                cx.listener(move |view, _, window, cx| {
                    view.change_note_font_size(step, window, cx);
                }),
            ), id, description, cx));
        }
        let mut toolbar = self.render_section_controls(toolbar, frame, cx);
        if let Some(outline) = self.outline_toggle(frame, cx) {
            toolbar = toolbar.child(toolbar_separator(cx)).child(outline);
        }
        if let Some(top) = header_top {
            toolbar = toolbar.relative().child(canvas(
                move |bounds, _, _| top.set(Some(bounds.origin.y)), |_, _, _, _| {},
            ).absolute().inset_0());
        }
        panel = panel.child(toolbar);
        if let Some(find) = self.find_panel(frame, cx) { panel = panel.child(find); }
        panel
    }

    #[inline(never)]
    fn render_close_decision(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Decision::Close { controls, jump, .. } = self.decision.as_mut()?;
        let revision = self.decision_epoch.load(Ordering::Acquire);
        let mount = self.mount.clone();
        let generation = jump.generation;
        let host = self.host.window_id();
        let active = !self.pending && !self.transition_pending && window.is_window_active()
            && host == window.window_handle().window_id()
            && controls.iter().any(|control| control.is_focused(window));
        if !active {
            jump.controller.retire();
            jump.frame.borrow_mut().take();
        }
        let draft = active.then(|| jump.begin()).flatten();
        let publisher = draft.clone().map(|draft| {
            let issued = mount.clone();
            jump.publish(draft, cx, move |view, frame, window, cx, changed| {
                if !view.close_decision_current(revision, &issued) || view.host.window_id() != host
                    || window.window_handle().window_id() != host
                {
                    return;
                }
                let Some(Decision::Close { controls, jump, .. }) = &mut view.decision else { return };
                if jump.generation != generation { return; }
                let repaint = if view.pending || view.transition_pending || !window.is_window_active()
                    || !controls.iter().any(|control| control.is_focused(window))
                {
                    jump.controller.retire()
                } else {
                    jump.controller.reconcile_frame(Some(frame))
                        || (changed && jump.controller.is_active() && frame.matches_active_session)
                };
                if repaint { cx.notify(); }
            })
        });
        let owner = cx.weak_entity();
        let decide = move |choice, window: &mut Window, app: &mut App| {
            let _ = owner.update(app, |view, cx| {
                if !view.close_decision_current(revision, &mount)
                    || view.pending
                    || !view.current(window, cx)
                {
                    return;
                }
                match choice {
                    CloseChoice::Save => view.save(AfterSave::Close, window, cx),
                    CloseChoice::Discard => view.retire(window, cx),
                    CloseChoice::KeepEditing => view.keep_editing(window, cx),
                }
            });
        };
        let mut buttons = div().flex().flex_wrap().gap(px(6.));
        for choice in CloseChoice::ALL {
            let index = choice as usize;
            let (name, label, id) = choice.metadata();
            let color = if choice == CloseChoice::Discard { cx.theme().danger } else { cx.theme().primary };
            let choose = decide.clone();
            let button = prompt::emphasized(
                Button::new(id)
                    .small()
                    .compact()
                    .h(px(28.))
                    .label(label)
                    .track_focus(&controls[index])
                    .disabled(self.pending)
                    .on_click(move |_, window, app| choose(choice, window, app)),
                color,
            );
            buttons = buttons.child(jump.wrap_button_above(
                button, name, label, index as u64, draft.clone(), cx,
            ));
        }
        let body = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Label::new("Save changes before closing this note?")
                    .id("note-decision-heading")
                    .text_size(px(17.))
                    .line_height(px(20.))
                    .whitespace_normal(),
            )
            .child(buttons);
        let prompt = prompt::Prompt::panel(
            "Discard unsaved changes?",
            body,
            move |window, app| decide(CloseChoice::KeepEditing, window, app),
            cx,
        )
        .key_context("NoteCloseDecision")
        .children(publisher)
        .w(px(344.))
        .max_w_full()
        .max_h_full()
        .overflow_hidden()
        .rounded(px(4.))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
        .shadow_md();
        let shield = div().absolute().inset_0().occlude().overflow_hidden();
        if self.presentation == note_editor_host::Presentation::Docked {
            // Deferred paint escapes the floating frame's clip while preserving
            // this editor's dispatch ancestry. Only the prompt and the editor
            // shield intercept pointers, never the viewport-sized centering box.
            let viewport = window.viewport_size();
            let centered = div()
                .w(viewport.width)
                .h(viewport.height)
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(prompt.occlude());
            let layer = deferred(anchored().position(point(px(0.), px(0.))).child(centered))
                .with_priority(gpui_kit::base::POPUP_PRIORITY - 1);
            return Some(shield.child(layer).into_any_element());
        }
        Some(shield.flex().items_center().justify_center().child(prompt).into_any_element())
    }
}

impl Render for NoteEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.committed_quick_notes_wrap.is_some() {
            let _ = self.apply_pending_quick_notes_wrap(window, cx);
        }
        self.flush_outline_filter_reset(window, cx);
        self.sync_outline_navigation(window, cx);
        let floating_suffix = match self.floating_key {
            floating_workspace::FloatingWindowKey::NoteEditor(id) => id.0,
            floating_workspace::FloatingWindowKey::HashGenerator
            | calendar_view::KEY
            | calendar_view::child::KEY
            | note_graph::KEY
            | qr_generator::FLOATING_KEY
            | table_utility::FLOATING_KEY
            | convert_panel::KEY
            | date_time_studio::KEY
            | password_generator::KEY
            | screen_recorder::KEY
            | image_compare::KEY
            | brightness::KEY
            | volume_host::KEY
            | cpu_list::KEY
            | data_health_host::KEY
            | floating_workspace::FloatingWindowKey::NoteImageViewer(_)
            | floating_workspace::FloatingWindowKey::CalculationDependencies
            | floating_workspace::FloatingWindowKey::CalculationSensitivity
            | floating_workspace::FloatingWindowKey::CalculationCharts
            | floating_workspace::FloatingWindowKey::CalculationReference
            | floating_workspace::FloatingWindowKey::NotePrint(_)
            | floating_workspace::FloatingWindowKey::NoteForm(_)
            | floating_workspace::FloatingWindowKey::MarkdownStudio
            | floating_workspace::FloatingWindowKey::DiagramStudio
            | floating_workspace::FloatingWindowKey::DiagramViewer
            | floating_workspace::FloatingWindowKey::QuickNotes(_)
            | floating_workspace::FloatingWindowKey::CalculationPad
            | floating_workspace::FloatingWindowKey::ClipboardModify(_)
            | floating_workspace::FloatingWindowKey::Snippets(_)
            | floating_workspace::FloatingWindowKey::MultiManager
            | floating_workspace::FloatingWindowKey::MultiManagerPaths
            | floating_workspace::FloatingWindowKey::PluginEditor
            | floating_workspace::FloatingWindowKey::Settings
            | floating_workspace::FloatingWindowKey::AppEditor
            | floating_workspace::FloatingWindowKey::AppEditorForm(_)
            | floating_workspace::FloatingWindowKey::FolderBookmarkForm(_)
            | floating_workspace::FloatingWindowKey::TempfileCreate
            | floating_workspace::FloatingWindowKey::TempfileAlias
            | floating_workspace::FloatingWindowKey::Timer
            | floating_workspace::FloatingWindowKey::TodoView
            | floating_workspace::FloatingWindowKey::PinboardList
            | floating_workspace::FloatingWindowKey::NotificationInbox
            | floating_workspace::FloatingWindowKey::TodoQuickAdd
            | floating_workspace::FloatingWindowKey::MouseGestures
            | floating_workspace::FloatingWindowKey::MouseGestureSettings
            | floating_workspace::FloatingWindowKey::MouseSettings
            | floating_workspace::FloatingWindowKey::ScreenshotEditor(_)
            | image_crop::KEY
            | floating_workspace::FloatingWindowKey::DashboardEditor
            | floating_workspace::FloatingWindowKey::Favorites
            | hotkey_directory::FLOATING_KEY
            | paste_sequences::FLOATING_KEY
            | file_search::FLOATING_KEY
            | folder_size::FLOATING_KEY
            | file_lock::FLOATING_KEY
            | duplicate_finder::FLOATING_KEY
            | diff_view::KEY
            | batch_rename::KEY
            | search_replace::KEY
            | explorer_tabs::KEY
            | todo_list::KEY
            | ocr_results::KEY
            | hotfolder::KEY
            | unused_note_assets::KEY
            | note_templates::KEY
            | legacy_macros::KEY
            | json_utility::KEY
            | xml_utility::KEY
            | regex_tester::floating::KEY
            | mkmacro::FLOATING_KEY
            | mkmacro::recording_review::FLOATING_KEY
            | mkmacro::CATALOG_KEY
            | mkmacro::EDITOR_KEY
            | floating_workspace::FloatingWindowKey::MkMacroWindowPicker
            | floating_workspace::FloatingWindowKey::MkMacroRecordingAnnotation
            | floating_workspace::FloatingWindowKey::MkMacroStepSearch
            | file_search_preview::FLOATING_KEY
            | floating_workspace::FloatingWindowKey::SnippetFill
            | floating_workspace::FloatingWindowKey::Help(_)
            | floating_workspace::FloatingWindowKey::TimerFinished => 0,
            #[cfg(windows)]
            zip_extractor::FLOATING_KEY | file_operations_center::KEY => 0,
        };
        let close_mount = self.mount.clone();
        let mut panel = div()
            .id(SharedString::from(format!("note-editor-pane-{floating_suffix}")))
            .key_context("NoteEditorPane")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .gap(px(NOTE_PANEL_SPACING))
            .w_full()
            .h_full()
            .flex_1()
            .min_h(px(0.0))
            .px_2()
            .py_2()
            .bg(cx.theme().background)
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Search, window, cx| {
                if view.open_find(window, cx) { cx.stop_propagation(); }
            }))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let gesture = &event.keystroke;
                if note_close_shortcut(&gesture.key, gesture.modifiers)
                    && close_mount.is_current() && close_mount.matches(&view.mount)
                    && view.owns_focus(window, cx) && view.current(window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held && !view.pending && view.decision.is_none()
                        && view.markdown_menu.is_none() && !view.image_upload_in_progress && !view.export_in_progress
                        && !view.find_composing(window, cx) && !view.aliases.composing(window, cx)
                        && !view.outline.composing(window, cx)
                        && !view.body.update(cx, |body, cx| body.marked_text_range(window, cx).is_some())
                    {
                        view.request_close(window, cx);
                    }
                    return;
                }
                if view.decision.is_some() && event.is_held && matches!(gesture.key.as_str(), "enter" | "space") {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                let font_shortcut = FontSizeStep::from_shortcut(&gesture.key, gesture.modifiers)
                    .is_some_and(|step| view.owns_focus(window, cx) && view.change_note_font_size(step, window, cx));
                if font_shortcut || view.find_enter(event, window, cx) || view.preview_source_history(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_action(
                cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if view.markdown_menu.is_none() && view.owns_focus(window, cx) {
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
        let header_top = (self.presentation == note_editor_host::Presentation::Docked && self.find.model.is_open())
            .then(|| Rc::new(Cell::new(None)));
        let mut frame = self.begin_editor_frame(window, cx);
        panel = self.render_header(panel, &mut frame, floating_suffix, header_top.clone(), window, cx);
        panel = panel.children(self.render_details(&mut frame, header_top, cx));
        let mut content = div()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .gap_2()
            .w_full()
            .overflow_hidden();
        if matches!(self.mode, NoteViewMode::Edit | NoteViewMode::Split) {
            content = content.child(frame.source(self.markdown_source(cx), self.body.focus_handle(cx), cx));
        }
        if self.mode == NoteViewMode::Split {
            content = content.child(div().w(px(1.0)).flex_shrink_0().bg(cx.theme().border));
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
                let image_owner = weak.clone();
                let find_owner = weak.clone();
                let find_reveal = self.preview_find_reveal_receipt();
                let image_mount = render_mount.clone();
                let assets = note::notes_dir().join("assets");
                let font_size = self.note_font_size(cx);
                let preview_style = TextViewStyle::from_theme(&gpui_kit::base::Theme::global(cx))
                    .with_link(appearance::to_hsla(appearance::current(cx).palette.hyperlink))
                    .with_link_underline(false)
                    .with_heading(move |level| {
                        let mut style = gpui::StyleRefinement::default();
                        style.text.font_size = Some(note_heading_font_size(font_size, level).into());
                        style.text.font_weight = Some(gpui::FontWeight::NORMAL);
                        style.padding.top = Some(px(0.).into());
                        style.padding.bottom = Some(px(0.).into());
                        style
                    });
                let text = TextView::new(&self.preview)
                    .text_size(font_size)
                    .line_height(font_size * 1.25)
                    .style(preview_style)
                    .selectable(true)
                    .markdown_extensions(
                        MarkdownExtensions::default().raw_html(false).gfm_autolink_literals(false),
                    )
                    .on_locate_reveal(move |line, window, app| {
                        if let Some(receipt) = &find_reveal {
                            window.defer(app, {
                                let find_owner = find_owner.clone();
                                let receipt = receipt.clone();
                                move |window, app| {
                                    let _ = find_owner.update(app, |view, cx| {
                                        view.preview_find_center(&receipt, line, window, cx);
                                    });
                                }
                            });
                        }
                    })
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
                    .image_source(move |target| image_upload::preview_image_source(target.as_ref(), &assets))
                    .image_width(|target| image_upload::preview_image_width(target.as_ref()))
                    .on_image_interaction(move |span, width, interaction, window, cx| {
                        if !render_ready { return; }
                        let _ = image_owner.update(cx, |view, cx| {
                            if !image_mount.matches(&view.mount)
                                || view.presentation_epoch != render_presentation
                                || view.link_revision.load(Ordering::Acquire) != render_revision
                            { return; }
                            let handled = match interaction {
                                ImageInteraction::Activate => view.open_preview_image(span, window, cx),
                                ImageInteraction::Context { position, focus } =>
                                    view.open_preview_image_menu(span, width, position, focus, window, cx),
                                ImageInteraction::Scroll(event) if event.modifiers.control =>
                                    view.resize_preview_image(span, width, event.delta.pixel_delta(px(40.0)).y, window, cx),
                                ImageInteraction::Scroll(_) => false,
                            };
                            if handled {
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        });
                    });
                let text = self.preview_quote_cards(text, render_ready, cx);
                let diagrams = self.note_diagram_cards(render_ready, cx);
                content = content.child(frame.preview(
                    div()
                        .id(SharedString::from(format!("note-render-scroll-{floating_suffix}")))
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .overflow_y_scroll()
                        .track_scroll(&self.preview_scroll)
                        .child(self.with_preview_tasks(text, cx))
                        .children(diagrams),
                    self.preview.read(cx).focus_handle().clone(), cx,
                ));
            }
        }
        // Reserve a few text lines even when expanded Details needs to scroll.
        panel = panel.child(
            div()
                .flex()
                .flex_1()
                .min_h(px(52.0))
                .min_w(px(0.0))
                .child(self.with_outline(content, &mut frame, window, cx)),
        );
        if self.body.read(cx).value().len() > 128 * 1024 {
            panel = panel.child(Label::new("Preview shows the beginning of this note."));
        }
        if let Some(message) = &self.message {
            panel = panel.child(Label::new(message.clone()));
        }
        panel.children(self.finish_editor_frame(frame, window, cx))
            .children(self.render_close_decision(window, cx)).children(self.render_markdown_menu())
    }
}

fn gesture_note_row(query: &str, row: &LauncherSearchResult) -> Option<(String, u64, Arc<Note>)> {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    let mut words = effective.split_whitespace();
    if !words.next().is_some_and(|word| word.eq_ignore_ascii_case("note") || word.eq_ignore_ascii_case("notes"))
        || !words.next().is_some_and(|word| word.eq_ignore_ascii_case("search"))
        || super::search_providers::note_relationship_query(&effective) { return None; }
    let LauncherResultOrigin::Note { version, note } = &row.origin else { return None; };
    let Ok(Command::Note(multi_launcher::commands::NoteCommand::Open { slug })) = parse_action(&row.action) else { return None; };
    if slug != note.slug || note.path.as_os_str().is_empty() { return None; }
    Some((effective, *version, note.clone()))
}

impl RootWindow {
    pub(super) fn gesture_note_search_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> Option<(u64, Arc<Note>)> {
        if !self.notes_search_enabled() || self.plugin_membership_uncertain
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.launcher_results.resolve_result(generation, 0, query).as_ref() != Some(row) { return None; }
        let (effective, version, note) = gesture_note_row(query, row)?;
        if version != note::note_version() { return None; }
        let (live_version, live) = self.search_catalog.providers.note_source(&effective, &row.action)?;
        (live_version == version && Arc::ptr_eq(&live, &note)).then_some((version, note))
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_note(&mut self, expected: Note, version: u64,
        receipt: Arc<super::gesture_query::GestureNoteReceipt>, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.presentation_current(self, window, cx) || !self.query.focus_handle(cx).is_focused(window) { return; }
        let destination = Destination::existing(expected.clone());
        let presentation = match self.note_editors.editor_for_destination(&destination, cx) {
            Some(editor) => match GestureNotePresentation::capture(&editor, cx) {
                Some(witness) => Some(witness), None => return,
            },
            None => None,
        };
        self.open_checked_note(expected, version, OpenOrigin::GestureSearch { receipt, presentation }, window, cx);
    }

    #[cfg(windows)]
    fn present_gesture_note(&mut self, destination: Destination, receipt: Arc<super::gesture_query::GestureNoteReceipt>,
        presentation: Option<&GestureNotePresentation>, open_epoch: &AtomicU64, attempt: u64,
        native: NativeWindow, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.presentation_current(self, window, cx) || !open_attempt_current(open_epoch, attempt) { return; }
        let existing = self.note_editors.editor_for_destination(&destination, cx);
        match (presentation, existing) {
            (Some(witness), Some(editor)) if witness.current(&editor, cx) => {
                let view = editor.read(cx);
                if !same_identity(&view.identity, &destination.identity) || !same_note(&view.note, &destination.note) { return; }
                if view.presentation == note_editor_host::Presentation::Docked {
                    self.raise_note_destination_in_editor(editor, &destination, native, None, None, None, window, cx);
                    return;
                }
                let floating_workspace::FloatingWindowKey::NoteEditor(key) = view.floating_key else { return; };
                let Some(host) = self.note_native_hosts.get(key) else { return; };
                let (target_window, target_native, host_receipt) = (host.window, host.native, host.receipt);
                if !self.inherited_note_host_current(note_editor_host::InheritedSource { key, native: target_native, host: host_receipt }, cx)
                    || !native_window_is_valid(target_native) { return; }
                let visibility = self.root_visibility.clone();
                let admission = self.restart_admission.clone();
                if !activate_for_secondary_window_if(open_epoch, attempt, target_native, Some(native.identity), &|| {
                    witness.mount.is_current() && receipt.identity_current() && !admission.is_fenced()
                        && json_utility::native_host_current(&visibility, receipt.revision(), Some(native), false)
                        && !visibility.has_current_visibility_request()
                }) || current_foreground_identity() != Some(target_native.identity)
                    || !receipt.root_current(self, cx) || !witness.current(&editor, cx)
                    || !self.inherited_note_host_current(note_editor_host::InheritedSource {
                        key, native: target_native, host: host_receipt,
                    }, cx) { return; }
                let _ = update_kit_window_content(target_window, &editor, cx, |view, window, cx| {
                    if witness.mount.is_current() && witness.mount.matches(&view.mount)
                        && view.transition == witness.transition && view.presentation_epoch == witness.presentation
                        && view.host.window_id() == window.window_handle().window_id() && view.native == Some(target_native)
                        && window.is_window_active() && !window.has_active_dialog(cx) && !window.has_active_prompt()
                        && current_foreground_identity() == Some(target_native.identity) && receipt.identity_current() {
                        view.focus_existing(None, window, cx);
                    }
                });
            }
            (None, None) => {
                let retained = destination.clone();
                self.mount_note_destination(destination, native, window, cx, None, None, None);
                let popout = multi_launcher::settings::UtilityToolKey::parse("note-editor").ok()
                    .and_then(|key| self.utility_presentations.preference(key))
                    == Some(multi_launcher::settings::RememberedPresentation::Popout);
                if popout && let Some(editor) = self.note_editors.editor_for_destination(&retained, cx) {
                    editor.update(cx, |view, _| {
                        if same_identity(&view.identity, &retained.identity) && same_source(&view.note, &retained.note) {
                            view.gesture_open = Some(receipt);
                        }
                    });
                }
            }
            _ => {}
        }
    }
    pub(super) fn notes_membership_pending(&self) -> bool {
        self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "notes")
    }

    pub(super) fn notes_membership_enabled(&self) -> bool {
        self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("notes"))
            && !self.notes_membership_pending()
    }

    pub(super) fn notes_search_enabled(&self) -> bool {
        self.notes_membership_enabled()
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(), "notes",
            )
    }

    pub(super) fn notes_membership_blocked(&self, cx: &App) -> bool {
        self.note_editors.blocks_membership_change(cx)
            || !self.note_retiring_windows.is_empty()
            || !self.note_editors.print_preview_windows(cx).is_empty()
            || !self.note_editors.note_form_windows(cx).is_empty()
            || self.quick_notes_popup.is_some() || !self.quick_notes_retiring.is_empty()
            || self.quick_notes_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.open || view.rehosting() || view.blocks_close(cx)
            })
            || self.note_graph_view.as_ref().is_some_and(|view| view.read(cx).open)
            || self.settings_actions.as_ref().is_some_and(|view| view.read(cx).notes_membership_blocked())
            || self.note_remove.blocks_membership_change() || self.note_reload.is_pending()
    }

    pub(super) fn retire_notes_membership(&mut self) {
        self.note_open_epoch.fetch_add(1, Ordering::AcqRel);
        self.note_remove.retire_membership();
        if let Some(gate) = &self.note_reload.effect_gate {
            super::invalidate_queued_note_reload(gate);
        }
    }
    fn native_note_parent_current(&self, parent: &NativeNoteParent, cx: &App, foreground: bool) -> bool {
        match parent {
            NativeNoteParent::QuickNotes(source) => {
                self.quick_notes_native_note_open_current(source, None, cx, false, foreground)
            }
            NativeNoteParent::TodoView { source, attempt } => {
                open_attempt_current(&self.note_open_epoch, *attempt)
                    && source.current(self, cx)
                    && (!foreground || (source.focus_lease_current()
                        && current_foreground_identity() == Some(source.native().identity)))
            }
        }
    }

    fn report_native_note_parent_error(
        &mut self,
        parent: &NativeNoteParent,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        match parent {
            NativeNoteParent::QuickNotes(source) => {
                self.report_quick_notes_native_open_error(source, message, cx);
            }
            NativeNoteParent::TodoView { source, .. } => {
                if self.native_note_parent_current(parent, cx, false) {
                    source.report(message.into(), cx);
                }
            }
        }
    }

    pub(super) fn quick_notes_browse_action_source_is_current(
        &self,
        source: &super::quick_notes::BrowseNoteActionSource,
        source_window: Option<&mut Window>,
        cx: &mut App,
    ) -> bool {
        if self.restart_admission.is_fenced()
            || !Arc::ptr_eq(&source.host_authority, &self.quick_notes_host_authority)
            || !source.source_is_current()
        {
            return false;
        }
        let source_window_current = if let Some(window) = source_window {
            let id_matches = window.window_handle().window_id() == source.host_window.window_id();
            let active = window.is_window_active();
            let modal_clear = !window.has_active_dialog(cx);
            let external_owner = source.popout
                || self.external_owner_is_current(window.focused(cx).as_ref(), window, cx);
            id_matches && active && modal_clear && external_owner
        } else {
            true
        };
        if !source_window_current
            || !self.quick_notes_view.as_ref().is_some_and(|view| {
                view.entity_id() == source.view
                    && view.read(cx).browse_action_source_is_current(source, cx)
            })
        {
            return false;
        }

        if source.popout {
            source.host.as_ref().is_some_and(|host| {
                host.window == source.host_window.window_id()
                    && self.quick_notes_host_authority.current(host, host.window)
            })
        } else {
            source.host.is_none()
                && self.root_window.is_some_and(|host| {
                    host.window_id() == source.host_window.window_id()
                })
                && self.native_window == Some(source.source_native)
                && self.root_visibility.is_current(source.visibility_revision, true)
        }
    }

    pub(super) fn wrap_quick_notes_editor_links(
        &mut self,
        editor: Entity<NoteEditor>,
        source: super::quick_notes::BrowseNoteActionSource,
        destination: QuickNotesWrapDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.quick_notes_browse_action_source_is_current(&source, None, cx)
            || !native_window_is_valid(destination.native)
            || !self.note_editors.quick_notes_wrap_destination_current(
                &editor,
                &destination,
                window,
                cx,
            )
        {
            return false;
        }

        let hosted = match (destination.presentation, destination.native_host) {
            (note_editor_host::Presentation::Docked, None) => {
                self.root_window.is_some_and(|root| {
                    root.window_id() == destination.window
                }) && self.native_window == Some(destination.native)
                    && self.floating_workspace.is_mounted(
                        floating_workspace::FloatingWindowKey::NoteEditor(destination.key),
                        destination.mount,
                    )
            }
            (note_editor_host::Presentation::Popout, Some(host)) => self
                .note_native_hosts
                .current(destination.key, host, destination.window)
                .is_some_and(|native_host| {
                    native_host.native == destination.native
                        && native_host.window.window_id() == destination.window
                        && native_host.view.read(cx).editor.as_ref().is_some_and(|current| {
                            current.entity_id() == destination.editor
                        })
                }),
            _ => false,
        };
        if !hosted {
            return false;
        }

        editor.update(cx, |editor, cx| {
            editor.wrap_links_from_quick_notes(source, destination, window, cx)
        })
    }

    fn settle_quick_notes_wrap(
        &mut self,
        editor_id: gpui::EntityId,
        receipt: &SaveAttemptReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.note_editors.editor_by_entity_id(editor_id) else {
            return false;
        };
        if !self.note_editors.committed_quick_notes_wrap_current(
            &editor,
            receipt,
            window,
            cx,
        ) {
            return false;
        }
        editor.update(cx, |editor, cx| {
            editor.apply_pending_quick_notes_wrap(window, cx)
        })
    }

    #[cfg(windows)]
    pub(super) fn editor_for_native_note_window(
        &self,
        window: WindowId,
        hwnd: usize,
        cx: &App,
    ) -> Option<Entity<NoteEditor>> {
        self.note_native_hosts.iter().find_map(|(key, host)| {
            if host.window.window_id() != window
                || host.native.identity.hwnd != hwnd
                || current_foreground_identity() != Some(host.native.identity)
                || !native_window_is_valid(host.native)
            {
                return None;
            }
            let source = note_editor_host::InheritedSource {
                key: *key,
                native: host.native,
                host: host.receipt,
            };
            self.inherited_note_host_current(source, cx).then(|| {
                self.note_editors.editor_by_window_key(
                    floating_workspace::FloatingWindowKey::NoteEditor(*key),
                    cx,
                )
            }).flatten()
        })
    }

    #[cfg(windows)]
    fn cancel_note_rehost(
        &mut self,
        editor: &Entity<NoteEditor>,
        receipt: note_editor_host::TransitionReceipt,
        inherited_source: Option<note_editor_host::InheritedSource>,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let message = message.into();
        if let Some(source) = inherited_source {
            self.abandon_inherited_candidate(editor, receipt.key, source, &message, cx);
        } else {
            editor.update(cx, |view, cx| {
                view.cancel_transition(receipt.transition, Some(message), cx);
            });
        }
    }

    #[cfg(windows)]
    fn cancel_note_rehost_with_native_parent(
        &mut self,
        editor: &Entity<NoteEditor>,
        receipt: note_editor_host::TransitionReceipt,
        inherited_source: Option<note_editor_host::InheritedSource>,
        native_parent: Option<&NativeNoteParent>,
        native_parent_owner: Option<NativeParentEditorOwnership>,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let message = message.into();
        self.cancel_note_rehost(editor, receipt, inherited_source, message.clone(), cx);
        if let Some(source) = native_parent {
            self.report_native_note_parent_error(source, message, cx);
            if native_parent_owner == Some(NativeParentEditorOwnership::FreshStaged) {
                self.retire_fresh_native_parent_candidate(editor, source, cx);
            }
        }
    }

    #[cfg(windows)]
    fn retire_fresh_native_parent_candidate(
        &mut self,
        editor: &Entity<NoteEditor>,
        source: &NativeNoteParent,
        cx: &mut Context<Self>,
    ) {
        let key = editor.read(cx).floating_key;
        let registered = self.note_editors.editor_by_window_key(key, cx)
            .is_some_and(|current| current.entity_id() == editor.entity_id());
        if !registered
            || !editor.update(cx, |view, _| {
                view.staged_quick_parent_attempt == Some(source.attempt())
            })
        {
            return;
        }
        editor.update(cx, |view, _| {
            view.retire_staged_quick_parent(source.attempt());
        });
        let _ = self.note_editors.remove_entity(editor.entity_id());
        self.floating_workspace.retire(key);
    }

    fn retire_superseded_staged_quick_parent_candidate(
        &mut self,
        editor: &Entity<NoteEditor>,
        staged_attempt: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = editor.read(cx).floating_key;
        let registered = self.note_editors.editor_by_window_key(key, cx)
            .is_some_and(|current| current.entity_id() == editor.entity_id());
        if !registered {
            return false;
        }
        if !staged_quick_parent_attempt_matches(
            editor.read(cx).staged_quick_parent_attempt,
            staged_attempt,
        ) {
            return false;
        }
        let retired = editor.update(cx, |view, _| {
            view.retire_staged_quick_parent(staged_attempt)
        });
        if !retired {
            return false;
        }
        let _ = self.note_editors.remove_entity(editor.entity_id());
        self.floating_workspace.retire(key);
        true
    }

    #[cfg(windows)]
    fn cancel_registered_note_rehost_with_native_parent(
        &mut self,
        editor: &Entity<NoteEditor>,
        receipt: note_editor_host::TransitionReceipt,
        inherited_source: Option<note_editor_host::InheritedSource>,
        native_parent: Option<&NativeNoteParent>,
        native_parent_owner: Option<NativeParentEditorOwnership>,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        if self.note_editors.editor_by_window_key(
            floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
        ).is_some_and(|registered| registered.entity_id() == editor.entity_id()) {
            self.cancel_note_rehost_with_native_parent(
                editor,
                receipt,
                inherited_source,
                native_parent,
                native_parent_owner,
                message,
                cx,
            );
        }
    }

    pub(super) fn inherited_note_host_current(
        &self,
        source: note_editor_host::InheritedSource,
        cx: &App,
    ) -> bool {
        let floating_key = floating_workspace::FloatingWindowKey::NoteEditor(source.key);
        let Some(host) = self.note_native_hosts.current(
            source.key,
            source.host,
            source.host.window,
        ) else { return false; };
        host.native == source.native
            && native_window_is_valid(source.native)
            && self.note_editors.editor_by_window_key(floating_key, cx).is_some_and(|editor| {
                let view = editor.read(cx);
                view.open
                    && view.presentation() == note_editor_host::Presentation::Popout
                    && view.host_window().window_id() == source.host.window
                    && view.native_window() == Some(source.native)
                    && view.floating_mount_identity() == source.host.mount
                    && view.native_host_transition() == source.host.transition
                    && view.native_host_presentation() == source.host.presentation
                    && host.view.read(cx).editor.as_ref().is_some_and(|hosted| hosted.entity_id() == editor.entity_id())
            })
    }

    #[cfg(windows)]
    fn observe_note_native_host_close(
        &mut self,
        window: AnyWindowHandle,
        native: NativeWindow,
        receipt: note_editor_host::HostReceipt,
        cx: &mut Context<Self>,
    ) -> Subscription {
        let owner = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        cx.on_window_closed(move |app, closed| {
            if closed != window.window_id() { return; }
            let Some(operation) = admission.admit() else { return; };
            let expected_foreground = current_foreground_identity();
            let task_owner = owner.clone();
            let _ = owner.update(app, move |root, cx| {
                if !root.note_native_hosts.mark_lost(receipt.key, receipt, closed, native) { return; }
                root.detach_note_editor_geometry(receipt, cx);
                if !root.note_retiring_windows.iter().any(|retiring| {
                    retiring.window.window_id() == closed && retiring.native == native
                }) {
                    root.note_retiring_windows.push(note_editor_host::RetiringWindow { window, native });
                }
                let task_owner = task_owner.clone();
                cx.spawn(async move |_, cx| {
                    let _operation = operation;
                    loop {
                        let Some(root_entity) = task_owner.upgrade() else { return; };
                        let pending = root_entity.update(cx, |root, cx| {
                            root.note_native_hosts.get(receipt.key).is_some_and(|host| {
                                host.receipt == receipt
                                    && host.window.window_id() == closed
                                    && host.native == native
                                    && !host.liveness.load(Ordering::Acquire)
                            }) && root.note_editors.editor_by_window_key(
                                floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
                            ).is_some_and(|editor| {
                                let view = editor.read(cx);
                                view.host_receipt() == Some(receipt)
                                    && (view.pending || view.transition_pending)
                            })
                        });
                        if !native_window_is_valid(native) && !pending {
                            break;
                        }
                        cx.background_executor().timer(Duration::from_millis(40)).await;
                    }
                    let Some(root_entity) = task_owner.upgrade() else { return; };
                    let recovery = root_entity.update(cx, |root, cx| {
                        let exact_lost_host = root.note_native_hosts.get(receipt.key).is_some_and(|host| {
                            host.receipt == receipt
                                && host.window.window_id() == closed
                                && host.native == native
                                && !host.liveness.load(Ordering::Acquire)
                        });
                        if !exact_lost_host {
                            root.note_retiring_windows.retain(|retiring| {
                                retiring.window.window_id() != closed || retiring.native != native
                            });
                            cx.notify();
                            return None;
                        }
                        let Some(editor) = root.note_editors.editor_by_window_key(
                            floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
                        ) else {
                            if let Some(retired) = root.retire_note_editor_host(receipt, cx) {
                                retired.view.update(cx, |host, _| host.set_editor(None));
                            }
                            root.note_retiring_windows.retain(|retiring| {
                                retiring.window.window_id() != closed || retiring.native != native
                            });
                            cx.notify();
                            return None;
                        };
                        if editor.read(cx).pending { return None; }
                        let source_editor_current = {
                            let view = editor.read(cx);
                            view.open
                                && view.floating_mount_identity() == receipt.mount
                                && view.host_receipt() == Some(receipt)
                                && view.presentation() == note_editor_host::Presentation::Popout
                        };
                        if !source_editor_current {
                            if let Some(retired) = root.retire_note_editor_host(receipt, cx) {
                                retired.view.update(cx, |host, _| host.set_editor(None));
                            }
                            root.note_retiring_windows.retain(|retiring| {
                                retiring.window.window_id() != closed || retiring.native != native
                            });
                            cx.notify();
                            return None;
                        }
                        let (Some(root_window), Some(root_native)) = (root.root_window, root.native_window) else {
                            return None;
                        };
                        let transition = editor.update(cx, |view, _| {
                            view.begin_closed_host_recovery(receipt, root_window.window_id())
                        });
                        match transition {
                            Ok(transition) => {
                                let Some(retired) = root.retire_note_editor_host(receipt, cx) else {
                                    return None;
                                };
                                retired.view.update(cx, |host, _| host.set_editor(None));
                                Some(Ok((editor, transition, root_window, root_native)))
                            }
                            Err(error) => {
                                editor.update(cx, |view, cx| {
                                    view.message = Some(format!("The Note Editor window closed, but its retained draft could not begin recovery: {error}"));
                                    cx.notify();
                                });
                                Some(Err(error))
                            }
                        }
                    });
                    let Some((editor, transition, root_window, root_native)) = (match recovery {
                        Some(Ok(recovery)) => Some(recovery),
                        Some(Err(_)) | None => None,
                    }) else { return; };
                    let prepared = cx.update(|app| {
                        update_kit_window_content(root_window, &editor, app, |view, window, cx| {
                            if !view.closed_host_recovery_source_current(transition, receipt) {
                                return Err("The closed Note Editor changed before its retained draft could be prepared.".to_owned());
                            }
                            view.prepare_closed_host_recovery_destination(transition, receipt, window, cx)
                        })
                    });
                    let prepare_error = match prepared {
                        Ok(Ok(())) => None,
                        Ok(Err(error)) => Some(format!("The Note Editor window closed. Its retained draft is still owned, but the launcher editor could not be prepared: {error}")),
                        Err(error) => Some(format!("The Note Editor window closed. Its retained draft is still owned, but the launcher editor could not be prepared: {error}")),
                    };
                    if let Some(message) = prepare_error {
                        let _ = root_entity.update(cx, |root, cx| {
                            if root.note_editors.editor_by_window_key(
                                floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
                            ).is_some_and(|current| current.entity_id() == editor.entity_id()) {
                                editor.update(cx, |view, cx| {
                                    view.message = Some(message.clone());
                                    cx.notify();
                                });
                                cx.notify();
                            }
                        });
                        return;
                    }
                    let committed = root_entity.update(cx, |root, cx| {
                        if root.note_native_hosts.get(receipt.key).is_some()
                            || root.native_window != Some(root_native)
                            || !native_window_is_valid(root_native)
                            || root.restart_admission.is_fenced()
                            || !root.note_editors.editor_by_window_key(
                                floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
                            ).is_some_and(|current| current.entity_id() == editor.entity_id())
                        {
                            return None;
                        }
                        let mount = root.note_editors.allocate_mount();
                        let commit = editor.update(cx, |view, cx| {
                            if !view.closed_host_recovery_source_current(transition, receipt) {
                                return Err("The Note Editor host was superseded during retained draft recovery.".to_owned());
                            }
                            view.commit_transition(
                                transition,
                                note_editor_host::Presentation::Docked,
                                root_window,
                                root_native,
                                None,
                                Some(mount),
                                true,
                                cx,
                            )
                        });
                        if let Err(error) = commit {
                            editor.update(cx, |view, cx| {
                                view.message = Some(format!("The Note Editor window closed, but its retained draft could not be mounted in the launcher: {error}"));
                                cx.notify();
                            });
                            return None;
                        }
                        root.mount_note_editor_with_size(receipt.key, mount, None);
                        root.note_retiring_windows.retain(|retiring| retiring.window.window_id() != closed);
                        if let Some(tool_key) = multi_launcher::settings::UtilityToolKey::parse("note-editor").ok() {
                            let _ = root.utility_presentations.remember(tool_key, multi_launcher::settings::RememberedPresentation::Docked);
                        }
                        let target = note_editor_host::FocusTarget {
                            key: receipt.key,
                            mount,
                            transition: transition.transition,
                            presentation: editor.read(cx).presentation_epoch(),
                            source: note_editor_host::FocusSource::ClosedHost {
                                receipt,
                                expected_foreground,
                            },
                        };
                        let reveal = root.root_visibility.request_note_focus(target);
                        if reveal.is_none() {
                            editor.update(cx, |view, cx| {
                                let warning = view.message.take();
                                view.message = Some(match warning {
                                    Some(warning) => format!("{warning}. The checked launcher focus request was superseded; show the launcher to continue editing."),
                                    None => "The Note Editor draft was recovered into the launcher, but its checked focus request was superseded. Show the launcher to continue editing.".into(),
                                });
                                cx.notify();
                            });
                        } else {
                            editor.update(cx, |view, cx| {
                                if view.message.as_deref().is_none_or(|message| !message.starts_with("The Note Editor draft was recovered, but native text history")) {
                                    view.message = Some("The Note Editor window closed unexpectedly. Its retained draft was recovered into the launcher.".into());
                                }
                                cx.notify();
                            });
                        }
                        cx.notify();
                        Some((target, reveal))
                    });
                    match committed {
                        Some((target, Some((signal, acknowledged_revision)))) => {
                            let task_owner = root_entity.downgrade();
                            cx.spawn(async move |cx| {
                                let _operation = _operation;
                                signal.wait().await;
                                if acknowledged_revision.load(Ordering::Acquire) != 0 { return; }
                                let Some(root_entity) = task_owner.upgrade() else { return; };
                                let _ = root_entity.update(cx, |root, cx| {
                                    if root.note_editors.editor_by_window_key(
                                        floating_workspace::FloatingWindowKey::NoteEditor(target.key), cx,
                                    ).is_some_and(|current| current.entity_id() == editor.entity_id())
                                        && editor.read(cx).transition_id() == target.transition
                                        && editor.read(cx).floating_mount_identity() == target.mount
                                        && editor.read(cx).presentation_epoch() == target.presentation
                                    {
                                        editor.update(cx, |view, cx| {
                                            if !view.message.as_deref().is_some_and(|message| message.contains("focus request was superseded")) {
                                                let warning = view.message.take();
                                                view.message = Some(match warning {
                                                    Some(warning) => format!("{warning}. The launcher could not confirm its focus request; show the launcher to continue editing."),
                                                    None => "The Note Editor draft was recovered into the launcher, but the launcher could not confirm its focus request. Show the launcher to continue editing.".into(),
                                                });
                                            }
                                            cx.notify();
                                        });
                                        cx.notify();
                                    }
                                });
                            }).detach();
                        }
                        Some((_, None)) => {}
                        None => {
                            let _ = root_entity.update(cx, |root, cx| {
                                if root.note_editors.editor_by_window_key(
                                    floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
                                ).is_some_and(|current| current.entity_id() == editor.entity_id()) {
                                    editor.update(cx, |view, cx| {
                                        if view.transition_id() == transition.transition {
                                            view.message = Some("The Note Editor window closed unexpectedly. Its draft remains retained while the launcher recovers it.".into());
                                            cx.notify();
                                        }
                                    });
                                }
                            });
                        }
                    }
                }).detach();
            });
        })
    }

    fn note_save_host_owner(&self, receipt: SaveHostReceipt) -> Option<SaveHostOwner> {
        match receipt.presentation {
            note_editor_host::Presentation::Docked => Some(SaveHostOwner::Attached {
                window: self.root_window?.window_id(),
                native: self.native_window?,
            }),
            note_editor_host::Presentation::Popout => {
                let host = self.note_native_hosts.get(receipt.key)?;
                Some(SaveHostOwner::Popout {
                    receipt: host.receipt,
                    window: host.window.window_id(),
                    native: host.native,
                    liveness: if host.liveness.load(Ordering::Acquire) {
                        SaveHostLiveness::Live
                    } else {
                        SaveHostLiveness::Lost
                    },
                })
            }
        }
    }

    #[cfg(windows)]
    fn abandon_inherited_candidate(
        &mut self,
        editor: &Entity<NoteEditor>,
        key: floating_workspace::NoteEditorWindowId,
        source: note_editor_host::InheritedSource,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        let floating_key = floating_workspace::FloatingWindowKey::NoteEditor(key);
        if self.note_editors.editor_by_window_key(floating_key, cx)
            .is_some_and(|registered| registered.entity_id() == editor.entity_id())
        {
            editor.update(cx, |view, _| view.abandon_uncommitted_inherited());
            self.note_editors.remove_entity(editor.entity_id());
            self.floating_workspace.retire(floating_key);
        }
        if let Some(source_editor) = self.note_editors.editor_by_window_key(
            floating_workspace::FloatingWindowKey::NoteEditor(source.key), cx,
        ) && self.inherited_note_host_current(source, cx)
        {
            source_editor.update(cx, |view, cx| {
                view.message = Some(message.to_owned());
                cx.notify();
            });
        }
        cx.notify();
    }

    #[cfg(windows)]
    fn note_transition_source_current(
        &self,
        editor: &Entity<NoteEditor>,
        receipt: note_editor_host::TransitionReceipt,
        transition_guard: &AtomicU64,
        source_native: NativeWindow,
        source_presentation: note_editor_host::Presentation,
        cx: &App,
    ) -> bool {
        transition_guard.load(Ordering::Acquire) == receipt.transition
            && self.note_editors.editor_by_window_key(
                floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
            ).is_some_and(|registered| registered.entity_id() == editor.entity_id())
            && editor.read(cx).transition_source_current(receipt)
            && editor.read(cx).presentation() == source_presentation
            && editor.read(cx).native_window() == Some(source_native)
            && native_window_is_valid(source_native)
            && !self.restart_admission.is_fenced()
    }

    #[cfg(windows)]
    fn cancel_registered_note_rehost(
        &mut self,
        editor: &Entity<NoteEditor>,
        receipt: note_editor_host::TransitionReceipt,
        inherited_source: Option<note_editor_host::InheritedSource>,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        if self.note_editors.editor_by_window_key(
            floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
        ).is_some_and(|registered| registered.entity_id() == editor.entity_id()) {
            self.cancel_note_rehost(editor, receipt, inherited_source, message, cx);
        }
    }

    #[cfg(windows)]
    fn start_note_rehost(
        &mut self,
        editor: Entity<NoteEditor>,
        mut receipt: note_editor_host::TransitionReceipt,
        target: note_editor_host::Presentation,
        source_focus: Option<EditorFocus>,
        inherited_source: Option<note_editor_host::InheritedSource>,
        native_parent: Option<NativeNoteParent>,
        native_parent_owner: Option<NativeParentEditorOwnership>,
        native_parent_focus_guard: Option<Subscription>,
        cx: &mut Context<Self>,
    ) {
        let key = receipt.key;
        let gesture_open = editor.read(cx).gesture_open.clone();
        if gesture_open.as_ref().is_some_and(|gesture| !gesture.root_current(self, cx)) {
            editor.update(cx, |view, cx| view.cancel_transition(receipt.transition, None, cx));
            return;
        }
        let source_presentation = editor.read(cx).presentation();
        let Some(source_native) = editor.read(cx).native_window() else {
            self.cancel_note_rehost_with_native_parent(&editor, receipt, inherited_source, native_parent.as_ref(), native_parent_owner, "The Note Editor has no checked native source window.", cx);
            return;
        };
        let source_host = editor.read(cx).host_window();
        if !editor.read(cx).transition_source_current(receipt) {
            self.cancel_note_rehost_with_native_parent(&editor, receipt, inherited_source, native_parent.as_ref(), native_parent_owner, "The Note Editor changed before its host transition started.", cx);
            return;
        }
        let Some(root_window) = self.root_window else {
            self.cancel_note_rehost_with_native_parent(&editor, receipt, inherited_source, native_parent.as_ref(), native_parent_owner, "The launcher window is unavailable; the Note Editor stayed in its current window.", cx);
            return;
        };
        let Some(root_native) = self.native_window.filter(|native| native_window_is_valid(*native)) else {
            self.cancel_note_rehost_with_native_parent(&editor, receipt, inherited_source, native_parent.as_ref(), native_parent_owner, "The launcher window has no checked native host.", cx);
            return;
        };
        let Some(operation) = self.restart_admission.admit() else {
            self.cancel_note_rehost_with_native_parent(&editor, receipt, inherited_source, native_parent.as_ref(), native_parent_owner, "The Note Editor cannot change windows while the launcher is restarting.", cx);
            return;
        };
        let transition_guard = editor.read(cx).transition_guard();
        let root = cx.entity().downgrade();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let editor_for_task = editor.clone();
        let note_tool_key = multi_launcher::settings::UtilityToolKey::parse("note-editor").ok();
        let quick_parent_host_authority = self.quick_notes_host_authority.clone();
        let note_open_epoch = self.note_open_epoch.clone();

        match target {
            note_editor_host::Presentation::Docked => {
                if source_presentation != note_editor_host::Presentation::Popout
                    || source_host.window_id() == root_window.window_id()
                    || inherited_source.is_some()
                    || native_parent.is_some()
                {
                    self.cancel_note_rehost(&editor, receipt, inherited_source, "The Note Editor is not hosted in a separate window.", cx);
                    return;
                }
                let Some(native_host) = self.note_native_hosts.get(key) else {
                    self.cancel_note_rehost(&editor, receipt, inherited_source, "The Note Editor's native host changed before it could be docked.", cx);
                    return;
                };
                let host_receipt = native_host.receipt;
                if native_host.window.window_id() != receipt.source_window
                    || native_host.native != source_native
                    || host_receipt.mount != receipt.mount
                    || !self.inherited_note_host_current(note_editor_host::InheritedSource {
                        key,
                        native: source_native,
                        host: host_receipt,
                    }, cx)
                    || current_foreground_identity() != Some(source_native.identity)
                {
                    self.cancel_note_rehost(&editor, receipt, inherited_source, "Activate this Note Editor before docking it.", cx);
                    return;
                }
                receipt.destination_window = root_window.window_id();
                let prepared = update_kit_window_content(root_window, &editor, cx, |view, window, cx| {
                    view.prepare_transition_destination(receipt, window, cx)
                });
                let preparation_error = match prepared {
                    Ok(Ok(())) => None,
                    Ok(Err(error)) => Some(error),
                    Err(error) => Some(format!("Could not prepare the docked Note Editor: {error}")),
                };
                if let Some(message) = preparation_error {
                    self.cancel_note_rehost(&editor, receipt, inherited_source, message, cx);
                    return;
                }
                let gesture = hash_dock::Gesture {
                    source: source_native,
                    foreground_authorized: current_foreground_identity() == Some(source_native.identity),
                    visibility_revision: visibility.request_revision.load(Ordering::Acquire),
                };
                let Some((signal, accepted_revision)) = visibility.request_note_visible(gesture, receipt, source_focus) else {
                    self.cancel_note_rehost(&editor, receipt, inherited_source, "The launcher could not accept the checked Note Editor Dock request.", cx);
                    return;
                };
                let worker_visibility = visibility.clone();
                let worker_root = root.clone();
                let worker_admission = admission.clone();
                let worker_transition_guard = Arc::clone(&transition_guard);
                cx.spawn(async move |_, cx| {
                    let _operation = operation;
                    let notified = signal.wait().await;
                    let accepted = accepted_revision.load(Ordering::Acquire);
                    let reveal_accepted = notified && note_editor_host::positive_dock_ack_current(
                        accepted,
                        worker_visibility.request_revision.load(Ordering::Acquire),
                        worker_visibility.has_current_established_request(),
                        worker_visibility.is_current_visible_revision(accepted, root_native),
                        current_foreground_identity() == Some(root_native.identity),
                        native_window_is_valid(source_native),
                        !worker_admission.is_fenced(),
                    );
                    let committed = if reveal_accepted {
                        worker_root.update(cx, |root, cx| {
                            let Some(active_host) = root.note_native_hosts.get(key).map(|host| host.receipt) else {
                                return Err("The Note Editor native host retired before docking completed.".to_owned());
                            };
                            if active_host != host_receipt
                                || worker_transition_guard.load(Ordering::Acquire) != receipt.transition
                                || !worker_visibility.is_current_visible_revision(accepted, root_native)
                                || current_foreground_identity() != Some(root_native.identity)
                                || root.restart_admission.is_fenced()
                                || !editor_for_task.read(cx).transition_source_current(receipt)
                                || editor_for_task.read(cx).presentation() != note_editor_host::Presentation::Popout
                                || editor_for_task.read(cx).pending_presentation.as_ref().is_none_or(|pending| pending.target_window != root_window.window_id())
                            {
                                return Err("The Note Editor Dock request was superseded before the host switch.".to_owned());
                            }
                            let floating_mount = root.note_editors.allocate_mount();
                            update_kit_window_content(root_window, &editor_for_task, cx, |view, window, cx| {
                                if window.has_active_dialog(cx)
                                    || !view.reconcile_pending_focus(receipt, source_focus, window, cx)
                                {
                                    return Err("The checked Note Editor Dock focus changed before the host switch.".to_owned());
                                }
                                view.commit_transition(
                                    receipt,
                                    note_editor_host::Presentation::Docked,
                                    root_window,
                                    root_native,
                                    None,
                                    Some(floating_mount),
                                    true,
                                    cx,
                                )
                            }).map_err(|error| format!("The Note Editor Dock window changed before the host switch: {error}"))??;
                            let Some(old_host) = root.retire_note_editor_host(host_receipt, cx) else {
                                return Err("The Note Editor native host changed during the accepted Dock switch.".to_owned());
                            };
                            #[cfg(windows)]
                            root.queue_window_level(cx);
                            root.mount_note_editor_with_size(
                                key,
                                floating_mount,
                                Some(editor_for_task.read(cx).details.is_visible()),
                            );
                            root.note_retiring_windows.push(note_editor_host::RetiringWindow {
                                window: old_host.window,
                                native: old_host.native,
                            });
                            old_host.view.update(cx, |host, _| host.set_editor(None));
                            if let Some(tool_key) = note_tool_key {
                                let _ = root.utility_presentations.remember(tool_key, multi_launcher::settings::RememberedPresentation::Docked);
                            }
                            cx.notify();
                            Ok(old_host)
                        }).ok().and_then(Result::ok)
                    } else {
                        None
                    };
                    if let Some(old_host) = committed {
                        let retiring = RetiringHashWindow { window: old_host.window, native_window: Some(old_host.native) };
                        let mut retired = remove_and_wait_for_hash_window(cx, retiring).await;
                        if !retired {
                            let _ = worker_root.update(cx, |root, cx| {
                                if let Some(editor) = root.note_editors.editor_by_window_key(
                                    floating_workspace::FloatingWindowKey::NoteEditor(key), cx,
                                ) {
                                    editor.update(cx, |view, cx| {
                                        view.message = Some("The Note Editor was docked, but its previous native window did not retire.".to_owned());
                                        cx.notify();
                                    });
                                }
                            });
                        }
                        while !retired && native_window_is_valid(old_host.native) {
                            cx.background_executor().timer(Duration::from_millis(40)).await;
                        }
                        retired = !native_window_is_valid(old_host.native);
                        if retired {
                            let window_id = old_host.window.window_id();
                            let _ = worker_root.update(cx, |root, cx| {
                                root.note_retiring_windows.retain(|retiring| retiring.window.window_id() != window_id);
                                cx.notify();
                            });
                        }
                    } else {
                        let message = if !notified || accepted == 0 || !reveal_accepted {
                            "The launcher could not confirm the Note Editor Dock reveal. The native editor remains open and editable.".to_owned()
                        } else {
                            "The Note Editor could not complete the checked Dock switch. Its native editor remains open and editable.".to_owned()
                        };
                        let _ = worker_root.update(cx, |root, cx| {
                            root.cancel_registered_note_rehost(
                                &editor_for_task,
                                receipt,
                                None,
                                message,
                                cx,
                            );
                            cx.notify();
                        });
                    }
                }).detach();
            }
            note_editor_host::Presentation::Popout => {
                let activation_source = native_parent
                    .as_ref()
                    .map_or_else(|| inherited_source.map_or(source_native, |source| source.native), NativeNoteParent::native);
                if source_presentation != note_editor_host::Presentation::Docked
                    || source_host.window_id() != root_window.window_id()
                    || self.note_native_hosts.get(key).is_some()
                    || self.native_window != Some(source_native)
                    || !native_window_is_valid(activation_source)
                    || current_foreground_identity() != Some(activation_source.identity)
                    || inherited_source.is_some_and(|source| !self.inherited_note_host_current(source, cx))
                    || native_parent.as_ref().is_some_and(|source| {
                        !self.native_note_parent_current(source, cx, true)
                    })
                {
                    self.cancel_note_rehost_with_native_parent(&editor, receipt, inherited_source, native_parent.as_ref(), native_parent_owner, "The Note Editor source changed before its popout could be prepared.", cx);
                    return;
                }
                let note_size = self.note_editor_factory_size();
                let minimum_client = (FLOATING_MIN_SIZE.width as i32, FLOATING_MIN_SIZE.height as i32);
                let sizes = Arc::clone(&self.utility_size_store);
                let title = format!("Note editor #{}", key.0);
                cx.notify();
                cx.spawn(async move |_, cx| {
                    let _operation = operation;
                    let _native_parent_focus_guard = native_parent_focus_guard;
                    let root_for_build = root.clone();
                    let editor_for_build = editor_for_task.clone();
                    let mut options = cx.update(|app| WindowOptions {
                        window_bounds: Some(WindowBounds::centered(size(px(note_size.width), px(note_size.height)), app)),
                        window_min_size: Some(size(px(minimum_client.0 as f32), px(minimum_client.1 as f32))),
                        titlebar: Some(TitlebarOptions { title: Some(title.clone().into()), ..Default::default() }),
                        show: false,
                        focus: false,
                        ..Default::default()
                    });
                    options.show = false;
                    options.focus = false;
                    let opened = cx.update(|app| gpui_kit::open_window(options, app, move |window, app| {
                        let native = checked_native_window(window).ok().flatten();
                        let mut destination_receipt = receipt;
                        destination_receipt.destination_window = window.window_handle().window_id();
                        let setup_error = if native.is_none() {
                            Some("The Note Editor popout did not provide a checked Windows handle.".to_owned())
                        } else {
                            editor_for_build.update(app, |view, cx| view.prepare_transition_destination(destination_receipt, window, cx)).err()
                        };
                        let host_receipt = note_editor_host::HostReceipt {
                            key,
                            mount: receipt.mount,
                            transition: receipt.transition,
                            presentation: receipt.source_presentation.wrapping_add(1).max(1),
                            window: window.window_handle().window_id(),
                        };
                        let close_root = root_for_build.clone();
                        window.on_window_should_close(app, move |window, app| {
                            let Some(root) = close_root.upgrade() else { return true; };
                            let current = root.update(app, |root, cx| {
                                if root.note_native_hosts.current(key, host_receipt, window.window_handle().window_id()).is_none() {
                                    return None;
                                }
                                root.note_editors.editor_by_window_key(
                                    floating_workspace::FloatingWindowKey::NoteEditor(key), cx,
                                )
                            });
                            let Some(editor) = current else { return true; };
                            let close_root = close_root.clone();
                            window.defer(app, move |window, app| {
                                let current = close_root.upgrade().is_some_and(|root| root.update(app, |root, _| {
                                    root.note_native_hosts.current(key, host_receipt, window.window_handle().window_id()).is_some()
                                }));
                                if current {
                                    editor.update(app, |view, cx| view.request_close(window, cx));
                                }
                            });
                            false
                        });
                        app.new(|_| note_editor_host::NoteEditorNativeWindow {
                            key,
                            transition: receipt.transition,
                            native,
                            setup_error,
                            editor: None,
                        })
                    }));
                    let (candidate_window, candidate_view) = match opened {
                        Ok(opened) => opened,
                        Err(error) => {
                            let _ = root.update(cx, |root, cx| {
                                root.cancel_registered_note_rehost_with_native_parent(
                                    &editor_for_task,
                                    receipt,
                                    inherited_source,
                                    native_parent.as_ref(),
                                    native_parent_owner,
                                    format!("Could not open the Note Editor popout: {error}"),
                                    cx,
                                );
                            });
                            return;
                        }
                    };
                    let (candidate_native, setup_error) = cx.update(|app| {
                        let host = candidate_view.read(app);
                        (host.native, host.setup_error.clone())
                    });
                    let Some(candidate_native) = candidate_native.filter(|native| native_window_is_valid(*native)) else {
                        let _ = candidate_window.update(cx, |_, window, _| window.remove_window());
                        let message = setup_error.unwrap_or_else(|| "The Note Editor popout has no checked native window.".to_owned());
                        let _ = root.update(cx, |root, cx| {
                            root.cancel_registered_note_rehost_with_native_parent(
                                &editor_for_task,
                                receipt,
                                inherited_source,
                                native_parent.as_ref(),
                                native_parent_owner,
                                message,
                                cx,
                            );
                        });
                        return;
                    };
                    let mut destination_receipt = receipt;
                    destination_receipt.destination_window = candidate_window.window_id();
                    let prepared = editor_for_task.update(cx, |view, _| view.transition_source_current(receipt)
                        && view.pending_presentation.as_ref().is_some_and(|pending| pending.target_window == destination_receipt.destination_window));
                    if setup_error.is_some() || !prepared {
                        let _ = candidate_window.update(cx, |_, window, _| window.remove_window());
                        let message = setup_error.unwrap_or_else(|| "Could not prepare the Note Editor popout state.".to_owned());
                        let _ = root.update(cx, |root, cx| {
                            root.cancel_registered_note_rehost_with_native_parent(
                                &editor_for_task,
                                receipt,
                                inherited_source,
                                native_parent.as_ref(),
                                native_parent_owner,
                                message,
                                cx,
                            );
                        });
                        return;
                    }
                    let source_current = root.update(cx, |root, cx| {
                        let inherited_current = if let Some(source) = inherited_source {
                            root.inherited_note_host_current(source, cx)
                                && current_foreground_identity() == Some(source.native.identity)
                        } else if let Some(source) = native_parent.as_ref() {
                            root.native_note_parent_current(source, cx, true)
                        } else {
                            root.root_visibility.is_current(visibility.request_revision.load(Ordering::Acquire), true)
                                && current_foreground_identity() == Some(source_native.identity)
                        };
                        root.note_transition_source_current(
                            &editor_for_task,
                            receipt,
                            &transition_guard,
                            source_native,
                            source_presentation,
                            cx,
                        ) && root.native_window == Some(source_native)
                            && root.root_window.is_some_and(|window| window.window_id() == receipt.source_window)
                            && inherited_current
                            && gesture_open.as_ref().is_none_or(|gesture| gesture.root_current(root, cx))
                    }).unwrap_or(false);
                    // The checked Win32 reveal bypasses the hidden GPUI window's
                    // deferred placement. Prepare the exact HWND while still hidden.
                    let geometry = (|| -> Result<(), String> {
                        if !source_current {
                            return Ok(());
                        }
                        if native_window_is_visible(candidate_native)? {
                            return Err("The Note Editor popout became visible before placement.".into());
                        }
                        let target = checked_geometry_target(candidate_native)
                            .ok_or("The Note Editor popout has no checked geometry target.")?;
                        let metrics = native_window_metrics(target, 1.0)?
                            .ok_or("The Note Editor popout has no checked window dimensions.")?;
                        let saved = note_tool_key.and_then(|tool| sizes.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner).effective_native_geometry(tool));
                        let initial = saved.or_else(|| utility_host::default_popup_geometry(metrics, (note_size.width, note_size.height)))
                            .ok_or("The Note Editor popout has invalid initial dimensions.")?;
                        restore_native_window_geometry(target, Some(initial), minimum_client, 1.0)?;
                        Ok(())
                    })();
                    let durable_current = source_current && geometry.is_ok()
                        && NativeNoteParent::durable_current(
                            native_parent.as_ref(), &note_open_epoch, &admission, cx,
                        ).await;
                    let activated = durable_current
                        && root.update(cx, |root, cx| {
                            let parent_current = native_parent.as_ref().is_none_or(|source| {
                                root.native_note_parent_current(source, cx, true)
                            });
                            root.note_transition_source_current(
                                &editor_for_task,
                                receipt,
                                &transition_guard,
                                source_native,
                                source_presentation,
                                cx,
                            ) && parent_current
                                && gesture_open.as_ref().is_none_or(|gesture| gesture.root_current(root, cx))
                                && !root.restart_admission.is_fenced()
                        }).unwrap_or(false)
                        && current_foreground_identity() == Some(activation_source.identity)
                        && set_native_window_visible(candidate_native, true).is_ok()
                        && activate_for_secondary_window_if(
                            &transition_guard,
                            receipt.transition,
                            candidate_native,
                            Some(activation_source.identity),
                            &|| {
                                transition_guard.load(Ordering::Acquire) == receipt.transition
                                    && gesture_open.as_ref().is_none_or(|gesture| gesture.worker_current(&visibility))
                                    && (inherited_source.is_some()
                                        || native_parent.is_some()
                                        || visibility.is_current(visibility.request_revision.load(Ordering::Acquire), true))
                                    && current_foreground_identity() == Some(activation_source.identity)
                                    && native_window_is_valid(activation_source)
                                    && native_parent.as_ref().is_none_or(|source| {
                                        source.activation_current(
                                            &quick_parent_host_authority,
                                            &note_open_epoch,
                                            &admission,
                                        )
                                    })
                                    && !admission.is_fenced()
                            },
                        )
                        && current_foreground_identity() == Some(candidate_native.identity)
                        && native_window_is_valid(candidate_native);
                    if !activated {
                        let _ = candidate_window.update(cx, |_, window, _| window.remove_window());
                        let inherited_source_current = inherited_source.is_none_or(|source| {
                            root.update(cx, |root, cx| root.inherited_note_host_current(source, cx)).unwrap_or(false)
                        }) && native_parent.as_ref().is_none_or(|source| {
                            root.update(cx, |root, cx| {
                                root.native_note_parent_current(source, cx, false)
                            }).unwrap_or(false)
                        }) && gesture_open.as_ref().is_none_or(|gesture| {
                            root.update(cx, |root, cx| gesture.root_current(root, cx)).unwrap_or(false)
                        });
                        if current_foreground_identity() == Some(candidate_native.identity)
                            && inherited_source_current
                            && native_window_is_valid(activation_source)
                        {
                            let _ = activate_native_window(activation_source);
                        }
                        let _ = root.update(cx, |root, cx| {
                            root.cancel_registered_note_rehost_with_native_parent(
                                &editor_for_task,
                                receipt,
                                inherited_source,
                                native_parent.as_ref(),
                                native_parent_owner,
                                geometry.err().map_or_else(
                                    || "The Note Editor popout could not activate from its checked source window.".to_owned(),
                                    |error| format!("Could not set the Note Editor popout geometry: {error}"),
                                ),
                                cx,
                            );
                            if inherited_source.is_none()
                                && native_parent.is_none()
                                && let Some(root_window) = root.root_window
                            {
                                let _ = update_kit_window_content(root_window, &editor_for_task, cx, |view, window, cx| {
                                    view.focus_existing(source_focus, window, cx);
                                });
                            }
                        });
                        return;
                    }
                    let host_receipt = note_editor_host::HostReceipt {
                        key,
                        mount: receipt.mount,
                        transition: receipt.transition,
                        presentation: receipt.source_presentation.wrapping_add(1).max(1),
                        window: candidate_window.window_id(),
                    };
                    let host_liveness = Arc::new(AtomicBool::new(true));
                    let committed = root.update(cx, |root, cx| {
                        let inherited_current = if let Some(source) = inherited_source {
                            root.inherited_note_host_current(source, cx)
                        } else if let Some(source) = native_parent.as_ref() {
                            root.native_note_parent_current(source, cx, false)
                        } else {
                            visibility.is_current(visibility.request_revision.load(Ordering::Acquire), true)
                        };
                        let source_current = root.note_transition_source_current(
                            &editor_for_task,
                            receipt,
                            &transition_guard,
                            source_native,
                            source_presentation,
                            cx,
                        ) && gesture_open.as_ref().is_none_or(|gesture| gesture.root_current(root, cx));
                        let editor = editor_for_task.read(cx);
                        let floating_workspace::FloatingWindowKey::NoteEditor(editor_key) = editor.floating_key else {
                            return Err("The Note Editor lost its retained workspace identity.".to_owned());
                        };
                        let prepared_window = editor.pending_presentation.as_ref().map(|pending| pending.target_window);
                        let destination_current = current_foreground_identity() == Some(candidate_native.identity)
                            && native_window_is_valid(candidate_native)
                            && root.native_window == Some(source_native)
                            && root.root_window.is_some_and(|window| window.window_id() == receipt.source_window)
                            && inherited_current
                            && root.note_native_hosts.get(key).is_none();
                        if !note_editor_host::switch_commit_current(
                            destination_receipt,
                            editor_key,
                            transition_guard.load(Ordering::Acquire),
                            editor.presentation_epoch(),
                            editor.host_window().window_id(),
                            candidate_window.window_id(),
                            prepared_window,
                            editor.floating_mount_identity(),
                            source_current,
                            destination_current,
                        ) {
                            return Err("The Note Editor source changed before the popout switch.".to_owned());
                        }
                        let committed = editor_for_task.update(cx, |view, cx| {
                            let result = view.commit_transition(
                                destination_receipt,
                                note_editor_host::Presentation::Popout,
                                candidate_window,
                                candidate_native,
                                Some((host_receipt, Arc::clone(&host_liveness))),
                                None,
                                true,
                                cx,
                            );
                            if result.is_ok() { view.gesture_open = None; }
                            result
                        });
                        if let Err(error) = committed { return Err(error); }
                        let presentation = editor_for_task.read(cx).native_host_presentation();
                        let host_receipt = note_editor_host::HostReceipt {
                            key,
                            mount: editor_for_task.read(cx).floating_mount_identity(),
                            transition: receipt.transition,
                            presentation,
                            window: candidate_window.window_id(),
                        };
                        let host = note_editor_host::NativeHost {
                            window: candidate_window,
                            native: candidate_native,
                            view: candidate_view.clone(),
                            receipt: host_receipt,
                            geometry: root.attach_note_editor_geometry(candidate_native),
                            liveness: Arc::clone(&host_liveness),
                            _window_closed_subscription: root.observe_note_native_host_close(
                                candidate_window,
                                candidate_native,
                                host_receipt,
                                cx,
                            ),
                        };
                        // The exact key was checked vacant above in this
                        // serialized RootWindow update, so this insert cannot race.
                        let _replaced = root.note_native_hosts.insert(host);
                        #[cfg(windows)]
                        root.watch_utility_level(candidate_window, Some(candidate_native), move |root, id, native, app| {
                            id == host_receipt.window && root.inherited_note_host_current(
                                note_editor_host::InheritedSource { key, native, host: host_receipt }, app,
                            )
                        }, cx);
                        root.floating_workspace.unmount(floating_workspace::FloatingWindowKey::NoteEditor(key));
                        candidate_view.update(cx, |host, _| host.set_editor(Some(editor_for_task.clone())));
                        if let Some(tool_key) = note_tool_key {
                            let _ = root.utility_presentations.remember(tool_key, multi_launcher::settings::RememberedPresentation::Popout);
                        }
                        cx.notify();
                        Ok(())
                    }).ok().and_then(Result::ok).is_some();
                    if committed {
                        let feedback = editor_for_task.update(cx, |view, _| view.pending_open_feedback.take());
                        if let Some(message) = feedback {
                            let _ = root_window.update(cx, |_, window, cx| {
                                let _ = root.update(cx, |root, cx| root.notify_note_opened(message, window, cx));
                            });
                        }
                        let _ = update_kit_window_content(candidate_window, &editor_for_task, cx, |view, window, cx| {
                            if view.host_window().window_id() == window.window_handle().window_id() {
                                view.focus_existing(source_focus, window, cx);
                            }
                        });
                    } else {
                        let _ = candidate_window.update(cx, |_, window, _| window.remove_window());
                        let activation_source_current = inherited_source.is_none_or(|source| {
                            root.update(cx, |root, cx| root.inherited_note_host_current(source, cx)).unwrap_or(false)
                        }) && native_parent.as_ref().is_none_or(|source| {
                            root.update(cx, |root, cx| {
                                root.native_note_parent_current(source, cx, false)
                            }).unwrap_or(false)
                        }) && gesture_open.as_ref().is_none_or(|gesture| {
                            root.update(cx, |root, cx| gesture.root_current(root, cx)).unwrap_or(false)
                        });
                        if current_foreground_identity() == Some(candidate_native.identity)
                            && activation_source_current
                            && native_window_is_valid(activation_source)
                        {
                            let _ = activate_native_window(activation_source);
                        }
                        let fallback_root_window = root.update(cx, |root, cx| {
                            root.cancel_registered_note_rehost_with_native_parent(
                                &editor_for_task,
                                receipt,
                                inherited_source,
                                native_parent.as_ref(),
                                native_parent_owner,
                                "The Note Editor popout could not commit. The attached editor remains available.",
                                cx,
                            );
                            (inherited_source.is_none() && native_parent.is_none() && activation_source_current)
                                .then_some(root.root_window)
                                .flatten()
                        }).ok().flatten();
                        if let Some(root_window) = fallback_root_window {
                            let _ = update_kit_window_content(root_window, &editor_for_task, cx, |view, window, cx| {
                                view.focus_existing(source_focus, window, cx);
                            });
                        }
                    }
                }).detach();
            }
        }
    }

    fn raise_note_destination_in_editor(
        &mut self,
        view: Entity<NoteEditor>,
        destination: &Destination,
        source_native: NativeWindow,
        inherited_source: Option<note_editor_host::InheritedSource>,
        native_parent: Option<NativeNoteParent>,
        native_parent_focus_guard: Option<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = view.read(cx).floating_key;
        let mount = view.read(cx).floating_mount_identity();
        let presentation = view.read(cx).presentation();
        let native_host = match key {
            floating_workspace::FloatingWindowKey::NoteEditor(id) => self.note_native_hosts.get(id).map(|host| {
                (host.window, host.native, host.receipt)
            }),
            floating_workspace::FloatingWindowKey::HashGenerator
            | calendar_view::KEY
            | calendar_view::child::KEY
            | note_graph::KEY
            | qr_generator::FLOATING_KEY
            | table_utility::FLOATING_KEY
            | convert_panel::KEY
            | date_time_studio::KEY
            | password_generator::KEY
            | screen_recorder::KEY
            | image_compare::KEY
            | brightness::KEY
            | volume_host::KEY
            | cpu_list::KEY
            | data_health_host::KEY
            | floating_workspace::FloatingWindowKey::NoteImageViewer(_)
            | floating_workspace::FloatingWindowKey::CalculationDependencies
            | floating_workspace::FloatingWindowKey::CalculationSensitivity
            | floating_workspace::FloatingWindowKey::CalculationCharts
            | floating_workspace::FloatingWindowKey::CalculationReference
            | floating_workspace::FloatingWindowKey::NotePrint(_)
            | floating_workspace::FloatingWindowKey::NoteForm(_)
            | floating_workspace::FloatingWindowKey::MarkdownStudio
            | floating_workspace::FloatingWindowKey::DiagramStudio
            | floating_workspace::FloatingWindowKey::DiagramViewer
            | floating_workspace::FloatingWindowKey::QuickNotes(_)
            | floating_workspace::FloatingWindowKey::CalculationPad
            | floating_workspace::FloatingWindowKey::ClipboardModify(_)
            | floating_workspace::FloatingWindowKey::Snippets(_)
            | floating_workspace::FloatingWindowKey::MultiManager
            | floating_workspace::FloatingWindowKey::MultiManagerPaths
            | floating_workspace::FloatingWindowKey::PluginEditor
            | floating_workspace::FloatingWindowKey::Settings
            | floating_workspace::FloatingWindowKey::AppEditor
            | floating_workspace::FloatingWindowKey::AppEditorForm(_)
            | floating_workspace::FloatingWindowKey::FolderBookmarkForm(_)
            | floating_workspace::FloatingWindowKey::TempfileCreate
            | floating_workspace::FloatingWindowKey::TempfileAlias
            | floating_workspace::FloatingWindowKey::Timer
            | floating_workspace::FloatingWindowKey::TodoView
            | floating_workspace::FloatingWindowKey::PinboardList
            | floating_workspace::FloatingWindowKey::NotificationInbox
            | floating_workspace::FloatingWindowKey::TodoQuickAdd
            | floating_workspace::FloatingWindowKey::MouseGestures
            | floating_workspace::FloatingWindowKey::MouseGestureSettings
            | floating_workspace::FloatingWindowKey::MouseSettings
            | floating_workspace::FloatingWindowKey::ScreenshotEditor(_)
            | image_crop::KEY
            | floating_workspace::FloatingWindowKey::DashboardEditor
            | floating_workspace::FloatingWindowKey::Favorites
            | hotkey_directory::FLOATING_KEY
            | paste_sequences::FLOATING_KEY
            | file_search::FLOATING_KEY
            | folder_size::FLOATING_KEY
            | file_lock::FLOATING_KEY
            | duplicate_finder::FLOATING_KEY
            | diff_view::KEY
            | batch_rename::KEY
            | search_replace::KEY
            | explorer_tabs::KEY
            | todo_list::KEY
            | ocr_results::KEY
            | hotfolder::KEY
            | unused_note_assets::KEY
            | note_templates::KEY
            | legacy_macros::KEY
            | json_utility::KEY
            | xml_utility::KEY
            | regex_tester::floating::KEY
            | mkmacro::FLOATING_KEY
            | mkmacro::recording_review::FLOATING_KEY
            | mkmacro::CATALOG_KEY
            | mkmacro::EDITOR_KEY
            | floating_workspace::FloatingWindowKey::MkMacroWindowPicker
            | floating_workspace::FloatingWindowKey::MkMacroRecordingAnnotation
            | floating_workspace::FloatingWindowKey::MkMacroStepSearch
            | file_search_preview::FLOATING_KEY
            | floating_workspace::FloatingWindowKey::SnippetFill
            | floating_workspace::FloatingWindowKey::Help(_)
            | floating_workspace::FloatingWindowKey::TimerFinished => None,
            #[cfg(windows)]
            zip_extractor::FLOATING_KEY | file_operations_center::KEY => None,
        };
        if let Some(source) = native_parent.as_ref() {
            let existing = view.read(cx);
            let target_is_exact = quick_parent_existing_target_matches(
                &existing.identity,
                &existing.note,
                &destination.identity,
                &destination.note,
            );
            let is_new_draft = matches!(&existing.identity, Identity::NewDraft(_));
            let path_conflict = existing.note.path != destination.note.path;
            if !target_is_exact {
                let parent = source.label();
                let message = if is_new_draft {
                    format!("That note is represented by a new draft. {parent} kept the attached editor and its draft unchanged.")
                } else if path_conflict {
                    format!("That note slug now resolves to another path. {parent} kept the attached editor unchanged.")
                } else {
                    format!("That note changed after this editor opened. {parent} kept the attached editor and its draft unchanged.")
                };
                self.report_native_note_parent_error(source, message, cx);
                return;
            }
        }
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
            if presentation == note_editor_host::Presentation::Docked && native_parent.is_none() {
                view.focus_content(window, cx);
            }
            cx.notify();
        });
        #[cfg(windows)]
        if quick_parent_existing_action(presentation) == QuickParentExistingAction::PromoteAttached
            && let Some(source) = native_parent.clone()
        {
            let transition = view.update(cx, |view, cx| {
                let focus = view.capture_focus(window, cx);
                view.begin_inherited_popout(window, cx).map(|receipt| (receipt, focus))
            });
            match transition {
                Ok((receipt, focus)) => self.start_note_rehost(
                    view,
                    receipt,
                    note_editor_host::Presentation::Popout,
                    focus,
                    inherited_source,
                    native_parent,
                    Some(NativeParentEditorOwnership::Existing),
                    native_parent_focus_guard,
                    cx,
                ),
                Err(error) => {
                    self.report_native_note_parent_error(&source, error, cx);
                }
            }
            return;
        }
        #[cfg(not(windows))]
        if let Some(source) = native_parent.as_ref() {
            self.report_native_note_parent_error(
                source,
                "Native Note Editor windows are unavailable on this platform.",
                cx,
            );
            return;
        }
        if presentation == note_editor_host::Presentation::Docked {
            if let (floating_workspace::FloatingWindowKey::NoteEditor(id), Some(source)) = (key, inherited_source) {
                let target = note_editor_host::FocusTarget {
                    key: id,
                    mount,
                    transition: view.read(cx).transition_id(),
                    presentation: view.read(cx).presentation_epoch(),
                    source: note_editor_host::FocusSource::Popup(source),
                };
                if self.root_visibility.request_note_focus(target).is_none()
                    && let Some(source_editor) = self.note_editors.editor_by_window_key(
                        floating_workspace::FloatingWindowKey::NoteEditor(source.key), cx,
                    )
                {
                    source_editor.update(cx, |view, cx| {
                        view.message = Some("The launcher could not accept the checked focus request for the already-open note. Its draft remains open.".into());
                        cx.notify();
                    });
                }
            } else {
                self.floating_workspace.raise(key);
            }
        } else {
            #[cfg(windows)]
            if let Some((host, native, receipt)) = native_host {
                let root = cx.entity().downgrade();
                let source_visibility_revision = self.root_visibility.request_revision.load(Ordering::Acquire);
                let source_window_id = self.root_window.map(|window| window.window_id());
                let quick_parent_host_authority = self.quick_notes_host_authority.clone();
                let note_open_epoch = self.note_open_epoch.clone();
                let admission = self.restart_admission.clone();
                let editor = view.clone();
                cx.spawn(async move |_, cx| {
                    let _native_parent_focus_guard = native_parent_focus_guard;
                    let activation_origin = native_parent.as_ref().map_or(source_native, NativeNoteParent::native);
                    let authorized = |root: &RootWindow, cx: &App| {
                        let source_current = if let Some(source) = native_parent.as_ref() {
                            root.native_note_parent_current(source, cx, true)
                        } else if let Some(source) = inherited_source {
                            root.inherited_note_host_current(source, cx)
                                && current_foreground_identity() == Some(source.native.identity)
                        } else {
                            root.root_window.map(|window| window.window_id()) == source_window_id
                                && root.native_window == Some(source_native)
                                && root.root_visibility.is_current_visible_revision(source_visibility_revision, source_native)
                                && current_foreground_identity() == Some(source_native.identity)
                        };
                        let target_current = root.note_native_hosts.current(receipt.key, receipt, host.window_id())
                            .is_some_and(|host| host.native == native)
                            && root.inherited_note_host_current(
                                note_editor_host::InheritedSource { key: receipt.key, native, host: receipt },
                                cx,
                            )
                            && root.note_editors.editor_by_window_key(
                                floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
                            ).is_some_and(|registered| registered.entity_id() == editor.entity_id())
                            && editor.read(cx).floating_mount_identity() == mount;
                        source_current && target_current && !root.restart_admission.is_fenced()
                    };
                    let authority = root.update(cx, |root, cx| {
                        authorized(root, cx)
                            .then(|| root.restart_admission.admit())
                            .flatten()
                    }).ok().flatten();
                    let Some(_permit) = authority else { return; };
                    if !NativeNoteParent::durable_current(
                        native_parent.as_ref(), &note_open_epoch, &admission, cx,
                    ).await
                        || !root.update(cx, |root, cx| authorized(root, cx)).unwrap_or(false)
                        || current_foreground_identity() != Some(activation_origin.identity)
                        || !native_window_is_valid(native)
                        || set_native_window_visible(native, true).is_err()
                    {
                        return;
                    }
                    let still_authorized = root.update(cx, |root, cx| authorized(root, cx)).unwrap_or(false);
                    let activated = still_authorized
                        && current_foreground_identity() == Some(activation_origin.identity)
                        && native_window_is_valid(native)
                        && if let Some(source) = native_parent.as_ref() {
                            activate_for_secondary_window_if(
                                &note_open_epoch,
                                source.attempt(),
                                native,
                                Some(activation_origin.identity),
                                &|| {
                                    source.activation_current(
                                        &quick_parent_host_authority,
                                        &note_open_epoch,
                                        &admission,
                                    ) && native_window_is_valid(native)
                                },
                            )
                        } else {
                            activate_native_window(native).is_ok()
                        };
                    if !activated || current_foreground_identity() != Some(native.identity) {
                        return;
                    }
                    let still_current = root.update(cx, |root, cx| {
                        root.note_native_hosts.current(receipt.key, receipt, host.window_id())
                            .is_some_and(|host| host.native == native)
                            && root.inherited_note_host_current(
                                note_editor_host::InheritedSource { key: receipt.key, native, host: receipt },
                                cx,
                            )
                            && root.note_editors.editor_by_window_key(
                                floating_workspace::FloatingWindowKey::NoteEditor(receipt.key), cx,
                            ).is_some_and(|registered| registered.entity_id() == editor.entity_id())
                            && editor.read(cx).floating_mount_identity() == mount
                            && native_parent.as_ref().is_none_or(|source| {
                                root.native_note_parent_current(source, cx, false)
                            })
                            && current_foreground_identity() == Some(native.identity)
                    }).unwrap_or(false);
                    if !still_current { return; }
                    if !matches!(&native_parent, Some(NativeNoteParent::QuickNotes(_))) {
                        let _ = update_kit_window_content(host, &editor, cx, |view, window, cx| {
                            if view.host_window().window_id() == window.window_handle().window_id()
                                && view.floating_mount_identity() == mount
                                && view.native_window() == Some(native)
                                && !window.has_active_dialog(cx)
                                && (native_parent.is_none() || view.capture_focus(window, cx).is_none())
                            {
                                view.focus_content(window, cx);
                            }
                        });
                    }
                }).detach();
            }
            #[cfg(not(windows))]
            let _ = native_host;
        }
        cx.notify();
    }

    fn notify_note_opened(&self, message: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.external_launch_preferences.enable_toasts { return; }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.external_notification(
            NEXT.fetch_add(1, Ordering::Relaxed) | (1 << 61), 0, message, false,
            self.external_launch_preferences.toast_duration, window, cx,
        );
    }

    fn mount_note_destination(
        &mut self,
        destination: Destination,
        native: NativeWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
        inherited_source: Option<note_editor_host::InheritedSource>,
        native_parent: Option<NativeNoteParent>,
        native_parent_focus_guard: Option<Subscription>,
    ) {
        if inherited_source.is_some() {
            self.note_open_epoch.fetch_add(1, Ordering::AcqRel);
        }
        let target_slug = match &destination.identity {
            Identity::Existing(slug) | Identity::NewDraft(slug) => slug.as_str(),
        };
        self.note_remove.revoke_if_slug(target_slug);
        if let Some(view) = self.note_editors.editor_for_destination(&destination, cx) {
            let staged_attempt = view.read(cx).staged_quick_parent_attempt;
            let superseded_quick_stage = staged_quick_parent_superseded(
                staged_attempt,
                native_parent.as_ref().map(NativeNoteParent::attempt),
                inherited_source.is_some(),
                self.note_open_epoch.load(Ordering::Acquire),
            );
            if superseded_quick_stage {
                self.retire_superseded_staged_quick_parent_candidate(
                    &view,
                    staged_attempt.unwrap(),
                    cx,
                );
            } else {
                self.raise_note_destination_in_editor(
                    view,
                    &destination,
                    native,
                    inherited_source,
                    native_parent,
                    native_parent_focus_guard,
                    window,
                    cx,
                );
                return;
            }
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
                self.raise_note_destination_in_editor(
                    view,
                    &destination,
                    native,
                    inherited_source,
                    native_parent,
                    native_parent_focus_guard,
                    window,
                    cx,
                );
            } else {
                if let Some(source) = inherited_source
                    && self.inherited_note_host_current(source, cx)
                    && let Some(source_editor) = self.note_editors.editor_by_window_key(
                        floating_workspace::FloatingWindowKey::NoteEditor(source.key),
                        cx,
                    )
                {
                    source_editor.update(cx, |view, cx| {
                        view.message = Some("That linked note is already owned by another editor. Its draft was preserved; retry after the other editor settles.".into());
                        cx.notify();
                    });
                } else if let Some(source) = native_parent.as_ref() {
                    self.report_native_note_parent_error(
                        source,
                        "That note is already reserved by another Note Editor. Its draft was preserved; try again after it settles.",
                        cx,
                    );
                } else {
                    self.launcher_search_error = Some(
                        "This note slug is already owned by another Note Editor. Its draft was preserved; retry after that editor settles.".into(),
                    );
                    cx.notify();
                }
            }
            return;
        }
        let floating_mount = self.note_editors.allocate_mount();
        let save_reservations = self.note_editors.save_reservation_registry();
        let feedback = opened_note_feedback(
            &destination.note,
            self.external_launch_preferences.enable_toasts,
        );
        if native_parent.is_none() {
            self.mount_note_editor_with_size(window_key, floating_mount, None);
        }
        let owner = cx.entity().downgrade();
        let settings = self.search_catalog.note_settings.clone();
        let images_as_links = self.search_catalog.note_images_as_links;
        let external_open = self.search_catalog.note_external_open;
        let note_defaults = settings_actions::NoteCreationPreferences::from_catalog(&self.search_catalog);
        let show_details = note_defaults.show_details;
        let more_limit = note_defaults.more_limit;
        let save = self.search_catalog.note_save_on_close;
        let always_overwrite = self.search_catalog.note_always_overwrite;
        let confirm = self.search_catalog.note_confirm_discard;
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let notes_wake = self.search_catalog.providers.notes_wake.clone();
        let font_size = self.note_font_size.clone();
        let backlink_todos = self.todo_owner.clone();
        let note_ui_state_path = multi_launcher::note_ui_state::path_for_settings(std::path::Path::new(&self.settings_path));
        let view = cx.new(|cx| NoteEditor::new(
            destination,
            settings,
            note_ui_state_path,
            images_as_links,
            external_open,
            show_details,
            more_limit,
            save,
            always_overwrite,
            confirm,
            owner,
            font_size,
            backlink_todos,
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
        if let Some(source) = native_parent.as_ref() {
            view.update(cx, |view, _| {
                view.staged_quick_parent_attempt = Some(source.attempt());
            });
        }
        if inherited_source.is_none() && native_parent.is_none() {
            view.update(cx, |view, cx| view.focus_content(window, cx));
        }
        self.note_editors.insert(identity, view.clone());
        if let Some(message) = feedback {
            if inherited_source.is_some() || native_parent.is_some() {
                view.update(cx, |view, _| view.pending_open_feedback = Some(message));
            } else {
                self.notify_note_opened(message, window, cx);
            }
        }
        #[cfg(windows)]
        {
            let preference = multi_launcher::settings::UtilityToolKey::parse("note-editor")
                .ok()
                .and_then(|key| self.utility_presentations.preference(key));
            let target = fresh_note_child_uses_popout(
                inherited_source.is_some(),
                native_parent.is_some(),
                preference == Some(multi_launcher::settings::RememberedPresentation::Popout),
            )
            .then_some(note_editor_host::Presentation::Popout);
            if target == Some(note_editor_host::Presentation::Popout) {
                let editor = view.clone();
                let root = cx.entity().downgrade();
                window.defer(cx, move |window, cx| {
                    let gesture = editor.read(cx).gesture_open.clone();
                    if gesture.as_ref().is_some_and(|gesture| {
                        root.upgrade().is_none_or(|root| !root.update(cx, |root, cx| gesture.root_current(root, cx)))
                    }) {
                        editor.update(cx, |view, _| view.gesture_open = None);
                        return;
                    }
                    let transition = editor.update(cx, |view, cx| {
                        let focus = view.capture_focus(window, cx);
                        let begun = if inherited_source.is_some() || native_parent.is_some() {
                            view.begin_inherited_popout(window, cx)
                        } else {
                            view.begin_transition(note_editor_host::Presentation::Popout, window, cx)
                        };
                        begun.map(|receipt| (receipt, focus))
                    });
                    match transition {
                        Ok((receipt, focus)) => {
                            let Some(root_entity) = root.upgrade() else { return; };
                            let _ = root_entity.update(cx, |root, cx| {
                                let still_registered = root.note_editors.editor_by_window_key(
                                    floating_workspace::FloatingWindowKey::NoteEditor(window_key),
                                    cx,
                                ).is_some_and(|registered| registered.entity_id() == editor.entity_id());
                                if !still_registered {
                                    editor.update(cx, |view, cx| {
                                        view.cancel_transition(receipt.transition, Some("The Note Editor owner changed before its remembered Pop Out could start.".to_owned()), cx);
                                    });
                                    return;
                                }
                                let native_parent_owner = native_parent
                                    .as_ref()
                                    .map(|_| NativeParentEditorOwnership::FreshStaged);
                                root.start_note_rehost(
                                    editor.clone(),
                                    receipt,
                                    note_editor_host::Presentation::Popout,
                                    focus,
                                    inherited_source,
                                    native_parent,
                                    native_parent_owner,
                                    native_parent_focus_guard,
                                    cx,
                                );
                            });
                        }
                        Err(error) => {
                            if let Some(source) = inherited_source {
                                if let Some(root_entity) = root.upgrade() {
                                    let _ = root_entity.update(cx, |root, cx| {
                                        root.abandon_inherited_candidate(&editor, window_key, source, &error, cx);
                                    });
                                }
                            } else if let Some(source) = native_parent.as_ref() {
                                if let Some(root_entity) = root.upgrade() {
                                    let _ = root_entity.update(cx, |root, cx| {
                                        root.report_native_note_parent_error(
                                            source,
                                            format!("Could not open the Note Editor window: {error}"),
                                            cx,
                                        );
                                        root.retire_fresh_native_parent_candidate(&editor, source, cx);
                                    });
                                }
                            } else {
                                editor.update(cx, |view, cx| {
                                    view.gesture_open = None;
                                    view.message = Some(error);
                                    cx.notify();
                                });
                            }
                        }
                    }
                });
            }
        }
        cx.notify();
    }
    fn note_origin_enabled(&self, origin: &OpenOrigin, expected: &Note, version: u64) -> bool {
        if self.notes_membership_pending() && !matches!(origin, OpenOrigin::Omni { .. }) { return false; }
        if let OpenOrigin::Search { query, action, .. } = origin {
            let effective = multi_launcher::common::query::split_action_filters(query).0;
            if super::search_providers::note_mentions_query(&effective)
                && !self.search_catalog.providers.note_source(&effective, action)
                    .is_some_and(|(current, note)| current == version && note.as_ref() == expected)
            {
                return false;
            }
        }
        match origin {
            OpenOrigin::TodoLink { generation, index, receipt } =>
                receipt.current_note(self, *generation, *index, expected, version),
            OpenOrigin::Link { generation, index, query, receipt } => {
                version == receipt.version
                    && same_source(&receipt.note, expected)
                    && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "link")
                    && self.search_catalog.providers.link.current_note_open(
                        &self.launcher_results,
                        *generation,
                        *index,
                        query,
                        receipt,
                        self.enabled_plugins.as_ref(),
                        self.enabled_capabilities.as_ref(),
                    )
            }
            OpenOrigin::Omni { query, action, .. } => {
                self.omni_search_enabled() && super::omni_search::notes_enabled(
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
            OpenOrigin::GestureOmni { receipt } => self.omni_search_enabled()
                && super::omni_search::notes_enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                    self.search_catalog.providers.omni.settings().include_notes)
                && receipt.identity_current()
                && receipt.source == multi_launcher::plugins::omni_search::OmniSource::Note
                && receipt.projection.note_for(&receipt.action).is_some_and(|(v, note)| v == version && note.as_ref() == expected),
            OpenOrigin::GestureSearch { receipt, .. } => self.notes_search_enabled() && receipt.identity_current(),
            OpenOrigin::Dashboard { .. } | OpenOrigin::PinnedDashboard { .. } | OpenOrigin::Graph { .. } => true,
            OpenOrigin::Search { .. }
            | OpenOrigin::Quick { .. }
            | OpenOrigin::QuickNative { .. } => {
                self.notes_search_enabled()
            }
        }
    }
    pub(super) fn open_checked_new_note(&mut self, version: u64, generation: u64, index: usize, query: String, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(Command::Note(multi_launcher::commands::NoteCommand::New { slug, template })) = parse_action(&action) else { return; };
        let effective = multi_launcher::common::query::split_action_filters(&query).0;
        if !action.action.starts_with("note:new:")
            || (template.is_some() && !self.search_catalog.note_settings.templates_enabled)
            || !self.notes_search_enabled()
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
        let flight = self.note_editors.begin_open_flight();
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
            let _flight = flight;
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
                    || !root.notes_search_enabled()
                    || root.query.read(cx).value().as_str() != query
                    || root.search_catalog.providers.note_new_source(&effective, &action) != Some(version)
                    || root.launcher_results.resolve_result(generation, index, &query).is_none_or(|row| row.action != action || row.origin != LauncherResultOrigin::NoteNew { version }) { return; }
                match result {
                    Ok(resolved) => { root.launcher_search_error = None; root.mount_note_destination(Destination::resolved(&prepared, resolved), native, window, cx, None, None, None); }
                    Err(error) => root.launcher_search_error = Some(format!("Could not open note: {error:#}")),
                }
                cx.notify();
            }); });
        }).detach();
    }

    pub(super) fn open_checked_todo_note(
        &mut self,
        source: todo_view::TodoNoteOpenReceipt,
        focus_guard: Subscription,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notes_membership_pending() || !source.foreground_current(self, window, cx) {
            return;
        }
        let (Some(root_window), Some(root_native)) = (self.root_window, self.native_window) else {
            return;
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let expected = source.note().clone();
        let version = source.note_version();
        let flight = self.note_editors.begin_open_flight();
        let open_epoch = self.note_open_epoch.clone();
        let attempt = open_epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let worker_epoch = open_epoch.clone();
        let worker_source = source.clone();
        let admission = self.restart_admission.clone();
        let slug = expected.slug.clone();
        let path = expected.path.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                open_attempt_current(&worker_epoch, attempt)
                    && worker_source.background_current()
                    && worker_source.focus_lease_current()
                    && current_foreground_identity() == Some(worker_source.native().identity)
                    && !admission.is_fenced()
            };
            let resolved = note::read_note_exact_if(&slug, Some(&path), &current)?;
            anyhow::ensure!(
                worker_source.durable_current(current)?,
                "The Todo source changed; refresh the list and try again"
            );
            Ok::<_, anyhow::Error>(resolved)
        });
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _flight = flight;
            let _permit = permit;
            let resolved = task.await;
            let checked = source.host().update(cx, |_, source_window, app| {
                root.update(app, |root, cx| {
                    if !open_attempt_current(&open_epoch, attempt)
                        || !source.foreground_current(root, source_window, cx)
                    {
                        return None;
                    }
                    match resolved {
                        Ok(Some(note)) if same_source(&note, &expected) => Some(note),
                        Ok(_) => {
                            source.report("That note changed or is unavailable. Refresh and try again.".into(), cx);
                            None
                        }
                        Err(error) => {
                            source.report(format!("Could not open note: {error:#}"), cx);
                            None
                        }
                    }
                }).ok().flatten()
            });
            let Ok(Some(note)) = checked else { return; };
            let _ = root_window.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    if !open_attempt_current(&open_epoch, attempt)
                        || root.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
                        || root.native_window != Some(root_native)
                        || note::note_version() != version
                        || window.has_active_dialog(cx)
                    {
                        return;
                    }
                    let native_parent = if source.popout() {
                        let parent = NativeNoteParent::TodoView { source: source.clone(), attempt };
                        if !root.native_note_parent_current(&parent, cx, true) {
                            return;
                        }
                        Some(parent)
                    } else {
                        if !source.foreground_current(root, window, cx) {
                            return;
                        }
                        None
                    };
                    if let Some(warning) = todo_note_anchor_warning(&note, source.anchor(), source.check_anchor()) {
                        source.report(warning, cx);
                    }
                    root.mount_note_destination(
                        Destination::existing(note),
                        root_native,
                        window,
                        cx,
                        None,
                        native_parent,
                        Some(focus_guard),
                    );
                });
            });
        }).detach();
    }

    pub(super) fn open_checked_native_quick_note(
        &mut self,
        mut source: super::quick_notes_host::NativeNoteOpenReceipt,
        focus_guard: Subscription,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let expected = source.note.clone();
        let version = source.version;
        let initial_origin = OpenOrigin::QuickNative { source: source.clone() };
        if self.restart_admission.is_fenced()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.quick_notes_native_note_open_current(
                &source,
                Some(window),
                cx,
                true,
                true,
            )
            || !self.note_origin_enabled(&initial_origin, &expected, version)
        {
            return;
        }
        let (Some(root_window), Some(root_native)) = (self.root_window, self.native_window) else {
            return;
        };
        let Some(focus) = window.focused(cx) else {
            return;
        };
        if !source.focus.contains(&focus, window) {
            return;
        }
        let flight = self.note_editors.begin_open_flight();
        let open_epoch = self.note_open_epoch.clone();
        let attempt = open_epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1).max(1);
        source.open_attempt = attempt;
        let origin = OpenOrigin::QuickNative { source: source.clone() };
        let worker_epoch = open_epoch.clone();
        let admission = self.restart_admission.clone();
        let host_authority = self.quick_notes_host_authority.clone();
        let worker_source = source.clone();
        let expected_worker = expected.clone();
        let task = cx.background_executor().spawn(async move {
            note::read_note_exact_if(&expected_worker.slug, Some(&expected_worker.path), || {
                open_attempt_current(&worker_epoch, attempt)
                    && worker_source.mount.is_current()
                    && worker_source.focus_lease.load(Ordering::Acquire)
                    && worker_source.host.mount.matches(&worker_source.mount)
                    && worker_source.host.window == worker_source.window.window_id()
                    && host_authority.current(&worker_source.host, worker_source.host.window)
                    && native_window_is_valid(worker_source.native)
                    && current_foreground_identity() == Some(worker_source.native.identity)
                    && note::note_version() == version
                    && !admission.is_fenced()
            })
        });
        let root = cx.entity().downgrade();
        let worker_source = source.clone();
        cx.spawn(async move |_, cx| {
            let _flight = flight;
            let result = task.await;
            let checked_note = source.window.update(cx, |_, parent_window, app| {
                if parent_window.has_active_dialog(app) {
                    return None;
                }
                let source_current = root
                    .update(app, |root, cx| {
                        root.quick_notes_native_note_open_current(
                            &source,
                            Some(parent_window),
                            cx,
                            true,
                            true,
                        ) && !root.restart_admission.is_fenced()
                            && root.note_origin_enabled(&origin, &expected, version)
                            && root.root_window.is_some_and(|current| {
                                current.window_id() == root_window.window_id()
                            })
                            && root.native_window == Some(root_native)
                            && open_attempt_current(&open_epoch, attempt)
                            && note::note_version() == version
                    })
                    .unwrap_or(false);
                if !source_current {
                    return None;
                }
                match result {
                    Ok(Some(note)) if same_source(&note, &expected) => Some(note),
                    Ok(_) => {
                        let _ = root.update(app, |root, cx| {
                            root.report_quick_notes_native_open_error(
                                &source,
                                "That note changed or is unavailable. Refresh and try again.",
                                cx,
                            );
                        });
                        None
                    }
                    Err(error) => {
                        let message = format!("Could not open note: {error:#}");
                        let _ = root.update(app, |root, cx| {
                            root.report_quick_notes_native_open_error(&source, message, cx);
                        });
                        None
                    }
                }
            });
            let Ok(Some(note)) = checked_note else {
                return;
            };
            let result_source = worker_source.clone();
            let result_origin = OpenOrigin::QuickNative {
                source: worker_source.clone(),
            };
            let _ = root_window.update(cx, move |_, root_window, app| {
                let _ = root.update(app, move |root, cx| {
                    if !open_attempt_current(&open_epoch, attempt)
                        || root.restart_admission.is_fenced()
                        || !root.quick_notes_native_note_open_current(
                            &result_source,
                            None,
                            cx,
                            false,
                            true,
                        )
                        || !root.note_origin_enabled(&result_origin, &expected, version)
                        || root.root_window.is_none_or(|current| {
                            current.window_id() != root_window.window_handle().window_id()
                        })
                        || root.native_window != Some(root_native)
                        || note::note_version() != version
                    {
                        return;
                    }
                    root.mount_note_destination(
                        Destination::existing(note),
                        root_native,
                        root_window,
                        cx,
                        None,
                        Some(NativeNoteParent::QuickNotes(result_source)),
                        Some(focus_guard),
                    );
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Open the exact note observed by a radial frame without creating a search row.
    pub(in crate::gpui_frontend) fn open_radial_saved_note(
        &mut self, slug: String, version: u64, current: Arc<dyn Fn() -> bool + Send + Sync>,
        requires_notes: bool,
        history: Option<super::radial_saved_actions::NoteHistory>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.notes_membership_pending() || !current() || (requires_notes && !self.notes_search_enabled())
            || self.restart_admission.is_fenced() || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
        let Ok((observed, notes)) = note::note_cache_snapshot_with_version() else { return; };
        let Some(expected) = radial_note_source(observed, version, notes, &slug) else { return; };
        let (Some(native), Some(focus)) = (self.native_window, window.focused(cx)) else { return; };
        if checked_native_window(window) != Ok(Some(native)) || current_foreground_identity() != Some(native.identity) { return; }
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let Some(permit) = self.restart_admission.admit() else { return; };
        let flight = self.note_editors.begin_open_flight();
        let epoch = self.note_open_epoch.clone();
        let attempt = epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let blurred = Rc::new(Cell::new(false));
        let lost = blurred.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| lost.set(true));
        cx.spawn_in(window, async move |root, cx| {
            let _flight = flight;
            let worker = expected.clone();
            let worker_epoch = epoch.clone();
            let worker_current = current.clone();
            let result = cx.background_executor().spawn(async move {
                note::read_note_exact_if(&worker.slug, Some(&worker.path), || {
                    worker_current() && open_attempt_current(&worker_epoch, attempt)
                        && note::note_version() == version && !admission.is_fenced()
                        && json_utility::native_host_current(&visibility, revision, Some(native), false)
                        && current_foreground_identity() == Some(native.identity)
                })
            }).await;
            let _ = root.update_in(cx, |root, window, cx| {
                if blurred.get() || !current() || root.notes_membership_pending() || (requires_notes && !root.notes_search_enabled())
                    || !open_attempt_current(&epoch, attempt)
                    || note::note_version() != version || root.restart_admission.is_fenced()
                    || root.native_window != Some(native) || !focus.is_focused(window)
                    || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
                    || current_foreground_identity() != Some(native.identity)
                    || !json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                    || !root.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
                match result {
                    Ok(Some(note)) if same_source(&note, &expected) => {
                        root.mount_note_destination(Destination::existing(note), native, window, cx, None, None, None);
                        if let Some(history) = history {
                            cx.background_executor().spawn(async move {
                                let bookkeeping = super::record_note_reload_history(&history.action, &history.query, history.source, history.limit);
                                for error in bookkeeping.history_error.iter().chain(bookkeeping.usage_result.as_ref().err()) {
                                    tracing::warn!(%error, "Radial note history bookkeeping failed");
                                }
                            }).detach();
                        }
                    }
                    _ => root.launcher_search_error = Some("That note changed or is unavailable. Try again.".into()),
                }
                cx.notify();
            });
            drop(blur);
            drop(permit);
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
            || matches!(&origin, OpenOrigin::Dashboard { source }
                if !self.dashboard_recent_note_current(source, &expected, version, window, cx))
            || matches!(&origin, OpenOrigin::PinnedDashboard { source }
                if !source.current(self, window, cx)
                    || !source.note_source().is_some_and(|(current, note)| current == version && *note == expected))
            || matches!(&origin, OpenOrigin::Graph { source }
                if !source.current(self, window, cx)
                    || !source.note_source(cx).is_some_and(|(current, note)| current == version && note == expected))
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
        let gesture_blurred = Rc::new(Cell::new(false));
        let gesture_blur = if matches!(&origin, OpenOrigin::GestureSearch { .. }) {
            let blurred = gesture_blurred.clone();
            Some(cx.on_blur(&focus, window, move |_, _, _| blurred.set(true)))
        } else { None };
        let flight = self.note_editors.begin_open_flight();
        let open_epoch = self.note_open_epoch.clone();
        let attempt = open_epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let worker_epoch = open_epoch.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let expected_worker = expected.clone();
        let host = window.window_handle();
        let todo_source = match &origin {
            OpenOrigin::TodoLink { receipt, .. } => Some(receipt.clone()),
            _ => None,
        };
        let omni_source = match &origin {
            OpenOrigin::Omni { query, action, .. } => {
                let Some(projection) = self.search_catalog.providers.omni.projection(query) else { return; };
                Some((projection, action.clone()))
            }
            _ => None,
        };
        let gesture_source = match &origin {
            OpenOrigin::GestureOmni { receipt } => Some(receipt.clone()),
            _ => None,
        };
        let gesture_note = match &origin {
            OpenOrigin::GestureSearch { receipt, .. } => Some(receipt.clone()),
            _ => None,
        };
        let task = cx.background_executor().spawn(async move {
            let current = || {
                open_attempt_current(&worker_epoch, attempt)
                    && omni_source.as_ref().is_none_or(|(projection, action)|
                        projection.source_for(action) == Some(multi_launcher::plugins::omni_search::OmniSource::Note))
                    && gesture_source.as_ref().is_none_or(|receipt| receipt.identity_current())
                    && gesture_note.as_ref().is_none_or(|receipt| receipt.worker_current(&visibility))
                    && note::note_version() == version
                    && !admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
                    && current_foreground_identity() == Some(native.identity)
            };
            if todo_source.is_some_and(|source| !source.durable_current(current)) { return None; }
            Some(note::read_note_exact_if(&expected_worker.slug, Some(&expected_worker.path), current))
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _flight = flight;
            let Some(result) = task.await else { return; };
            let _ = host.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| {
                    if !open_attempt_current(&open_epoch, attempt)
                        || gesture_blurred.get()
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
                        OpenOrigin::TodoLink { receipt, .. } => root.query.read(cx).value().as_str() == receipt.query(),
                        OpenOrigin::Link { query, .. } => root.query.read(cx).value().as_str() == query,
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
                        OpenOrigin::GestureOmni { receipt } => receipt.presentation_current(root, window, cx)
                            && receipt.row.origin == (LauncherResultOrigin::OmniNote { version, note: Arc::new(expected.clone()) }),
                        OpenOrigin::GestureSearch { receipt, .. } => receipt.presentation_current(root, window, cx)
                            && receipt.matches_note(version, &expected),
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
                        OpenOrigin::QuickNative { source } => {
                            source.note == expected
                                && source.version == version
                                && root.quick_notes_native_note_open_current(
                                    source,
                                    Some(window),
                                    cx,
                                    true,
                                    true,
                                )
                        }
                        OpenOrigin::Dashboard { source } => root.dashboard_recent_note_current(
                            source, &expected, version, window, cx,
                        ),
                        OpenOrigin::PinnedDashboard { source } => source.current(root, window, cx)
                            && source.note_source().is_some_and(|(current, note)| current == version && *note == expected),
                        OpenOrigin::Graph { source } => source.current(root, window, cx)
                            && source.note_source(cx).is_some_and(|(current, note)| current == version && note == expected),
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
                    if let OpenOrigin::GestureSearch { receipt, presentation } = &origin {
                        #[cfg(windows)]
                        root.present_gesture_note(destination, receipt.clone(), presentation.as_ref(), &open_epoch, attempt, native, window, cx);
                        #[cfg(not(windows))]
                        let _ = (destination, receipt, presentation);
                    } else {
                        root.mount_note_destination(destination, native, window, cx, None, None, None);
                    }
                    cx.notify();
                });
            });
            drop(gesture_blur);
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
        quick_parent_existing_target_matches, staged_quick_parent_attempt_matches,
        staged_quick_parent_superseded,
        quick_parent_existing_action, QuickParentExistingAction,
        fresh_note_child_uses_popout,
        rekey_window_identity,
    };

    #[test]
    fn note_close_shortcut_requires_exact_control_w() {
        use super::{Modifiers, note_close_shortcut};
        let ctrl = Modifiers { control: true, ..Modifiers::default() };
        assert!(note_close_shortcut("w", ctrl));
        assert!(!note_close_shortcut("f", ctrl));
        for modifiers in [
            Modifiers::default(),
            Modifiers { shift: true, ..ctrl },
            Modifiers { alt: true, ..ctrl },
            Modifiers { platform: true, ..ctrl },
            Modifiers { function: true, ..ctrl },
        ] {
            assert!(!note_close_shortcut("w", modifiers));
        }
    }

    #[test]
    fn source_menu_shortcut_matches_stock_control_period() {
        use super::{Modifiers, markdown_source_menu_shortcut};

        let control = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let control_shift = Modifiers {
            shift: true,
            ..control
        };
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };

        assert!(markdown_source_menu_shortcut(".", control, false));
        assert!(!markdown_source_menu_shortcut(".", control_shift, false));
        assert!(!markdown_source_menu_shortcut(".", Modifiers::default(), false));
        assert!(!markdown_source_menu_shortcut(".", control, true));
        assert!(markdown_source_menu_shortcut("f10", shift, false));
        assert!(!markdown_source_menu_shortcut("f10", shift, true));
    }

    #[::core::prelude::v1::test]
    fn opened_note_feedback_counts_words_and_respects_toast_preference() {
        use super::opened_note_feedback;
        let mut note = note("feedback", "feedback.md");
        note.content = "One two\nthree".into();
        assert_eq!(opened_note_feedback(&note, true).as_deref(),
            Some("Opened note (3 words) – press Esc or Ctrl+W to close"));
        assert!(opened_note_feedback(&note, false).is_none());
    }

    #[test]
    fn todo_note_open_warns_only_for_an_explicit_missing_anchor() {
        use super::{Note, todo_note_anchor_warning};

        let note = Note {
            title: "Cedar schedule".into(),
            path: "cedar-schedule.md".into(),
            content: "# Cedar schedule\nReview the PACKAGE list.".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "cedar-schedule".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        };
        assert_eq!(todo_note_anchor_warning(&note, None, true), None);
        assert_eq!(todo_note_anchor_warning(&note, Some("missing"), false), None);
        assert_eq!(todo_note_anchor_warning(&note, Some("package"), true), None);
        assert_eq!(
            todo_note_anchor_warning(&note, Some("missing"), true).as_deref(),
            Some("Anchor 'missing' not found in note 'Cedar schedule'; opened note top.")
        );
    }

    #[test]
    fn note_details_wiki_routes_exact_slugs_missing_drafts_and_ambiguity() {
        use super::{NoteLinkDestination, note, resolve_details_note_link};
        use note::NoteTarget;

        let exact = resolve_details_note_link("An alias", NoteTarget::Resolved("exact-slug".into()));
        assert!(matches!(exact, Ok(NoteLinkDestination::ExactSlug(slug)) if slug == "exact-slug"));

        let missing = resolve_details_note_link("New Note", NoteTarget::Broken);
        let Ok(NoteLinkDestination::OpenOrPrepare { slug, notice }) = missing else {
            panic!("missing wiki link did not produce a draft intent");
        };
        assert_eq!(slug, "new-note");
        assert_eq!(notice, "Broken note link: [[New Note]]");
        let prepared = note::prepare_new_note(&slug, None, chrono::Local::now());
        let draft = Destination::resolved(&prepared, note::CheckedNewNote::Draft(prepared.draft().clone()));
        assert_eq!(draft.identity, Identity::NewDraft("new-note".into()));
        assert!(draft.note.path.as_os_str().is_empty());
        assert_eq!(draft.note.content, "# new note\n\n");

        let ambiguous = resolve_details_note_link("Duplicate", NoteTarget::Ambiguous(vec!["one".into(), "two".into()]));
        assert!(matches!(ambiguous, Err(error) if error.to_string().ends_with("Candidates: one, two")));
    }

    #[test]
    fn note_font_size_matches_stock_steps_floor_and_typography_scaling() {
        use super::{FontSizeStep, NoteFontSize, note_heading_font_size, px};

        let mut font = NoteFontSize::default();
        assert_eq!(font.effective(14.0), px(16.0));
        assert!(font.step(FontSizeStep::Increase));
        assert_eq!(font.effective(14.0), px(17.0));
        assert_eq!(font.effective(21.0), px(25.5));
        for _ in 0..9 {
            assert!(font.step(FontSizeStep::Decrease));
        }
        assert_eq!(font.effective(14.0), px(8.0));
        assert!(!font.step(FontSizeStep::Decrease));
        assert!(font.step(FontSizeStep::Increase));
        assert_eq!(font.effective(14.0), px(9.0));
        let body = px(20.0);
        for (level, ratio) in [(1, 1.45), (2, 1.30), (3, 1.15), (4, 1.0), (5, 1.0), (6, 1.0)] {
            assert_eq!(note_heading_font_size(body, level), body * ratio);
        }
    }

    #[test]
    fn note_font_shortcut_uses_stock_control_equals_and_minus() {
        use super::{FontSizeStep, Modifiers};

        let control = Modifiers { control: true, ..Modifiers::default() };
        assert_eq!(FontSizeStep::from_shortcut("=", control), Some(FontSizeStep::Increase));
        for key in ["-", "−", "_"] {
            assert_eq!(FontSizeStep::from_shortcut(key, control), Some(FontSizeStep::Decrease));
        }
        assert_eq!(FontSizeStep::from_shortcut("+", control), None);
        assert_eq!(FontSizeStep::from_shortcut("=", Modifiers::default()), None);
    }

    #[test]
    fn note_view_settings_normalize_current_and_default_modes_without_restoring_a_mode() {
        use super::{NoteSettings, NoteViewMode::*, supported_view_mode};

        let mut settings = NoteSettings { default_view_mode: Split, ..NoteSettings::default() };
        assert_eq!(supported_view_mode(&settings, settings.default_view_mode), Split);
        settings.split_view_enabled = false;
        let current = supported_view_mode(&settings, Split);
        assert_eq!(current, Preview);
        assert_eq!(supported_view_mode(&settings, Edit), Edit);
        assert_eq!(supported_view_mode(&settings, settings.default_view_mode), Preview);

        settings.rich_markdown_enabled = false;
        let current = supported_view_mode(&settings, current);
        assert_eq!(current, Edit);
        assert_eq!(supported_view_mode(&settings, settings.default_view_mode), Edit);
        assert_eq!(supported_view_mode(&settings, Preview), Edit);
        settings.rich_markdown_enabled = true;
        settings.split_view_enabled = true;
        assert_eq!(supported_view_mode(&settings, current), Edit);
        assert_eq!(settings.default_view_mode, Split);
        assert_eq!(supported_view_mode(&settings, settings.default_view_mode), Split);
    }

    #[test]
    fn note_view_settings_rebind_only_content_focus_for_current_mode() {
        use super::{EditorFocus::*, NoteViewMode::{Edit, Split}, visible_details_focus, visible_editor_focus, visible_outline_focus};
        let render = super::NoteViewMode::Preview;

        assert_eq!(visible_editor_focus(Edit, Some(Preview)), Body);
        assert_eq!(visible_editor_focus(render, Some(Body)), Preview);
        assert_eq!(visible_editor_focus(Split, Some(Preview)), Preview);
        assert_eq!(visible_editor_focus(Split, Some(Body)), Body);
        assert_eq!(visible_editor_focus(render, None), Preview);
        assert_eq!(visible_editor_focus(Edit, None), Body);
        for mode in [Edit, render, Split] {
            for focus in [FindQuery, FindReplacement, FindControl(2), Resize, Pane] {
                assert_eq!(visible_editor_focus(mode, Some(focus)), focus);
            }
        }
        assert_eq!(visible_outline_focus(Some(OutlineInput(1)), true), Some(OutlineInput(1)));
        assert_eq!(visible_outline_focus(Some(OutlinePane), false), None);
        assert_eq!(visible_editor_focus(render, visible_outline_focus(Some(OutlineInput(0)), false)), Preview);
        assert_eq!(visible_outline_focus(Some(FindQuery), false), Some(FindQuery));
        assert_eq!(visible_details_focus(Some(DetailsPane), true), Some(DetailsPane));
        assert_eq!(visible_details_focus(Some(DetailsPane), false), None);
        assert_eq!(visible_details_focus(Some(AliasInput(1)), true), Some(AliasInput(1)));
    }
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
    fn gesture_note_search_requires_exact_existing_first_row() {
        use super::{Action, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults, gesture_note_row};
        use std::sync::Arc;

        let expected = Arc::new(note("alpha", "alpha.md"));
        let row = |action: &str, origin| LauncherSearchResult {
            action: Action { label: "Alpha".into(), desc: "Note".into(), action: action.into(), args: None },
            origin, display_label: None, hide_description: false,
        };
        let origin = || LauncherResultOrigin::Note { version: 17, note: expected.clone() };
        let valid = row("note:open:alpha", origin());
        let (effective, version, live) = gesture_note_row("note search alpha", &valid).unwrap();
        assert_eq!((effective.as_str(), version), ("note search alpha", 17));
        assert!(Arc::ptr_eq(&expected, &live));
        assert!(gesture_note_row("notes search alpha", &valid).is_some());
        for query in ["note backlinks alpha", "note mentions alpha", "note list", "note new alpha", "omni alpha"] {
            assert!(gesture_note_row(query, &valid).is_none());
        }
        for invalid in [row("note:open:other", origin()), row("note:remove:alpha", origin()),
            row("note:open:alpha", LauncherResultOrigin::Saved),
            row("note:open:alpha", LauncherResultOrigin::OmniNote { version: 17, note: expected.clone() }),
            row("note:open:alpha", LauncherResultOrigin::Note { version: 17, note: Arc::new(note("alpha", "")) })] {
            assert!(gesture_note_row("note search alpha", &invalid).is_none());
        }
        let mut results = LauncherSearchResults::default();
        results.replace("note search alpha".into(), vec![row("note:remove:alpha", origin()), valid.clone()], Default::default(), 10);
        let generation = results.generation;
        assert!(gesture_note_row("note search alpha", &results.resolve_result(generation, 0, "note search alpha").unwrap()).is_none());
        results.replace("note search alpha".into(), vec![valid], Default::default(), 10);
        assert!(results.resolve_result(generation, 0, "note search alpha").is_none());
    }

    #[::core::prelude::v1::test]
    fn radial_note_requires_exact_version_and_unique_slug() {
        let expected = note("alpha", "alpha.md");
        assert!(super::radial_note_source(4, 4, vec![expected.clone()], "alpha").is_some());
        assert!(super::radial_note_source(5, 4, vec![expected.clone()], "alpha").is_none());
        assert!(super::radial_note_source(4, 4, vec![expected.clone()], "Alpha").is_none());
        assert!(super::radial_note_source(4, 4, vec![expected, note("alpha", "other.md")], "alpha").is_none());
    }

    #[test]
    fn note_external_open_ack_revokes_old_menu_even_when_choice_returns_to_neither() {
        use super::{AfterSave, ExternalOpenPreference, NoteExternalOpen};
        let mut preference = ExternalOpenPreference { choice: NoteExternalOpen::Neither, revision: 0 };
        let issued_menu = preference;
        let accepted = AfterSave::OpenExternal(NoteExternalOpen::Notepad);
        assert!(!preference.update(NoteExternalOpen::Neither));
        assert!(preference == issued_menu);
        assert!(preference.update(NoteExternalOpen::Powershell));
        assert!(preference != issued_menu);
        assert!(preference.update(NoteExternalOpen::Neither));
        assert!(preference != issued_menu);
        assert!(matches!(accepted, AfterSave::OpenExternal(NoteExternalOpen::Notepad)));
    }

    #[test]
    fn saved_external_open_uses_exact_promoted_path_and_single_effect() {
        use super::{AfterSave, NoteExternalOpen, SaveAttemptReceipt, SaveHostReceipt,
            SavedExternalOpen, SavedExternalOpenOutcome, issued_receipt_current};
        use std::{cell::RefCell, path::Path, sync::atomic::AtomicBool};

        let draft = SaveAttemptReceipt {
            editor: gpui_kit::EntityId::from(12),
            identity: Identity::NewDraft("draft".into()),
            host: SaveHostReceipt {
                key: super::floating_workspace::NoteEditorWindowId(4),
                mount: super::floating_workspace::MountIdentity { generation: 1, session_epoch: 2 },
                presentation: super::note_editor_host::Presentation::Docked,
                window: super::WindowId::from(20),
                native: super::NativeWindow { identity: super::ForegroundIdentity {
                    hwnd: 30, process_id: 50, thread_id: 60,
                } },
                native_host: None,
            },
            attempt: 2,
        };
        let saved = note("canonical-1", r"C:\Shared Notes [x] & 日本語\canonical-1.md");
        let current = SaveAttemptReceipt { identity: existing_identity(&saved), ..draft.clone() };
        let requested = AfterSave::OpenExternal(NoteExternalOpen::Notepad);
        let effect = || SavedExternalOpen::from_publication(requested, true, true, &draft, &saved).unwrap();
        let attempts = RefCell::new(Vec::new());
        let fake = |path: &Path, choice| { attempts.borrow_mut().push((path.to_owned(), choice)); Ok(()) };

        assert!(SavedExternalOpen::from_publication(requested, false, true, &draft, &saved).is_none(),
            "a durable commit with a publication warning cannot launch");
        assert!(SavedExternalOpen::from_publication(requested, true, false, &draft, &saved).is_none(),
            "a reservation or promotion conflict cannot launch");
        assert!(SavedExternalOpen::from_publication(AfterSave::Stay, true, true, &draft, &saved).is_none());
        assert!(SavedExternalOpen::from_publication(AfterSave::Close, true, true, &draft, &saved).is_none());
        assert!(SavedExternalOpen::from_publication(AfterSave::OpenExternal(NoteExternalOpen::Neither),
            true, true, &draft, &saved).is_none());
        let newer = SaveAttemptReceipt { attempt: current.attempt + 1, ..current.clone() };
        let rehosted = SaveAttemptReceipt { host: SaveHostReceipt { window: super::WindowId::from(21), ..current.host }, ..current.clone() };
        for invalid in [&draft, &newer, &rehosted] {
            assert_eq!(effect().launch_if_current(Some(invalid), &saved.path, true, fake).unwrap(),
                SavedExternalOpenOutcome::Stale);
        }
        assert_eq!(effect().launch_if_current(Some(&current), Path::new("draft.md"), true, fake).unwrap(),
            SavedExternalOpenOutcome::Stale);
        assert_eq!(effect().launch_if_current(Some(&current), &saved.path, false, fake).unwrap(),
            SavedExternalOpenOutcome::Skipped);
        assert!(attempts.borrow().is_empty());
        let refocus_lease = AtomicBool::new(false);
        assert!(!issued_receipt_current(&refocus_lease, 14, 14));
        assert_eq!(effect().launch_if_current(Some(&current), &saved.path, true, fake).unwrap(),
            SavedExternalOpenOutcome::Launched);
        assert_eq!(*attempts.borrow(), [(saved.path, NoteExternalOpen::Notepad)]);
    }

    #[test]
    fn committed_save_receipt_accepts_exact_lost_host_and_rejects_stale_attempts() {
        let key = super::floating_workspace::NoteEditorWindowId(71);
        let mount = super::floating_workspace::MountIdentity {
            generation: 12,
            session_epoch: 3,
        };
        let window = super::WindowId::from(81);
        let native = super::NativeWindow {
            identity: super::ForegroundIdentity {
                hwnd: 91,
                process_id: 101,
                thread_id: 111,
            },
        };
        let host = super::note_editor_host::HostReceipt {
            key,
            mount,
            transition: 22,
            presentation: 23,
            window,
        };
        let issued = super::SaveAttemptReceipt {
            editor: gpui_kit::EntityId::from(44),
            identity: Identity::Existing("alpha".into()),
            host: super::SaveHostReceipt {
                key,
                mount,
                presentation: super::note_editor_host::Presentation::Popout,
                window,
                native,
                native_host: Some(host),
            },
            attempt: 31,
        };
        let exact_lost_host = super::SaveHostOwner::Popout {
            receipt: host,
            window,
            native,
            liveness: super::SaveHostLiveness::Lost,
        };
        let exact_inactive_host = super::SaveHostOwner::Popout {
            receipt: host,
            window,
            native,
            liveness: super::SaveHostLiveness::Live,
        };

        assert!(super::save_attempt_receipt_current(
            &issued,
            Some(&issued),
            true,
            true,
            true,
            Some(exact_lost_host),
        ));
        assert!(super::save_attempt_receipt_current(
            &issued,
            Some(&issued),
            true,
            true,
            true,
            Some(exact_inactive_host),
        ));

        let mut newer_attempt = issued.clone();
        newer_attempt.attempt += 1;
        assert!(!super::save_attempt_receipt_current(
            &issued,
            Some(&newer_attempt),
            true,
            true,
            true,
            Some(exact_lost_host),
        ));
        assert!(!super::save_attempt_receipt_current(
            &issued,
            None,
            true,
            true,
            true,
            Some(exact_lost_host),
        ));
        assert!(!super::save_attempt_receipt_current(
            &issued,
            Some(&issued),
            false,
            true,
            true,
            Some(exact_lost_host),
        ));
        assert!(!super::save_attempt_receipt_current(
            &issued,
            Some(&issued),
            true,
            true,
            false,
            Some(exact_lost_host),
        ));

        let replaced_host = super::SaveHostOwner::Popout {
            receipt: super::note_editor_host::HostReceipt {
                transition: host.transition + 1,
                ..host
            },
            window,
            native,
            liveness: super::SaveHostLiveness::Lost,
        };
        assert!(!super::save_attempt_receipt_current(
            &issued,
            Some(&issued),
            true,
            true,
            true,
            Some(replaced_host),
        ));
    }

    #[test]
    fn background_quick_notes_wrap_uses_source_authority_but_keeps_direct_save_guard() {
        assert!(super::save_worker_authority_current(true, false, Some(true)));
        assert!(!super::save_worker_authority_current(true, true, Some(false)));
        assert!(!super::save_worker_authority_current(false, true, Some(true)));

        assert!(super::save_worker_authority_current(true, true, None));
        assert!(!super::save_worker_authority_current(true, false, None));
    }

    #[test]
    fn committed_quick_notes_wrap_survives_exact_editor_host_recovery() {
        let key = super::floating_workspace::NoteEditorWindowId(17);
        let mount = super::floating_workspace::MountIdentity {
            generation: 4,
            session_epoch: 2,
        };
        let issued = super::SaveAttemptReceipt {
            editor: gpui_kit::EntityId::from(33),
            identity: Identity::Existing("alpha".into()),
            host: super::SaveHostReceipt {
                key,
                mount,
                presentation: super::note_editor_host::Presentation::Popout,
                window: super::WindowId::from(52),
                native: super::NativeWindow {
                    identity: super::ForegroundIdentity {
                        hwnd: 62,
                        process_id: 72,
                        thread_id: 82,
                    },
                },
                native_host: Some(super::note_editor_host::HostReceipt {
                    key,
                    mount,
                    transition: 9,
                    presentation: 10,
                    window: super::WindowId::from(52),
                }),
            },
            attempt: 11,
        };
        let recovered = super::SaveAttemptReceipt {
            host: super::SaveHostReceipt {
                presentation: super::note_editor_host::Presentation::Docked,
                window: super::WindowId::from(53),
                native: super::NativeWindow {
                    identity: super::ForegroundIdentity {
                        hwnd: 63,
                        process_id: 72,
                        thread_id: 83,
                    },
                },
                native_host: None,
                ..issued.host
            },
            ..issued.clone()
        };

        assert!(super::committed_wrap_identity_current(&issued, &recovered));
        let mut stale_attempt = recovered.clone();
        stale_attempt.attempt += 1;
        assert!(!super::committed_wrap_identity_current(&issued, &stale_attempt));
        let mut stale_mount = recovered;
        stale_mount.host.mount.session_epoch += 1;
        assert!(!super::committed_wrap_identity_current(&issued, &stale_mount));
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
    fn quick_parent_promotes_only_the_exact_existing_owner() {
        let attached = note("alpha", "notes/alpha.md");
        let identity = existing_identity(&attached);
        assert!(quick_parent_existing_target_matches(
            &identity,
            &attached,
            &existing_identity(&attached),
            &attached,
        ));

        let other_path = note("alpha", "archive/alpha.md");
        assert!(!quick_parent_existing_target_matches(
            &identity,
            &attached,
            &existing_identity(&other_path),
            &other_path,
        ));
        let updated = Note { content: "# New title".into(), ..attached.clone() };
        assert!(!quick_parent_existing_target_matches(
            &identity,
            &attached,
            &existing_identity(&updated),
            &updated,
        ));
        assert!(!quick_parent_existing_target_matches(
            &Identity::NewDraft("alpha".into()),
            &attached,
            &existing_identity(&attached),
            &attached,
        ));
    }

    #[test]
    fn quick_parent_promotes_attached_matches_and_raises_native_matches() {
        assert_eq!(
            quick_parent_existing_action(super::note_editor_host::Presentation::Docked),
            QuickParentExistingAction::PromoteAttached,
        );
        assert_eq!(
            quick_parent_existing_action(super::note_editor_host::Presentation::Popout),
            QuickParentExistingAction::RaiseNative,
        );
    }

    #[test]
    fn quick_parent_creates_fresh_notes_directly_in_native_windows() {
        assert!(fresh_note_child_uses_popout(false, true, false));
        assert!(fresh_note_child_uses_popout(true, false, false));
        assert!(fresh_note_child_uses_popout(false, false, true));
        assert!(!fresh_note_child_uses_popout(false, false, false));
    }

    #[test]
    fn staged_quick_parent_cleanup_requires_its_exact_nonzero_attempt() {
        assert!(staged_quick_parent_attempt_matches(Some(9), 9));
        assert!(!staged_quick_parent_attempt_matches(Some(8), 9));
        assert!(!staged_quick_parent_attempt_matches(Some(0), 0));
        assert!(!staged_quick_parent_attempt_matches(None, 9));
    }

    #[test]
    fn checked_note_links_supersede_only_provisional_quick_children() {
        assert!(staged_quick_parent_superseded(Some(9), None, true, 9));
        assert!(staged_quick_parent_superseded(Some(9), None, false, 10));
        assert!(!staged_quick_parent_superseded(Some(9), Some(9), false, 9));
        assert!(staged_quick_parent_superseded(Some(9), Some(10), false, 10));
        assert!(!staged_quick_parent_superseded(None, None, true, 10));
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
        assert!(attempted.is_err_and(|error| {
            error.downcast_ref::<super::note::EditorDestinationOccupied>()
                .is_some_and(|occupied| occupied.0 == "beta")
        }));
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
    fn close_decision_jump_orders_buttons_and_rejects_stale_or_foreign_hints() {
        use super::{CLOSE_JUMP_SURFACE, CloseChoice, TargetKind, TargetMetadata, scoped_jump};
        use multi_launcher::launcher::jump_mode::{HintMap, HintSession, MatchOutcome};

        let generation = 51;
        let map = HintMap::assign(CloseChoice::ALL.into_iter().rev().map(|choice| {
            let (name, label, _) = choice.metadata();
            let id = scoped_jump::target_id(CLOSE_JUMP_SURFACE, generation, name);
            TargetMetadata::new(id, label, TargetKind::Button, choice as u64)
        })).unwrap();
        for (key, expected) in [
            ('A', CloseChoice::Save),
            ('B', CloseChoice::Discard),
            ('C', CloseChoice::KeepEditing),
        ] {
            let MatchOutcome::Completed(id) = HintSession::new(map.clone()).push_char(key) else {
                panic!("expected an exact close decision hint for {key}");
            };
            assert_eq!(CloseChoice::from_target(&id, generation), Some(expected));
            assert_eq!(CloseChoice::from_target(&id, generation + 1), None);
        }
        let sibling = scoped_jump::target_id("note-save-conflict", generation, "save");
        assert_eq!(CloseChoice::from_target(&sibling, generation), None);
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
    fn notes_membership_waits_for_every_open_flight() {
        use std::sync::atomic::Ordering;
        let owner = super::Owner::default();
        let first = owner.begin_open_flight();
        let second = owner.begin_open_flight();
        assert_eq!(owner.open_flights.load(Ordering::Acquire), 2);
        drop(first);
        assert_eq!(owner.open_flights.load(Ordering::Acquire), 1);
        drop(second);
        assert_eq!(owner.open_flights.load(Ordering::Acquire), 0);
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
