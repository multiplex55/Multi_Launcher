//! Retained saved Snippets browser backed by the canonical snippet store.
use super::*;
use gpui_kit::base::Selectable;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::common::persistence::LoadState;
use multi_launcher::plugins::snippets::{self, MAX_SNIPPET_TAG_CHARS, MAX_SNIPPET_TAGS, SnippetEntry};
mod host;
mod jump;
mod context_remove;
pub(in crate::gpui_frontend) use context_remove::ContextSnippetRemoveTarget;

fn matching_selection(selected: Option<(u64, usize)>, generation: u64, rows: &[SnippetEntry],
    filter: &str, tags: &[String]) -> Option<(u64, usize)> {
    selected.filter(|&(epoch, row)| epoch == generation && rows.get(row)
        .is_some_and(|entry| snippets::snippet_matches_list_filter(entry, filter, tags)))
}

fn tag_heading(count: usize) -> String {
    format!("Tags ({count}/{MAX_SNIPPET_TAGS})")
}

fn tag_placeholder() -> String {
    format!("Add a tag (up to {MAX_SNIPPET_TAG_CHARS} characters)")
}

fn editor_checkbox(id: SharedString, label: &'static str, checked: bool, cx: &App) -> Checkbox {
    let palette = appearance::current(cx).palette;
    Checkbox::new(id)
        .checked(checked)
        .accessibility_label(label)
        .child(
            div().flex().items_center().gap_x(px(5.0))
                .child(
                    CheckboxIndicator::new()
                        .checked(checked)
                        .size(px(16.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(appearance::to_hsla(palette.control_border))
                        .bg(cx.theme().input)
                        .items_center()
                        .justify_center()
                        .child(if checked { "✓" } else { "" }),
                )
                .child(Label::new(label)),
        )
}

fn field_input_choices() -> [(&'static str, snippets::SnippetInputKind); 2] {
    [
        ("Single line", snippets::SnippetInputKind::SingleLine),
        ("Multiline", snippets::SnippetInputKind::Multiline),
    ]
}

#[derive(Clone, Copy)]
enum FieldSetting {
    Required(bool),
    InputKind(snippets::SnippetInputKind),
}

fn apply_field_setting(field: &mut snippets::SnippetFieldDefinition, setting: FieldSetting) {
    match setting {
        FieldSetting::Required(required) => field.required = required,
        FieldSetting::InputKind(kind) => field.input_kind = kind,
    }
}

fn draft_control_current(
    issued: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
    instance: u64,
    current_instance: Option<u64>,
    busy: bool,
) -> bool {
    issued.is_current() && issued.matches(current) && current_instance == Some(instance) && !busy
}

fn mask_after_privacy_change(kind: DraftKind, was_hidden: bool, hidden: bool) -> bool {
    !was_hidden && hidden && matches!(kind, DraftKind::Existing(_))
}

const PLACEHOLDER_EXAMPLE: &str = "Example — Hello {{name}}. Your appointment is on {{date}}. Today is {{sys.date}}.";
const AUTOMATIC_HELP: &str = "Automatic values: {{sys.date}}, {{sys.time}}, {{sys.clipboard}}, {{sys.window_title}}. Date/time default to %Y-%m-%d and %H:%M:%S. Add :<format> to customize. Unavailable clipboard/title values are empty. {{date}} remains an ordinary prompted field.";

fn row_tags(tags: &[String]) -> String {
    tags.iter().map(|tag| format!("#{tag}")).collect::<Vec<_>>().join("  ")
}

fn field_help(prompted: bool, revealed: bool, retained: bool, keys: &[String]) -> Option<&'static str> {
    if !prompted {
        retained.then_some("Field settings are retained while prompting is off.")
    } else if !revealed {
        Some("Field settings are hidden until contents are revealed.")
    } else if keys.is_empty() {
        Some(if retained {
            "Add at least one placeholder, for example {{name}}, to enable prompting. Previously configured field settings are retained until Save."
        } else {
            "Add at least one placeholder, for example {{name}}, to enable prompting."
        })
    } else {
        Some("Fields follow their first appearance in the text.")
    }
}

fn discover_template(text: &str, definitions: &[snippets::SnippetFieldDefinition])
    -> Result<multi_launcher::snippet_prompt::EditorDiscovery, String> {
    multi_launcher::snippet_prompt::discover_editor_fields(text, definitions).map_err(|_| {
        // The public discovery API erases parse details. Draft preparation exposes
        // the canonical parser diagnostic without modifying the retained fields.
        let mut draft = new_snippet();
        draft.prompt_for_fields = true;
        snippets::prepare_snippet_draft(&draft, text).err()
            .unwrap_or_else(|| "Invalid prompted template".to_owned())
    })
}
mod transfer;
pub(super) const SAVE_WAIT: &str = "Finish or cancel the Snippets review, or wait for its save.";
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 600.0,
    height: 500.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 160.0,
    height: 160.0,
};

#[derive(Default)]
pub(super) struct SearchState {
    pending_enter_remove: std::sync::Weak<AtomicBool>,
    pub pending: bool,
    pub membership_epoch: Arc<AtomicU64>,
    pub wake: Arc<HashWakeSignal>,
    pub projection: Option<(String, String, snippets::SnippetSearchSnapshot)>,
    pub published: Option<(String, String, u64, snippets::SnippetSearchSnapshot)>,
    pub request_epoch: Arc<AtomicU64>,
}

impl SearchState {
    pub(super) fn selection_changed(&mut self) {
        if let Some(lease) = std::mem::take(&mut self.pending_enter_remove).upgrade() {
            lease.store(false, Ordering::Release);
        }
    }
}

impl RootWindow {
    pub(super) fn snippets_membership_enabled(&self) -> bool {
        !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "snippets")
            && self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("snippets"))
    }

    pub(super) fn snippet_membership_guard(&self) -> Arc<dyn Fn() -> bool + Send + Sync> {
        membership_guard(self.snippets_search.membership_epoch.clone(), self.snippets_membership_enabled())
    }
}

pub(super) fn gesture_run_supported(entry: &SnippetEntry) -> bool {
    use multi_launcher::snippet_prompt::PreparedInvocation;
    matches!(multi_launcher::snippet_prompt::prepare(entry),
        Ok(PreparedInvocation::Plain(_) | PreparedInvocation::Automatic(_) | PreparedInvocation::Prompted(_)))
}

#[cfg(any(windows, test))]
fn snippets_reveal_uncontested(rehosting: bool, gesture: bool, named: bool, cold: bool) -> bool {
    !rehosting && !gesture && !named && !cold
}

fn membership_guard(epoch: Arc<AtomicU64>, enabled: bool) -> Arc<dyn Fn() -> bool + Send + Sync> {
    let expected = epoch.load(Ordering::Acquire);
    Arc::new(move || enabled && epoch.load(Ordering::Acquire) == expected)
}

#[cfg(test)]
mod membership_tests {
    #[::core::prelude::v1::test]
    fn gesture_run_admits_prepared_system_and_prompted_snippets() {
        let mut entry = multi_launcher::plugins::snippets::SnippetEntry {
            alias: "fixture".into(), text: "plain".into(), hide_contents: false,
            prompt_for_fields: false, fields: Vec::new(), tags: Vec::new(),
        };
        assert!(super::gesture_run_supported(&entry));
        entry.text = "{{sys.date}} {{sys.time}} {{sys.clipboard}}".into();
        assert!(super::gesture_run_supported(&entry));
        entry.text = "{{sys.window_title}}".into();
        assert!(super::gesture_run_supported(&entry));
        entry.text = "{{name}}".into();
        entry.prompt_for_fields = true;
        assert!(super::gesture_run_supported(&entry));
    }

    #[test]
    fn membership_change_revokes_retained_snippet_effects() {
        use std::sync::{Arc, atomic::{AtomicU64, Ordering}};
        let epoch = Arc::new(AtomicU64::new(0));
        let active = super::membership_guard(epoch.clone(), true);
        let disabled = super::membership_guard(epoch.clone(), false);
        assert!(active());
        assert!(!disabled());
        epoch.fetch_add(1, Ordering::AcqRel);
        assert!(!active());
        assert!(super::membership_guard(epoch, true)());
    }
}

pub(super) fn search_snapshot_current(owner: &snippets::SnippetSearchOwner, expected: &snippets::SnippetSearchSnapshot) -> bool {
    owner.snapshot_is_current(expected)
}
pub(super) fn named_row_is_current(
    query: &str, action: &Action, snapshot: &snippets::SnippetSearchSnapshot,
    owner: Option<&snippets::SnippetSearchOwner>, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|enabled| enabled.contains("snippets"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "snippets")
        && owner.is_some_and(|owner| search_snapshot_current(owner, snapshot))
        && search_providers::snippets_named_rows(query, &snapshot.entries, enabled, caps).contains(action)
}

pub(super) fn decode_typed_add_action(action: &Action) -> Option<(String, String)> {
    let Ok(Command::Storage(multi_launcher::commands::StorageCommand::SnippetAdd { alias, text })) = parse_action(action) else {
        return None;
    };
    let projected_alias = action.label.strip_prefix("Add snippet ")
        .or_else(|| action.label.strip_prefix("Edit snippet "))?;
    (projected_alias == alias && !alias.trim().is_empty() && !alias.contains('|') && !text.trim().is_empty())
        .then_some((alias, text))
}

pub(super) fn typed_add_result_is_current(
    query: &str,
    published_query: &str,
    published_effective: &str,
    published_generation: u64,
    current_generation: u64,
    action: &Action,
    entries: &[SnippetEntry],
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> Option<(String, String)> {
    if query != published_query
        || published_generation != current_generation
        || multi_launcher::common::query::split_action_filters(query).0 != published_effective
        || enabled.is_some_and(|enabled| !enabled.contains("snippets"))
        || !multi_launcher::settings::provider_search_capability_enabled(caps, "snippets")
        || !search_providers::snippets_named_rows(query, entries, enabled, caps).contains(action)
    { return None; }
    decode_typed_add_action(action)
}

fn edit_is_current(edit: &EditDraft, generation: u64, rows: &Arc<Vec<SnippetEntry>>, instance: u64) -> bool {
    edit.instance == instance && edit.generation == generation && Arc::ptr_eq(&edit.snapshot, rows)
}
#[derive(Clone)]
pub(super) struct PreviewLifecycleReceipt {
    parent_mount: utility_mount::MountReceipt,
    editor_instance: u64,
    host: WindowId,
    sequence: u64,
}
fn preview_lifecycle_is_current<H: Copy + Eq>(
    expected_mount: &utility_mount::MountReceipt,
    current_mount: &utility_mount::MountReceipt,
    open: bool,
    expected_instance: u64,
    current_instance: Option<u64>,
    expected_host: H,
    current_host: H,
    window_host: H,
    expected_sequence: u64,
    current_sequence: u64,
) -> bool {
    expected_mount.is_current()
        && expected_mount.matches(current_mount)
        && open
        && current_instance == Some(expected_instance)
        && expected_host == current_host
        && expected_host == window_host
        && expected_sequence == current_sequence
}
fn preview_child_is_current<T: PartialEq>(installed: Option<T>, returning: T) -> bool {
    installed == Some(returning)
}
pub(super) fn floating_key_for_receipt(
    receipt: &utility_mount::MountReceipt,
) -> floating_workspace::FloatingWindowKey {
    floating_workspace::FloatingWindowKey::Snippets(floating_workspace::SnippetsWindowId(
        receipt.owner_identity(),
        receipt.generation(),
    ))
}
fn floating_mount_identity(receipt: &utility_mount::MountReceipt) -> floating_workspace::MountIdentity {
    floating_workspace::MountIdentity {
        generation: receipt.generation(),
        session_epoch: receipt.owner_identity(),
    }
}
fn floating_attachment_is_current(
    expected: &utility_mount::MountReceipt,
    mounted: &utility_mount::MountReceipt,
    open: bool,
    popout: bool,
    rehosting: bool,
    dock_staged: bool,
    cold_popout: bool,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
) -> bool {
    open
        && !popout
        && !cold_popout
        && (!rehosting || dock_staged)
        && expected.is_current()
        && expected.matches(mounted)
        && key == floating_key_for_receipt(expected)
        && mount == floating_mount_identity(expected)
}
fn edited_alias(original: &str, initial_display: &str, current_display: &str) -> String {
    if initial_display == current_display { original.to_owned() } else { current_display.to_owned() }
}
fn list_alias(alias: &str) -> String {
    alias.split(|ch: char| ch.is_whitespace() || ch.is_control())
        .filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

fn tag_choices(rows: &[SnippetEntry], selected: &[String], excluded: &[String]) -> Vec<String> {
    let mut known: std::collections::HashSet<_> = excluded.iter().map(|tag| tag.to_lowercase()).collect();
    let mut tags: Vec<_> = rows.iter().flat_map(|entry| &entry.tags).chain(selected)
        .filter(|tag| known.insert(tag.to_lowercase())).cloned().collect();
    tags.sort_by_cached_key(|tag| tag.to_lowercase());
    tags
}

fn validate_body(prompted: bool, text: &str) -> Result<(), &'static str> {
    if !prompted && text.trim().is_empty() { Err("Snippet text is required.") } else { Ok(()) }
}

fn preview_enabled(prompted: bool, text: &str, valid_draft: impl FnOnce() -> bool) -> bool {
    if prompted { return true; }
    if !text.contains("{{") { return false; }
    let mut draft = new_snippet();
    draft.text = text.to_owned();
    !matches!(multi_launcher::snippet_prompt::prepare(&draft),
        Ok(multi_launcher::snippet_prompt::PreparedInvocation::Plain(_))) && valid_draft()
}

fn add_normalized_tag(tags: &mut Vec<String>, value: &str) -> Result<(), &'static str> {
    let mut candidate = tags.clone();
    candidate.push(value.to_owned());
    *tags = snippets::normalize_snippet_tags(candidate)?;
    Ok(())
}
fn rehost_allowed(open: bool, rehosting: bool, same_mode: bool, busy: bool) -> bool {
    open && !rehosting && !same_mode && !busy
}
pub(super) fn exact_named_index(rows: &[SnippetEntry], expected: &[SnippetEntry], alias: &str) -> Option<usize> {
    if rows != expected { return None; }
    let mut matches = rows.iter().enumerate().filter(|(_, row)| row.alias == alias);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

impl RootWindow {
    pub(super) fn snippets_gesture_open_current(&self, query: &str, action: &Action, generation: u64, cx: &App) -> bool {
        if !self.snippets_membership_enabled() || self.plugin_membership_uncertain
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending) { return false; }
        let (effective, _) = multi_launcher::common::query::split_action_filters(query);
        gesture_open_row_current(&self.launcher_results, query, &effective, action, generation,
            self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
    pub(super) fn named_snippet_run_current(
        &self, query: &str, action: &Action, generation: u64,
    ) -> Option<(SnippetEntry, snippets::SnippetSearchSnapshot, Arc<snippets::SnippetSearchOwner>)> {
        if !self.snippets_membership_enabled() || self.plugin_membership_uncertain {
            return None;
        }
        let (raw, effective, issued, snapshot) = self.snippets_search.published.as_ref()?;
        let owner = self.search_catalog.providers.snippets_owner()?;
        if raw != query || *issued != generation || generation != self.launcher_results.generation
            || *effective != multi_launcher::common::query::split_action_filters(query).0
            || !search_snapshot_current(&owner, snapshot)
            || self.launcher_results.actions.iter().filter(|row| &row.action == action).count() != 1
            || !named_row_is_current(query, action, snapshot, Some(&owner),
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
        { return None; }
        let Command::Storage(multi_launcher::commands::StorageCommand::SnippetRun(alias)) = parse_action(action).ok()? else { return None; };
        let index = exact_named_index(&snapshot.entries, &snapshot.entries, &alias)?;
        Some((snapshot.entries[index].clone(), snapshot.clone(), owner))
    }

    pub(super) fn named_snippet_edit_current(
        &self, query: &str, action: &Action, generation: u64, cx: &App,
    ) -> Option<NamedEditWitness> {
        if !self.snippets_membership_enabled() || self.plugin_membership_uncertain
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.query.read(cx).value().as_str() != query { return None; }
        let (raw, effective, issued, snapshot) = self.snippets_search.published.as_ref()?;
        let owner = self.search_catalog.providers.snippets_owner()?;
        if raw != query || *issued != generation || generation != self.launcher_results.generation
            || *effective != multi_launcher::common::query::split_action_filters(query).0
            || !search_snapshot_current(&owner, snapshot) { return None; }
        let index = gesture_edit_index(&self.launcher_results, query, action, generation, &snapshot.entries,
            self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())?;
        Some(NamedEditWitness { entry: snapshot.entries[index].clone(), snapshot: snapshot.clone(), owner })
    }
}

#[derive(Clone)]
pub(super) struct NamedEditWitness {
    entry: SnippetEntry,
    snapshot: snippets::SnippetSearchSnapshot,
    owner: Arc<snippets::SnippetSearchOwner>,
}

impl NamedEditWitness {
    pub(super) fn same(&self, other: &Self) -> bool {
        self.entry == other.entry && self.snapshot.generation == other.snapshot.generation
            && Arc::ptr_eq(&self.snapshot.entries, &other.snapshot.entries) && Arc::ptr_eq(&self.owner, &other.owner)
    }
}

impl RootWindow {
    pub(super) fn context_snippet_witness(&self, receipt: &ContextFavoriteReceipt, alias: &str, cx: &App) -> Option<NamedEditWitness> {
        let query = &receipt.invocation.history_query;
        if self.context_favorite_serial != receipt.serial
            || !receipt.matches(&self.launcher_results, self.query.read(cx).value().as_str(), self.root_visibility.request_revision.load(Ordering::Acquire))
            || !matches!(&receipt.result.origin, LauncherResultOrigin::Provider(name) if name == "snippets")
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "snippets")
            || multi_launcher::plugins::snippets::decode_snippet_run_action(&receipt.result.action.action).as_deref() != Some(alias)
        { return None; }
        let (entry, snapshot, owner) = self.named_snippet_run_current(query, &receipt.result.action, receipt.generation)?;
        Some(NamedEditWitness { entry, snapshot, owner })
    }

    pub(super) fn start_context_named_snippet(&mut self, receipt: ContextFavoriteReceipt, witness: NamedEditWitness,
        window: &mut Window, cx: &mut Context<Self>) {
        if !self.context_snippet_witness(&receipt, &witness.entry.alias, cx).is_some_and(|current| witness.same(&current)) { return; }
        self.start_named_snippet_checked(witness.entry.alias, receipt.invocation.history_query.clone(), receipt.generation,
            witness.snapshot, None, Some(receipt), window, cx);
    }
}

fn gesture_edit_index(
    results: &LauncherSearchResults, query: &str, action: &Action, generation: u64, entries: &[SnippetEntry],
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
) -> Option<usize> {
    let row = results.resolve_result(generation, 0, query)?;
    if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "snippets")
        || row.action != *action || action.args.is_some() || action.desc != "Snippet"
        || results.actions.iter().filter(|row| row.action == *action).count() != 1 { return None; }
    let Command::Storage(multi_launcher::commands::StorageCommand::SnippetEdit(alias)) = parse_action(action).ok()? else { return None; };
    if action.label != format!("Edit snippet {alias}") || action.action != format!("snippet:edit:{alias}")
        || !search_providers::snippets_named_rows(query, entries, enabled, caps).contains(action) { return None; }
    exact_named_index(entries, entries, &alias)
}

struct EditDraft {
    snapshot: Arc<Vec<SnippetEntry>>,
    generation: u64,
    kind: DraftKind,
    instance: u64,
    alias: Entity<InputState>,
    alias_initial_display: String,
    body: Option<Entity<TextareaState>>,
    body_private: String,
    tags: Vec<String>,
    tag_input: Entity<InputState>,
    hidden: bool,
    revealed: bool,
    prompt_for_fields: bool,
    fields: Vec<AuthorField>,
    _input_subs: Vec<Subscription>,
    body_sub: Option<Subscription>,
}

fn subscribe_draft_inputs(
    alias: &Entity<InputState>,
    tag_input: &Entity<InputState>,
    cx: &mut Context<SnippetsView>,
) -> Vec<Subscription> {
    [alias, tag_input].into_iter().map(|input| {
        cx.subscribe(input, |view: &mut SnippetsView, source, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && view.edit.as_ref().is_some_and(|edit| edit.alias == source || edit.tag_input == source)
            {
                view.feedback = None;
                cx.notify();
            }
        })
    }).collect()
}

struct AuthorField {
    definition: snippets::SnippetFieldDefinition,
    label: Option<Entity<InputState>>,
    label_initial_display: String,
    default_value: Option<Entity<TextareaState>>,
}

impl AuthorField {
    fn current(&self, cx: &App) -> snippets::SnippetFieldDefinition {
        let mut definition = self.definition.clone();
        if let Some(label) = &self.label {
            definition.label = edited_alias(&definition.label, &self.label_initial_display, label.read(cx).value().as_str());
        }
        if let Some(default) = &self.default_value { definition.default_value = default.read(cx).value().to_string(); }
        definition
    }
    fn detach(&mut self, cx: &App) {
        self.definition = self.current(cx);
        self.label = None;
        self.default_value = None;
    }
    fn attach(&mut self, window: &mut Window, cx: &mut Context<SnippetsView>) {
        if self.label.is_some() { return; }
        let label = cx.new(|cx| InputState::new(window, cx).placeholder("Field label"));
        label.update(cx, |input, cx| input.set_value(self.definition.label.clone(), window, cx));
        self.label_initial_display = label.read(cx).value().to_string();
        let default = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 4).placeholder("Default value"));
        default.update(cx, |input, cx| input.set_value(self.definition.default_value.clone(), window, cx));
        self.label = Some(label);
        self.default_value = Some(default);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DraftKind { New, Existing(usize) }
#[derive(Clone)]
struct RemovalReview {
    snapshot: Arc<Vec<SnippetEntry>>,
    generation: u64,
    index: usize,
    entry: SnippetEntry,
    instance: u64,
}
struct NamedOpen {
    rows: Vec<SnippetEntry>,
    index: usize,
    snapshot: snippets::SnippetSearchSnapshot,
    owner: Arc<snippets::SnippetSearchOwner>,
    query: String,
    generation: u64,
    epoch: u64,
    gesture: Option<gesture_query::GestureSnippetsOpenReceipt>,
    context: Option<ContextFavoriteReceipt>,
    focus: FocusHandle,
    lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
}
struct ColdOpen {
    focus: FocusHandle,
    lease: Arc<AtomicBool>,
    query: String,
    generation: u64,
    epoch: u64,
    _focus_guard: Subscription,
}
#[derive(Clone, Copy)]
enum Mutation { Save(u64), Remove(u64) }
impl Mutation {
    fn saved_notice(self, result: Option<&snippets::CheckedSnapshotUpdate>, current: bool) -> bool {
        current && matches!(self, Self::Save(_))
            && matches!(result, Some(snippets::CheckedSnapshotUpdate::Saved(_) | snippets::CheckedSnapshotUpdate::Unchanged(_)))
    }
}
fn new_snippet() -> SnippetEntry {
    SnippetEntry { alias: String::new(), text: String::new(), hide_contents: false,
        prompt_for_fields: false, fields: Vec::new(), tags: Vec::new() }
}
fn removal_candidate(review: &RemovalReview, rows: &Arc<Vec<SnippetEntry>>, generation: u64, instance: u64) -> Option<Vec<SnippetEntry>> {
    if review.instance != instance || review.generation != generation || !Arc::ptr_eq(&review.snapshot, rows)
        || review.snapshot.get(review.index) != Some(&review.entry) { return None; }
    let mut candidate = review.snapshot.as_ref().clone();
    candidate.remove(review.index);
    Some(candidate)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RestartDraft {
    snapshot: Vec<SnippetEntry>,
    kind: DraftKind,
    alias: String,
    body: String,
    tags: Vec<String>,
    tag_input: String,
    hidden: bool,
    revealed: bool,
    prompt_for_fields: bool,
    fields: Vec<snippets::SnippetFieldDefinition>,
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    search_providers::snippets_rows(query, enabled, caps)
        .iter().any(|row| row == action)
        && matches!(parse_action(action), Ok(Command::Storage(multi_launcher::commands::StorageCommand::SnippetDialog)))
}

fn gesture_open_row_current(results: &LauncherSearchResults, query: &str, effective: &str, action: &Action, generation: u64,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    results.resolve_result(generation, 0, query).is_some_and(|row|
        matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "snippets")
            && row.action == *action && current_provider(effective, action, enabled, caps))
}

struct GestureSnippetsOpen {
    receipt: gesture_query::GestureSnippetsOpenReceipt,
    focus: FocusHandle,
    lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
}

struct ProvisionalSnippetsOpen {
    owner: EntityId,
    previous: Option<Entity<SnippetsView>>,
    origin: utility_host::ColdUtilityOrigin,
    source: utility_mount::MountReceipt,
    current: utility_mount::MountReceipt,
}

fn provisional_restore_current<T: PartialEq>(issued: T, current: Option<T>, popup: bool, retired: bool) -> bool {
    current == Some(issued) && !popup && retired
}

fn provisional_commit_current(source: bool, destination: bool, mount: bool, intent: bool) -> bool {
    source && destination && mount && intent
}

fn provisional_mount_current(expected: &utility_mount::MountReceipt, current: &utility_mount::MountReceipt) -> bool {
    expected.matches(current) && current.is_current()
}

pub(super) struct SnippetsView {
    jump: jump::Jump,
    pub open: bool,
    pub(super) root: WeakEntity<RootWindow>,
    owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    floating_dock_staged: bool,
    pub(super) admission: Arc<RestartAdmission>,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    cold_popout: bool,
    pending_named: Option<NamedOpen>,
    cold_origin: Option<ColdOpen>,
    gesture_open: Option<GestureSnippetsOpen>,
    provisional_open: Option<ProvisionalSnippetsOpen>,
    path: PathBuf,
    focus: FocusHandle,
    save_focus: FocusHandle,
    preview_focus: FocusHandle,
    filter: Entity<InputState>,
    _filter_sub: Subscription,
    selected_tags: Vec<String>,
    rows: Arc<Vec<SnippetEntry>>,
    generation: u64,
    loading: bool,
    diagnostic: Option<String>,
    selected: Option<(u64, usize)>,
    edit: Option<EditDraft>,
    removal: Option<RemovalReview>,
    removal_focus: FocusHandle,
    removal_cancel_focus: FocusHandle,
    removal_confirm_focus: FocusHandle,
    instance: u64,
    pending: bool,
    authority: Arc<AtomicU64>,
    activation: Arc<AtomicU64>,
    activation_source_lease: Option<Arc<AtomicBool>>,
    feedback: Option<String>,
    preview_pending: bool,
    preview_child: Option<Entity<super::snippet_fill::SnippetFill>>,
    preview_scroll_offset: Option<Point<Pixels>>,
    pub(super) outer_scroll: ScrollHandle,
    popout_outer_scroll: ScrollHandle,
    floating_workspace_key: floating_workspace::FloatingWindowKey,
    floating_resize_focus: FocusHandle,
    preview_focus_guard: Option<Subscription>,
    preview_activation_guard: Option<Subscription>,
    preview_lifecycle: u64,
    pending_editor_transfer: Option<transfer::PendingTransfer>,
    editor_transfer_serial: u64,
    transition_focus_hint: Option<transfer::FocusTarget>,
    post_transition_focus: Option<transfer::FocusTarget>,
    recovery_focus_target: Option<transfer::FocusTarget>,
    lost_source_recovery_failed: bool,
}

impl SnippetsView {
    pub(super) fn blocks_membership_change(&self) -> bool {
        self.open || self.loading || self.pending || self.rehosting || self.preview_pending
            || self.preview_child.is_some() || self.edit.is_some() || self.removal.is_some()
            || self.pending_named.is_some() || self.cold_origin.is_some()
            || self.pending_editor_transfer.is_some()
    }
    pub(super) fn has_pending_named(&self) -> bool { self.pending_named.is_some() }
    pub(super) fn has_cold_origin(&self) -> bool { self.cold_origin.is_some() }
    pub(super) fn has_gesture_open(&self) -> bool { self.gesture_open.is_some() }
    pub(super) fn has_pending_host_focus(&self) -> bool { self.post_transition_focus.is_some() }
    pub(super) fn revoke_source(&mut self) {
        if let Some(lease) = &self.activation_source_lease { lease.store(false, Ordering::Release); }
        if let Some(named) = &self.pending_named { named.lease.store(false, Ordering::Release); }
        if let Some(cold) = &self.cold_origin { cold.lease.store(false, Ordering::Release); }
        if let Some(gesture) = &self.gesture_open { gesture.lease.store(false, Ordering::Release); }
    }
    pub(super) fn named_intent_current(&self, root: &RootWindow, cx: &App) -> bool {
        let named_current = self.pending_named.as_ref().is_none_or(|named| {
            root.snippets_search.request_epoch.load(Ordering::Acquire) == named.epoch
                && root.launcher_results.generation == named.generation && root.query.read(cx).value().as_str() == named.query
                && root.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("snippets"))
                && multi_launcher::settings::provider_search_capability_enabled(root.enabled_capabilities.as_ref(), "snippets")
                && search_snapshot_current(&named.owner, &named.snapshot)
                && named.context.as_ref().is_none_or(|source| root.context_editor_transfer_current(source, cx))
                && named.gesture.as_ref().is_none_or(|gesture| gesture.current(root, cx))
                && (named.gesture.is_none() || self.provisional_open.as_ref().is_none_or(|provisional|
                    root.snippets_view.as_ref().is_some_and(|view| view.entity_id() == provisional.owner)))
        });
        named_current && self.gesture_open.as_ref().is_none_or(|gesture| {
            gesture.receipt.current(root, cx) && self.provisional_open.as_ref().is_none_or(|provisional|
                root.snippets_view.as_ref().is_some_and(|view| view.entity_id() == provisional.owner))
        }) && self.cold_origin.as_ref().is_none_or(|cold| {
            root.snippets_search.request_epoch.load(Ordering::Acquire) == cold.epoch
                && root.launcher_results.generation == cold.generation && root.query.read(cx).value().as_str() == cold.query
        })
    }
    pub(super) fn named_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        let source = self.pending_named.as_ref().map(|named| (&named.focus, &named.lease))
            .or_else(|| self.cold_origin.as_ref().map(|cold| (&cold.focus, &cold.lease)))
            .or_else(|| self.gesture_open.as_ref().map(|gesture| (&gesture.focus, &gesture.lease)));
        let gesture = self.gesture_open.is_some() || self.pending_named.as_ref().is_some_and(|named| named.gesture.is_some());
        source.is_none_or(|(focus, lease)| lease.load(Ordering::Acquire)
            && !modal && (!gesture || (!window.has_active_prompt()
                && checked_native_window(window).ok().flatten() == root.native_window
                && root.query.focus_handle(cx).is_focused(window))) && window.is_window_active()
            && root.external_owner_is_current(Some(focus), window, cx)
            && root.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)))
            && self.named_intent_current(root, cx)
    }
    fn provisional_transfer_current(&self, source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt, native: Option<NativeWindow>, window: &mut Window,
        cx: &mut Context<Self>) -> bool {
        let Some(open) = self.provisional_open.as_ref() else { return false; };
        let Some(root) = self.root.upgrade() else { return false; };
        let contexts = window.context_stack();
        let destination_current = !window.has_active_dialog(cx) && !window.has_active_prompt()
            && !context_stack_has_primary(&contexts, "PopupMenu")
            && !context_stack_has_primary(&contexts, "Dialog") && !context_stack_has_primary(&contexts, "AlertDialog")
            && window.is_window_active() && self.popout && self.rehosting && self.is_mounted_in(window.window_handle().window_id(), true)
            && native.is_some_and(|native| self.native == Some(native) && checked_native_window(window).ok().flatten() == Some(native)
                && current_foreground_identity() == Some(native.identity));
        let mount_current = open.owner == cx.entity().entity_id() && open.source.matches(source) && provisional_mount_current(&open.current, &self.mount)
            && destination.is_current() && destination.matches(&self.mount);
        let source_current = open.origin.host.update(cx, |_, source_window, app| {
            let modal = source_window.has_active_dialog(app);
            let root = root.read(app);
            !modal && !source_window.has_active_prompt() && root.root_window == Some(open.origin.host)
                && root.native_window == Some(open.origin.native)
                && checked_native_window(source_window).ok().flatten() == Some(open.origin.native)
                && source_window.focused(app).as_ref() == Some(&open.origin.focus)
                && root.external_owner_is_current(Some(&open.origin.focus), source_window, app)
                && !root.root_menu_or_dialog_open(&source_window.context_stack())
        }).unwrap_or(false);
        let intent_current = {
            let root = root.read(cx);
            root.snippets_view.as_ref().is_some_and(|view| view.entity_id() == open.owner)
                && root.snippets_popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host.window_id() && popup.native == self.native)
                && (self.gesture_open.is_some() || self.pending_named.as_ref().is_some_and(|named| named.gesture.is_some()))
                && self.named_intent_current(root, cx)
        };
        provisional_commit_current(source_current, destination_current, mount_current, intent_current)
    }
    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    pub(super) fn floating_workspace_key(&self) -> floating_workspace::FloatingWindowKey {
        self.floating_workspace_key
    }
    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_mount_identity(&self.mount)
    }
    pub(super) fn floating_resize_focus_handle(&self) -> FocusHandle {
        self.floating_resize_focus.clone()
    }
    pub(super) fn floating_resize_handle_is_focused(&self, window: &Window) -> bool {
        self.floating_resize_focus.is_focused(window)
    }
    pub(super) fn popout_outer_scroll_handle(&self) -> ScrollHandle {
        self.popout_outer_scroll.clone()
    }
    fn active_outer_scroll(&self) -> ScrollHandle {
        if self.popout {
            self.popout_outer_scroll.clone()
        } else {
            self.outer_scroll.clone()
        }
    }
    pub(super) fn focus_floating_resize_handle(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.floating_resize_focus.focus(window, cx);
    }
    pub(super) fn can_render_attached_floating(&self) -> bool {
        self.open
            && !self.popout
            && !self.cold_popout
            && (!self.rehosting || self.floating_dock_staged)
    }
    pub(super) fn attached_floating_mount_is_current(
        &self,
        receipt: &utility_mount::MountReceipt,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        floating_attachment_is_current(
            receipt,
            &self.mount,
            self.open,
            self.popout,
            self.rehosting,
            self.floating_dock_staged,
            self.cold_popout,
            key,
            mount,
        )
    }
    pub(super) fn set_floating_workspace_key(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        key: floating_workspace::FloatingWindowKey,
    ) -> bool {
        if !receipt.is_current()
            || !receipt.matches(&self.mount)
            || key != floating_key_for_receipt(receipt)
        {
            return false;
        }
        self.floating_workspace_key = key;
        true
    }
    pub(super) fn set_hosted_popout(&mut self, value: bool) {
        if self.rehosting && self.popout && !value {
            self.floating_dock_staged = true;
            self.cold_popout = false;
        } else if value {
            self.floating_dock_staged = false;
        }
        self.popout = value;
    }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.mount.is_current() && self.host.window_id() == id
    }
    pub(super) fn shutdown_host(&mut self, cx: &mut Context<Self>) {
        if self.provisional_open.is_some() { self.rollback_gesture_open(cx); return; }
        if let Some(child) = self.preview_child.take() { child.update(cx, |child, cx| child.retire(cx)); }
        self.open = false;
        self.owner.retire();
        self.authority.fetch_add(1, Ordering::AcqRel);
        self.loading = false;
        self.edit = None;
        self.removal = None;
        self.selected = None;
        self.selected_tags.clear();
        self.preview_pending = false;
        self.floating_dock_staged = false;
        self.preview_child = None;
        self.preview_scroll_offset = None;
        self.pending_named = None;
        self.cold_origin = None;
        self.gesture_open = None;
        self.pending_editor_transfer = None;
        self.transition_focus_hint = None;
        self.post_transition_focus = None;
        self.recovery_focus_target = None;
        self.lost_source_recovery_failed = false;
    }
    fn adopt_provisional_as_docked(&mut self, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        if self.provisional_open.is_none() || !self.is_mounted_in(window.window_handle().window_id(), false) { return; }
        if self.rehosting { self.replace_mount(window.window_handle(), native, window, cx); }
        self.provisional_open = None;
        self.gesture_open = None;
        self.cold_popout = false;
        if self.rehosting { self.set_rehosting(false, cx); }
    }
    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(provisional) = self.provisional_open.take() else { return; };
        if !provisional_mount_current(&provisional.current, &self.mount) { return; }
        self.shutdown_host(cx);
        let retired = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let current = root.snippets_view.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !view.open && !retired.is_current() && retired.matches(&view.mount)
                });
                if !provisional_restore_current(provisional.owner, root.snippets_view.as_ref().map(|view| view.entity_id()),
                    root.snippets_popup.is_some(), current) { return; }
                root.snippets_view = provisional.previous;
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window) || self.focus.contains_focused(window, cx)
    }
    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gesture_open.is_some() { return; }
        if self.rehosting { self.focus.focus(window, cx); }
        else if let Some(target) = self.post_transition_focus.take()
            && transfer::focus_target(self, &target, window, cx)
        {
            return;
        }
        else if let Some(target) = self.recovery_focus_target.take()
            && transfer::focus_target(self, &target, window, cx)
        {
            return;
        }
        else if let Some(child) = &self.preview_child {
            child.update(cx, |child, cx| {
                if !child.contains_focus(window, cx) { child.focus_initial(window, cx); }
            });
        }
        else if let Some(edit) = &self.edit { edit.alias.focus_handle(cx).focus(window, cx); }
        else { self.filter.focus_handle(cx).focus(window, cx); }
    }
    pub(super) fn after_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && host::HostAuthority::capture(self, window, cx).is_some() {
            if let Some(gesture) = self.gesture_open.as_ref() {
                if window.has_active_dialog(cx) || window.has_active_prompt()
                    || !self.root.upgrade().is_some_and(|root| gesture.receipt.current(root.read(cx), cx)) { return; }
                self.gesture_open = None;
                self.provisional_open = None;
            }
            self.cold_origin = None;
            if let Some(named) = self.pending_named.take() {
                let gesture = named.gesture.is_some();
                let installed = self.install_named(named, window, cx);
                if gesture && self.provisional_open.is_some() {
                    if installed { self.provisional_open = None; }
                    else { self.rollback_gesture_open(cx); }
                }
            }
            else if self.recovery_focus_target.is_none() { self.focus_host(window, cx); }
        }
    }
    pub(super) fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value && !self.popout { self.cold_origin = None; }
        if !value {
            self.floating_dock_staged = false;
            if !self.popout {
                self.cold_popout = false;
            }
        }
        if !value && !self.popout && self.pending_named.take().is_some() {
            self.feedback = Some("Could not open the snippet in its window. Try again.".into());
        }
        if !value && self.pending_editor_transfer.is_none() {
            self.transition_focus_hint = None;
        }
        self.filter.update(cx, |input, cx| input.set_readonly(value, cx));
        self.set_editor_readonly(value, cx);
        if !value && !self.popout && self.provisional_open.is_some() { self.rollback_gesture_open(cx); }
    }
    fn install_named(&mut self, named: NamedOpen, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if named.gesture.is_some() && host::HostAuthority::capture(self, window, cx).is_none() { return false; }
        self.install_named_current(named, window, cx)
    }
    fn install_named_current(&mut self, named: NamedOpen, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let valid = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.snippets_search.request_epoch.load(Ordering::Acquire) == named.epoch
                && root.launcher_results.generation == named.generation && root.query.read(cx).value().as_str() == named.query
                && root.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("snippets"))
                && multi_launcher::settings::provider_search_capability_enabled(root.enabled_capabilities.as_ref(), "snippets")
                && search_snapshot_current(&named.owner, &named.snapshot)
                && named.context.as_ref().is_none_or(|source| root.context_editor_transfer_current(source, cx))
                && named.gesture.as_ref().is_none_or(|gesture| gesture.current(root, cx))
        });
        let contexts = window.context_stack();
        if !valid || (named.gesture.is_some() && (window.has_active_dialog(cx) || window.has_active_prompt()
            || context_stack_has_primary(&contexts, "PopupMenu") || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog")))
            || self.loading || self.pending || self.edit.is_some() || self.removal.is_some() || self.preview_pending || self.preview_child.is_some() { return false; }
        self.rows = Arc::new(named.rows);
        self.generation = self.generation.wrapping_add(1);
        self.diagnostic = None;
        self.selected = Some((self.generation, named.index));
        self.begin_edit(self.generation, named.index, window, cx);
        self.edit.is_some()
    }
    pub(super) fn replace_mount(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        let owns_provisional = self.provisional_open.as_ref().is_some_and(|open| provisional_mount_current(&open.current, &self.mount)
            && self.rehosting && self.pending_editor_transfer.as_ref().is_some_and(|transfer| transfer.source_mount.matches(&open.source)));
        let filter = self.filter.read(cx).value().to_string();
        let scroll_target = self.pending_editor_transfer.as_ref().and_then(|pending| {
            if host.window_id() == pending.source_window {
                Some(pending.source_popout)
            } else if pending.destination_window.is_none_or(|id| id == host.window_id()) {
                Some(pending.target_popout)
            } else {
                None
            }
        });
        let scroll_offset = self.pending_editor_transfer.as_ref().map(|pending| pending.outer_scroll_offset);
        let source_field_slots = self.pending_editor_transfer.as_ref().map(|pending| {
            pending.source.iter().map(|(slot, _)| slot.clone()).collect::<Vec<_>>()
        });
        self.mount = self.owner.attach();
        if owns_provisional && let Some(open) = self.provisional_open.as_mut() { open.current = self.mount.clone(); }
        self.host = host;
        self.native = native;
        if let (Some(popout), Some(offset)) = (scroll_target, scroll_offset) {
            if popout {
                transfer::stage_outer_scroll(&self.popout_outer_scroll, offset);
            } else {
                transfer::stage_outer_scroll(&self.outer_scroll, offset);
            }
        }
        self.floating_resize_focus = cx.focus_handle();
        self.focus = cx.focus_handle();
        self.save_focus = cx.focus_handle();
        self.preview_focus = cx.focus_handle();
        self.removal_focus = cx.focus_handle();
        self.removal_cancel_focus = cx.focus_handle();
        self.removal_confirm_focus = cx.focus_handle();
        self.filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter snippets"));
        self.filter.update(cx, |input, cx| input.set_value(filter, window, cx));
        self._filter_sub = cx.subscribe(&self.filter, |_: &mut Self, _: Entity<InputState>, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        if let Some(edit) = &mut self.edit {
            let alias_value = edit.alias.read(cx).value().to_string();
            let tag_value = edit.tag_input.read(cx).value().to_string();
            let body_value = edit.body.as_ref().map(|body| body.read(cx).value().to_string());
            for field in &mut edit.fields { field.detach(cx); }
            edit.alias = cx.new(|cx| InputState::new(window, cx).placeholder("Alias"));
            edit.alias.update(cx, |input, cx| input.set_value(alias_value, window, cx));
            edit.tag_input = cx.new(|cx| InputState::new(window, cx).placeholder(tag_placeholder()));
            edit.tag_input.update(cx, |input, cx| input.set_value(tag_value, window, cx));
            edit._input_subs = subscribe_draft_inputs(&edit.alias, &edit.tag_input, cx);
            edit.body = body_value.map(|value| {
                let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 14).placeholder("Snippet text"));
                body.update(cx, |input, cx| input.set_value(value, window, cx));
                body
            });
            edit.body_sub = edit.body.as_ref().map(|body| cx.subscribe(body, |view: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { view.feedback = None; view.jump.invalidate(); cx.notify(); }
            }));
            for (index, field) in edit.fields.iter_mut().enumerate() {
                let was_attached = source_field_slots.as_ref().is_some_and(|slots| {
                    transfer::has_field_editor_pair(
                        slots,
                        edit.instance,
                        index,
                        &field.definition.name,
                    )
                });
                let should_attach = source_field_slots
                    .as_ref()
                    .map(|_| was_attached)
                    .unwrap_or(edit.revealed && edit.prompt_for_fields);
                if should_attach { field.attach(window, cx); }
            }
        }
        cx.notify();
    }
    fn new(window: &mut Window, cx: &mut Context<Self>, root: WeakEntity<RootWindow>, native: Option<NativeWindow>, admission: Arc<RestartAdmission>, path: PathBuf, controller: JumpModeController) -> Self {
        let owner = super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter snippets"));
        let subscription = cx.subscribe(&filter, |_: &mut Self, _: Entity<InputState>, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        let floating_workspace_key = floating_key_for_receipt(&mount);
        Self { jump: jump::Jump::new(controller), open: false, root, owner, mount, host: window.window_handle(), native, popout: false, rehosting: false, floating_dock_staged: false, admission, cold_popout: false, pending_named: None, cold_origin: None, gesture_open: None, provisional_open: None, presentation_error: None, geometry_error: None, path, focus: cx.focus_handle(), save_focus: cx.focus_handle(), preview_focus: cx.focus_handle(), filter,
            _filter_sub: subscription, selected_tags: Vec::new(), rows: Arc::new(Vec::new()), generation: 0,
            loading: false, diagnostic: None, selected: None, edit: None, removal: None,
            removal_focus: cx.focus_handle(), removal_cancel_focus: cx.focus_handle(), removal_confirm_focus: cx.focus_handle(), instance: 0, pending: false,
            authority: Arc::new(AtomicU64::new(0)), activation: Arc::new(AtomicU64::new(0)), activation_source_lease: None, feedback: None, preview_pending: false, preview_child: None, preview_scroll_offset: None, outer_scroll: ScrollHandle::new(), popout_outer_scroll: ScrollHandle::new(), floating_workspace_key, floating_resize_focus: cx.focus_handle(), preview_focus_guard: None, preview_activation_guard: None, preview_lifecycle: 0,
            pending_editor_transfer: None, editor_transfer_serial: 0, transition_focus_hint: None, post_transition_focus: None, recovery_focus_target: None, lost_source_recovery_failed: false }
    }
    fn open(&mut self, native: Option<NativeWindow>, focus_on_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_pending || self.preview_child.is_some() { return; }
        if !self.open {
            if !self.mount.is_current() {
                self.mount = self.owner.attach();
                self.floating_workspace_key = floating_key_for_receipt(&self.mount);
            }
            self.open = true;
            self.host = window.window_handle();
            self.popout = false;
            self.native = native;
            self.refresh(cx);
        }
        if focus_on_open {
            if self.removal.is_some() { self.removal_cancel_focus.focus(window, cx); }
            else if let Some(edit) = &self.edit { edit.alias.focus_handle(cx).focus(window, cx); }
            else { self.filter.focus_handle(cx).focus(window, cx); }
        }
        cx.notify();
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.loading || self.pending || self.edit.is_some() || self.removal.is_some() { return; }
        self.loading = true;
        let path = self.path.clone();
        let receipt = self.mount.clone();
        let task = cx.background_executor().spawn(async move {
            match snippets::load_snippets_for_reload(path) {
                Ok(LoadState::Missing | LoadState::Empty) => Ok(Vec::new()),
                Ok(LoadState::Loaded(rows)) => Ok(rows),
                Err(_) => Err("Could not load snippets. Existing entries are shown read-only."),
            }
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !view.open || !receipt.is_current() || !receipt.matches(&view.mount) { return; }
                view.loading = false;
                match result {
                    Ok(rows) => { view.rows = Arc::new(rows); view.generation = view.generation.wrapping_add(1); view.selected = None; view.diagnostic = None; }
                    Err(message) => view.diagnostic = Some(message.into()),
                }
                if view.cold_popout {
                    if view.gesture_open.as_ref().is_some_and(|gesture| {
                        !gesture.lease.load(Ordering::Acquire) || !view.root.upgrade()
                            .is_some_and(|root| gesture.receipt.current(root.read(cx), cx))
                    }) { view.rollback_gesture_open(cx); return; }
                    let host = view.host;
                    let receipt = view.mount.clone();
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        let _ = host.update(cx, |_, window, app| {
                            let _ = weak.update(app, |view, cx| {
                                if !receipt.is_current()
                                    || !receipt.matches(&view.mount)
                                    || !view.open
                                    || !view.cold_popout
                                {
                                    return;
                                }
                                let modal = window.has_active_dialog(cx);
                                if view.gesture_open.is_some() && !view.root.upgrade().is_some_and(|root|
                                    view.named_source_current(root.read(cx), window, cx, modal)) {
                                    view.rollback_gesture_open(cx); return;
                                }
                                view.cold_popout = false;
                                view.request_rehost(true, window, cx);
                                if !view.rehosting && view.provisional_open.is_some() {
                                    view.rollback_gesture_open(cx); return;
                                }
                                if !view.rehosting {
                                    view.feedback = Some("Could not open Snippets in its window. Try again.".into());
                                    cx.notify();
                                }
                            });
                        });
                    }).detach();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.pending || self.preview_pending || self.removal.is_some() || self.host.window_id() != window.window_handle().window_id() { return; }
        if let Some(child) = self.preview_child.take() { child.update(cx, |child, cx| child.retire(cx)); }
        let owns_focus = self.focus.is_focused(window) || self.focus.contains_focused(window, cx);
        let popout = self.popout;
        if popout { let _ = self.root.update(cx, |root, cx| root.drain_snippets_geometry(cx, true)); }
        let workspace_key = self.floating_workspace_key;
        self.open = false;
        self.owner.retire();
        self.pending_editor_transfer = None;
        self.transition_focus_hint = None;
        self.post_transition_focus = None;
        self.recovery_focus_target = None;
        self.lost_source_recovery_failed = false;
        self.loading = false;
        self.authority.fetch_add(1, Ordering::AcqRel);
        self.edit = None;
        self.selected = None;
        self.selected_tags.clear();
        self.filter.update(cx, |input, cx| input.set_value("", window, cx));
        if popout { window.remove_window(); }
        let _ = self.root.update(cx, |root, cx| {
            root.retire_snippets_workspace_key(workspace_key, cx);
            if owns_focus && window.is_window_active() && !window.has_active_dialog(cx)
                && root.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) {
                root.query.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        });
        cx.notify();
    }
    fn request_rehost(&mut self, popout: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !rehost_allowed(self.open, self.rehosting, self.popout == popout, self.busy() || self.preview_child.is_some())
            || window.has_active_dialog(cx) || !window.is_window_active() {
            let message = if self.preview_pending || self.preview_child.is_some() {
                Some("Close the active Snippet Preview before changing windows.")
            } else if self.loading {
                Some("Wait for Snippets to finish loading before changing windows.")
            } else if self.pending {
                Some("Wait for the Snippet save to finish before changing windows.")
            } else if self.removal.is_some() {
                Some("Finish or cancel the Snippet removal review before changing windows.")
            } else {
                None
            };
            if let Some(message) = message {
                self.feedback = Some(message.into());
                cx.notify();
            }
            return;
        }
        let Some(authority) = host::HostAuthority::capture(self, window, cx) else { return; };
        if let Err(error) = transfer::source_eligibility(self, cx) {
            self.feedback = Some(error);
            cx.notify();
            return;
        }
        let Some(root) = self.root.upgrade() else { return; };
        let revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        let gesture = Some(hash_dock::Gesture { source: authority.native, foreground_authorized: true, visibility_revision: revision });
        let receipt = self.mount.clone();
        self.transition_focus_hint = if self.pending_named.is_none() && self.cold_origin.is_none() && self.gesture_open.is_none() {
            transfer::capture_focus(self, window, cx).or(Some(transfer::FocusTarget::Workspace))
        } else {
            None
        };
        self.set_rehosting(true, cx);
        if self.pending_named.is_none() && self.cold_origin.is_none() && self.gesture_open.is_none() { self.focus.focus(window, cx); }
        let root = self.root.clone();
        cx.spawn(async move |_, cx| { let _ = root.update(cx, |root, cx| root.start_snippets_rehost(popout, gesture, receipt, cx)); }).detach();
        cx.notify();
    }

    pub(super) fn begin_editor_transfer(
        &mut self,
        source: &utility_mount::MountReceipt,
        target_popout: bool,
        cx: &mut Context<Self>,
    ) -> Result<Option<u64>, String> {
        if self.pending_editor_transfer.is_some()
            || !self.open
            || !self.rehosting
            || !transfer::transition_admitted(
                source.is_current() && source.matches(&self.mount),
                self.popout != target_popout,
                self.loading || self.pending || self.removal.is_some(),
                self.preview_pending || self.preview_child.is_some(),
            )
        {
            return Err("Snippets is busy or its source host changed before editor transfer began.".into());
        }
        transfer::source_eligibility(self, cx)?;
        let source_controls = transfer::controls(self)?;
        self.editor_transfer_serial = self.editor_transfer_serial.wrapping_add(1).max(1);
        let ticket = self.editor_transfer_serial;
        self.pending_editor_transfer = Some(transfer::PendingTransfer {
            ticket,
            source_mount: source.clone(),
            source_window: self.host.window_id(),
            source_native: self.native,
            source_popout: self.popout,
            target_popout,
            outer_scroll_offset: self.active_outer_scroll().offset(),
            source: source_controls,
            destination_mount: None,
            destination_window: None,
            prepared: None,
            focus: self.transition_focus_hint.take(),
        });
        self.lost_source_recovery_failed = false;
        Ok(Some(ticket))
    }

    pub(super) fn prepare_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        native: Option<NativeWindow>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(ticket) = ticket else { return Ok(()); };
        let Some(pending) = self.pending_editor_transfer.as_ref() else {
            return Err("Snippets' retained source editors are unavailable for destination preparation.".into());
        };
        if pending.ticket != ticket
            || !pending.source_mount.matches(source)
            || pending.source_window == window.window_handle().window_id()
            || pending.source_popout == target_popout
            || pending.target_popout != target_popout
            || !transfer::source_host_current(self, pending, cx)
            || !destination.is_current()
            || !destination.matches(&self.mount)
            || self.host.window_id() != window.window_handle().window_id()
            || self.popout != target_popout
            || self.native != native
            || !self.rehosting
            || pending.destination_mount.is_some()
        {
            return Err("Snippets' exact source, destination, or transition changed during editor preparation.".into());
        }
        let source_controls = pending.source.clone();
        let destination_controls = transfer::controls(self)?;
        let prepared = transfer::prepare(&source_controls, &destination_controls, cx)?;
        let Some(pending) = self.pending_editor_transfer.as_mut() else {
            return Err("Snippets' editor transfer was superseded during destination preparation.".into());
        };
        pending.destination_mount = Some(destination.clone());
        pending.destination_window = Some(window.window_handle().window_id());
        pending.prepared = Some(prepared);
        Ok(())
    }

    pub(super) fn commit_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(ticket) = ticket else { return Ok(()); };
        if self.provisional_open.is_some() && (!target_popout
            || !self.provisional_transfer_current(source, destination, native, window, cx)) {
            return Err("The Snippets gesture source or destination changed before presentation.".into());
        }
        let destination_controls = transfer::controls(self)?;
        let Some(pending) = self.pending_editor_transfer.as_ref() else {
            return Err("Snippets' retained source editors are unavailable at host commit.".into());
        };
        if pending.ticket != ticket
            || !pending.source_mount.matches(source)
            || pending.source_popout == target_popout
            || pending.target_popout != target_popout
            || !transfer::source_host_current(self, pending, cx)
            || pending.source_window == window.window_handle().window_id()
            || pending.destination_window != Some(window.window_handle().window_id())
            || pending.destination_mount.as_ref().is_none_or(|expected| !expected.matches(destination))
            || !destination.is_current()
            || !destination.matches(&self.mount)
            || self.host.window_id() != window.window_handle().window_id()
            || self.popout != target_popout
            || self.native != native
            || !self.rehosting
            || window.has_active_dialog(cx)
            || !transfer::destination_host_current(self, window, cx)
        {
            return Err("Snippets' destination is not the exact active host for this editor transfer.".into());
        }
        let source_controls = pending.source.clone();
        let prepared = self
            .pending_editor_transfer
            .as_mut()
            .and_then(|pending| pending.prepared.take())
            .ok_or_else(|| "Snippets' editor pairs were not all prepared before host commit.".to_owned())?;
        let validated = transfer::validate(prepared, &source_controls, &destination_controls, cx)?;
        transfer::apply(validated, cx)?;
        if self.provisional_open.is_some() {
            if let Some(named) = self.pending_named.take() {
                if !self.install_named_current(named, window, cx) {
                    return Err("The named Snippet gesture could not open its editor.".into());
                }
            } else if self.gesture_open.is_none() {
                return Err("The Snippets gesture was superseded before presentation.".into());
            }
        }
        let Some(pending) = self.pending_editor_transfer.take() else {
            return Err("Snippets' editor transfer was superseded after validation.".into());
        };
        self.post_transition_focus = pending.focus;
        if self.provisional_open.is_some() {
            self.gesture_open = None;
            self.provisional_open = None;
        }
        self.recovery_focus_target = None;
        self.lost_source_recovery_failed = false;
        Ok(())
    }

    pub(super) fn restore_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(ticket) = ticket else { return Ok(()); };
        let (source_controls, authorized) = {
            let Some(pending) = self.pending_editor_transfer.as_ref() else {
                return Err("Snippets' retained source controls are unavailable for rollback.".into());
            };
            let authorized = transfer::rollback_authorized(
                pending.ticket == ticket,
                pending.source_mount.matches(source),
                transfer::source_host_current(self, pending, cx),
                pending.source_window == window.window_handle().window_id(),
                restored.is_current() && restored.matches(&self.mount),
                self.host.window_id() == window.window_handle().window_id(),
                self.popout == pending.source_popout,
            );
            (pending.source.clone(), authorized)
        };
        if !authorized {
            return Err("Snippets could not verify the exact original host for rollback.".into());
        }
        transfer::restore_controls(self, &source_controls, cx)?;
        let Some(pending) = self.pending_editor_transfer.take() else {
            return Err("Snippets' editor transfer was superseded during rollback.".into());
        };
        self.post_transition_focus = pending.focus;
        self.recovery_focus_target = None;
        self.lost_source_recovery_failed = false;
        self.feedback = Some("Snippets kept its original editing state because the new host was not accepted.".into());
        cx.notify();
        Ok(())
    }

    pub(super) fn recover_lost_source_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        source_host_lost: bool,
        source_native: Option<NativeWindow>,
        destination_native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let Some(ticket) = ticket else { return Ok(false); };
        let Some(pending) = self.pending_editor_transfer.as_ref() else { return Ok(false); };
        let source_is_gone = source_native
            .map(|native| !native_window_is_valid(native))
            .unwrap_or(!cfg!(windows));
        let root_current = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.root_window.is_some_and(|root_window| {
                root_window.window_id() == window.window_handle().window_id()
            }) && root.native_window == destination_native
                && root.snippets_popup.is_none()
                && root.snippets_view.as_ref().is_some_and(|view| {
                    view.entity_id() == cx.entity().entity_id()
                })
                && !root.restart_admission.is_fenced()
                && destination_native
                    .map(native_window_is_valid)
                    .unwrap_or(!cfg!(windows))
        });
        let authorized = transfer::lost_source_recovery_authorized(
            pending.ticket == ticket,
            pending.source_mount.matches(source),
            source_host_lost && source_is_gone,
            pending.source_native == source_native,
            pending.destination_window.is_none_or(|id| id == window.window_handle().window_id()),
            destination.is_current()
                && destination.matches(&self.mount)
                && !self.popout
                && self.native == destination_native
                && self.host.window_id() == window.window_handle().window_id()
                && root_current,
            self.rehosting && pending.source_popout && !pending.target_popout,
        );
        if !authorized { return Ok(false); }
        let destination_controls = transfer::controls(self)?;
        let recovery = transfer::prepare(&pending.source, &destination_controls, cx)
            .and_then(|prepared| {
                transfer::validate(prepared, &pending.source, &destination_controls, cx)
            })
            .and_then(|validated| transfer::apply(validated, cx));
        if let Err(error) = recovery {
            self.lost_source_recovery_failed = true;
            self.feedback = Some(format!(
                "Snippets kept its original editor state for retry: {error}"
            ));
            cx.notify();
            return Err(error);
        }
        let Some(pending) = self.pending_editor_transfer.take() else { return Ok(false); };
        self.post_transition_focus = None;
        self.recovery_focus_target = pending.focus;
        self.lost_source_recovery_failed = false;
        self.feedback = Some(
            "Snippets restored its retained editor state to the launcher after the original window closed.".into(),
        );
        cx.notify();
        Ok(true)
    }

    fn retry_lost_source_editor_transfer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_editor_transfer.as_ref() else { return; };
        let ticket = pending.ticket;
        let source = pending.source_mount.clone();
        let source_native = pending.source_native;
        let destination = self.mount.clone();
        let native = self.native;
        if matches!(
            self.recover_lost_source_editor_transfer(
                Some(ticket),
                &source,
                &destination,
                true,
                source_native,
                native,
                window,
                cx,
            ),
            Ok(true)
        ) {
            self.set_rehosting(false, cx);
            self.after_host(window, cx);
        }
    }

    pub(super) fn cancel_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
    ) {
        let Some(ticket) = ticket else { return; };
        let Some(pending) = self.pending_editor_transfer.as_ref() else { return; };
        if pending.ticket != ticket
            || !pending.source_mount.matches(source)
            || !source.is_current()
            || !source.matches(&self.mount)
        {
            return;
        }
        if let Some(pending) = self.pending_editor_transfer.take() {
            self.post_transition_focus = pending.focus;
        }
        self.lost_source_recovery_failed = false;
    }

    pub(super) fn busy(&self) -> bool { self.rehosting || self.loading || self.pending || self.preview_pending || self.removal.is_some() }
    fn draft_control_current(&self, issued: &utility_mount::MountReceipt, instance: u64) -> bool {
        draft_control_current(
            issued, &self.mount, instance, self.edit.as_ref().map(|edit| edit.instance),
            self.pending || self.preview_pending || self.preview_child.is_some(),
        )
    }
    pub(super) fn preview_values(&self, cx: &App) -> Option<Vec<String>> {
        self.preview_child.as_ref().and_then(|child| child.read(cx).restart_draft(cx))
    }
    pub(super) fn blocks_snippet_run(&self) -> bool { self.pending || self.edit.is_some() || self.removal.is_some() }
    fn clear_wait(&self, cx: &mut Context<Self>) {
        if self.busy() { return; }
        let _ = self.root.update(cx, |root, cx| {
            if root.restart_status.as_deref() == Some(SAVE_WAIT) {
                root.restart_status = None;
                cx.notify();
            }
        });
    }
    fn row_visible(&self, generation: u64, index: usize, cx: &App) -> bool {
        self.open && !self.loading && !self.pending && self.removal.is_none() && self.diagnostic.is_none() && self.generation == generation
            && self.rows.get(index).is_some_and(|entry| {
                snippets::snippet_matches_list_filter(entry, self.filter.read(cx).value().as_str(), &self.selected_tags)
            })
    }
    fn request_removal(&mut self, generation: u64, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.row_visible(generation, index, cx) || self.edit.is_some() || window.has_active_dialog(cx) || !window.is_window_active() { return; }
        if host::HostAuthority::capture(self, window, cx).is_none() { return; }
        let Some(entry) = self.rows.get(index).cloned() else { return; };
        self.instance = self.instance.wrapping_add(1);
        self.removal = Some(RemovalReview { snapshot: self.rows.clone(), generation, index, entry, instance: self.instance });
        self.filter.update(cx, |input, cx| input.set_readonly(true, cx));
        self.removal_cancel_focus.focus(window, cx);
        cx.notify();
    }
    fn confirm_removal(&mut self, instance: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.diagnostic.is_some() || window.has_active_dialog(cx) || !window.is_window_active() { return; }
        let Some(review) = &self.removal else { return; };
        let Some(candidate) = removal_candidate(review, &self.rows, self.generation, instance) else { return; };
        self.submit(review.snapshot.clone(), candidate, None, Mutation::Remove(instance), window, cx);
    }
    pub(super) fn restart_draft(&self, cx: &App) -> Option<RestartDraft> {
        self.edit.as_ref().map(|edit| RestartDraft {
            snapshot: edit.snapshot.as_ref().clone(), kind: edit.kind,
            alias: edit.alias.read(cx).value().to_string(),
            body: edit.body.as_ref().map(|body| body.read(cx).value().to_string()).unwrap_or_else(|| edit.body_private.clone()), tags: edit.tags.clone(),
            tag_input: edit.tag_input.read(cx).value().to_string(),
            hidden: edit.hidden, revealed: edit.revealed,
            prompt_for_fields: edit.prompt_for_fields, fields: edit.fields.iter().map(|field| field.current(cx)).collect(),
        })
    }

    fn begin_edit(&mut self, generation: u64, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.pending || self.diagnostic.is_some() || self.edit.is_some() || self.removal.is_some()
            || self.generation != generation || self.selected != Some((generation, index)) { return; }
        let Some(entry) = self.rows.get(index).cloned() else { return; };
        self.begin_draft(DraftKind::Existing(index), entry, window, cx);
    }
    fn begin_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.loading || self.pending || self.diagnostic.is_some() || self.edit.is_some() || self.removal.is_some() { return; }
        self.begin_draft(DraftKind::New, new_snippet(), window, cx);
    }
    fn begin_draft(&mut self, kind: DraftKind, entry: SnippetEntry, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        let alias = cx.new(|cx| InputState::new(window, cx).placeholder("Alias"));
        let tag_input = cx.new(|cx| InputState::new(window, cx).placeholder(tag_placeholder()));
        let body = (!entry.hide_contents).then(|| cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 14).placeholder("Snippet text")));
        alias.update(cx, |input, cx| input.set_value(entry.alias.clone(), window, cx));
        let alias_initial_display = alias.read(cx).value().to_string();
        if let Some(body) = &body { body.update(cx, |input, cx| input.set_value(entry.text.clone(), window, cx)); }
        self.instance = self.instance.wrapping_add(1);
        let body_sub = body.as_ref().map(|body| cx.subscribe(body, |view: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { view.feedback = None; view.jump.invalidate(); cx.notify(); }
        }));
        let input_subs = subscribe_draft_inputs(&alias, &tag_input, cx);
        let fields = entry.fields.iter().cloned().map(|definition| AuthorField { definition, label: None,
            label_initial_display: String::new(), default_value: None }).collect();
        self.edit = Some(EditDraft { snapshot: self.rows.clone(), generation, kind, instance: self.instance,
            alias: alias.clone(), alias_initial_display, body, body_private: entry.text.clone(), tags: entry.tags.clone(), tag_input, hidden: entry.hide_contents, revealed: !entry.hide_contents,
            prompt_for_fields: entry.prompt_for_fields, fields, _input_subs: input_subs, body_sub });
        self.feedback = None;
        alias.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn set_revealed(&mut self, instance: u64, revealed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.as_mut().filter(|edit| edit.instance == instance) else { return; };
        if revealed == edit.revealed { return; }
        if revealed {
            let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 14).placeholder("Snippet text"));
            body.update(cx, |input, cx| input.set_value(edit.body_private.clone(), window, cx));
            edit.body = Some(body);
            edit.body_sub = edit.body.as_ref().map(|body| cx.subscribe(body, |view: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { view.feedback = None; view.jump.invalidate(); cx.notify(); }
            }));
        } else if let Some(body) = edit.body.take() {
            if body.focus_handle(cx).is_focused(window) { self.focus.focus(window, cx); }
            edit.body_private = body.read(cx).value().to_string();
            edit.body_sub = None;
            for field in &mut edit.fields { field.detach(cx); }
        }
        edit.revealed = revealed;
        cx.notify();
    }

    fn discover_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<Vec<String>, String> {
        if self.pending || self.preview_pending || self.preview_child.is_some() { return Ok(Vec::new()); }
        let Some(edit) = self.edit.as_mut() else { return Ok(Vec::new()); };
        if !edit.revealed || !edit.prompt_for_fields { return Ok(Vec::new()); }
        let text = edit.body.as_ref().map(|body| body.read(cx).value().to_string()).unwrap_or_else(|| edit.body_private.clone());
        let definitions: Vec<_> = edit.fields.iter().map(|field| field.current(cx)).collect();
        let discovery = discover_template(&text, &definitions)?;
        for definition in discovery.fields {
            if !edit.fields.iter().any(|field| field.definition.name == definition.name) {
                edit.fields.push(AuthorField { definition, label: None, label_initial_display: String::new(), default_value: None });
            }
        }
        for field in &mut edit.fields {
            if discovery.keys.contains(&field.definition.name) { field.attach(window, cx); }
        }
        Ok(discovery.keys)
    }

    fn editor_candidate(&self, instance: u64, cx: &App) -> Result<(Arc<Vec<SnippetEntry>>, Vec<SnippetEntry>, Option<usize>, String), String> {
        let edit = self.edit.as_ref().ok_or("The editor is no longer available.")?;
        if !edit_is_current(edit, self.generation, &self.rows, instance) { return Err("The saved list changed.".into()); }
        let original = match edit.kind {
            DraftKind::Existing(index) => edit.snapshot.get(index).cloned().ok_or("The edited snippet no longer exists.")?,
            DraftKind::New => new_snippet(),
        };
        let alias = edited_alias(&original.alias, &edit.alias_initial_display, edit.alias.read(cx).value().as_str());
        if alias.trim().is_empty() { return Err("An alias is required.".into()); }
        let tags = snippets::normalize_snippet_tags(edit.tags.clone()).map_err(str::to_owned)?;
        let text = edit.body.as_ref().map(|body| body.read(cx).value().to_string()).unwrap_or_else(|| edit.body_private.clone());
        validate_body(edit.prompt_for_fields, &text)?;
        let mut draft = original;
        draft.prompt_for_fields = edit.prompt_for_fields;
        draft.fields = edit.fields.iter().map(|field| field.current(cx)).collect();
        let mut candidate = snippets::prepare_snippet_draft(&draft, &text).map_err(|_| "The prompted snippet template is invalid.".to_owned())?;
        candidate.alias = alias.clone();
        candidate.tags = tags;
        candidate.hide_contents = edit.hidden;
        let mut rows = edit.snapshot.as_ref().clone();
        let index = match edit.kind {
            DraftKind::Existing(index) => { rows[index] = candidate; Some(index) }
            DraftKind::New => { rows.push(candidate); None }
        };
        snippets::snapshot_edit_decision(&edit.snapshot, &edit.snapshot, &rows, Some((index, &alias)))
            .map_err(|_| "An entry with this exact alias already exists.".to_owned())?;
        Ok((edit.snapshot.clone(), rows, index, alias))
    }

    fn set_editor_readonly(&mut self, readonly: bool, cx: &mut Context<Self>) {
        if let Some(edit) = &self.edit {
            for input in [&edit.alias, &edit.tag_input] { input.update(cx, |input, cx| input.set_readonly(readonly, cx)); }
            if let Some(body) = &edit.body { body.update(cx, |input, cx| input.set_readonly(readonly, cx)); }
            for field in &edit.fields {
                if let Some(label) = &field.label { label.update(cx, |input, cx| input.set_readonly(readonly, cx)); }
                if let Some(default) = &field.default_value { default.update(cx, |input, cx| input.set_readonly(readonly, cx)); }
            }
        }
    }

    pub(super) fn preview_jump_child(&self, window: &Window) -> Option<Entity<super::snippet_fill::SnippetFill>> {
        if self.rehosting || self.preview_pending || self.admission.is_fenced()
            || !self.is_mounted_in(window.window_handle().window_id(), self.popout) { return None; }
        self.preview_child.clone()
    }

    pub(super) fn preview_jump_current(&self, receipt: &PreviewLifecycleReceipt, child: EntityId, window: &Window) -> bool {
        self.preview_jump_child(window).is_some() && self.preview_owner_current(receipt, child, window)
    }

    fn preview_owner_current(&self, receipt: &PreviewLifecycleReceipt, child: EntityId, window: &Window) -> bool {
        preview_lifecycle_is_current(
            &receipt.parent_mount,
            &self.mount,
            self.preview_child.is_some() && !self.preview_pending,
            receipt.editor_instance,
            self.edit.as_ref().map(|edit| edit.instance),
            receipt.host,
            self.host.window_id(),
            window.window_handle().window_id(),
            receipt.sequence,
            self.preview_lifecycle,
        )
            && preview_child_is_current(self.preview_child.as_ref().map(|current| current.entity_id()), child)
    }

    pub(super) fn return_from_preview(&mut self, receipt: &PreviewLifecycleReceipt, child: EntityId,
        focus: Option<FocusHandle>, owns: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.preview_owner_current(receipt, child, window) { return; }
        self.preview_child = None;
        self.set_editor_readonly(false, cx);
        if owns && window.is_window_active() && !window.has_active_dialog(cx)
            && host::HostAuthority::capture(self, window, cx).is_some() {
            let _ = focus;
            let preview_focus = self.preview_focus.clone();
            preview_focus.focus(window, cx);
            if let Some(offset) = self.preview_scroll_offset.clone() {
                let weak = cx.entity().downgrade();
                let receipt = receipt.clone();
                window.defer(cx, move |window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if !preview_lifecycle_is_current(
                            &receipt.parent_mount,
                            &view.mount,
                            view.open,
                            receipt.editor_instance,
                            view.edit.as_ref().map(|edit| edit.instance),
                            receipt.host,
                            view.host.window_id(),
                            window.window_handle().window_id(),
                            receipt.sequence,
                            view.preview_lifecycle,
                        ) {
                            return;
                        }
                        let can_restore = view.preview_child.is_none()
                            && !view.preview_pending
                            && window.is_window_active()
                            && !window.has_active_dialog(cx)
                            && preview_focus.is_focused(window)
                            && host::HostAuthority::capture(view, window, cx).is_some();
                        if can_restore {
                            view.active_outer_scroll().set_offset(offset);
                            cx.notify();
                        }
                        view.preview_scroll_offset = None;
                    });
                });
            }
        } else {
            self.preview_scroll_offset = None;
        }
        cx.notify();
    }

    fn start_preview(&mut self, instance: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.preview_pending || self.preview_child.is_some() || self.loading || self.diagnostic.is_some()
            || !self.open || !self.mount.is_current() || !window.is_window_active() || window.has_active_dialog(cx)
            || !(self.focus.is_focused(window) || self.focus.contains_focused(window, cx) || self.preview_focus.is_focused(window))
            || !self.edit.as_ref().is_some_and(|edit| edit.instance == instance && edit.revealed) { return; }
        let (_, rows, index, _) = match self.editor_candidate(instance, cx) {
            Ok(candidate) => candidate,
            Err(error) => { self.feedback = Some(error); cx.notify(); return; }
        };
        let index = index.unwrap_or(rows.len() - 1);
        let definition = match multi_launcher::snippet_prompt::prepare(&rows[index]) {
            Ok(multi_launcher::snippet_prompt::PreparedInvocation::Automatic(definition)
                | multi_launcher::snippet_prompt::PreparedInvocation::Prompted(definition)) => definition,
            Ok(multi_launcher::snippet_prompt::PreparedInvocation::Plain(_)) => {
                self.feedback = Some("Add a prompt field or automatic value to preview.".into()); cx.notify(); return;
            }
            Err(_) => {
                self.feedback = Some("The snippet template contains an invalid automatic value.".into()); cx.notify(); return;
            }
        };
        let Some(mounted) = host::HostAuthority::capture(self, window, cx) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let root_state = root.read(cx);
        let native = mounted.native;
        let host = mounted.host;
        let focus = window.focused(cx);
        if (!self.popout && !root_state.external_owner_is_current(focus.as_ref(), window, cx))
            || root_state.snippet_fill.as_ref().is_some_and(|view| view.read(cx).open) { return; }
        let Some(permit) = root_state.restart_admission.admit() else { return; };
        let admission = root_state.restart_admission.clone();
        let visibility = root_state.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let origin = visibility.snippet_origin.lock().ok().and_then(|origin| origin.as_ref().filter(|(issued, _)| *issued == revision).map(|(_, origin)| origin.clone()));
        let timestamp = chrono::Local::now().fixed_offset();
        let receipt = self.mount.clone();
        let worker_receipt = receipt.clone();
        self.preview_scroll_offset = None;
        self.preview_lifecycle = self.preview_lifecycle.wrapping_add(1).max(1);
        let preview_receipt = PreviewLifecycleReceipt {
            parent_mount: receipt.clone(),
            editor_instance: instance,
            host: host.window_id(),
            sequence: self.preview_lifecycle,
        };
        let Some(origin_focus) = focus.as_ref() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let focus_lease = lease.clone();
        self.preview_focus_guard = Some(cx.on_blur(origin_focus, window, move |_, _, _| focus_lease.store(false, Ordering::Release)));
        if !self.popout { root.update(cx, |root, _| root.external_launch.set_snippet_preview_lease(lease.clone())); }
        let active_lease = lease.clone();
        self.preview_activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { active_lease.store(false, Ordering::Release); }
        }));
        let worker_lease = lease.clone();
        let worker_host = mounted.clone();
        let ack_host = mounted.clone();
        self.preview_pending = true;
        self.set_editor_readonly(true, cx);
        self.feedback = None;
        let task = cx.background_executor().spawn(async move {
            let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || worker_lease.load(Ordering::Acquire) && worker_receipt.is_current() && !admission.is_fenced()
                && worker_host.current());
            if !current() { return None; }
            let context = definition.has_system_variables().then(|| multi_launcher::snippet_prompt::capture_protected_context_guarded(
                timestamp, definition.uses_clipboard(), definition.uses_window_title(), current.clone(), || origin)).flatten();
            if !current() { return None; }
            definition.begin(context).ok()
        });
        cx.spawn(async move |parent, cx| {
            let _permit = permit;
            let session = task.await;
            let view_entity = parent.upgrade()?;
            let fallback_receipt = receipt.clone();
            let fallback_preview_receipt = preview_receipt.clone();
            let ack_lease = lease.clone();
            let result = update_kit_window_content(host, &view_entity, cx, |view, window, cx| {
                if !view.preview_pending
                    || !preview_lifecycle_is_current(
                        &preview_receipt.parent_mount,
                        &view.mount,
                        view.open,
                        preview_receipt.editor_instance,
                        view.edit.as_ref().map(|edit| edit.instance),
                        preview_receipt.host,
                        view.host.window_id(),
                        window.window_handle().window_id(),
                        preview_receipt.sequence,
                        view.preview_lifecycle,
                    )
                { return; }
                view.preview_pending = false;
                view.preview_focus_guard = None;
                view.preview_activation_guard = None;
                let Some(root) = view.root.upgrade() else { return; };
                root.update(cx, |root, _| root.external_launch.clear_snippet_preview_lease(&ack_lease));
                let valid = ack_lease.load(Ordering::Acquire) && window.is_window_active() && !window.has_active_dialog(cx)
                    && current_foreground_identity() == Some(native.identity)
                    && ack_host.current_for(view, window, cx)
                    && (view.popout || root.read(cx).external_owner_is_current(focus.as_ref(), window, cx))
                    && focus.as_ref() == window.focused(cx).as_ref()
                    && !root.read(cx).restart_admission.is_fenced();
                if !valid { view.set_editor_readonly(false, cx); view.clear_wait(cx); cx.notify(); return; }
                let Some(session) = session else { view.set_editor_readonly(false, cx); view.clear_wait(cx); view.feedback = Some("Could not prepare the preview.".into()); cx.notify(); return; };
                if root.read(cx).snippet_fill.as_ref().is_some_and(|child| child.read(cx).open) {
                    view.set_editor_readonly(false, cx); view.clear_wait(cx);
                    view.feedback = Some("Close the active Snippet Fill before previewing.".into()); cx.notify(); return;
                }
                let parent = cx.entity().downgrade();
                let root_weak = view.root.clone();
                if view.preview_scroll_offset.is_none() {
                    view.preview_scroll_offset = Some(view.active_outer_scroll().offset());
                }
                let child = cx.new(|cx| super::snippet_fill::SnippetFill::preview(session, parent, preview_receipt.clone(),
                    root_weak, focus, window, cx));
                child.update(cx, |child, cx| child.focus_initial(window, cx));
                view.preview_child = Some(child);
                view.active_outer_scroll().set_offset(point(px(0.0), px(0.0)));
                view.clear_wait(cx);
                cx.notify();
            });
            if result.is_err() {
                let _ = view_entity.update(cx, |view, cx| {
                    if view.preview_pending
                        && fallback_receipt.is_current()
                        && fallback_receipt.matches(&view.mount)
                        && preview_lifecycle_is_current(
                            &fallback_preview_receipt.parent_mount,
                            &view.mount,
                            view.open,
                            fallback_preview_receipt.editor_instance,
                            view.edit.as_ref().map(|edit| edit.instance),
                            fallback_preview_receipt.host,
                            view.host.window_id(),
                            fallback_preview_receipt.host,
                            fallback_preview_receipt.sequence,
                            view.preview_lifecycle,
                        )
                    {
                        view.preview_pending = false;
                        view.preview_focus_guard = None;
                        view.preview_activation_guard = None;
                        view.set_editor_readonly(false, cx);
                        if let Some(root) = view.root.upgrade() { root.update(cx, |root, _| root.external_launch.clear_snippet_preview_lease(&lease)); }
                        view.clear_wait(cx);
                        view.feedback = Some("Could not open the preview.".into());
                        cx.notify();
                    }
                });
            }
            Some(())
        }).detach();
        cx.notify();
    }

    fn save(&mut self, instance: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.preview_pending || self.preview_child.is_some() || self.loading || self.diagnostic.is_some() || !window.is_window_active()
            || window.has_active_dialog(cx) || !self.mount.is_current() { return; }
        let (expected, rows, index, alias) = match self.editor_candidate(instance, cx) {
            Ok(candidate) => candidate,
            Err(error) => { self.feedback = Some(error); cx.notify(); return; }
        };
        self.submit(expected, rows, Some((index, alias)), Mutation::Save(instance), window, cx);
    }

    fn submit(&mut self, expected: Arc<Vec<SnippetEntry>>, rows: Vec<SnippetEntry>,
        alias: Option<(Option<usize>, String)>, mutation: Mutation, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.loading || !self.open || !window.is_window_active() || window.has_active_dialog(cx) || !self.mount.is_current() { return; }
        let Some(mounted) = host::HostAuthority::capture(self, window, cx) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        let native = mounted.native;
        let Some(permit) = root.restart_admission.admit() else { return; };
        let admission = root.restart_admission.clone();
        let worker_host = mounted.clone();
        let ack_host = mounted.clone();
        let authority = self.authority.clone();
        let ack_authority = authority.clone();
        let epoch = authority.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let receipt = self.mount.clone();
        let worker_receipt = receipt.clone();
        let path = self.path.clone();
        let host = self.host;
        self.set_editor_readonly(true, cx);
        self.focus.focus(window, cx);
        self.pending = true;
        self.feedback = None;
        let task = cx.background_executor().spawn(async move {
            snippets::update_snapshot_checked(path, &expected, rows, alias.as_ref().map(|(index, alias)| (*index, alias.as_str())), || {
                worker_receipt.is_current() && authority.load(Ordering::Acquire) == epoch
                    && !admission.is_fenced() && worker_host.current()
            })
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else { return; };
            let update = update_kit_window_content(host, &view, cx, |view, window, cx| {
                let exact = view.pending && ack_authority.load(Ordering::Acquire) == epoch
                    && view.open && receipt.is_current() && receipt.matches(&view.mount)
                    && match mutation {
                        Mutation::Save(instance) => view.edit.as_ref().is_some_and(|edit| edit.instance == instance),
                        Mutation::Remove(instance) => view.removal.as_ref().is_some_and(|review| review.instance == instance),
                    };
                if !exact { cx.notify(); return; }
                let owns_focus = view.focus.is_focused(window) || view.focus.contains_focused(window, cx);
                if mutation.saved_notice(result.as_ref().ok(), owns_focus && window.is_window_active()
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && ack_host.current_for(view, window, cx))
                {
                    let _ = view.root.update(cx, |root, cx| root.snippet_saved_notification(window, cx));
                }
                view.pending = false;
                match result {
                    Ok(snippets::CheckedSnapshotUpdate::Saved(rows) | snippets::CheckedSnapshotUpdate::Unchanged(rows)) => {
                        view.rows = Arc::new(rows); view.generation = view.generation.wrapping_add(1);
                        view.selected = None; view.edit = None; view.removal = None;
                        view.filter.update(cx, |input, cx| input.set_readonly(false, cx));
                        view.feedback = matches!(mutation, Mutation::Remove(_)).then(|| "Snippet removed.".into());
                        if window.is_window_active() && current_foreground_identity() == Some(native.identity)
                            && view.focus.is_focused(window) { view.filter.focus_handle(cx).focus(window, cx); }
                    }
                    Ok(snippets::CheckedSnapshotUpdate::Rejected(snippets::SnapshotRejection::DuplicateAlias)) => view.feedback = Some("An entry with this exact alias already exists.".into()),
                    Ok(snippets::CheckedSnapshotUpdate::Rejected(_) | snippets::CheckedSnapshotUpdate::DiskChanged) => {
                        view.diagnostic = Some("Snippets changed on disk. Reload before editing.".into());
                        if matches!(mutation, Mutation::Remove(_)) {
                            view.removal = None;
                            view.filter.update(cx, |input, cx| input.set_readonly(false, cx));
                        }
                        view.feedback = Some("Snippets changed on disk. Reload before editing.".into());
                    }
                    Ok(snippets::CheckedSnapshotUpdate::Superseded) => view.feedback = Some("Save was superseded. Draft retained.".into()),
                    Err(error) => {
                        if matches!(error.downcast_ref::<multi_launcher::common::persistence::PersistenceError>(),
                            Some(multi_launcher::common::persistence::PersistenceError::Read { .. } | multi_launcher::common::persistence::PersistenceError::MalformedJson { .. }))
                        {
                            view.diagnostic = Some("Could not load snippets. Existing entries are shown read-only.".into());
                            if matches!(mutation, Mutation::Remove(_)) {
                                view.removal = None;
                                view.filter.update(cx, |input, cx| input.set_readonly(false, cx));
                            }
                        }
                        view.feedback = Some("Could not save snippet. Draft retained.".into());
                    }
                }
                view.set_editor_readonly(false, cx);
                if view.removal.is_some() && owns_focus && window.is_window_active()
                    && !window.has_active_dialog(cx) && current_foreground_identity() == Some(native.identity)
                    && ack_host.current_for(view, window, cx)
                {
                    view.removal_cancel_focus.focus(window, cx);
                }
                view.clear_wait(cx);
                cx.notify();
            });
            if update.is_err() { let _ = view.update(cx, |view, cx| {
                let exact = view.pending && ack_authority.load(Ordering::Acquire) == epoch
                    && view.open && receipt.is_current() && receipt.matches(&view.mount)
                    && match mutation {
                        Mutation::Save(instance) => view.edit.as_ref().is_some_and(|edit| edit.instance == instance),
                        Mutation::Remove(instance) => view.removal.as_ref().is_some_and(|review| review.instance == instance),
                    };
                if !exact { return; }
                view.pending = false; view.feedback = Some("Save result could not be delivered.".into());
                view.set_editor_readonly(false, cx);
                view.clear_wait(cx); cx.notify(); }); }
        }).detach();
        cx.notify();
    }
}

pub(super) fn attached_frame(
    root: WeakEntity<RootWindow>,
    view: Entity<SnippetsView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> AnyElement {
    AttachedFrame { root, view, key, mount, metrics, palette }.into_any_element()
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<SnippetsView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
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
        let Self { ref view, ref key, ref mount, metrics, palette, .. } = self;
        if !root.floating_workspace_mount_is_current(*key, *mount, cx) {
            return None;
        }
        let window_key = *key;
        let mount_identity = *mount;
        let available = root
            .root_body_viewport
            .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
        let fitted = root.floating_workspace.fitted_rect(
            *key,
            root.floating_workspace.preferred_size(
                *key,
                FLOATING_DEFAULT_SIZE,
            ),
            available,
        )?;
        let resize_focus = view.read(cx).floating_resize_focus_handle();
        let body_scroll = view.read(cx).outer_scroll.clone();
        let Some(title_capture) = root.floating_workspace.reserve_capture(
            window_key,
            mount_identity,
            floating_workspace::PointerKind::Move,
        ) else {
            return None;
        };
        let title_payload = FloatingWorkspacePointerPayload {
            capture: title_capture,
            resize: None,
            geometry: fitted,
        };
        let title_mouse_down = title_payload.clone();
        let title_drag = title_payload;
        let Some(resize_capture) = root.floating_workspace.reserve_capture(
            window_key,
            mount_identity,
            floating_workspace::PointerKind::Resize,
        ) else {
            return None;
        };
        let resize_payload = FloatingWorkspacePointerPayload {
            capture: resize_capture,
            resize: None,
            geometry: fitted,
        };
        let resize_mouse_down = resize_payload.clone();
        let resize_drag = resize_payload;
        let title_bar = div()
            .id("snippets-floating-titlebar")
            .role(Role::Group)
            .aria_label("Snippets title bar")
            .flex()
            .flex_shrink_0()
            .items_center()
            .w_full()
            .h(px(36.0))
            .px(px(metrics.panel_padding))
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.primary_text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.begin_floating_workspace_pointer_capture(
                        &title_mouse_down,
                        event.position,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
            .child(Label::new("Snippets").text_size(px(metrics.heading_text_size)));
        let resize_handle = div()
            .id("snippets-floating-resize-handle")
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(26.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Snippets window")
            .key_context("SnippetsWindow")
            .track_focus(&resize_focus)
            .tab_index(0)
            .bg(appearance::to_hsla(palette.panel_surface))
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
            .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        window_key,
                        mount_identity,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
        let focused = view.read(cx).contains_focus(window, cx)
            || resize_focus.is_focused(window);
        Some(
            floating_workspace::floating_frame(
                SharedString::from("snippets-floating-frame"),
                "Snippets floating window",
                fitted,
                appearance::to_hsla(palette.panel_surface),
                appearance::to_hsla(if focused {
                    palette.focus
                } else {
                    palette.control_border
                }),
                metrics.corner_radius,
                title_bar,
                div()
                    .id("snippets-floating-content")
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("snippets-floating-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .overflow_y_scroll()
                            .track_scroll(&body_scroll)
                            .child(view.clone()),
                    )
                    .child(resize_handle),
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
                    root.raise_floating_utility_preserving_child_focus(
                        window_key,
                        mount_identity,
                        window,
                        cx,
                    );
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
            .into_any_element(),
        )
    }
}

impl Render for SnippetsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.rehosting
            && self.pending_named.is_none()
            && self.cold_origin.is_none()
            && self.post_transition_focus.is_some()
            && window.is_window_active()
            && host::HostAuthority::capture(self, window, cx).is_some()
        {
            if let Some(target) = self.post_transition_focus.clone()
                && transfer::focus_target(self, &target, window, cx)
            {
                self.post_transition_focus = None;
            }
        }
        if self.rehosting && self.lost_source_recovery_failed {
            let receipt = self.mount.clone();
            return div()
                .id("snippets-recovery")
                .track_focus(&self.focus)
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .child(Label::new(self.feedback.clone().unwrap_or_else(|| {
                    "Snippets kept its editor state while waiting to restore the launcher host.".into()
                })))
                .child(Button::new("snippets-retry-editor-transfer")
                    .label("Retry restoring editor state")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if receipt.is_current() && receipt.matches(&view.mount) {
                            view.retry_lost_source_editor_transfer(window, cx);
                        }
                    })));
        }
        if self.rehosting { return div().id("snippets-rehosting").track_focus(&self.focus).child(Label::new("Moving Snippets…")); }
        let mount = self.mount.clone();
        let key_mount = mount.clone();
        if self.edit.is_none() && self.removal.is_none() && !self.loading {
            self.selected = matching_selection(self.selected, self.generation, &self.rows,
                self.filter.read(cx).value().as_str(), &self.selected_tags);
        }
        self.begin_jump(window, cx);
        let mut panel = div().id("snippets-browser").key_context("SnippetsWindow").track_focus(&self.focus)
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if key_mount.is_current() && key_mount.matches(&view.mount)
                    && event.is_held && event.keystroke.modifiers == Modifiers::default()
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                    && (view.save_focus.is_focused(window) || view.removal_cancel_focus.is_focused(window)
                        || view.removal_confirm_focus.is_focused(window) || view.removal_focus.is_focused(window))
                { window.prevent_default(); cx.stop_propagation(); }
                if key_mount.is_current() && key_mount.matches(&view.mount) && view.removal.is_some()
                    && (view.removal_focus.is_focused(window) || view.removal_focus.contains_focused(window, cx))
                    && event.keystroke.modifiers == Modifiers::default() && event.keystroke.key == "escape"
                {
                    window.prevent_default(); cx.stop_propagation();
                    if !event.is_held && !view.pending {
                        view.removal = None;
                        view.filter.update(cx, |input, cx| input.set_readonly(false, cx));
                        view.filter.focus_handle(cx).focus(window, cx);
                        view.clear_wait(cx);
                        cx.notify();
                    }
                }
            }))
            .w_full().flex().flex_col().gap_2().p_3();
        let rehost = mount.clone();
        panel = panel.child(div().flex().child(self.jump.button("rehost", true, None, Button::new("snippets-rehost").label(if self.popout { "Dock" } else { "Pop Out" })
            .disabled(self.rehosting || self.busy())
            .on_click(cx.listener(move |view, _, window, cx| {
                if rehost.is_current() && rehost.matches(&view.mount) { view.request_rehost(!view.popout, window, cx); }
            })), cx)));
        if let Some(error) = &self.presentation_error { panel = panel.child(Label::new(error.clone())); }
        if let Some(error) = &self.geometry_error { panel = panel.child(Label::new(error.clone())); }
        if let Some(child) = &self.preview_child {
            return div()
                .id("snippets-preview-parent")
                .flex()
                .flex_col()
                .size_full()
                .min_h_0()
                .min_w_0()
                .child(child.clone());
        }
        if self.preview_pending {
            panel = panel.child(Label::new("Wait for Snippet Preview to finish opening before changing windows."));
        } else if self.loading {
            panel = panel.child(Label::new("Wait for Snippets to finish loading before changing windows."));
        } else if self.pending {
            panel = panel.child(Label::new("Wait for the Snippet save to finish before changing windows."));
        } else if self.removal.is_some() {
            panel = panel.child(Label::new("Finish or cancel the Snippet removal review before changing windows."));
        }
        if self.edit.is_none() {
            let clear = mount.clone();
            let tags = tag_choices(&self.rows, &self.selected_tags, &[]);
            let has_filters = !self.filter.read(cx).value().is_empty() || !self.selected_tags.is_empty();
            panel = panel.child(Label::new("Saved snippets")).child(
                div().flex().items_center().gap_2()
                    .child(Label::new("Filter"))
                    .child(div().flex_1().min_w_0().child(self.jump.input("filter", self.filter.focus_handle(cx), Input::new(&self.filter).aria_label("Filter snippets"), cx)))
                    .child(self.jump.button("clear-filter", has_filters, None, Button::new("snippet-clear-filter").label("Clear Filters").disabled(!has_filters || self.removal.is_some() || self.pending)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if clear.is_current() && clear.matches(&view.mount) && view.open && view.removal.is_none() && !view.pending {
                                view.selected_tags.clear();
                                view.filter.update(cx, |input, cx| input.set_value("", window, cx));
                                cx.notify();
                            }
                        })), cx))
            );
            let mut tag_row = div().flex().flex_wrap().gap_2();
            if !tags.is_empty() { tag_row = tag_row.child(Label::new("Tags")); }
            for (index, tag) in tags.into_iter().enumerate() {
                let selected = self.selected_tags.iter().any(|value| value.to_lowercase() == tag.to_lowercase());
                let receipt = mount.clone();
                tag_row = tag_row.child(self.jump.button(&format!("filter-tag-{index}"), true, None, Button::new(SharedString::from(format!("snippet-filter-tag-{index}")))
                    .label(tag.clone()).selected(selected).on_click(cx.listener(move |view, _, _, cx| {
                        if !receipt.is_current() || !receipt.matches(&view.mount) || !view.open || view.removal.is_some() || view.pending || view.preview_pending || view.preview_child.is_some() { return; }
                        if view.selected_tags.iter().any(|value| value.to_lowercase() == tag.to_lowercase()) { view.selected_tags.retain(|value| value.to_lowercase() != tag.to_lowercase()); }
                        else { view.selected_tags.push(tag.clone()); }
                        cx.notify();
                    })), cx));
            }
            panel = panel.child(tag_row);
        }
        if let Some(message) = &self.diagnostic { panel = panel.child(Label::new(message.clone())); }
        if let Some(message) = &self.feedback { panel = panel.child(Label::new(message.clone())); }
        if self.loading { panel = panel.child(Label::new("Loading snippets…")); }
        if let Some(review) = &self.removal {
            let instance = review.instance;
            let confirm = mount.clone();
            let cancel = mount.clone();
            panel = panel.child(div().track_focus(&self.removal_focus).flex().flex_col().gap_2()
                .child(Label::new(format!("Remove snippet {}?", review.entry.alias)))
                .child(Label::new(snippets::snippet_preview_text(&review.entry)))
                .child(div().flex().gap_2()
                    .child(self.jump.button("remove-confirm", self.diagnostic.is_none(), Some(&self.removal_confirm_focus), Button::new("snippet-remove-confirm").label("Remove").disabled(self.pending)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if confirm.is_current() && confirm.matches(&view.mount) { view.confirm_removal(instance, window, cx); }
                        })), cx))
                    .child(self.jump.button("remove-cancel", true, Some(&self.removal_cancel_focus), Button::new("snippet-remove-cancel").label("Cancel").disabled(self.pending)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if cancel.is_current() && cancel.matches(&view.mount) && !view.pending
                                && view.removal.as_ref().is_some_and(|review| review.instance == instance)
                                && !window.has_active_dialog(cx) {
                                view.removal = None;
                                view.filter.update(cx, |input, cx| input.set_readonly(false, cx));
                                view.filter.focus_handle(cx).focus(window, cx);
                                view.clear_wait(cx);
                                cx.notify();
                            }
                        })), cx))));
        } else {
            panel = panel.child(SnippetsBody { view: cx.entity(), mount: mount.clone() });
        }
        if self.edit.is_some() {
            return panel.children(self.jump.publisher(self.active_outer_scroll(), cx));
        }
        let reload = mount.clone();
        let close = mount;
        panel.child(div().flex().gap_2()
            .child(self.jump.button("reload", true, None, Button::new("snippet-reload").label("Reload").disabled(self.loading || self.edit.is_some() || self.removal.is_some() || self.pending)
                .on_click(cx.listener(move |view, _, _, cx| { if reload.is_current() && reload.matches(&view.mount) { view.refresh(cx); } })), cx))
            .child(self.jump.button("close", true, None, Button::new("snippet-close").label("Close").disabled(self.pending || self.removal.is_some())
                .on_click(cx.listener(move |view, _, window, cx| { if close.is_current() && close.matches(&view.mount) { view.close(window, cx); } })), cx)))
            .children(self.jump.publisher(self.active_outer_scroll(), cx))
    }
}

#[derive(IntoElement)]
struct SnippetsBody {
    view: Entity<SnippetsView>,
    mount: utility_mount::MountReceipt,
}

impl RenderOnce for SnippetsBody {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.view.update(app, |view, cx| {
            let panel = div().id("snippets-body").flex().flex_col().gap_2();
            if !self.mount.is_current() || !self.mount.matches(&view.mount) || !view.open {
                return panel;
            }
            let discovered = view.discover_fields(window, cx);
            if let Some(edit) = &view.edit {
                view.render_editor(panel, edit, &self.mount, discovered, cx)
            } else {
                view.render_list(panel, &self.mount, cx)
            }
        })
    }
}

#[derive(IntoElement)]
struct SnippetPromptFields {
    view: Entity<SnippetsView>,
    mount: utility_mount::MountReceipt,
    instance: u64,
    discovered: Vec<String>,
}

impl RenderOnce for SnippetPromptFields {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.view.update(app, |view, cx| {
            if self.mount.is_current()
                && self.mount.matches(&view.mount)
                && let Some(edit) = view.edit.as_ref().filter(|edit| edit.instance == self.instance)
            {
                view.render_prompt_fields(edit, &self.mount, &self.discovered, cx)
            } else {
                div()
            }
        })
    }
}

impl SnippetsView {
    fn add_tag(&mut self, instance: u64, mount: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !mount.is_current() || !mount.matches(&self.mount) || self.pending || self.preview_pending || self.preview_child.is_some() { return; }
        let Some(edit) = self.edit.as_mut().filter(|edit| edit.instance == instance) else { return; };
        let value = edit.tag_input.read(cx).value().to_string();
        match add_normalized_tag(&mut edit.tags, &value) {
            Ok(()) => { edit.tag_input.update(cx, |input, cx| input.set_value("", window, cx)); self.feedback = None; }
            Err(message) => self.feedback = Some(message.into()),
        }
        cx.notify();
    }

    #[inline(never)]
    fn render_editor(
        &self,
        mut panel: Stateful<Div>,
        edit: &EditDraft,
        mount: &utility_mount::MountReceipt,
        discovered: Result<Vec<String>, String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let instance = edit.instance;
        let revealed = edit.revealed;
        let hidden = edit.hidden;
        let reveal_mount = mount.clone();
        let edit_mount = mount.clone();
        let cancel_mount = mount.clone();
        let add_tag_mount = mount.clone();
        let tag_key_mount = mount.clone();
        let tag_input = edit.tag_input.clone();
        panel = panel.child(Label::new(if edit.kind == DraftKind::New { "New snippet" } else { "Edit snippet" }))
            .child(div().text_sm().whitespace_normal().child("Aliases are matched exactly, including case and surrounding spaces."))
            .child(Label::new("Alias"))
            .child(self.jump.input("alias", edit.alias.focus_handle(cx), Input::new(&edit.alias).aria_label("Snippet alias"), cx));
        let owner = cx.weak_entity();
        panel = panel.child(self.jump.checkbox("hide-contents", editor_checkbox(
            "snippet-hide-contents".into(), "Hide contents", hidden, cx,
        ).disabled(self.pending || self.preview_pending).on_change(move |state, _, window, app| {
            let _ = owner.update(app, |view, cx| {
                if !view.draft_control_current(&edit_mount, instance) { return; }
                let Some(edit) = view.edit.as_mut().filter(|edit| edit.instance == instance) else { return; };
                let hidden = state == CheckboxState::Checked;
                let mask = mask_after_privacy_change(edit.kind, edit.hidden, hidden);
                edit.hidden = hidden;
                if mask {
                    view.set_revealed(instance, false, window, cx);
                }
                cx.notify();
            });
        }), cx));
        if !revealed {
            panel = panel.child(div().flex().child(self.jump.button("reveal", true, None, Button::new("snippet-reveal").label("Reveal to Edit").disabled(self.pending || self.preview_pending)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if reveal_mount.is_current() && reveal_mount.matches(&view.mount) && !view.pending && !view.preview_pending && !view.preview_child.is_some() {
                        view.set_revealed(instance, true, window, cx);
                    }
                })), cx)));
        }
        panel = panel.child(div().text_sm().whitespace_normal().child(
            "Hiding replaces previews only. Saved text and copied clipboard/history remain plaintext. This is not encryption."));
        let prompted = edit.prompt_for_fields;
        {
            let toggle_mount = mount.clone();
            let owner = cx.weak_entity();
            panel = panel.child(self.jump.checkbox("prompt-fields", editor_checkbox(
                "snippet-prompt-fields".into(), "Prompt for fields", prompted, cx,
            ).disabled(self.pending || self.preview_pending).on_change(move |state, _, _, app| {
                let _ = owner.update(app, |view, cx| {
                    if view.draft_control_current(&toggle_mount, instance) {
                        if let Some(edit) = view.edit.as_mut().filter(|edit| edit.instance == instance) {
                            edit.prompt_for_fields = state == CheckboxState::Checked;
                            view.feedback = None;
                            cx.notify();
                        }
                    }
                });
            }), cx));
        }
        panel = panel.child(div().text_sm().whitespace_normal().child(
            r"Turn on Prompt for Fields to request values for {{field}} before copying. Use \{{field}} for literal braces."))
            .child(div().text_sm().whitespace_normal().child(PLACEHOLDER_EXAMPLE))
            .child(div().text_sm().whitespace_normal().child(AUTOMATIC_HELP));
        panel = panel.child(Label::new(tag_heading(edit.tags.len())))
            .child(div().text_sm().whitespace_normal().child(
                "Tags are searchable labels. Adding or removing them leaves the snippet text unchanged."));
        let mut tag_edit = div().flex().flex_wrap().gap_2();
        for (index, tag) in edit.tags.iter().enumerate() {
            let receipt = mount.clone();
            let tag = tag.clone();
            tag_edit = tag_edit.child(self.jump.button(&format!("remove-tag-{index}"), true, None, Button::new(SharedString::from(format!("snippet-remove-tag-{instance}-{index}")))
                .label(format!("Remove {tag}"))
                .disabled(self.pending || self.preview_pending)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !receipt.is_current() || !receipt.matches(&view.mount) || view.pending || view.preview_pending || view.preview_child.is_some() { return; }
                    if let Some(edit) = view.edit.as_mut().filter(|edit| edit.instance == instance)
                        && edit.tags.get(index) == Some(&tag)
                    { edit.tags.remove(index); cx.notify(); }
                })), cx));
        }
        panel = panel.child(div().flex().items_center().gap_2()
            .child(div().flex_1().min_w_0()
                .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key != "enter" || event.keystroke.modifiers != Modifiers::default()
                        || !tag_input.focus_handle(cx).is_focused(window) || tag_input.read(cx).has_active_composition()
                        || !tag_key_mount.is_current() || !tag_key_mount.matches(&view.mount) { return; }
                    if !event.is_held { view.add_tag(instance, &tag_key_mount, window, cx); }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .child(self.jump.input("tag-input", edit.tag_input.focus_handle(cx), Input::new(&edit.tag_input).aria_label("Add snippet tag"), cx)))
            .child(self.jump.button("add-tag", true, None, Button::new("snippet-add-tag").label("Add tag").disabled(self.pending || self.preview_pending)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.add_tag(instance, &add_tag_mount, window, cx);
            })), cx))).child(tag_edit);
        if edit.tags.is_empty() {
            panel = panel.child(div().text_sm().whitespace_normal().child(format!(
                "No tags yet. Add up to {MAX_SNIPPET_TAGS} labels. Repeated spaces within a tag are combined."
            )));
        }
        let suggestions = tag_choices(&edit.snapshot, &[], &edit.tags);
        if !suggestions.is_empty() {
            let mut row = div().flex().flex_wrap().items_center().gap_2().child(Label::new("Add existing"));
            for (index, tag) in suggestions.into_iter().enumerate() {
                let receipt = mount.clone();
                row = row.child(self.jump.button(&format!("existing-tag-{index}"), true, None, Button::new(SharedString::from(format!("snippet-existing-tag-{instance}-{index}")))
                    .label(tag.clone()).disabled(self.pending || self.preview_pending)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !receipt.is_current() || !receipt.matches(&view.mount) || view.busy() || view.preview_child.is_some() { return; }
                        let Some(edit) = view.edit.as_mut() else { return; };
                        if !edit_is_current(edit, view.generation, &view.rows, instance) { return; }
                        view.feedback = add_normalized_tag(&mut edit.tags, &tag).err().map(str::to_owned);
                        cx.notify();
                    })), cx));
            }
            panel = panel.child(row);
        }
        panel = panel.child(Label::new("Text"));
        if let Some(body) = &edit.body { panel = panel.child(self.jump.input("body", body.focus_handle(cx), Textarea::new(body).aria_label("Snippet text"), cx)); }
        else { panel = panel.child(Label::new("Contents hidden")); }
        if !self.pending && !self.preview_pending {
            if prompted { panel = panel.child(Label::new("Prompt fields")); }
            match discovered {
                Err(error) => {
                    panel = panel.child(Label::new(format!("Template error: {error}")).text_color(cx.theme().danger))
                        .child(Label::new("Existing field settings remain in this draft until the template is valid."));
                }
                Ok(keys) => {
                    if let Some(help) = field_help(prompted, revealed, !edit.fields.is_empty(), &keys) {
                        panel = panel.child(div().text_sm().whitespace_normal().child(help));
                    }
                    if !keys.is_empty() {
                        panel = panel.child(SnippetPromptFields {
                            view: cx.entity(), mount: mount.clone(), instance, discovered: keys,
                        });
                    }
                }
            }
        }
        let can_preview = revealed && edit.body.as_ref().is_some_and(|body| {
            preview_enabled(prompted, body.read(cx).value().as_str(), || self.editor_candidate(instance, cx).is_ok())
        });
        panel = panel.child(div().flex().flex_wrap().gap_2()
            .child(self.jump.button("save", self.diagnostic.is_none(), Some(&self.save_focus), Button::new("snippet-save").label("Save").disabled(self.pending || self.preview_pending || self.diagnostic.is_some())
                .on_click(cx.listener(move |view, _, window, cx| view.save(instance, window, cx))), cx))
            .child(self.jump.button("preview", can_preview && self.diagnostic.is_none(), Some(&self.preview_focus), Button::new("snippet-preview").label("Test / Preview").disabled(self.rehosting || self.pending || self.preview_pending || !can_preview || self.diagnostic.is_some())
                .on_click(cx.listener(move |view, _, window, cx| view.start_preview(instance, window, cx))), cx))
            .child(self.jump.button("cancel-edit", true, None, Button::new("snippet-cancel-edit").label("Cancel").disabled(self.pending || self.preview_pending)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if cancel_mount.is_current() && cancel_mount.matches(&view.mount) && !view.pending && !view.preview_pending && !view.preview_child.is_some()
                        && view.edit.as_ref().is_some_and(|edit| edit.instance == instance) {
                        view.edit = None; view.feedback = None;
                        if view.diagnostic.is_some() { view.refresh(cx); }
                        view.filter.focus_handle(cx).focus(window, cx); cx.notify();
                    }
                })), cx)));
        panel
    }

    #[inline(never)]
    fn render_prompt_fields(
        &self,
        edit: &EditDraft,
        mount: &utility_mount::MountReceipt,
        discovered: &[String],
        cx: &mut Context<Self>,
    ) -> Div {
        let instance = edit.instance;
        let mut panel = div().flex().flex_col().gap_2();
        for (order, key) in discovered.iter().enumerate() {
            let Some(field) = edit.fields.iter().find(|field| &field.definition.name == key) else { continue; };
            let (Some(label), Some(default)) = (&field.label, &field.default_value) else { continue; };
            let required = field.definition.required;
            let kind = field.definition.input_kind;
            let required_key = key.clone();
            let required_mount = mount.clone();
            let kind_mount = mount.clone();
            let required_owner = cx.weak_entity();
            let kind_owner = cx.weak_entity();
            let kind_key = key.clone();
            let kind_label = field_input_choices().into_iter()
                .find(|(_, choice)| *choice == kind).map_or("Single line", |(label, _)| label);
            let trigger = Button::new(SharedString::from(format!("snippet-field-kind-{instance}-{order}")))
                .label(format!("{kind_label}  ▾")).disabled(self.pending || self.preview_pending);
            let kind_menu = self.jump.selector(&format!("field-kind-{order}"), trigger, cx, |button| {
                button.dropdown_menu(move |mut menu, _, _| {
                    for (label, choice) in field_input_choices() {
                        let owner = kind_owner.clone();
                        let receipt = kind_mount.clone();
                        let key = kind_key.clone();
                        menu = menu.item(PopupMenuItem::new(label).checked(choice == kind)
                            .on_click(move |_, window, app| {
                                let owner = owner.clone();
                                let receipt = receipt.clone();
                                let key = key.clone();
                                window.defer(app, move |_, app| {
                                    let _ = owner.update(app, |view, cx| {
                                        if !view.draft_control_current(&receipt, instance) { return; }
                                        if let Some(field) = view.edit.as_mut().filter(|edit| edit.instance == instance)
                                            .and_then(|edit| edit.fields.iter_mut().find(|field| field.definition.name == key)) {
                                            apply_field_setting(&mut field.definition, FieldSetting::InputKind(choice));
                                            view.feedback = None;
                                            cx.notify();
                                        }
                                    });
                                });
                            }));
                    }
                    menu
                })
            });
            panel = panel.child(div().id(SharedString::from(format!("snippet-field-{instance}-{order}"))).flex().flex_col().gap_1()
                .child(Label::new(format!("Field {key}")))
                .child(self.jump.input(&format!("label-{order}"), label.focus_handle(cx), Input::new(label).aria_label(format!("Label for {key}")), cx))
                .child(self.jump.input(&format!("default-{order}"), default.focus_handle(cx), Textarea::new(default).aria_label(format!("Default for {key}")), cx))
                .child(div().flex().gap_2()
                    .child(self.jump.checkbox(&format!("field-required-{order}"), editor_checkbox(
                        SharedString::from(format!("snippet-field-required-{instance}-{order}")), "Required", required, cx,
                    ).disabled(self.pending || self.preview_pending).on_change(move |state, _, _, app| {
                        let _ = required_owner.update(app, |view, cx| {
                            if !view.draft_control_current(&required_mount, instance) { return; }
                            if let Some(field) = view.edit.as_mut().filter(|edit| edit.instance == instance)
                                .and_then(|edit| edit.fields.iter_mut().find(|field| field.definition.name == required_key)) {
                                apply_field_setting(&mut field.definition, FieldSetting::Required(state == CheckboxState::Checked));
                                view.feedback = None;
                                cx.notify();
                            }
                        });
                    }), cx))
                    .child(kind_menu)));
        }
        panel
    }

    #[inline(never)]
    fn render_list(
        &self,
        mut panel: Stateful<Div>,
        mount: &utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let filter = self.filter.read(cx).value().to_string();
        let mut list = div().id("snippet-list-scroll").track_scroll(&self.jump.scroll).overflow_y_scroll().max_h(px(195.)).flex_shrink_0().flex().flex_col().gap_1();
        let mut count = 0;
        for (index, entry) in self.rows.iter().enumerate() {
            if !snippets::snippet_matches_list_filter(entry, &filter, &self.selected_tags) { continue; }
            count += 1;
            let generation = self.generation;
            let select = mount.clone();
            let edit_mount = mount.clone();
            let remove_mount = mount.clone();
            let selected = self.selected == Some((generation, index));
            list = list.child(div().id(SharedString::from(format!("snippet-row-{generation}-{index}"))).flex().flex_col().flex_shrink_0().gap_1()
                .child(div().flex().gap_2()
                .child(div().flex_1().min_w_0().overflow_hidden().child(self.jump.button(&format!("select-{index}"), self.diagnostic.is_none(), None, Button::new(SharedString::from(format!("snippet-select-{generation}-{index}")))
                    .label(format!("{}: {}", list_alias(&entry.alias), snippets::snippet_preview_text(entry)))
                    .selected(selected).disabled(self.loading || self.diagnostic.is_some())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if select.is_current() && select.matches(&view.mount) && view.row_visible(generation, index, cx) {
                            view.selected = Some((generation, index)); cx.notify();
                        }
                    })), cx)))
                .child(self.jump.button(&format!("edit-{index}"), self.diagnostic.is_none(), None, Button::new(SharedString::from(format!("snippet-edit-{generation}-{index}"))).label("Edit")
                    .disabled(self.loading || self.diagnostic.is_some())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if edit_mount.is_current() && edit_mount.matches(&view.mount) && view.row_visible(generation, index, cx) {
                            view.selected = Some((generation, index)); view.begin_edit(generation, index, window, cx);
                        }
                    })), cx))
                .child(self.jump.button(&format!("remove-{index}"), self.diagnostic.is_none(), None, Button::new(SharedString::from(format!("snippet-remove-{generation}-{index}"))).label("Remove…")
                    .disabled(self.loading || self.diagnostic.is_some())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if remove_mount.is_current() && remove_mount.matches(&view.mount) {
                            view.request_removal(generation, index, window, cx);
                        }
                    })), cx)))
                .when(!entry.tags.is_empty(), |row| row.child(div().text_sm().whitespace_normal().child(row_tags(&entry.tags)))));
        }
        if !self.loading && self.diagnostic.is_none() {
            let suffix = if self.selected_tags.is_empty() { "" } else { " · all selected tags required" };
            panel = panel.child(Label::new(format!("{count} of {} snippets{suffix}", self.rows.len())));
        }
        if count == 0 && !self.loading && self.diagnostic.is_none() {
            list = list.child(Label::new("No snippets match the current filters"));
        }
        let add = mount.clone();
        panel = panel.child(list).child(div().flex().child(self.jump.button("add", self.diagnostic.is_none(), None, Button::new("snippet-add").label("Add Snippet")
            .disabled(self.loading || self.pending || self.diagnostic.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if add.is_current() && add.matches(&view.mount) && !window.has_active_dialog(cx) && window.is_window_active() {
                    view.begin_new(window, cx);
                }
            })), cx)));
        panel
    }
}

impl RootWindow {
    fn activate_snippets_popup(&mut self, named: Option<NamedOpen>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(popup), Some(view), Some(root_native)) = (&self.snippets_popup, self.snippets_view.clone(), self.native_window) else { return; };
        let Some(native) = popup.native else { return; };
        if current_foreground_identity() != Some(root_native.identity) || view.read(cx).rehosting { return; }
        if named.as_ref().is_some_and(|named| !named.lease.load(Ordering::Acquire)
            || window.has_active_dialog(cx) || !self.external_owner_is_current(Some(&named.focus), window, cx)) { return; }
        if named.as_ref().is_some_and(|named| named.context.is_some()) {
            let Some(named) = named else { return; };
            let Some(source) = named.context.clone() else { return; };
            let snapshot = named.snapshot.clone();
            let owner = named.owner.clone();
            let epoch = named.epoch;
            let authority = self.snippets_search.request_epoch.clone();
            let worker_authority = authority.clone();
            let worker_owner = owner.clone();
            let worker_snapshot = snapshot.clone();
            let guard: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                worker_authority.load(Ordering::Acquire) == epoch && search_snapshot_current(&worker_owner, &worker_snapshot));
            self.reveal_hosted_popup_if_with_guard::<SnippetsView>(window, cx, false, Some(guard), move |root, cx| {
                authority.load(Ordering::Acquire) == epoch && search_snapshot_current(&owner, &snapshot)
                    && root.context_editor_transfer_current(&source, cx)
            }, move |view, window, cx| { view.install_named(named, window, cx); });
            return;
        }
        if named.as_ref().and_then(|named| named.gesture.as_ref()).is_some_and(|gesture|
            !gesture.current(self, cx) || window.has_active_prompt() || !window.is_window_active()
                || !self.query.focus_handle(cx).is_focused(window)
                || checked_native_window(window).ok().flatten() != Some(root_native)
                || !checked_hash_popup_visible(native) || {
                    let view = view.read(cx);
                    !view.is_mounted_in(popup.window.window_id(), true) || view.loading || view.pending
                        || view.edit.is_some() || view.removal.is_some() || view.preview_pending || view.preview_child.is_some()
                        || view.pending_named.is_some() || view.cold_origin.is_some() || view.gesture_open.is_some()
                }) { return; }
        if named.as_ref().is_some_and(|named| named.gesture.is_some()) {
            let Some(named) = named else { return; };
            let Some(gesture) = named.gesture.clone() else { return; };
            let worker_gesture = gesture.clone();
            let visibility = self.root_visibility.clone();
            let guard: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                worker_gesture.worker_current() && !visibility.has_current_visibility_request());
            let snapshot = named.snapshot.clone();
            let owner = named.owner.clone();
            let epoch = named.epoch;
            self.reveal_hosted_popup_if_with_guard::<SnippetsView>(window, cx, true, Some(guard), move |root, cx| {
                root.snippets_search.request_epoch.load(Ordering::Acquire) == epoch
                    && search_snapshot_current(&owner, &snapshot) && gesture.current(root, cx)
            }, move |view, window, cx| { view.install_named(named, window, cx); });
            return;
        }
        let bare = if named.is_none() {
            let Some(focus) = window.focused(cx) else { return; };
            if window.has_active_dialog(cx) || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
            let lease = Arc::new(AtomicBool::new(true));
            let blur = lease.clone();
            let guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
            Some(ColdOpen { focus, lease, query: self.query.read(cx).value().to_string(),
                generation: self.launcher_results.generation, epoch: self.snippets_search.request_epoch.load(Ordering::Acquire), _focus_guard: guard })
        } else { None };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let popup_window = popup.window;
        let mount = view.read(cx).mount.clone();
        let worker_mount = mount.clone();
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.restart_admission.clone();
        let activation = view.read(cx).activation.clone();
        let named_guard = named.as_ref().map(|named| (named.snapshot.clone(), named.owner.clone(), named.epoch, named.lease.clone(), named.gesture.clone()));
        let bare_worker = bare.as_ref().map(|bare| (bare.lease.clone(), bare.epoch));
        let source_lease = named.as_ref().map(|named| named.lease.clone()).or_else(|| bare.as_ref().map(|bare| bare.lease.clone()));
        view.update(cx, |view, _| view.activation_source_lease = source_lease);
        let named_epoch = self.snippets_search.request_epoch.clone();
        let attempt = activation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let worker = activation.clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let activated = cx.background_executor().spawn(async move {
                activate_for_secondary_window_if(&worker, attempt, native, Some(root_native.identity), &|| {
                    worker_mount.is_current() && !admission.is_fenced()
                        && json_utility::native_host_current(&visibility, revision, Some(root_native), false)
                        && named_guard.as_ref().is_none_or(|(snapshot, owner, epoch, lease, gesture)| lease.load(Ordering::Acquire)
                            && named_epoch.load(Ordering::Acquire) == *epoch && search_snapshot_current(owner, snapshot)
                            && gesture.as_ref().is_none_or(|gesture| gesture.worker_current() && !visibility.has_current_visibility_request()))
                        && bare_worker.as_ref().is_none_or(|(lease, epoch)| lease.load(Ordering::Acquire) && named_epoch.load(Ordering::Acquire) == *epoch)
                })
            }).await;
            if !activated || !mount.is_current() || activation.load(Ordering::Acquire) != attempt || current_foreground_identity() != Some(native.identity) { return; }
            let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                if !view.is_mounted_in(window.window_handle().window_id(), true) || view.rehosting || !window.is_window_active()
                    || host::HostAuthority::capture(view, window, cx).is_none() { return; }
                if named.as_ref().is_some_and(|named| named.gesture.is_some())
                    && (window.has_active_dialog(cx) || window.has_active_prompt()
                        || checked_native_window(window).ok().flatten() != Some(native)) { return; }
                if let Some(bare) = &bare {
                    let valid = view.root.upgrade().is_some_and(|root| { let root = root.read(cx);
                        root.snippets_search.request_epoch.load(Ordering::Acquire) == bare.epoch
                            && root.launcher_results.generation == bare.generation && root.query.read(cx).value().as_str() == bare.query });
                    if !valid { return; }
                }
                if let Some(named) = named { view.install_named(named, window, cx); }
                else { view.focus_host(window, cx); }
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn start_snippets_search(&mut self, cx: &mut Context<Self>) {
        if self.snippets_search.pending || self.search_catalog.providers.snippets_owner().is_some() { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        self.snippets_search.pending = true;
        #[cfg(windows)]
        let path = self.app_data_root.path().join(snippets::SNIPPETS_FILE);
        #[cfg(not(windows))]
        let path = PathBuf::from(snippets::SNIPPETS_FILE);
        let wake = self.snippets_search.wake.clone();
        let notify = wake.clone();
        let task = cx.background_executor().spawn(async move {
            snippets::SnippetSearchOwner::open(path, Arc::new(move || notify.notify()))
        });
        cx.spawn(async move |weak, cx| {
            let owner = task.await;
            let _ = weak.update(cx, |root, cx| {
                if !root.snippets_search.pending { return; }
                root.snippets_search.pending = false;
                root.search_catalog.providers.install_snippets_owner(owner);
                let query = root.query.read(cx).value().to_string();
                let (effective, _) = multi_launcher::common::query::split_action_filters(&query);
                if search_providers::snippet_query(&effective) {
                    root.refresh_launcher_results_with_viewport(query, false, cx);
                }
                cx.notify();
            });
            drop(permit);
            while wake.wait().await {
                if weak.update(cx, |root, cx| {
                    let query = root.query.read(cx).value().to_string();
                    let (effective, _) = multi_launcher::common::query::split_action_filters(&query);
                    if search_providers::snippet_query(&effective) {
                        root.refresh_launcher_results_with_viewport(query, false, cx);
                        cx.notify();
                    } else if root.dashboard_needs_clipboard_snippets(cx) {
                        cx.notify();
                    }
                }).is_err() { break; }
            }
        }).detach();
    }

    pub(super) fn start_named_snippet(&mut self, alias: String, query: String, generation: u64,
        snapshot: snippets::SnippetSearchSnapshot, window: &mut Window, cx: &mut Context<Self>) {
        self.start_named_snippet_checked(alias, query, generation, snapshot, None, None, window, cx);
    }

    pub(super) fn start_gesture_named_snippet(&mut self, witness: NamedEditWitness, query: String, generation: u64,
        gesture: gesture_query::GestureSnippetsOpenReceipt, window: &mut Window, cx: &mut Context<Self>) {
        let native = gesture.native();
        if !gesture.current(self, cx) || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.query.focus_handle(cx).is_focused(window) || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.root_visibility.is_current_visible_revision(gesture.revision(), native) { return; }
        if self.root_visibility.claim_without_visibility_request(|| gesture.claim_admitted()) != Some(true) { return; }
        self.start_named_snippet_checked(witness.entry.alias, query, generation, witness.snapshot, Some(gesture), None, window, cx);
    }

    fn start_named_snippet_checked(&mut self, alias: String, query: String, generation: u64,
        snapshot: snippets::SnippetSearchSnapshot, gesture: Option<gesture_query::GestureSnippetsOpenReceipt>,
        context: Option<ContextFavoriteReceipt>,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "snippets")
            || window.has_active_dialog(cx) || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || gesture.as_ref().is_some_and(|gesture| !gesture.current(self, cx) || window.has_active_prompt()
                || !self.query.focus_handle(cx).is_focused(window))
            || self.snippets_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.loading || view.pending || view.rehosting || view.preview_pending || view.preview_child.is_some() || view.edit.is_some() || view.removal.is_some()
                    || ((gesture.is_some() || context.is_some()) && (view.pending_named.is_some() || view.cold_origin.is_some() || view.gesture_open.is_some()
                        || view.cold_popout || (view.open && !view.is_mounted_in(window.window_handle().window_id(), false) && self.snippets_popup.is_none())))
            }) { return; }
        let Some(owner) = self.search_catalog.providers.snippets_owner() else { return; };
        if !search_snapshot_current(&owner, &snapshot) { return; }
        let Some(host) = self.root_window else { return; };
        let Some(native) = self.native_window else { return; };
        if host.window_id() != window.window_handle().window_id() || current_foreground_identity() != Some(native.identity) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let epoch = self.snippets_search.request_epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let authority = self.snippets_search.request_epoch.clone();
        let worker_authority = authority.clone();
        let worker_owner = owner.clone();
        let worker_snapshot = snapshot.clone();
        let worker_alias = alias.clone();
        let worker_gesture = gesture.clone();
        let Some(focus) = window.focused(cx) else { return; };
        let source_lease = Arc::new(AtomicBool::new(true));
        let worker_lease = source_lease.clone();
        let blur_lease = source_lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur_lease.store(false, Ordering::Release));
        #[cfg(windows)]
        let path = self.app_data_root.path().join(snippets::SNIPPETS_FILE);
        #[cfg(not(windows))]
        let path = PathBuf::from(snippets::SNIPPETS_FILE);
        let task = cx.background_executor().spawn(async move {
            let current = || worker_lease.load(Ordering::Acquire) && worker_authority.load(Ordering::Acquire) == epoch && !admission.is_fenced()
                && search_snapshot_current(&worker_owner, &worker_snapshot)
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && worker_gesture.as_ref().is_none_or(|gesture| gesture.worker_current() && !visibility.has_current_visibility_request())
                && current_foreground_identity() == Some(native.identity);
            if !current() { return None; }
            let rows = match snippets::load_snippets_for_reload(&path) {
                Ok(LoadState::Loaded(rows)) => rows,
                _ => return None,
            };
            if !current() { return None; }
            let index = exact_named_index(&rows, &worker_snapshot.entries, &worker_alias)?;
            Some((rows, index, path))
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let loaded = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    let valid = authority.load(Ordering::Acquire) == epoch
                        && !root.restart_admission.is_fenced()
                        && root.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("snippets"))
                        && multi_launcher::settings::provider_search_capability_enabled(root.enabled_capabilities.as_ref(), "snippets")
                        && root.launcher_results.generation == generation
                        && root.query.read(cx).value().as_str() == query
                        && root.root_window.is_some_and(|current| current.window_id() == host.window_id())
                        && root.native_window == Some(native) && window.is_window_active()
                        && !window.has_active_dialog(cx) && root.external_owner_is_current(Some(&focus), window, cx)
                        && source_lease.load(Ordering::Acquire)
                        && context.as_ref().is_none_or(|source| root.context_favorite_serial == source.serial
                            && source.matches(&root.launcher_results, root.query.read(cx).value().as_str(), root.root_visibility.request_revision.load(Ordering::Acquire)))
                        && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                        && gesture.as_ref().is_none_or(|gesture| gesture.current(root, cx) && !window.has_active_prompt()
                            && checked_native_window(window).ok().flatten() == Some(native) && root.query.focus_handle(cx).is_focused(window))
                        && current_foreground_identity() == Some(native.identity) && search_snapshot_current(&owner, &snapshot);
                    if !valid { return; }
                    if (gesture.is_some() || context.is_some()) && root.snippets_view.as_ref().is_some_and(|view| {
                        let view = view.read(cx);
                        view.loading || view.pending || view.rehosting || view.cold_popout || view.pending_named.is_some()
                            || view.cold_origin.is_some() || view.gesture_open.is_some() || view.edit.is_some()
                            || view.removal.is_some() || view.preview_pending || view.preview_child.is_some()
                            || (view.open && root.snippets_popup.is_none() && !view.is_mounted_in(window.window_handle().window_id(), false))
                    }) { return; }
                    let Some((rows, index, path)) = loaded else {
                        root.launcher_search_error = Some("Snippet is unavailable or changed. Refresh and try again.".into()); cx.notify(); return;
                    };
                    if root.snippets_popup.is_some() {
                        root.activate_snippets_popup(Some(NamedOpen { rows, index, snapshot: snapshot.clone(), owner: owner.clone(), query: query.clone(), generation, epoch, gesture: gesture.clone(), context: context.clone(), focus, lease: source_lease, _focus_guard: focus_guard }), window, cx);
                        return;
                    }
                    let weak = cx.entity().downgrade();
                    let admission = root.restart_admission.clone();
                    let previous = root.snippets_view.clone();
                    let view = root.snippets_view.as_ref().filter(|view| view.read(cx).open).cloned().unwrap_or_else(|| cx.new(|cx| SnippetsView::new(window, cx, weak, Some(native), admission, path, root.search_jump_mode.fresh())));
                    let prefers_popout = (gesture.is_none() || !view.read(cx).open) && multi_launcher::settings::UtilityToolKey::parse("snippets").ok().is_some_and(|key|
                        root.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
                    let opened = view.update(cx, |view, cx| {
                        if view.loading || view.pending || view.edit.is_some() || view.removal.is_some() { return false; }
                        if !view.mount.is_current() {
                            view.mount = view.owner.attach();
                            view.floating_workspace_key = floating_key_for_receipt(&view.mount);
                        }
                        view.open = true; view.host = window.window_handle(); view.native = Some(native); view.popout = false;
                        if prefers_popout {
                            view.cold_popout = true;
                            if let Some(gesture) = &gesture {
                                let origin = utility_host::ColdUtilityOrigin { host: window.window_handle(), native,
                                    focus: focus.clone(), revision: gesture.revision() };
                                view.provisional_open = Some(ProvisionalSnippetsOpen { owner: cx.entity().entity_id(), previous,
                                    origin, source: view.mount.clone(), current: view.mount.clone() });
                            }
                            view.pending_named = Some(NamedOpen { rows, index, snapshot: snapshot.clone(), owner: owner.clone(), query: query.clone(), generation, epoch, gesture: gesture.clone(), context: context.clone(), focus, lease: source_lease, _focus_guard: focus_guard });
                            return true;
                        }
                        view.rows = Arc::new(rows);
                        view.generation = view.generation.wrapping_add(1); view.diagnostic = None;
                        view.selected = Some((view.generation, index));
                        view.begin_edit(view.generation, index, window, cx);
                        view.edit.is_some()
                    });
                    if opened {
                        root.snippets_view = Some(view.clone());
                        let receipt = view.read(cx).mount_receipt();
                        if prefers_popout {
                            let weak = view.downgrade();
                            window.defer(cx, move |window, app| {
                                let modal = window.has_active_dialog(app);
                                let _ = weak.update(app, |view, cx| {
                                if !receipt.is_current() || !receipt.matches(&view.mount) || !view.open || !view.cold_popout { return; }
                                if view.provisional_open.is_some() {
                                    if !view.root.upgrade().is_some_and(|root| view.named_source_current(root.read(cx), window, cx, modal)) {
                                        view.rollback_gesture_open(cx); return;
                                    }
                                }
                                view.cold_popout = false;
                                view.request_rehost(true, window, cx);
                                if !view.rehosting && view.provisional_open.is_some() { view.rollback_gesture_open(cx); return; }
                                if !view.rehosting && view.pending_named.take().is_some() {
                                    view.feedback = Some("Could not open the snippet in its window. Try again.".into());
                                    cx.notify();
                                }
                            }); });
                        } else if let Some((key, mount)) = root.sync_snippets_workspace_mount(&receipt, cx) {
                            root.raise_floating_workspace_window(key, mount, window, cx);
                        }
                        cx.notify();
                    }
                });
            });
        }).detach();
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_snippets(&mut self, receipt: gesture_query::GestureSnippetsOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let native = receipt.native();
        if !receipt.current(self, cx)
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.root_visibility.is_current_visible_revision(receipt.revision(), native) { return; }
        let existing = self.snippets_view.clone();
        if let Some(popup) = &self.snippets_popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let current = view.read(cx);
            if !snippets_reveal_uncontested(current.rehosting, current.gesture_open.is_some(),
                current.pending_named.is_some(), current.cold_origin.is_some())
                || !current.is_mounted_in(popup.window.window_id(), true) || !checked_hash_popup_visible(target) { return; }
            let mount = current.mount.clone();
            let activation = current.activation.clone();
            let popup_window = popup.window;
            if self.root_visibility.claim_without_visibility_request(|| receipt.claim_admitted()) != Some(true) { return; }
            let revision = activation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let worker = receipt.clone();
            let worker_mount = mount.clone();
            let visibility = self.root_visibility.clone();
            let guard = Arc::new(move || worker.worker_current() && worker_mount.is_current()
                && activation.load(Ordering::Acquire) == revision && !visibility.has_current_visibility_request());
            let owner = view.entity_id();
            self.reveal_hosted_popup_if_with_guard::<SnippetsView>(window, cx, true, Some(guard),
                move |root, cx| {
                    receipt.current(root, cx)
                        && root.snippets_view.as_ref().is_some_and(|live| {
                            let state = live.read(cx);
                            live.entity_id() == owner && snippets_reveal_uncontested(state.rehosting,
                                state.gesture_open.is_some(), state.pending_named.is_some(), state.cold_origin.is_some())
                        })
                        && root.snippets_popup.as_ref().is_some_and(|popup| popup.window == popup_window && popup.native == Some(target))
                },
                move |view, window, cx| {
                    let contexts = window.context_stack();
                    if mount.is_current() && mount.matches(&view.mount)
                        && snippets_reveal_uncontested(view.rehosting, view.gesture_open.is_some(),
                            view.pending_named.is_some(), view.cold_origin.is_some())
                        && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
                        && !context_stack_has_primary(&contexts, "AlertDialog")
                        && host::HostAuthority::capture(view, window, cx).is_some() {
                        view.focus_host(window, cx);
                    }
                });
            return;
        }
        if existing.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.open && (!view.is_mounted_in(window.window_handle().window_id(), false)
                || ((view.rehosting || view.cold_popout || view.pending_named.is_some() || view.cold_origin.is_some())
                    && view.provisional_open.is_none()) || view.preview_pending || view.preview_child.is_some())
        }) { return; }
        let Some(focus) = window.focused(cx) else { return; };
        if self.root_visibility.claim_without_visibility_request(|| receipt.claim_admitted()) != Some(true) { return; }
        let was_open = existing.as_ref().is_some_and(|view| view.read(cx).open);
        let prefers_popout = !was_open && multi_launcher::settings::UtilityToolKey::parse("snippets").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        if was_open {
            let Some(view) = existing else { return; };
            view.update(cx, |view, cx| {
                view.adopt_provisional_as_docked(Some(native), window, cx);
                view.open(Some(native), true, window, cx);
            });
            let mount = view.read(cx).mount_receipt();
            if let Some((key, identity)) = self.sync_snippets_workspace_mount(&mount, cx) {
                self.raise_floating_workspace_window(key, identity, window, cx);
            }
            cx.notify();
            return;
        }
        #[cfg(windows)]
        let path = self.app_data_root.path().join(snippets::SNIPPETS_FILE);
        let root = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        let view = cx.new(|cx| SnippetsView::new(window, cx, root, Some(native), admission, path, self.search_jump_mode.fresh()));
        if prefers_popout {
            let lease = Arc::new(AtomicBool::new(true));
            let blur = lease.clone();
            let guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
            view.update(cx, |view, cx| {
                let origin = utility_host::ColdUtilityOrigin { host: window.window_handle(), native,
                    focus: focus.clone(), revision: receipt.revision() };
                view.provisional_open = Some(ProvisionalSnippetsOpen { owner: cx.entity().entity_id(), previous: existing,
                    origin, source: view.mount.clone(), current: view.mount.clone() });
                view.gesture_open = Some(GestureSnippetsOpen { receipt, focus, lease, _focus_guard: guard });
                view.cold_popout = true;
                view.open(Some(native), false, window, cx);
            });
            self.snippets_view = Some(view);
        } else {
            view.update(cx, |view, cx| view.open(Some(native), true, window, cx));
            let mount = view.read(cx).mount_receipt();
            self.snippets_view = Some(view);
            if let Some((key, identity)) = self.sync_snippets_workspace_mount(&mount, cx) {
                self.raise_floating_workspace_window(key, identity, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn open_snippets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "snippets")
            || self.enabled_plugins.as_ref().is_some_and(|enabled| !enabled.contains("snippets"))
        { return; }
        if self.snippets_popup.is_some() { self.activate_snippets_popup(None, window, cx); return; }
        if let Some(view) = self.snippets_view.clone() {
            let native = self.native_window;
            view.update(cx, |view, cx| view.adopt_provisional_as_docked(native, window, cx));
        }
        #[cfg(windows)]
        let path = self.app_data_root.path().join(snippets::SNIPPETS_FILE);
        #[cfg(not(windows))]
        let path = PathBuf::from(snippets::SNIPPETS_FILE);
        let root = cx.entity().downgrade();
        let native = self.native_window;
        let admission = self.restart_admission.clone();
        let view = self.snippets_view.as_ref().filter(|view| view.read(cx).open).cloned().unwrap_or_else(|| cx.new(|cx| SnippetsView::new(window, cx, root, native, admission, path, self.search_jump_mode.fresh())));
        let was_open = view.read(cx).open;
        let previous_key = view.read(cx).floating_workspace_key();
        let prefers_popout = !was_open && multi_launcher::settings::UtilityToolKey::parse("snippets").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        if !was_open {
            self.floating_workspace.retire(previous_key);
        }
        view.update(cx, |view, cx| view.open(native, !prefers_popout, window, cx));
        self.snippets_view = Some(view);
        if !was_open {
            if prefers_popout {
                if let (Some(view), Some(focus)) = (&self.snippets_view, window.focused(cx)) {
                    let lease = Arc::new(AtomicBool::new(true));
                    let blur = lease.clone();
                    let guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
                    let query = self.query.read(cx).value().to_string();
                    let generation = self.launcher_results.generation;
                    let epoch = self.snippets_search.request_epoch.load(Ordering::Acquire);
                    view.update(cx, |view, _| { view.cold_popout = true; view.cold_origin = Some(ColdOpen { focus, lease, query, generation, epoch, _focus_guard: guard }); });
                }
            }
        }
        let snippets_view = self.snippets_view.clone();
        if let Some(view) = snippets_view {
            let receipt = view.read(cx).mount_receipt();
            if view.read(cx).can_render_attached_floating()
                && let Some((key, mount)) = self.sync_snippets_workspace_mount(&receipt, cx)
            {
                self.raise_floating_workspace_window(key, mount, window, cx);
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use multi_launcher::plugins::snippets::SnippetEntry;
    #[test]
    fn snippets_gesture_reveal_rejects_competing_owners() {
        use super::snippets_reveal_uncontested;
        assert!(snippets_reveal_uncontested(false, false, false, false));
        for index in 0..4 {
            assert!(!snippets_reveal_uncontested(index == 0, index == 1, index == 2, index == 3));
        }
    }

    #[test]
    fn saved_notice_requires_current_successful_snippet_save() {
        use super::Mutation;
        use multi_launcher::plugins::snippets::{CheckedSnapshotUpdate as Update, SnapshotRejection};
        let save = Mutation::Save(3);
        for update in [Update::Saved(vec![]), Update::Unchanged(vec![])] {
            assert!(save.saved_notice(Some(&update), true));
            assert!(!save.saved_notice(Some(&update), false));
            assert!(!Mutation::Remove(3).saved_notice(Some(&update), true));
        }
        for update in [Update::Superseded, Update::DiskChanged, Update::Rejected(SnapshotRejection::DuplicateAlias)] {
            assert!(!save.saved_notice(Some(&update), true));
        }
        assert!(!save.saved_notice(None, true));
    }
    #[test]
    fn gesture_open_requires_exact_first_bare_snippets_row() {
        use super::{gesture_open_row_current, LauncherResultOrigin, LauncherSearchResults};
        use std::collections::{HashMap, HashSet};
        let action = multi_launcher::plugins::snippets::bare_dialog_opener("cs").unwrap();
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("cs".into(), vec![action.clone(), action.clone()], Default::default(), 10);
        results.actions[0].origin = LauncherResultOrigin::Provider("snippets".into());
        results.actions[1].origin = LauncherResultOrigin::Provider("snippets".into());
        let generation = results.generation;
        assert!(gesture_open_row_current(&results, "cs", "cs", &action, generation, None, None));
        assert!(!gesture_open_row_current(&results, "cs", "cs", &action, generation, Some(&HashSet::new()), None));
        let denied = HashMap::from([("snippets".to_owned(), Vec::new())]);
        assert!(!gesture_open_row_current(&results, "cs", "cs", &action, generation, None, Some(&denied)));
        let mut forged = action.clone(); forged.args = Some("forged".into());
        assert!(!gesture_open_row_current(&results, "cs", "cs", &forged, generation, None, None));
        results.actions[0].origin = LauncherResultOrigin::Provider("other".into());
        assert!(!gesture_open_row_current(&results, "cs", "cs", &action, generation, None, None));
        results.actions.swap(0, 1);
        assert!(gesture_open_row_current(&results, "cs", "cs", &action, generation, None, None));
        results.replace_test_actions("cs".into(), vec![action.clone()], Default::default(), 10);
        assert!(!gesture_open_row_current(&results, "cs", "cs", &action, generation, None, None));
        for query in ["cs add", "cs edit", "cs add alias text", "cs alias"] {
            assert!(!gesture_open_row_current(&results, "cs", query, &action, results.generation, None, None));
        }
    }
    #[test]
    fn gesture_open_rollback_preserves_replaced_or_live_views() {
        use super::provisional_restore_current;
        assert!(provisional_restore_current(1, Some(1), false, true));
        assert!(!provisional_restore_current(1, Some(2), false, true));
        assert!(!provisional_restore_current(1, Some(1), true, true));
        assert!(!provisional_restore_current(1, Some(1), false, false));
    }
    #[test]
    fn gesture_cold_commit_rejects_prompt_changed_host_mount_or_intent() {
        use super::{provisional_commit_current as commit, provisional_mount_current};
        assert!(commit(true, true, true, true));
        assert!(!commit(false, true, true, true)); // Source prompt, focus or native identity changed.
        assert!(!commit(true, false, true, true)); // Destination prompt or native host changed.
        assert!(!commit(true, true, false, true));
        assert!(!commit(true, true, true, false));
        let owner = super::utility_mount::MountOwner::default();
        let first = owner.attach();
        assert!(provisional_mount_current(&first, &first));
        let replacement = owner.attach();
        assert!(!provisional_mount_current(&first, &replacement));
        assert!(!provisional_mount_current(&first, &first));
    }
    #[test]
    fn rehost_allows_idle_draft_and_rejects_active_operations() {
        assert!(super::rehost_allowed(true, false, false, false));
        assert!(!super::rehost_allowed(true, false, false, true));
        assert!(!super::rehost_allowed(true, true, false, false));
        assert!(!super::rehost_allowed(true, false, true, false));
    }
    fn entry(alias: &str, text: &str) -> SnippetEntry {
        SnippetEntry { alias: alias.into(), text: text.into(), hide_contents: false, prompt_for_fields: false, fields: Vec::new(), tags: Vec::new() }
    }
    #[test]
    fn gesture_named_edit_binds_the_first_visible_projection_without_revealing_hidden_text() {
        use super::{gesture_edit_index, LauncherResultOrigin, LauncherSearchResults};
        use std::collections::{HashMap, HashSet};
        let mut hidden = entry("alpha", "private matching phrase");
        hidden.hide_contents = true;
        let entries = vec![hidden, entry("beta", "other")];
        // A single search term can match the hidden body without exposing it.
        let query = "cs edit private";
        let rows = super::search_providers::snippets_named_rows(query, &entries, None, None);
        assert_eq!(rows.len(), 1);
        let action = rows[0].clone();
        assert_eq!(action.label, "Edit snippet alpha");
        assert_eq!(action.action, "snippet:edit:alpha");
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions(query.into(), vec![action.clone()], Default::default(), 10);
        results.actions[0].origin = LauncherResultOrigin::Provider("snippets".into());
        let generation = results.generation;
        assert_eq!(gesture_edit_index(&results, query, &action, generation, &entries, None, None), Some(0));
        assert!(gesture_edit_index(&results, query, &action, generation + 1, &entries, None, None).is_none());
        assert!(gesture_edit_index(&results, "cs edit alpha", &action, generation, &entries, None, None).is_none());
        assert!(gesture_edit_index(&results, query, &action, generation, &entries, Some(&HashSet::new()), None).is_none());
        let denied = HashMap::from([("snippets".to_owned(), Vec::new())]);
        assert!(gesture_edit_index(&results, query, &action, generation, &entries, None, Some(&denied)).is_none());
        let mut forged = action.clone(); forged.args = Some("replacement".into());
        assert!(gesture_edit_index(&results, query, &forged, generation, &entries, None, None).is_none());
        results.actions[0].origin = LauncherResultOrigin::Provider("other".into());
        assert!(gesture_edit_index(&results, query, &action, generation, &entries, None, None).is_none());
        results.actions[0].origin = LauncherResultOrigin::Provider("snippets".into());
        let mut duplicates = entries.clone(); duplicates.push(entry("alpha", "another"));
        assert!(gesture_edit_index(&results, query, &action, generation, &duplicates, None, None).is_none());
        let mut second = results.actions[0].clone();
        second.action.action = "snippet:run:alpha".into();
        results.actions.insert(0, second);
        assert!(gesture_edit_index(&results, query, &action, generation, &entries, None, None).is_none());
    }

    #[test]
    fn gesture_named_edit_rejects_stock_typed_replacement_even_with_edit_label() {
        use super::{gesture_edit_index, LauncherResultOrigin, LauncherSearchResults};
        let entries = vec![entry("alpha", "body")];
        let query = "cs edit alpha replacement";
        let action = super::search_providers::snippets_named_rows(query, &entries, None, None).remove(0);
        assert_eq!(action.action, "snippet:add:alpha|replacement");
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions(query.into(), vec![action.clone()], Default::default(), 10);
        results.actions[0].origin = LauncherResultOrigin::Provider("snippets".into());
        assert!(gesture_edit_index(&results, query, &action, results.generation, &entries, None, None).is_none());
    }
    #[test]
    fn typed_add_projection_preserves_stock_trim_unicode_and_body_pipes() {
        let query = "  CS ADD Ω-alias first | middle | last Ω  ";
        let rows = multi_launcher::plugins::snippets::search_with_entries(query, &[]);
        assert_eq!(rows.len(), 1);
        let action = &rows[0];
        let effective = multi_launcher::common::query::split_action_filters(query).0;
        assert_eq!(super::typed_add_result_is_current(
            query, query, &effective, 7, 7, action, &[], None, None,
        ), Some(("Ω-alias".into(), "first | middle | last Ω".into())));

        let edit = multi_launcher::plugins::snippets::search_with_entries("cS eDiT Alias replacement | remains", &[]);
        assert_eq!(edit[0].action, "snippet:add:Alias|replacement | remains");
        assert_eq!(super::decode_typed_add_action(&edit[0]), Some(("Alias".into(), "replacement | remains".into())));
    }

    #[test]
    fn typed_add_authority_rejects_stale_query_generation_capability_and_ambiguous_alias_pipe() {
        let query = "cs add alias text | body";
        let action = multi_launcher::plugins::snippets::search_with_entries(query, &[]).remove(0);
        let effective = multi_launcher::common::query::split_action_filters(query).0;
        let disabled = std::collections::HashSet::new();
        let no_search = std::collections::HashMap::from([("snippets".to_owned(), vec!["completion_dialog".into()])]);
        assert!(super::typed_add_result_is_current(query, query, &effective, 5, 5, &action, &[], None, None).is_some());
        assert!(super::typed_add_result_is_current(query, "cs add other text", &effective, 5, 5, &action, &[], None, None).is_none());
        assert!(super::typed_add_result_is_current(query, query, &effective, 4, 5, &action, &[], None, None).is_none());
        assert!(super::typed_add_result_is_current(query, query, &effective, 5, 5, &action, &[], Some(&disabled), None).is_none());
        assert!(super::typed_add_result_is_current(query, query, &effective, 5, 5, &action, &[], None, Some(&no_search)).is_none());

        let ambiguous_query = "cs add alpha|beta body | pipes stay in body";
        let ambiguous = multi_launcher::plugins::snippets::search_with_entries(ambiguous_query, &[]).remove(0);
        assert!(super::decode_typed_add_action(&ambiguous).is_none());
        assert!(!super::search_providers::snippets_named_rows(ambiguous_query, &[], None, None).contains(&ambiguous));
    }

    #[test]
    fn preview_return_rejects_replaced_parent_and_editor() {
        let owner = super::utility_mount::MountOwner::default();
        let first = owner.attach();
        let current = |current_mount: &super::utility_mount::MountReceipt,
                       current_instance,
                       current_host,
                       current_sequence| {
            super::preview_lifecycle_is_current(
                &first,
                current_mount,
                true,
                7,
                current_instance,
                11_u64,
                current_host,
                11,
                3,
                current_sequence,
            )
        };
        assert!(current(&first, Some(7), 11, 3));
        assert!(!current(&first, Some(8), 11, 3));
        assert!(!current(&first, Some(7), 12, 3));
        assert!(!current(&first, Some(7), 11, 4));
        let replacement = owner.attach();
        assert!(!current(&replacement, Some(7), 11, 3));
        assert!(!super::preview_lifecycle_is_current(
            &first,
            &first,
            false,
            7,
            Some(7),
            11_u64,
            11,
            11,
            3,
            3,
        ));
    }

    #[test]
    fn fresh_snippet_owners_cannot_reuse_a_retired_floating_frame_receipt() {
        let old_owner = super::utility_mount::MountOwner::default();
        let old_receipt = old_owner.attach();
        let old_key = super::floating_key_for_receipt(&old_receipt);
        let old_mount = super::floating_mount_identity(&old_receipt);
        let mut workspace = super::floating_workspace::FloatingWorkspace::default();
        let available = super::AppliedWindowSize { width: 900.0, height: 700.0 };
        workspace.mount(old_key, old_mount);
        let rect = workspace
            .fitted_rect(old_key, super::FLOATING_DEFAULT_SIZE, available)
            .unwrap();
        let painted_capture = workspace
            .reserve_capture(old_key, old_mount, super::floating_workspace::PointerKind::Move)
            .unwrap();
        assert!(workspace.begin_capture(
            painted_capture,
            rect.fitted.x,
            rect.fitted.y,
            rect,
        ));
        old_owner.retire();

        let replacement_owner = super::utility_mount::MountOwner::default();
        let replacement_receipt = replacement_owner.attach();
        assert_eq!(old_receipt.generation(), replacement_receipt.generation());
        let replacement_key = super::floating_key_for_receipt(&replacement_receipt);
        let replacement_mount = super::floating_mount_identity(&replacement_receipt);
        assert_ne!(old_key, replacement_key);
        assert_ne!(old_mount, replacement_mount);
        assert!(!super::floating_attachment_is_current(
            &old_receipt,
            &replacement_receipt,
            true,
            false,
            false,
            false,
            false,
            old_key,
            old_mount,
        ));

        workspace.rekey_mount(old_key, replacement_key, replacement_mount);
        assert!(!workspace.capture_is_current(painted_capture));
        assert!(!workspace.is_mounted(old_key, old_mount));
        assert!(workspace.is_mounted(replacement_key, replacement_mount));
    }
    #[test]
    fn preview_return_requires_the_installed_child_identity() {
        assert!(super::preview_child_is_current(Some(3), 3));
        assert!(!super::preview_child_is_current(Some(4), 3));
        assert!(!super::preview_child_is_current(None, 3));
    }
    #[test]
    fn attached_floating_mount_requires_exact_receipt_and_staged_dock() {
        let owner = super::utility_mount::MountOwner::default();
        let receipt = owner.attach();
        let key = super::floating_key_for_receipt(&receipt);
        let mount = super::floating_mount_identity(&receipt);
        let current = |receipt: &super::utility_mount::MountReceipt,
                       open,
                       popout,
                       rehosting,
                       staged,
                       cold_popout| {
            super::floating_attachment_is_current(
                receipt,
                receipt,
                open,
                popout,
                rehosting,
                staged,
                cold_popout,
                key,
                mount,
            )
        };
        assert!(current(&receipt, true, false, false, false, false));
        assert!(current(&receipt, true, false, true, true, false));
        assert!(!current(&receipt, true, false, true, false, false));
        assert!(!current(&receipt, true, false, false, false, true));

        let replacement = owner.attach();
        assert!(!super::floating_attachment_is_current(
            &receipt,
            &replacement,
            true,
            false,
            false,
            false,
            false,
            key,
            mount,
        ));
    }
    #[test]
    fn unchanged_single_line_projection_preserves_legacy_alias() {
        assert_eq!(super::edited_alias("line\r\nbreak", "line break", "line break"), "line\r\nbreak");
        assert_eq!(super::edited_alias("line\r\nbreak", "line break", "new alias"), "new alias");
    }
    #[test]
    fn snippet_browser_authoring_hints_match_tag_limits_and_placeholder_behavior() {
        use super::{AUTOMATIC_HELP, MAX_SNIPPET_TAG_CHARS, MAX_SNIPPET_TAGS, PLACEHOLDER_EXAMPLE};
        assert_eq!(super::tag_heading(2), "Tags (2/16)");
        assert_eq!(super::tag_placeholder(), "Add a tag (up to 64 characters)");
        let mut tags: Vec<_> = (1..MAX_SNIPPET_TAGS).map(|i| i.to_string()).collect();
        assert!(super::add_normalized_tag(&mut tags, &"東".repeat(MAX_SNIPPET_TAG_CHARS + 1)).is_err());
        assert!(super::add_normalized_tag(&mut tags, &"東".repeat(MAX_SNIPPET_TAG_CHARS)).is_ok());
        assert_eq!(super::tag_heading(tags.len()), "Tags (16/16)");
        assert!(super::add_normalized_tag(&mut tags, "extra").is_err());
        let fields = super::discover_template(PLACEHOLDER_EXAMPLE, &[]).unwrap();
        assert_eq!(fields.keys, ["name", "date"]);
        for hint in ["{{sys.date}}", "{{sys.time}}", "{{sys.clipboard}}", "{{sys.window_title}}",
            "%Y-%m-%d", "%H:%M:%S", ":<format>", "Unavailable clipboard/title values are empty", "{{date}} remains an ordinary prompted field"] {
            assert!(AUTOMATIC_HELP.contains(hint));
        }
    }

    #[test]
    fn snippet_browser_template_recovery_preserves_settings_and_masks_unrevealed_help() {
        let mut field = multi_launcher::plugins::snippets::SnippetFieldDefinition::new("name");
        field.label = "Recipient".into();
        field.default_value = "private example".into();
        let retained = [field.clone()];
        let malformed = super::discover_template("{{name", &retained).err().unwrap();
        assert!(!malformed.is_empty() && !malformed.contains("private example"));
        let missing = super::discover_template("plain text", &retained).unwrap();
        assert!(missing.keys.is_empty());
        assert!(super::field_help(true, true, true, &[]).unwrap().contains("retained until Save"));
        assert!(super::field_help(false, true, true, &[]).unwrap().contains("prompting is off"));
        assert_eq!(super::field_help(true, false, true, &[]), Some("Field settings are hidden until contents are revealed."));
        let restored = super::discover_template("{{first}} {{name}} {{first}}", &missing.fields).unwrap();
        assert_eq!(restored.keys, ["first", "name"]);
        assert!(restored.fields.contains(&field));
    }

    #[test]
    fn snippet_browser_tags_and_filters_clear_invisible_selection_without_exposing_text() {
        let mut hidden = entry("East", "private value");
        hidden.hide_contents = true;
        hidden.tags = vec!["Work".into(), "Été".into()];
        assert_eq!(super::row_tags(&hidden.tags), "#Work  #Été");
        assert_eq!(multi_launcher::plugins::snippets::snippet_preview_text(&hidden), "******");
        let rows = [hidden, entry("West", "two")];
        let selected = Some((2, 0));
        assert_eq!(super::matching_selection(selected, 2, &rows, "east", &["WORK".into(), "été".into()]), selected);
        assert_eq!(super::matching_selection(selected, 2, &rows, "West", &[]), None);
        assert_eq!(super::matching_selection(selected, 2, &rows, "", &["Work".into(), "Other".into()]), None);
        assert_eq!(super::matching_selection(selected, 3, &rows, "", &[]), None);
    }

    #[test]
    fn snippet_browser_choices_keep_first_spelling_and_exclude_assigned_tags() {
        let mut first = entry("a", "first");
        first.tags = vec!["Work".into(), "Été".into(), "b,c".into()];
        let mut second = entry("b", "second");
        second.tags = vec!["work".into(), "ÉTÉ".into(), "A".into()];
        let rows = [first, second];
        assert_eq!(super::tag_choices(&rows, &["Gone".into()], &[]), ["A", "b,c", "Gone", "Work", "Été"]);
        assert_eq!(super::tag_choices(&rows, &[], &["été".into(), "WORK".into()]), ["A", "b,c"]);
    }
    #[test]
    fn snippet_browser_alias_is_single_line_without_changing_saved_value() {
        let alias = " \nA\t東\u{0000} B\r\n";
        assert_eq!(super::list_alias(alias), "A 東 B");
        assert_eq!(super::edited_alias(alias, "A 東 B", "A 東 B"), alias);
    }
    #[test]
    fn snippet_browser_plain_body_and_preview_follow_editor_mode() {
        assert!(super::validate_body(false, " \n\t").is_err());
        assert!(super::validate_body(false, " 青 ").is_ok());
        assert!(super::validate_body(true, "").is_ok());
        assert!(!super::preview_enabled(false, "Hello {{name}}", || true));
        assert!(super::preview_enabled(true, "Hello {{name}}", || false));
        assert!(super::preview_enabled(false, "{{sys.date}}", || true));
        assert!(!super::preview_enabled(false, "{{sys.date}}", || false));
        assert!(super::preview_enabled(false, "{{sys.unknown}}", || true));
    }
    #[test]
    fn snippet_browser_field_input_menu_contains_each_supported_kind_once() {
        use multi_launcher::plugins::snippets::SnippetInputKind;
        let choices = super::field_input_choices();
        assert_eq!(choices[0], ("Single line", SnippetInputKind::SingleLine));
        assert_eq!(choices[1], ("Multiline", SnippetInputKind::Multiline));
        assert_ne!(choices[0].1, choices[1].1);
    }

    #[test]
    fn snippet_browser_field_controls_set_explicit_values_and_preserve_other_settings() {
        use super::{FieldSetting, apply_field_setting};
        use multi_launcher::plugins::snippets::{SnippetFieldDefinition, SnippetInputKind};

        let mut field = SnippetFieldDefinition::new("recipient");
        field.label = "Recipient".into();
        field.default_value = "Example".into();
        for (_, kind) in super::field_input_choices().into_iter().rev() {
            apply_field_setting(&mut field, FieldSetting::InputKind(kind));
            apply_field_setting(&mut field, FieldSetting::InputKind(kind));
            assert_eq!(field.input_kind, kind);
            assert_eq!(field.label, "Recipient");
            assert_eq!(field.default_value, "Example");
        }
        assert_eq!(field.input_kind, SnippetInputKind::SingleLine);
        for required in [true, true, false, false] {
            apply_field_setting(&mut field, FieldSetting::Required(required));
            assert_eq!(field.required, required);
            assert_eq!(field.input_kind, SnippetInputKind::SingleLine);
        }
    }

    #[test]
    fn snippet_browser_editor_controls_reject_stale_or_busy_drafts() {
        let owner = super::utility_mount::MountOwner::default();
        let issued = owner.attach();
        assert!(super::draft_control_current(&issued, &issued, 5, Some(5), false));
        assert!(!super::draft_control_current(&issued, &issued, 5, Some(6), false));
        assert!(!super::draft_control_current(&issued, &issued, 5, None, false));
        assert!(!super::draft_control_current(&issued, &issued, 5, Some(5), true));
        let replacement = owner.attach();
        assert!(!super::draft_control_current(&issued, &replacement, 5, Some(5), false));
        assert!(!super::draft_control_current(&replacement, &issued, 5, Some(5), false));
    }

    #[test]
    fn snippet_browser_privacy_masks_existing_content_only_on_enabling() {
        use super::{DraftKind, mask_after_privacy_change};

        assert!(mask_after_privacy_change(DraftKind::Existing(0), false, true));
        assert!(!mask_after_privacy_change(DraftKind::Existing(0), true, false));
        assert!(!mask_after_privacy_change(DraftKind::Existing(0), true, true));
        assert!(!mask_after_privacy_change(DraftKind::New, false, true));
    }
    #[test]
    fn tag_draft_preserves_comma_inside_one_tag() {
        assert_eq!(multi_launcher::plugins::snippets::normalize_snippet_tags(vec!["alpha,beta".into(), "work".into()]).unwrap(), vec!["alpha,beta", "work"]);
    }
    #[test]
    fn tag_add_is_atomic_and_repeated_entry_is_idempotent() {
        let mut tags = vec!["Work".to_owned()];
        super::add_normalized_tag(&mut tags, "  release   note ").unwrap();
        super::add_normalized_tag(&mut tags, "RELEASE NOTE").unwrap();
        assert_eq!(tags, vec!["Work", "release note"]);
        let before = tags.clone();
        assert!(super::add_normalized_tag(&mut tags, &"x".repeat(65)).is_err());
        assert_eq!(tags, before);
    }
    #[test]
    fn removal_receipt_targets_exact_duplicate_occurrence_and_expires() {
        let rows = Arc::new(vec![entry("same", "first"), entry("same", "second"), entry("third", "last")]);
        let review = super::RemovalReview { snapshot: rows.clone(), generation: 3, index: 1, entry: rows[1].clone(), instance: 7 };
        let candidate = super::removal_candidate(&review, &rows, 3, 7).unwrap();
        assert_eq!(candidate, vec![rows[0].clone(), rows[2].clone()]);
        assert!(super::removal_candidate(&review, &rows, 3, 8).is_none());
        assert!(super::removal_candidate(&review, &rows, 4, 7).is_none());
        assert!(super::removal_candidate(&review, &Arc::new(rows.as_ref().clone()), 3, 7).is_none());
    }
    #[test]
    fn new_snippet_is_blank_and_duplicate_add_is_rejected() {
        let mut draft = super::new_snippet();
        assert!(draft.alias.is_empty() && draft.text.is_empty() && draft.tags.is_empty());
        assert!(!draft.hide_contents && !draft.prompt_for_fields && draft.fields.is_empty());
        let rows = vec![entry("Exact", "original")];
        draft.alias = "Exact".into();
        let mut candidate = rows.clone();
        candidate.push(draft);
        assert_eq!(multi_launcher::plugins::snippets::snapshot_edit_decision(&rows, &rows, &candidate, Some((None, "Exact"))), Err(multi_launcher::plugins::snippets::SnapshotRejection::DuplicateAlias));
        let mut changed = rows.clone(); changed.push(entry("new", "external"));
        assert_eq!(multi_launcher::plugins::snippets::snapshot_edit_decision(&changed, &rows, &candidate, Some((None, "Exact"))), Err(multi_launcher::plugins::snippets::SnapshotRejection::StaleSnapshot));
    }
    #[test]
    fn named_open_requires_unique_exact_alias_and_complete_snapshot() {
        let rows = vec![entry("Case", "one"), entry("other", "two")];
        assert_eq!(super::exact_named_index(&rows, &rows, "Case"), Some(0));
        assert_eq!(super::exact_named_index(&rows, &rows, "case"), None);
        let mut changed = rows.clone(); changed[1].text = "external".into();
        assert_eq!(super::exact_named_index(&changed, &rows, "Case"), None);
        let mut duplicate = rows.clone(); duplicate.push(entry("Case", "two"));
        assert_eq!(super::exact_named_index(&duplicate, &duplicate, "Case"), None);
    }
}
