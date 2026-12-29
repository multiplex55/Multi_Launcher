mod external_open;
mod editor_save;
pub mod find;

pub use editor_save::{EditorDestinationOccupied, EditorFirstSave, EditorSaveChoice, NoteSaveConflict, RefreshNoteConflict, write_editor_first_note_if};
pub use external_open::{build_nvim_command, build_wezterm_command, spawn_external};

use crate::actions::Action;
use crate::common::entity_ref::{EntityKind, EntityRef};
use crate::common::query::parse_query_filters;
use crate::common::slug::{register_slug, reset_slug_lookup, slugify, unique_slug};
use crate::linking::{
    EntityKey, LinkRef, LinkTarget, build_index_from_notes_and_todos, format_link_id,
};
use crate::plugin::Plugin;
use crate::plugins::todo::TODO_DATA;
use anyhow::Context;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Local;
use eframe::egui;
use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{SyncSender, TrySendError, sync_channel},
};
use std::thread::{self, JoinHandle};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteExternalOpen {
    Neither,
    Powershell,
    Notepad,
    Wezterm,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotePluginSettings {
    pub external_open: NoteExternalOpen,
    #[serde(default = "default_note_backlinks_enabled")]
    pub backlinks_enabled: bool,
    #[serde(default = "default_note_aliases_enabled")]
    pub aliases_enabled: bool,
    #[serde(default = "default_note_templates_enabled")]
    pub templates_enabled: bool,
}

fn default_note_backlinks_enabled() -> bool {
    true
}

fn default_note_aliases_enabled() -> bool {
    true
}

fn default_note_templates_enabled() -> bool {
    true
}

pub fn note_plugin_settings_with_backlinks(
    value: Option<&serde_json::Value>,
    backlinks_enabled: bool,
    aliases_enabled: bool,
    templates_enabled: bool,
) -> serde_json::Value {
    let mut cfg = value
        .cloned()
        .and_then(|v| serde_json::from_value::<NotePluginSettings>(v).ok())
        .unwrap_or_default();
    cfg.backlinks_enabled = backlinks_enabled;
    cfg.aliases_enabled = aliases_enabled;
    cfg.templates_enabled = templates_enabled;
    serde_json::to_value(cfg).unwrap_or_else(|_| {
        serde_json::json!({
            "external_open": NoteExternalOpen::Wezterm,
            "backlinks_enabled": backlinks_enabled,
            "aliases_enabled": aliases_enabled,
            "templates_enabled": templates_enabled,
        })
    })
}

impl Default for NotePluginSettings {
    fn default() -> Self {
        Self {
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub title: String,
    pub path: PathBuf,
    pub content: String,
    pub tags: Vec<String>,
    pub links: Vec<String>,
    pub slug: String,
    pub alias: Option<String>,
    pub aliases: Vec<String>,
    pub entity_refs: Vec<EntityRef>,
}

/// A stock `note rm` result bound to the exact note observed in the Notes
/// cache. The action keeps the existing title/alias projection while the
/// private receipt carries the checked removal authority.
pub struct CheckedNoteRemovalRow {
    action: Action,
    receipt: NoteRemovalReceipt,
}

impl CheckedNoteRemovalRow {
    pub fn action(&self) -> &Action {
        &self.action
    }
}

struct NoteRemovalReceipt {
    note: Note,
    #[cfg(windows)]
    directory: NoteRemovalDirectoryProof,
    #[cfg(windows)]
    file_identity: NoteRemovalFileIdentity,
}

#[cfg(windows)]
#[derive(Clone)]
struct NoteRemovalDirectoryProof {
    notes_path: PathBuf,
    configured_path: PathBuf,
    resolved_path: PathBuf,
    identities: Vec<crate::file_operations::NativeFileIdentity>,
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct NoteRemovalFileIdentity {
    file_id: crate::file_operations::NativeFileIdentity,
    creation_time: u64,
}

/// A note removal that committed to disk but could not publish the resulting
/// Notes cache. Callers can report the committed effect without retrying it.
pub enum CheckedNoteRemovalOutcome {
    Removed(Note),
    CommittedButCachePublicationFailed {
        removed: Note,
        cache_error: anyhow::Error,
    },
    /// The native disposition or its name effect could not be confirmed.
    /// The receipt is consumed; callers must inspect Notes before offering a
    /// new Remove action instead of retrying this effect automatically.
    EffectUncertain {
        note: Note,
        error: anyhow::Error,
    },
    /// The selected object was removed, then a note with the same exact slug
    /// appeared before the post-commit inventory was published.
    CommittedButNameReappeared {
        removed: Note,
        current: Note,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteLinkMenuTarget {
    pub slug: String,
    pub title: String,
    pub alias: Option<String>,
    pub aliases: Vec<String>,
}

impl NoteLinkMenuTarget {
    pub fn display_title(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.title)
    }

    pub fn search_text(&self) -> String {
        let mut text = self.title.clone();
        if let Some(alias) = &self.alias {
            text.push('\n');
            text.push_str(alias);
        }
        for alias in &self.aliases {
            text.push('\n');
            text.push_str(alias);
        }
        text.push('\n');
        text.push_str(&self.slug);
        text
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteTarget {
    Resolved(String),
    Broken,
    Ambiguous(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiReference {
    pub raw: String,
    pub target: String,
    pub resolved: NoteTarget,
}

#[derive(Default)]
pub struct NoteCache {
    /// All loaded notes.
    pub notes: Vec<Note>,
    /// Unique list of tags extracted from notes.
    pub tags: Vec<String>,
    /// Map of note slug -> notes that link to it (backlinks).
    pub links: HashMap<String, Vec<String>>,
    /// Lowercased contents for simple full-text search.
    pub index: Vec<String>,
    /// Map of lowercased note alias -> candidate note slugs for quick lookup.
    pub aliases: HashMap<String, Vec<String>>,
    /// Set of canonical note slugs for exact-existence checks.
    pub slug_set: HashSet<String>,
    /// Map of lowercased slug -> canonical slug.
    pub slug_map: HashMap<String, String>,
    /// Map of lowercased title -> candidate slugs.
    pub title_map: HashMap<String, Vec<String>>,
}

impl NoteCache {
    fn resolution_cache(mut notes: Vec<Note>) -> Self {
        let mut resolver = Self::default();
        for n in &mut notes {
            normalize_note_aliases(n);
            for a in &n.aliases {
                let entry = resolver.aliases.entry(a.to_lowercase()).or_default();
                if !entry.contains(&n.slug) {
                    entry.push(n.slug.clone());
                }
            }
            resolver.slug_set.insert(n.slug.clone());
            resolver.slug_map.insert(n.slug.to_lowercase(), n.slug.clone());
            resolver.title_map
                .entry(n.title.to_lowercase())
                .or_default()
                .push(n.slug.clone());
        }

        resolver.notes = notes;
        resolver
    }

    fn from_notes(notes: Vec<Note>) -> Self {
        let resolver = Self::resolution_cache(notes);
        let mut notes = resolver.notes.clone();
        let mut tag_set: HashSet<String> = HashSet::new();
        let mut link_map: HashMap<String, Vec<String>> = HashMap::new();
        for n in &mut notes {
            if n.tags.is_empty() {
                n.tags = extract_tags(&n.content);
            } else {
                n.tags = n.tags.iter().map(|t| t.to_lowercase()).collect();
            }
            tag_set.extend(n.tags.iter().cloned());
            let mut resolved: Vec<String> = resolve_wiki_references(&resolver, &n.content)
                .into_iter()
                .filter_map(|r| match r.resolved {
                    NoteTarget::Resolved(slug) if slug != n.slug => Some(slug),
                    _ => None,
                })
                .collect();
            resolved.sort();
            resolved.dedup();
            n.links = resolved;

            for target_slug in &n.links {
                let entry = link_map.entry(target_slug.clone()).or_default();
                if !entry.contains(&n.slug) {
                    entry.push(n.slug.clone());
                }
            }
        }

        let mut tags: Vec<String> = tag_set.into_iter().collect();
        tags.sort();

        let index = notes
            .iter()
            .map(|n| {
                let mut txt = n.title.to_lowercase();
                txt.push('\n');
                txt.push_str(&n.slug.to_lowercase());
                if let Some(a) = &n.alias {
                    txt.push('\n');
                    txt.push_str(&a.to_lowercase());
                }
                for a in &n.aliases {
                    txt.push('\n');
                    txt.push_str(&a.to_lowercase());
                }
                txt.push('\n');
                txt.push_str(&n.content.to_lowercase());
                txt
            })
            .collect();

        Self {
            notes,
            tags,
            links: link_map,
            index,
            ..resolver
        }
    }
}

static CACHE: Lazy<Arc<Mutex<NoteCache>>> =
    Lazy::new(|| Arc::new(Mutex::new(NoteCache::default())));
static NOTE_CACHE_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Read only the retained cache size without loading or copying note contents.
pub fn cached_note_count() -> Option<usize> {
    let cache = CACHE.try_lock().ok()?;
    NOTE_CACHE_READY.load(std::sync::atomic::Ordering::Acquire).then_some(cache.notes.len())
}

static TEMPLATE_CACHE: Lazy<Arc<Mutex<HashMap<String, String>>>> =
    Lazy::new(|| Arc::new(Mutex::new(HashMap::new())));

static NOTE_MUTATION_LOCK: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));
static TEMPLATE_MUTATION_LOCK: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

static TAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:[#@])([A-Za-z0-9_]+)").unwrap());
static WIKI_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[\[([^\]]+)\]\]").unwrap());
// Matches markdown image syntax `![alt](path)` capturing the path portion.
static IMAGE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"!\[[^\]]*\]\(([^)]+)\)").unwrap());
static NOTE_VERSION: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
type NoteReloadBeforePublishHook = Box<dyn FnOnce() + Send + 'static>;
#[cfg(test)]
static NOTE_RELOAD_BEFORE_PUBLISH_HOOK_ARMED: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static NOTE_RELOAD_BEFORE_PUBLISH_HOOK: Lazy<Mutex<Option<NoteReloadBeforePublishHook>>> =
    Lazy::new(|| Mutex::new(None));

#[cfg(test)]
type NoteSnapshotAfterRevisionHook = Box<dyn FnOnce(u64) + Send + 'static>;
#[cfg(test)]
static NOTE_SNAPSHOT_AFTER_REVISION_HOOK_ARMED: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static NOTE_SNAPSHOT_AFTER_REVISION_HOOK: Lazy<Mutex<Option<NoteSnapshotAfterRevisionHook>>> =
    Lazy::new(|| Mutex::new(None));

#[cfg(test)]
fn run_note_reload_before_publish_hook() {
    if !NOTE_RELOAD_BEFORE_PUBLISH_HOOK_ARMED.swap(false, Ordering::AcqRel) {
        return;
    }
    let hook = NOTE_RELOAD_BEFORE_PUBLISH_HOOK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(hook) = hook {
        hook();
    }
}

#[cfg(test)]
fn run_note_snapshot_after_revision_hook(version: u64) {
    if !NOTE_SNAPSHOT_AFTER_REVISION_HOOK_ARMED.swap(false, Ordering::AcqRel) {
        return;
    }
    let hook = NOTE_SNAPSHOT_AFTER_REVISION_HOOK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(hook) = hook {
        hook(version);
    }
}

#[cfg(test)]
type NoteSaveHook = dyn Fn(&std::path::Path, &[u8]) -> anyhow::Result<()> + Send + Sync;

#[cfg(test)]
static NOTE_SAVE_HOOK: Lazy<Mutex<Option<Box<NoteSaveHook>>>> = Lazy::new(|| Mutex::new(None));

#[cfg(test)]
type NoteRemoveHook = dyn Fn(&std::path::Path) -> anyhow::Result<()> + Send + Sync;

#[cfg(test)]
static NOTE_REMOVE_HOOK: Lazy<Mutex<Option<Box<NoteRemoveHook>>>> = Lazy::new(|| Mutex::new(None));

fn persist_note_file(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    #[cfg(test)]
    if let Some(hook) = NOTE_SAVE_HOOK
        .lock()
        .expect("note save hook lock poisoned")
        .as_ref()
    {
        return hook(path, bytes);
    }

    crate::common::atomic_file::save_atomic(path, bytes)
}

fn remove_note_file(path: &std::path::Path) -> anyhow::Result<()> {
    #[cfg(test)]
    if let Some(hook) = NOTE_REMOVE_HOOK
        .lock()
        .expect("note remove hook lock poisoned")
        .as_ref()
    {
        return hook(path);
    }

    std::fs::remove_file(path).map_err(Into::into)
}

#[cfg(test)]
type TemplateSaveHook = dyn Fn(&std::path::Path, &[u8]) -> anyhow::Result<()> + Send + Sync;

#[cfg(test)]
static TEMPLATE_SAVE_HOOK: Lazy<Mutex<Option<Box<TemplateSaveHook>>>> =
    Lazy::new(|| Mutex::new(None));

fn persist_template_file(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    #[cfg(test)]
    if let Some(hook) = TEMPLATE_SAVE_HOOK
        .lock()
        .expect("template save hook lock poisoned")
        .as_ref()
    {
        return hook(path, bytes);
    }

    crate::common::atomic_file::save_atomic(path, bytes)
}

fn extract_tags(content: &str) -> Vec<String> {
    extract_tags_matching(content, &TAG_RE)
}

pub fn extract_editor_web_links(content: &str) -> Vec<(String, String)> {
    static MARKDOWN_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[([^\]]+)\]\(([^)]+)\)").unwrap());
    static LINK_RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"([a-zA-Z][a-zA-Z0-9+.-]*://\S+|www\.\S+)").unwrap());

    let mut links: Vec<(String, String)> = Vec::new();

    for cap in MARKDOWN_RE.captures_iter(content) {
        let label = cap[1].to_string();
        let raw = cap[2].to_string();
        let url = if raw.starts_with("www.") {
            format!("https://{raw}")
        } else {
            raw.clone()
        };
        if url::Url::parse(&url)
            .ok()
            .filter(|u| u.scheme() == "https")
            .is_some()
        {
            links.push((label, url));
        }
    }

    let stripped = MARKDOWN_RE.replace_all(content, "");
    links.extend(LINK_RE.find_iter(&stripped).filter_map(|m| {
        let raw = m.as_str();
        let url = if raw.starts_with("www.") {
            format!("https://{raw}")
        } else {
            raw.to_string()
        };
        url::Url::parse(&url)
            .ok()
            .filter(|u| u.scheme() == "https")
            .map(|_| (raw.to_string(), url))
    }));

    links.sort();
    links.dedup();
    links
}


pub fn extract_editor_wiki_links(content: &str) -> Vec<String> {
    static WIKI_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[\[([^\]]+)\]\]").unwrap());
    let mut links: Vec<String> = WIKI_RE
        .captures_iter(content)
        .map(|c| c[1].to_string())
        .collect();
    links.sort();
    links.dedup();
    links
}


/// Tags shown in a note editor's live Details strip.
pub fn extract_editor_tags(content: &str) -> Vec<String> {
    static HASH_TAG: Lazy<Regex> = Lazy::new(|| Regex::new(r"#([A-Za-z0-9_]+)").unwrap());
    extract_tags_matching(content, &HASH_TAG)
}

fn extract_tags_matching(content: &str, pattern: &Regex) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    let mut in_code = false;
    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        for cap in pattern.captures_iter(line) {
            if let Some(tag) = cap.get(1) {
                tags.push(tag.as_str().to_lowercase());
            }
        }
    }
    tags.sort();
    tags.dedup();
    tags
}

fn content_without_fenced_code(content: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    for line in content.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            out.push('\n');
            continue;
        }
        if !in_code {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

fn extract_links(content: &str) -> Vec<String> {
    let searchable = content_without_fenced_code(content);
    let mut links: Vec<String> = WIKI_RE
        .captures_iter(&searchable)
        .map(|c| slugify(&c[1]))
        .collect();
    links.sort();
    links.dedup();
    links
}

pub fn extract_entity_refs(content: &str) -> Vec<EntityRef> {
    let searchable = content_without_fenced_code(content);
    let mut refs = Vec::new();
    for token in searchable.split_whitespace() {
        let token = token.trim_matches(|c: char| ",.;()[]{}<>`".contains(c));
        if let Some(slug) = token.strip_prefix("link://note/") {
            let id = slug
                .split(['#', '?'])
                .next()
                .unwrap_or(slug)
                .trim_matches('/');
            if !id.is_empty() {
                refs.push(EntityRef::new(EntityKind::Note, id.to_string(), None));
            }
            continue;
        }
        let token = token.strip_prefix('@').unwrap_or(token);
        if let Some((kind, id)) = token.split_once(':') {
            let kind = match kind.to_ascii_lowercase().as_str() {
                "todo" => EntityKind::Todo,
                "event" => EntityKind::Event,
                "note" => EntityKind::Note,
                _ => continue,
            };
            if !id.trim().is_empty() {
                refs.push(EntityRef::new(kind, id.trim().to_string(), None));
            }
        }
    }
    refs.sort_by(|a, b| a.id.cmp(&b.id));
    refs.dedup_by(|a, b| a.kind == b.kind && a.id == b.id);
    refs
}

fn parse_wiki_references(content: &str) -> Vec<String> {
    WIKI_RE
        .captures_iter(content)
        .filter_map(|cap| cap.get(1).map(|m| m.as_str().trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect()
}

fn target_from_reference(raw: &str) -> &str {
    raw.split('|').next().unwrap_or(raw).trim()
}

fn path_matches_note(path_query: &str, note: &Note) -> bool {
    let q = path_query.trim().trim_start_matches("./").to_lowercase();
    if q.is_empty() {
        return false;
    }
    let file_name = note
        .path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    let full = note.path.to_string_lossy().to_lowercase();
    file_name == q || full.ends_with(&q)
}

fn resolve_target(cache: &NoteCache, query: &str) -> NoteTarget {
    let query = query.trim();
    if query.is_empty() {
        return NoteTarget::Broken;
    }
    let query_lower = query.to_lowercase();
    if let Some(slugs) = cache.aliases.get(&query_lower) {
        return match slugs.as_slice() {
            [slug] => NoteTarget::Resolved(slug.clone()),
            [] => NoteTarget::Broken,
            _ => NoteTarget::Ambiguous(slugs.clone()),
        };
    }
    if let Some(slug) = query_lower.strip_prefix("slug:") {
        let slug = slug.trim();
        return if cache.slug_set.contains(slug) {
            NoteTarget::Resolved(slug.to_string())
        } else {
            NoteTarget::Broken
        };
    }
    if let Some(path) = query_lower.strip_prefix("path:") {
        let mut matches: Vec<String> = cache
            .notes
            .iter()
            .filter(|n| path_matches_note(path, n))
            .map(|n| n.slug.clone())
            .collect();
        matches.sort();
        matches.dedup();
        return match matches.len() {
            0 => NoteTarget::Broken,
            1 => NoteTarget::Resolved(matches.remove(0)),
            _ => NoteTarget::Ambiguous(matches),
        };
    }
    if let Some(slug) = cache.slug_map.get(&query_lower) {
        return NoteTarget::Resolved(slug.clone());
    }

    if let Some(title_matches) = cache.title_map.get(&query_lower) {
        if title_matches.len() == 1 {
            return NoteTarget::Resolved(title_matches[0].clone());
        }
        if !title_matches.is_empty() {
            return NoteTarget::Ambiguous(title_matches.clone());
        }
    }

    let slug = slugify(query);
    if cache.slug_set.contains(&slug) {
        NoteTarget::Resolved(slug)
    } else {
        NoteTarget::Broken
    }
}

fn resolve_wiki_references(cache: &NoteCache, content: &str) -> Vec<WikiReference> {
    let mut refs = Vec::new();
    for raw in parse_wiki_references(content) {
        let target = target_from_reference(&raw).to_string();
        refs.push(WikiReference {
            raw,
            resolved: resolve_target(cache, &target),
            target,
        });
    }
    refs
}

fn format_link_row(
    notes: &[Note],
    todos: &[crate::plugins::todo::TodoEntry],
    link: &LinkRef,
    status: &str,
) -> Action {
    let title = match link.target_type {
        LinkTarget::Note => notes
            .iter()
            .find(|n| n.slug == link.target_id)
            .map(|n| n.alias.as_ref().unwrap_or(&n.title).clone())
            .unwrap_or_else(|| link.target_id.clone()),
        LinkTarget::Todo => todos
            .iter()
            .find(|t| t.id == link.target_id)
            .map(|t| t.text.clone())
            .unwrap_or_else(|| link.target_id.clone()),
        _ => link
            .display_text
            .clone()
            .unwrap_or_else(|| link.target_id.clone()),
    };
    let anchor = link.anchor.clone().unwrap_or_else(|| "-".into());
    let action = match link.target_type {
        LinkTarget::Note => format!("note:open:{}", link.target_id),
        LinkTarget::Todo => format!("query:todo links id:{}", link.target_id),
        _ => format!("link:open:{}", format_link_id(link)),
    };
    Action {
        label: format!(
            "type={} | title={} | target={} | anchor={} | status={}",
            match link.target_type {
                LinkTarget::Note => "note",
                LinkTarget::Todo => "todo",
                LinkTarget::Bookmark => "bookmark",
                LinkTarget::Layout => "layout",
                LinkTarget::File => "file",
            },
            title,
            format_link_id(link),
            anchor,
            status
        ),
        desc: "Links".into(),
        action,
        args: None,
    }
}

pub fn resolve_note_query(query: &str) -> NoteTarget {
    CACHE
        .lock()
        .map(|cache| resolve_target(&cache, query))
        .unwrap_or(NoteTarget::Broken)
}

pub fn note_backlinks(slug: &str) -> Vec<Note> {
    CACHE
        .lock()
        .ok()
        .map(|cache| {
            cache
                .links
                .get(slug)
                .into_iter()
                .flat_map(|v| v.iter())
                .filter_map(|s| cache.notes.iter().find(|n| n.slug == *s).cloned())
                .collect()
        })
        .unwrap_or_default()
}

/// Return the number of notes linking to the exact canonical slug without
/// cloning the linked note bodies.
pub fn note_backlink_count(slug: &str) -> anyhow::Result<usize> {
    let cache = CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("note cache lock poisoned while counting backlinks"))?;
    Ok(cache.links.get(slug).map_or(0, Vec::len))
}

pub fn note_refs_for(slug: &str) -> Vec<WikiReference> {
    CACHE
        .lock()
        .ok()
        .and_then(|cache| {
            cache
                .notes
                .iter()
                .find(|n| n.slug == slug)
                .map(|n| resolve_wiki_references(&cache, &n.content))
        })
        .unwrap_or_default()
}

pub fn note_relationship_edges() -> Vec<(String, String)> {
    CACHE
        .lock()
        .ok()
        .map(|cache| {
            let mut edges = Vec::new();
            for n in &cache.notes {
                for to in &n.links {
                    edges.push((n.slug.clone(), to.clone()));
                }
            }
            edges
        })
        .unwrap_or_default()
}

pub fn extract_alias(content: &str) -> Option<String> {
    extract_aliases(content).into_iter().next()
}

/// An explicit alias edit changes the primary alias used by persistence.
/// Retain the original content and path for the checked write's disk comparison.
pub fn sync_edited_aliases(note: &mut Note, draft: &str) {
    note.aliases = extract_aliases(draft);
    note.alias = note.aliases.first().cloned();
}

pub fn extract_aliases(content: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    for line in content.lines().skip(1).take_while(|l| !l.trim().is_empty()) {
        let trimmed = line.trim_start();
        if let Some(alias) = trimmed.strip_prefix("Alias:") {
            aliases.push(alias.trim().to_string());
        } else if let Some(alias_list) = trimmed.strip_prefix("Aliases:") {
            aliases.extend(
                alias_list
                    .split(',')
                    .map(str::trim)
                    .filter(|alias| !alias.is_empty())
                    .map(str::to_string),
            );
        }
    }
    dedup_aliases(aliases)
}

fn dedup_aliases(aliases: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut deduped = Vec::new();
    for alias in aliases {
        let alias = alias.trim();
        if alias.is_empty() {
            continue;
        }
        if seen.insert(alias.to_lowercase()) {
            deduped.push(alias.to_string());
        }
    }
    deduped
}

fn normalize_note_aliases(note: &mut Note) {
    let mut aliases = Vec::new();
    if let Some(alias) = &note.alias {
        aliases.push(alias.clone());
    }
    aliases.extend(note.aliases.clone());
    if !note.content.is_empty() {
        aliases.extend(extract_aliases(&note.content));
    }
    note.aliases = dedup_aliases(aliases);
    note.alias = note.aliases.first().cloned();
}

pub fn template_dir() -> PathBuf {
    template_dir_configuration().0
}

pub(crate) fn template_dir_configuration() -> (PathBuf, bool) {
    match std::env::var("ML_NOTE_TEMPLATES_DIR") {
        Ok(dir) => (PathBuf::from(dir), true),
        Err(_) => (
            dirs_next::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".multi_launcher")
                .join("templates"),
            false,
        ),
    }
}

pub fn validate_template_name(name: &str) -> anyhow::Result<&str> {
    let name = name.trim();
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || std::path::Path::new(name).is_absolute()
    {
        anyhow::bail!("invalid note template name: {name}");
    }
    Ok(name)
}

pub fn template_path(name: &str) -> anyhow::Result<PathBuf> {
    let name = validate_template_name(name)?;
    Ok(template_dir().join(format!("{name}.md")))
}

fn load_templates() -> anyhow::Result<HashMap<String, String>> {
    let dir = template_dir();
    let mut map = HashMap::new();
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
        return Ok(map);
    }
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        if let Some(name) = path.file_stem().and_then(|s| s.to_str()) {
            if validate_template_name(name).is_err() {
                continue;
            }
            if let Ok(content) = std::fs::read_to_string(&path) {
                map.insert(name.to_string(), content);
            }
        }
    }
    Ok(map)
}

pub fn list_templates() -> anyhow::Result<Vec<String>> {
    let mut names: Vec<String> = load_templates()?.into_keys().collect();
    names.sort();
    Ok(names)
}

pub fn reload_templates() -> anyhow::Result<()> {
    let templates = load_templates()?;
    if let Ok(mut guard) = TEMPLATE_CACHE.lock() {
        *guard = templates;
    }
    Ok(())
}

fn refresh_template_cache() -> anyhow::Result<()> {
    reload_templates()
}

pub fn get_template(name: &str) -> Option<String> {
    let name = validate_template_name(name).ok()?;
    TEMPLATE_CACHE
        .lock()
        .ok()
        .and_then(|m| m.get(name).cloned())
}

pub fn expand_template_variables<Tz: chrono::TimeZone>(
    template: &str,
    title: &str,
    slug: &str,
    now: chrono::DateTime<Tz>,
) -> String
where
    Tz::Offset: std::fmt::Display,
{
    template
        .replace("{{title}}", title)
        .replace("{{slug}}", slug)
        .replace("{{date}}", slug)
        .replace("{{datetime}}", &now.format("%Y-%m-%d %H:%M:%S").to_string())
        .replace("{{year}}", &now.format("%Y").to_string())
        .replace("{{month}}", &now.format("%m").to_string())
        .replace("{{day}}", &now.format("%d").to_string())
        .replace("{{time}}", &now.format("%H:%M:%S").to_string())
}

pub fn save_template(name: &str, content: &str) -> anyhow::Result<()> {
    let name = validate_template_name(name)?.to_string();
    let path = template_path(&name)?;
    let _mutation = TEMPLATE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note template mutation lock poisoned"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    persist_template_file(&path, content.as_bytes())
        .with_context(|| format!("save note template {}", path.display()))?;
    if let Ok(mut templates) = TEMPLATE_CACHE.lock() {
        templates.insert(name, content.to_string());
    }
    Ok(())
}

pub fn delete_template(name: &str) -> anyhow::Result<()> {
    delete_template_inner(name, None).map(|_| ())
}

/// Returns false when the reviewed file disappeared or its contents changed.
pub fn delete_template_if_unchanged(name: &str, reviewed: &str) -> anyhow::Result<bool> {
    delete_template_inner(name, Some(reviewed))
}

fn delete_template_inner(name: &str, reviewed: Option<&str>) -> anyhow::Result<bool> {
    let name = validate_template_name(name)?.to_string();
    let path = template_path(&name)?;
    let _mutation = TEMPLATE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note template mutation lock poisoned"))?;
    if let Some(expected) = reviewed {
        match std::fs::read(&path) {
            Ok(bytes) if bytes == expected.as_bytes() => {}
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        }
        std::fs::remove_file(path)?;
    } else if path.exists() {
        std::fs::remove_file(path)?;
    }
    if let Ok(mut templates) = TEMPLATE_CACHE.lock() {
        templates.remove(&name);
    }
    Ok(true)
}

pub fn notes_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("ML_NOTES_DIR") {
        return PathBuf::from(dir);
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("notes")
}

/// Path to the assets directory inside the notes folder.
///
/// This directory stores images referenced from notes. The directory is
/// created if it does not already exist.
pub fn assets_dir() -> PathBuf {
    let dir = notes_dir().join("assets");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Encode an RGBA image as a uniquely named PNG in the notes assets directory.
///
/// The returned value is the asset's file name, not its full path. The final
/// file is installed without replacing any existing asset.
pub fn save_note_image_asset(image: &image::RgbaImage) -> anyhow::Result<String> {
    save_note_image_asset_at(image, Local::now())
}

fn save_note_image_asset_at(
    image: &image::RgbaImage,
    timestamp: chrono::DateTime<Local>,
) -> anyhow::Result<String> {
    save_note_image_asset_in_dir_at(image, &notes_dir().join("assets"), timestamp)
}

/// Directory-injected implementation used by the panel's integration test. Keeping the
/// destination explicit avoids changing `ML_NOTES_DIR` (and therefore avoids cross-test races).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn save_note_image_asset_in_dir_at(
    image: &image::RgbaImage,
    dir: &std::path::Path,
    timestamp: chrono::DateTime<Local>,
) -> anyhow::Result<String> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("create note assets directory {}", dir.display()))?;

    // Keep staging and destination on the same filesystem. The temporary name
    // deliberately does not have a .png extension, so an interrupted encode
    // can never be mistaken for a finished asset.
    let mut staged = tempfile::Builder::new()
        .prefix(".note-image-staging-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .with_context(|| format!("create staged note image in {}", dir.display()))?;
    image::DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut staged, image::ImageOutputFormat::Png)
        .context("encode staged note image as PNG")?;
    staged
        .flush()
        .context("flush staged note image before finalization")?;

    let stem = format!("note-image-{}", timestamp.format("%Y%m%d-%H%M%S%.3f"));
    let mut candidate_number = 1usize;
    loop {
        let filename = if candidate_number == 1 {
            format!("{stem}.png")
        } else {
            format!("{stem}-{candidate_number}.png")
        };
        let destination = dir.join(&filename);
        match staged.persist_noclobber(&destination) {
            Ok(_) => return Ok(filename),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                staged = error.file;
                candidate_number += 1;
            }
            Err(error) => {
                return Err(error.error)
                    .with_context(|| format!("finalize note image at {}", destination.display()));
            }
        }
    }
}

/// Return a sorted list of image file names located in [`assets_dir`].
///
/// Only common image extensions are considered.
pub fn image_files() -> Vec<String> {
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(assets_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && let Some(ext) = path.extension().and_then(|s| s.to_str())
            {
                let ext = ext.to_ascii_lowercase();
                // Only allow formats supported by `egui`/`image` for rendering.
                if matches!(
                    ext.as_str(),
                    "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp"
                ) && let Some(name) = path.file_name().and_then(|s| s.to_str())
                {
                    files.push(name.to_string());
                }
            }
        }
    }
    files.sort();
    files
}

/// Return a list of asset filenames that are not referenced by any note.
///
/// This scans all notes for markdown image links using [`IMAGE_RE`] and
/// compares the referenced files to the contents of [`assets_dir`]. Only files
/// directly inside the assets directory are considered.
pub fn unused_assets() -> Vec<String> {
    unreferenced_asset_names(load_notes().unwrap_or_default())
}

/// Compute the unused inventory only after reading the note references successfully.
pub fn checked_unused_assets() -> anyhow::Result<Vec<String>> {
    Ok(unreferenced_asset_names(load_notes()?))
}

fn unreferenced_asset_names(notes: Vec<Note>) -> Vec<String> {
    let mut referenced = HashSet::new();
    for note in notes {
        for cap in IMAGE_RE.captures_iter(&note.content) {
            let target = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            // Remove optional width specifier like `path|300`
            let (path, _) = target.split_once('|').unwrap_or((target, ""));
            if let Some(stripped) = path.strip_prefix("assets/")
                && let Some(name) = std::path::Path::new(stripped)
                    .file_name()
                    .and_then(|s| s.to_str())
            {
                referenced.insert(name.to_string());
            }
        }
    }
    image_files()
        .into_iter()
        .filter(|f| !referenced.contains(f))
        .collect()
}

/// Revalidate the current reference inventory before deleting a selected asset.
pub fn remove_unused_asset_if(name: &str, current: impl Fn() -> bool) -> anyhow::Result<()> {
    let _mutation = NOTE_MUTATION_LOCK.lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    anyhow::ensure!(current(), "Unused Assets selection was superseded");
    anyhow::ensure!(checked_unused_assets()?.iter().any(|asset| asset == name),
        "The asset is now referenced, missing, or no longer supported");
    let path = assets_dir().join(name);
    anyhow::ensure!(std::fs::symlink_metadata(&path)?.file_type().is_file(),
        "The selected asset is no longer a regular file");
    anyhow::ensure!(current(), "Unused Assets selection was superseded");
    std::fs::remove_file(path)?;
    Ok(())
}

pub fn load_notes() -> anyhow::Result<Vec<Note>> {
    let dir = notes_dir();
    std::fs::create_dir_all(&dir)?;
    load_notes_in_dir(&dir, &dir)
}

/// Read notes from a pinned directory while preserving the canonical path
/// spelling returned by the configured Notes location. The caller owns any
/// required directory-creation policy.
fn load_notes_in_dir(
    scan_dir: &std::path::Path,
    note_path_root: &std::path::Path,
) -> anyhow::Result<Vec<Note>> {
    let mut notes = Vec::new();
    for entry in std::fs::read_dir(scan_dir)? {
        let entry = entry?;
        let path = note_path_root.join(entry.file_name());
        if path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        let slug = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let content = std::fs::read_to_string(entry.path())?;
        let aliases = extract_aliases(&content);
        let alias = aliases.first().cloned();
        let title = content
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("# "))
            .map(|s| s.to_string())
            .unwrap_or_else(|| slug.replace('-', " "));
        let tags = extract_tags(&content);
        let links = extract_links(&content);
        let entity_refs = extract_entity_refs(&content);
        notes.push(Note {
            title,
            path,
            content,
            tags,
            links,
            slug,
            alias,
            aliases,
            entity_refs,
        });
    }
    Ok(notes)
}

pub fn refresh_cache() -> anyhow::Result<()> {
    let _mutation = NOTE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned before cache refresh"))?;
    let notes = load_notes().context("load notes before refreshing the cache")?;
    #[cfg(test)]
    run_note_reload_before_publish_hook();
    publish_note_cache(notes).context("publish refreshed notes cache")?;
    Ok(())
}

/// Replace the cache while its lock is held. A changed note list is assigned
/// before the matching revision bump; equal content leaves both untouched.
fn replace_note_cache_locked(current: &mut NoteCache, next: NoteCache) -> Option<NoteCache> {
    if current.notes == next.notes {
        return None;
    }
    let previous = std::mem::replace(current, next);
    bump_note_version();
    Some(previous)
}

fn publish_note_cache(notes: Vec<Note>) -> anyhow::Result<bool> {
    let next = NoteCache::from_notes(notes);
    let mut current = CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("note cache lock poisoned while publishing notes"))?;
    let changed = replace_note_cache_locked(&mut current, next).is_some();
    NOTE_CACHE_READY.store(true, std::sync::atomic::Ordering::Release);
    Ok(changed)
}

fn bump_note_version() {
    NOTE_VERSION.fetch_add(1, Ordering::SeqCst);
}

pub fn note_version() -> u64 {
    NOTE_VERSION.load(Ordering::SeqCst)
}

/// A coherent set of display labels for notes that already claim `alias`.
///
/// The revision, alias candidates, and ordered note entries are read while one
/// cache lock is held. `None` means there is no conflicting slug after
/// excluding the current draft; `Some` preserves the cache's note order and
/// duplicate source entries.
pub fn note_alias_conflict_display_labels(
    alias: &str,
    excluded_slug: &str,
) -> anyhow::Result<(u64, Option<Vec<String>>)> {
    #[cfg(test)]
    let query_started = note_alias_conflict_query_test_started();
    #[cfg(test)]
    let mut observed = NoteAliasConflictQueryTestStats::default();

    let normalized_alias = alias.trim().to_lowercase();
    #[cfg(test)]
    if take_note_alias_conflict_query_failure_for_test() {
        finish_note_alias_conflict_query_test(query_started, false, observed);
        return Err(anyhow::anyhow!(
            "note cache conflict-label query failed in the scoped test seam"
        ));
    }

    #[cfg(test)]
    let lock_wait_started = query_started.map(|_| std::time::Instant::now());
    let cache = match CACHE.lock() {
        Ok(cache) => cache,
        Err(_) => {
            #[cfg(test)]
            {
                observed.lock_wait_nanos = lock_wait_started
                    .map(|started| elapsed_nanos(started.elapsed()))
                    .unwrap_or(0);
                finish_note_alias_conflict_query_test(query_started, false, observed);
            }
            return Err(anyhow::anyhow!(
                "note cache lock poisoned while querying alias conflicts"
            ));
        }
    };
    #[cfg(test)]
    {
        observed.lock_wait_nanos = lock_wait_started
            .map(|started| elapsed_nanos(started.elapsed()))
            .unwrap_or(0);
    }
    #[cfg(test)]
    let lock_hold_started = query_started.map(|_| std::time::Instant::now());

    let revision = NOTE_VERSION.load(Ordering::SeqCst);
    #[cfg(test)]
    {
        observed.note_revision = revision;
    }
    #[cfg(test)]
    run_note_alias_conflict_query_test_hook();

    let mut conflicting_slugs = HashSet::new();
    if let Some(slugs) = cache.aliases.get(&normalized_alias) {
        #[cfg(test)]
        {
            observed.candidate_entries = slugs.len() as u64;
        }
        for slug in slugs {
            #[cfg(test)]
            {
                observed.candidate_slugs_examined =
                    observed.candidate_slugs_examined.saturating_add(1);
            }
            if slug.as_str() != excluded_slug {
                conflicting_slugs.insert(slug.as_str());
            }
        }
    }

    let labels = if conflicting_slugs.is_empty() {
        None
    } else {
        let mut labels = Vec::new();
        for note in &cache.notes {
            #[cfg(test)]
            {
                observed.notes_visited = observed.notes_visited.saturating_add(1);
            }
            if conflicting_slugs.contains(note.slug.as_str()) {
                labels.push(note_display_with_secondary(note));
            }
        }
        #[cfg(test)]
        {
            observed.labels_returned = labels.len() as u64;
            observed.label_bytes = labels
                .iter()
                .map(|label| label.len() as u64)
                .fold(0, u64::saturating_add);
        }
        Some(labels)
    };

    #[cfg(test)]
    {
        observed.lock_hold_nanos = lock_hold_started
            .map(|started| elapsed_nanos(started.elapsed()))
            .unwrap_or(0);
    }
    drop(cache);
    #[cfg(test)]
    finish_note_alias_conflict_query_test(query_started, true, observed);
    Ok((revision, labels))
}

/// Format a note label using its primary alias when one is available.
fn note_display_with_secondary(note: &Note) -> String {
    if let Some(alias) = note
        .alias
        .as_deref()
        .filter(|alias| !alias.trim().is_empty())
    {
        format!("{alias} ({} · {})", note.title, note.slug)
    } else {
        format!("{} ({})", note.title, note.slug)
    }
}

#[cfg(test)]
fn elapsed_nanos(duration: std::time::Duration) -> u64 {
    duration.as_nanos().min(u64::MAX as u128) as u64
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NoteAliasConflictQueryTestStats {
    pub calls: u64,
    pub successes: u64,
    pub failures: u64,
    pub lock_wait_nanos: u64,
    pub lock_hold_nanos: u64,
    pub candidate_entries: u64,
    pub candidate_slugs_examined: u64,
    pub notes_visited: u64,
    pub labels_returned: u64,
    pub label_bytes: u64,
    pub query_nanos: u64,
    pub note_revision: u64,
}

#[cfg(test)]
thread_local! {
    static NOTE_ALIAS_CONFLICT_QUERY_TEST_STATS:
        std::cell::RefCell<Option<NoteAliasConflictQueryTestStats>> = const { std::cell::RefCell::new(None) };
    static NOTE_ALIAS_CONFLICT_QUERY_FAIL_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static NOTE_ALIAS_CONFLICT_QUERY_TEST_HOOK:
        std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
}

#[cfg(test)]
pub(crate) struct NoteAliasConflictQueryTestObserver;

#[cfg(test)]
impl NoteAliasConflictQueryTestObserver {
    pub(crate) fn begin() -> Self {
        NOTE_ALIAS_CONFLICT_QUERY_TEST_STATS.with(|slot| {
            let mut slot = slot.borrow_mut();
            assert!(
                slot.is_none(),
                "alias conflict query observer is already active"
            );
            *slot = Some(NoteAliasConflictQueryTestStats::default());
        });
        Self
    }

    pub(crate) fn snapshot(&self) -> NoteAliasConflictQueryTestStats {
        NOTE_ALIAS_CONFLICT_QUERY_TEST_STATS.with(|slot| {
            slot.borrow()
                .as_ref()
                .copied()
                .expect("alias conflict query observer remains active")
        })
    }
}

#[cfg(test)]
impl Drop for NoteAliasConflictQueryTestObserver {
    fn drop(&mut self) {
        NOTE_ALIAS_CONFLICT_QUERY_TEST_STATS.with(|slot| {
            slot.borrow_mut().take();
        });
    }
}

#[cfg(test)]
fn note_alias_conflict_query_test_started() -> Option<std::time::Instant> {
    NOTE_ALIAS_CONFLICT_QUERY_TEST_STATS
        .with(|slot| slot.borrow().is_some().then(std::time::Instant::now))
}

#[cfg(test)]
fn finish_note_alias_conflict_query_test(
    started: Option<std::time::Instant>,
    success: bool,
    mut sample: NoteAliasConflictQueryTestStats,
) {
    let Some(started) = started else {
        return;
    };
    sample.calls = 1;
    sample.successes = u64::from(success);
    sample.failures = u64::from(!success);
    sample.query_nanos = elapsed_nanos(started.elapsed());
    NOTE_ALIAS_CONFLICT_QUERY_TEST_STATS.with(|slot| {
        if let Some(total) = slot.borrow_mut().as_mut() {
            total.calls = total.calls.saturating_add(sample.calls);
            total.successes = total.successes.saturating_add(sample.successes);
            total.failures = total.failures.saturating_add(sample.failures);
            total.lock_wait_nanos = total.lock_wait_nanos.saturating_add(sample.lock_wait_nanos);
            total.lock_hold_nanos = total.lock_hold_nanos.saturating_add(sample.lock_hold_nanos);
            total.candidate_entries = total
                .candidate_entries
                .saturating_add(sample.candidate_entries);
            total.candidate_slugs_examined = total
                .candidate_slugs_examined
                .saturating_add(sample.candidate_slugs_examined);
            total.notes_visited = total.notes_visited.saturating_add(sample.notes_visited);
            total.labels_returned = total.labels_returned.saturating_add(sample.labels_returned);
            total.label_bytes = total.label_bytes.saturating_add(sample.label_bytes);
            total.query_nanos = total.query_nanos.saturating_add(sample.query_nanos);
            total.note_revision = sample.note_revision;
        }
    });
}

#[cfg(test)]
pub(crate) struct NoteAliasConflictQueryFailureGuard;

#[cfg(test)]
pub(crate) fn fail_next_note_alias_conflict_query_for_test() -> NoteAliasConflictQueryFailureGuard {
    NOTE_ALIAS_CONFLICT_QUERY_FAIL_NEXT.with(|pending| {
        assert!(
            !pending.replace(true),
            "a scoped query failure is already armed"
        );
    });
    NoteAliasConflictQueryFailureGuard
}

#[cfg(test)]
impl Drop for NoteAliasConflictQueryFailureGuard {
    fn drop(&mut self) {
        NOTE_ALIAS_CONFLICT_QUERY_FAIL_NEXT.with(|pending| pending.set(false));
    }
}

#[cfg(test)]
fn take_note_alias_conflict_query_failure_for_test() -> bool {
    NOTE_ALIAS_CONFLICT_QUERY_FAIL_NEXT.with(|pending| pending.replace(false))
}

#[cfg(test)]
fn run_note_alias_conflict_query_test_hook() {
    let hook = NOTE_ALIAS_CONFLICT_QUERY_TEST_HOOK.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

/// Publish a deterministic in-memory cache through the real owner path while
/// retaining the original cache for isolated workload-test cleanup.
#[cfg(test)]
pub(crate) fn publish_note_cache_for_test(notes: Vec<Note>) -> NoteCachePublicationGuard {
    let next = NoteCache::from_notes(notes);
    let original = {
        let mut guard = CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let original = std::mem::replace(&mut *guard, next);
        if original.notes != guard.notes {
            bump_note_version();
        }
        original
    };
    NoteCachePublicationGuard(Some(original))
}

/// Build the canonical cache candidate without publishing it globally.
///
/// Track C's test-only projection gate uses this seam to compare equal and
/// changed local candidate construction/replacement costs while keeping the
/// process-wide cache and revision untouched.
#[cfg(test)]
pub(crate) fn build_note_cache_candidate_for_test(notes: Vec<Note>) -> NoteCache {
    NoteCache::from_notes(notes)
}

#[cfg(test)]
pub(crate) struct NoteCachePublicationGuard(Option<NoteCache>);

#[cfg(test)]
impl Drop for NoteCachePublicationGuard {
    fn drop(&mut self) {
        if let Some(original) = self.0.take() {
            let mut guard = CACHE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.notes != original.notes {
                *guard = original;
                bump_note_version();
            }
        }
    }
}

/// Return `(revision, notes)` captured together under the cache lock.
///
/// Each materially changed publication assigns the new notes and increments
/// the revision once while holding that lock; an equal publication changes
/// neither. This helper does no disk I/O and is the consistent API for callers
/// that need to associate derived work with a note revision.
pub fn note_cache_snapshot_with_version() -> anyhow::Result<(u64, Vec<Note>)> {
    let perf_enabled = crate::performance::enabled();
    let wait_started = crate::performance::started_if(perf_enabled);
    let cache = match CACHE.lock() {
        Ok(cache) => cache,
        Err(_) => {
            if let Some(wait_started) = wait_started {
                crate::performance::record_metric_sample(
                    crate::performance::Metric::NoteSnapshot,
                    0,
                    std::time::Duration::ZERO,
                    Some(wait_started.elapsed()),
                );
                crate::performance::record_metric_outcome(
                    crate::performance::Metric::NoteSnapshot,
                    crate::performance::MetricOutcome::Error,
                );
            }
            return Err(anyhow::anyhow!(
                "note cache lock poisoned while taking a versioned snapshot"
            ));
        }
    };
    let lock_wait = wait_started.map(|started| started.elapsed());
    let hold_started = perf_enabled.then(std::time::Instant::now);
    let version = NOTE_VERSION.load(Ordering::SeqCst);
    #[cfg(test)]
    run_note_snapshot_after_revision_hook(version);

    if !perf_enabled {
        return Ok((version, cache.notes.clone()));
    }

    let estimated_bytes = cache
        .notes
        .iter()
        .map(estimated_note_clone_bytes)
        .fold(0_usize, usize::saturating_add);
    let notes = cache.notes.clone();
    let hold_time = hold_started
        .expect("enabled note snapshot records its cache hold start")
        .elapsed();
    drop(cache);
    crate::performance::record_metric_sample(
        crate::performance::Metric::NoteSnapshot,
        u64::try_from(estimated_bytes).unwrap_or(u64::MAX),
        hold_time,
        lock_wait,
    );
    Ok((version, notes))
}

/// Snapshot Browse rows and their backlink counts under one cache revision.
pub fn quick_note_browse_snapshot() -> anyhow::Result<(u64, Vec<(Note, usize)>)> {
    let cache = CACHE.lock()
        .map_err(|_| anyhow::anyhow!("note cache lock poisoned while taking a Browse snapshot"))?;
    let version = NOTE_VERSION.load(Ordering::SeqCst);
    let rows = cache.notes.iter().map(|note| {
        let backlinks = cache.links.get(&note.slug).map_or(0, Vec::len);
        (note.clone(), backlinks)
    }).collect();
    Ok((version, rows))
}

pub fn quick_note_metadata(note: &Note, backlinks: Option<usize>, checkboxes: usize) -> String {
    let slug = if note.slug.is_empty() { "unsaved" } else { &note.slug };
    let mut meta = format!("slug: {slug}");
    if !note.tags.is_empty() {
        meta.push_str(&format!(" · tags: {}", note.tags.join(", ")));
    }
    if let Some(backlinks) = backlinks.filter(|_| !note.slug.is_empty()) {
        meta.push_str(&format!(" · {backlinks} backlinks"));
    }
    if checkboxes > 0 {
        meta.push_str(&format!(" · {checkboxes} checkboxes"));
    }
    meta
}

pub fn is_quick_note_checkbox_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("- [ ] ") || trimmed.starts_with("- [x] ") || trimmed.starts_with("- [X] ")
}

/// Return a snapshot of notes from the in-memory cache without hitting disk.
///
/// This compatibility wrapper retains the historical empty-on-poison behavior;
/// callers that need to distinguish a failed snapshot should use
/// [`note_cache_snapshot_with_version`].
pub fn note_cache_snapshot() -> Vec<Note> {
    note_cache_snapshot_with_version()
        .map(|(_, notes)| notes)
        .unwrap_or_default()
}

fn estimated_note_clone_bytes(note: &Note) -> usize {
    use std::mem::size_of;

    let string_bytes = note
        .tags
        .iter()
        .chain(&note.links)
        .chain(&note.aliases)
        .map(String::len)
        .fold(0_usize, usize::saturating_add);
    let entity_bytes = note
        .entity_refs
        .iter()
        .map(|entity| {
            size_of::<crate::common::entity_ref::EntityRef>()
                .saturating_add(entity.id.len())
                .saturating_add(entity.title.as_ref().map_or(0, String::len))
        })
        .fold(0_usize, usize::saturating_add);

    size_of::<Note>()
        .saturating_add(note.path.as_os_str().len())
        .saturating_add(note.title.len())
        .saturating_add(note.content.len())
        .saturating_add(note.slug.len())
        .saturating_add(note.alias.as_ref().map_or(0, String::len))
        .saturating_add(
            note.tags
                .len()
                .saturating_add(note.links.len())
                .saturating_add(note.aliases.len())
                .saturating_mul(size_of::<String>()),
        )
        .saturating_add(string_bytes)
        .saturating_add(entity_bytes)
}

/// Return the cached lowercased alias -> note slug map without hitting disk.
pub fn note_alias_map_snapshot() -> HashMap<String, Vec<String>> {
    let snapshot = CACHE.lock().map(|cache| cache.aliases.clone());
    #[cfg(test)]
    record_note_alias_snapshot_for_test(snapshot.as_ref().ok().map(|aliases| aliases.len()));
    snapshot.unwrap_or_default()
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NoteAliasSnapshotTestStats {
    pub calls: u64,
    pub key_entries: u64,
    pub failures: u64,
}

#[cfg(test)]
thread_local! {
    static NOTE_ALIAS_SNAPSHOT_TEST_STATS: std::cell::RefCell<Option<NoteAliasSnapshotTestStats>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) struct NoteAliasSnapshotTestObserver;

#[cfg(test)]
impl NoteAliasSnapshotTestObserver {
    pub(crate) fn begin() -> Self {
        NOTE_ALIAS_SNAPSHOT_TEST_STATS.with(|slot| {
            let mut slot = slot.borrow_mut();
            assert!(slot.is_none(), "alias snapshot observer is already active");
            *slot = Some(NoteAliasSnapshotTestStats::default());
        });
        Self
    }

    pub(crate) fn snapshot(&self) -> NoteAliasSnapshotTestStats {
        NOTE_ALIAS_SNAPSHOT_TEST_STATS.with(|slot| {
            slot.borrow()
                .as_ref()
                .copied()
                .expect("alias snapshot observer remains active")
        })
    }
}

#[cfg(test)]
impl Drop for NoteAliasSnapshotTestObserver {
    fn drop(&mut self) {
        NOTE_ALIAS_SNAPSHOT_TEST_STATS.with(|slot| {
            slot.borrow_mut().take();
        });
    }
}

#[cfg(test)]
fn record_note_alias_snapshot_for_test(key_entries: Option<usize>) {
    NOTE_ALIAS_SNAPSHOT_TEST_STATS.with(|slot| {
        if let Some(stats) = slot.borrow_mut().as_mut() {
            stats.calls = stats.calls.saturating_add(1);
            if let Some(key_entries) = key_entries {
                stats.key_entries = stats.key_entries.saturating_add(key_entries as u64);
            } else {
                stats.failures = stats.failures.saturating_add(1);
            }
        }
    });
}

pub const NOTE_LINK_CONTEXT_MENU_RESULT_LIMIT: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkMenuResult {
    pub slug: String,
    pub display_title: String,
    search_text: String,
}

impl From<NoteLinkMenuTarget> for LinkMenuResult {
    fn from(target: NoteLinkMenuTarget) -> Self {
        Self {
            display_title: target.display_title().to_owned(),
            search_text: target.search_text(),
            slug: target.slug,
        }
    }
}

pub fn rank_note_link_targets<'a>(
    targets: &'a [LinkMenuResult],
    source_slug: &str,
    query: &str,
) -> Vec<&'a LinkMenuResult> {
    let query = query.trim().to_lowercase();
    let matcher = SkimMatcherV2::default();
    let mut matches: Vec<_> = targets.iter().filter(|target| target.slug != source_slug)
        .filter_map(|target| {
            let score = if query.is_empty() { 0 } else { matcher.fuzzy_match(&target.search_text, &query)? };
            Some((score, target.display_title.to_lowercase(), target))
        }).collect();
    matches.sort_by(|(left_score, left_title, left), (right_score, right_title, right)| {
        right_score.cmp(left_score).then_with(|| left_title.cmp(right_title))
            .then_with(|| left.slug.cmp(&right.slug))
    });
    matches.into_iter().take(NOTE_LINK_CONTEXT_MENU_RESULT_LIMIT)
        .map(|(_, _, target)| target).collect()
}

/// Return lightweight note link menu targets from the in-memory cache without hitting disk.
pub fn note_link_menu_targets_snapshot() -> Vec<NoteLinkMenuTarget> {
    note_link_menu_targets_snapshot_with_version()
        .map(|(_, targets)| targets)
        .unwrap_or_default()
}

/// Return `(revision, link targets)` captured together under the cache lock.
///
/// The target projection avoids cloning note bodies for link-menu refreshes.
pub fn note_link_menu_targets_snapshot_with_version()
-> anyhow::Result<(u64, Vec<NoteLinkMenuTarget>)> {
    let cache = CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("note cache lock poisoned while taking link targets"))?;
    let version = NOTE_VERSION.load(Ordering::SeqCst);
    let targets = cache
        .notes
        .iter()
        .map(|note| NoteLinkMenuTarget {
            slug: note.slug.clone(),
            title: note.title.clone(),
            alias: note.alias.clone(),
            aliases: note.aliases.clone(),
        })
        .collect();
    Ok((version, targets))
}

/// Return a list of all unique tags from the cached notes.
pub fn available_tags() -> Vec<String> {
    CACHE.lock().map(|c| c.tags.clone()).unwrap_or_default()
}

/// Persist a single note to disk.
///
/// Returns `Ok(true)` when the note was written successfully. If `overwrite`
/// is `false` and a different note already exists at the target path, the
/// function returns `Ok(false)` without modifying the file system or the note
/// itself.
fn note_from_persisted_content(path: PathBuf, slug: String, content: String) -> Note {
    let aliases = extract_aliases(&content);
    Note {
        title: content
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("# "))
            .map(str::to_owned)
            .unwrap_or_else(|| slug.replace('-', " ")),
        tags: extract_tags(&content),
        links: extract_links(&content),
        alias: aliases.first().cloned(),
        aliases,
        entity_refs: extract_entity_refs(&content),
        path,
        content,
        slug,
    }
}

fn note_content_for_persistence(note: &Note) -> String {
    let mut content = if note.content.starts_with("# ") {
        note.content.clone()
    } else {
        format!("# {}\n\n{}", note.title, note.content)
    };
    if let Some(alias) = &note.alias
        && !content.lines().any(|line| line.starts_with("Alias:"))
    {
        let mut lines = content.lines();
        let first = lines.next().unwrap_or("");
        let rest = lines.collect::<Vec<_>>().join("\n");
        content = format!("{first}\nAlias: {alias}\n{rest}");
    }
    content
}

/// Stock Quick Notes search corpus; callers can cache this for filtering.
pub fn quick_note_search_text(note: &Note) -> String {
    let mut text = note.content.to_lowercase();
    if let Some(alias) = &note.alias { text.push('\n'); text.push_str(&alias.to_lowercase()); }
    for alias in &note.aliases { text.push('\n'); text.push_str(&alias.to_lowercase()); }
    text.push('\n');
    text.push_str(&note.slug.to_lowercase());
    for tag in &note.tags { text.push('\n'); text.push_str(&tag.to_lowercase()); }
    text
}

pub fn quick_note_preview(content: &str) -> String {
    const LIMIT: usize = 120;

    let mut preview = String::with_capacity(LIMIT + 3);
    let mut char_count = 0;
    let mut pending_space = false;
    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("# ") || trimmed.starts_with("Alias:") {
            continue;
        }
        if !preview.is_empty() {
            pending_space = true;
        }

        for character in line.chars() {
            if character.is_whitespace() {
                pending_space |= !preview.is_empty();
                continue;
            }
            if pending_space {
                if char_count == LIMIT {
                    if preview.ends_with(' ') {
                        preview.pop();
                    }
                    preview.push('…');
                    return preview;
                }
                preview.push(' ');
                char_count += 1;
                pending_space = false;
            }
            if char_count == LIMIT {
                preview.push('…');
                return preview;
            }
            preview.push(character);
            char_count += 1;
        }
    }
    preview
}


/// A checked Quick Notes write distinguishes an accepted disk commit from a
/// cache publication failure, so callers never retry an already committed add.
pub enum QuickNoteWrite {
    Published(Note),
    Committed { note: Note, cache_error: anyhow::Error },
}

pub enum QuickNoteDraft<'a> {
    New(&'a str),
    Edit { original: &'a Note, content: &'a str },
    Editor { original: &'a Note, content: &'a str },
}

/// A plain New Note resolves an existing primary identity or an unsaved draft.
pub enum CheckedNewNote {
    Existing(Note),
    Draft(Note),
}

/// A pathless stock draft and its lookup slug, frozen before a deferred open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedNewNote {
    slug: String,
    draft: Note,
}

impl PreparedNewNote {
    pub fn slug(&self) -> &str {
        &self.slug
    }
    pub fn draft(&self) -> &Note {
        &self.draft
    }
    pub fn into_draft(self) -> Note {
        self.draft
    }
}

/// Construct the same unsaved note used by the stock editor; no file is read or written.
pub fn prepare_new_note<Tz: chrono::TimeZone>(
    slug: &str,
    template: Option<&str>,
    now: chrono::DateTime<Tz>,
) -> PreparedNewNote
where
    Tz::Offset: std::fmt::Display,
{
    let title = slug.replace('-', " ");
    let content = match template {
        Some(template) => {
            let filled = expand_template_variables(template, &title, slug, now);
            if filled.starts_with("# ") {
                filled
            } else {
                format!("# {title}\n\n{filled}")
            }
        }
        None => format!("# {title}\n\n"),
    };
    let aliases = extract_aliases(&content);
    let draft = Note {
        title,
        path: PathBuf::new(),
        content,
        tags: Vec::new(),
        links: Vec::new(),
        slug: String::new(),
        alias: aliases.first().cloned(),
        aliases,
        entity_refs: Vec::new(),
    };
    PreparedNewNote {
        slug: slug.to_owned(),
        draft,
    }
}

/// Resolve the stock plain-New slug without creating a Markdown file.
/// Ambiguous slugs or primary aliases are never silently assigned an owner.
pub fn resolve_plain_new_note_if(slug: &str, is_current: impl Fn() -> bool) -> anyhow::Result<CheckedNewNote> {
    resolve_prepared_new_note_if(&prepare_new_note(slug, None, chrono::Local::now()), is_current)
}

/// Resolve an immutable prepared draft against the current exact primary identity.
pub fn resolve_prepared_new_note_if(
    prepared: &PreparedNewNote,
    is_current: impl Fn() -> bool,
) -> anyhow::Result<CheckedNewNote> {
    let slug = prepared.slug();
    anyhow::ensure!(!slug.is_empty() && slugify(slug) == slug, "Invalid note slug");
    let _mutation = NOTE_MUTATION_LOCK.lock().map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    anyhow::ensure!(is_current(), "Note read superseded");
    let notes = load_notes()?;
    anyhow::ensure!(is_current(), "Note read superseded");
    let mut matches = notes.into_iter().filter(|note| note.slug == slug
        || note.alias.as_ref().is_some_and(|alias| alias.eq_ignore_ascii_case(slug)));
    if let Some(note) = matches.next() {
        anyhow::ensure!(matches.next().is_none(), "Note identity is ambiguous");
        anyhow::ensure!(is_current(), "Note read superseded");
        return Ok(CheckedNewNote::Existing(note));
    }
    anyhow::ensure!(is_current(), "Note read superseded");
    Ok(CheckedNewNote::Draft(prepared.draft.clone()))
}

/// Save a pathless full-editor draft without replacing an independently created note.
/// A committed result remains usable even when the shared cache cannot publish it.
pub fn write_plain_new_note_if(draft: &Note, content: &str, is_current: impl Fn() -> bool) -> anyhow::Result<QuickNoteWrite> {
    write_plain_new_note_with_publish(draft, content, is_current, publish_note_cache)
}

/// Save a pathless editor draft and publish the resolved identity to its owner
/// immediately before attempting to create the file. The reservation callback
/// runs under the note mutation lock and may be called again when a filename
/// collision selects a numeric suffix.
pub fn write_plain_new_note_if_with_reservation(
    draft: &Note,
    content: &str,
    is_current: impl Fn() -> bool,
    before_publish: impl FnMut(&str, &std::path::Path) -> anyhow::Result<()>,
) -> anyhow::Result<QuickNoteWrite> {
    write_plain_new_note_with_publish_and_reservation(
        draft,
        content,
        is_current,
        publish_note_cache,
        true,
        before_publish,
    )
}

/// Resolve a Link New target against disk under the same lock used to create it.
/// Prepare the source edit with the canonical link text before publishing any file.
pub fn resolve_or_create_named_note_link_if<T>(
    name: &str,
    source_slug: &str,
    is_current: impl Fn() -> bool,
    mut prepare_link: impl FnMut(&str) -> anyhow::Result<T>,
) -> anyhow::Result<Option<T>> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "Name is required.");
    anyhow::ensure!(is_current(), "Note link superseded");
    let _mutation = NOTE_MUTATION_LOCK.lock().map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    anyhow::ensure!(is_current(), "Note link superseded");
    let cache = NoteCache::resolution_cache(load_notes()?);
    let target = resolve_target(&cache, name);
    anyhow::ensure!(is_current(), "Note link superseded");
    let slug = match &target {
        NoteTarget::Resolved(slug) => slug.clone(),
        NoteTarget::Ambiguous(slugs) => {
            let cached = match resolve_note_query(name) {
                NoteTarget::Ambiguous(cached) => cached.into_iter().find(|slug| slugs.contains(slug)),
                NoteTarget::Resolved(cached) => slugs.contains(&cached).then_some(cached),
                NoteTarget::Broken => None,
            };
            cached.or_else(|| slugs.first().cloned()).ok_or_else(|| anyhow::anyhow!("No matching note."))?
        }
        NoteTarget::Broken => slugify(name),
    };
    anyhow::ensure!(is_current(), "Note link superseded");
    if slug == source_slug {
        return Ok(None);
    }
    match target {
        NoteTarget::Resolved(_) => {
            let title = cache.notes.iter().find(|note| note.slug == slug).map_or(slug.as_str(), |note| &note.title);
            prepare_link(title).map(Some)
        }
        NoteTarget::Ambiguous(_) => prepare_link(&slug).map(Some),
        NoteTarget::Broken => {
            let mut draft = prepare_new_note(&slug, None, chrono::Local::now()).into_draft();
            draft.title = name.to_owned();
            let mut edit = prepare_link(&slug)?;
            let result = write_plain_new_note_locked(
                &draft,
                "",
                &cache.notes,
                &is_current,
                publish_note_cache,
                true,
                &mut |reserved_slug, _| {
                    edit = prepare_link(reserved_slug)?;
                    Ok(())
                },
            )
            .context("Failed to create note while linking")?;
            if let QuickNoteWrite::Committed { cache_error, .. } = result {
                tracing::warn!(%cache_error, "linked note committed before cache publication");
            }
            Ok(Some(edit))
        }
    }
}

fn write_plain_new_note_with_publish(
    draft: &Note,
    content: &str,
    is_current: impl Fn() -> bool,
    publish: impl FnOnce(Vec<Note>) -> anyhow::Result<bool>,
) -> anyhow::Result<QuickNoteWrite> {
    write_plain_new_note_with_publish_and_reservation(
        draft,
        content,
        is_current,
        publish,
        false,
        |_, _| Ok(()),
    )
}

fn write_plain_new_note_with_publish_and_reservation(
    draft: &Note,
    content: &str,
    is_current: impl Fn() -> bool,
    publish: impl FnOnce(Vec<Note>) -> anyhow::Result<bool>,
    check_after_reservation: bool,
    mut before_publish: impl FnMut(&str, &std::path::Path) -> anyhow::Result<()>,
) -> anyhow::Result<QuickNoteWrite> {
    anyhow::ensure!(draft.path.as_os_str().is_empty() && draft.slug.is_empty(), "Note draft already has an identity");
    let _mutation = NOTE_MUTATION_LOCK.lock().map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    anyhow::ensure!(is_current(), "Note write superseded");
    let notes = load_notes()?;
    write_plain_new_note_locked(
        draft, content, &notes, &is_current, publish, check_after_reservation, &mut before_publish,
    )
}

fn write_plain_new_note_locked(
    draft: &Note,
    content: &str,
    notes: &[Note],
    is_current: &dyn Fn() -> bool,
    publish: impl FnOnce(Vec<Note>) -> anyhow::Result<bool>,
    check_after_reservation: bool,
    before_publish: &mut dyn FnMut(&str, &std::path::Path) -> anyhow::Result<()>,
) -> anyhow::Result<QuickNoteWrite> {
    let (title, persisted) = first_save_content(draft, content)?;
    let (path, slug) = create_note_noclobber_with_reservation(
        notes,
        &title,
        &persisted,
        is_current,
        check_after_reservation,
        before_publish,
    )?;
    publish_created_note(path, slug, persisted, publish)
}

fn first_save_content(draft: &Note, content: &str) -> anyhow::Result<(String, String)> {
    let mut note = draft.clone();
    note.content = content.to_owned();
    if let Some(title) = content.lines().next().and_then(|line| line.strip_prefix("# ")) {
        note.title = title.to_owned();
    }
    anyhow::ensure!(!slugify(&note.title).is_empty(), "Note title must produce a file name");
    let persisted = note_content_for_persistence(&note);
    Ok((note.title, persisted))
}

fn publish_created_note(
    path: PathBuf,
    slug: String,
    persisted: String,
    publish: impl FnOnce(Vec<Note>) -> anyhow::Result<bool>,
) -> anyhow::Result<QuickNoteWrite> {
    let note = note_from_persisted_content(path, slug, persisted);
    let notes = match reload_after_create(&note) {
        Ok(notes) => notes,
        Err(cache_error) => return Ok(QuickNoteWrite::Committed { note, cache_error: cache_error.context("reload notes after committed create") }),
    };
    match publish(notes) {
        Ok(_) => Ok(QuickNoteWrite::Published(note)),
        Err(cache_error) => Ok(QuickNoteWrite::Committed { note, cache_error }),
    }
}

fn reload_after_create(note: &Note) -> anyhow::Result<Vec<Note>> {
    let notes = load_notes()?;
    anyhow::ensure!(notes.iter().any(|current| current.path == note.path && current.slug == note.slug && current.content == note.content), "Committed note changed before cache publication");
    Ok(notes)
}

fn create_note_noclobber(notes: &[Note], title: &str, content: &str, is_current: &dyn Fn() -> bool) -> anyhow::Result<(PathBuf, String)> {
    create_note_noclobber_with_reservation(
        notes,
        title,
        content,
        is_current,
        false,
        &mut |_, _| Ok(()),
    )
}

fn create_note_noclobber_with_reservation(
    notes: &[Note],
    title: &str,
    content: &str,
    is_current: &dyn Fn() -> bool,
    check_after_reservation: bool,
    before_publish: &mut dyn FnMut(&str, &std::path::Path) -> anyhow::Result<()>,
) -> anyhow::Result<(PathBuf, String)> {
    anyhow::ensure!(!slugify(title).is_empty(), "Note title must produce a file name");
    reset_slug_lookup();
    for existing in notes { register_slug(&existing.slug); }
    create_note_from_registered_slugs(
        title, content, is_current, check_after_reservation, &mut |slug, path| {
            before_publish(slug, path).map(|()| CandidateReservation::Reserved)
        },
    )
}

fn stage_new_note(dir: &std::path::Path, content: &str) -> anyhow::Result<tempfile::NamedTempFile> {
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    staged.write_all(content.as_bytes())?;
    staged.flush()?;
    staged.as_file().sync_all()?;
    Ok(staged)
}

enum CandidateReservation {
    Reserved,
    Occupied,
}

fn create_note_from_registered_slugs(
    title: &str,
    content: &str,
    is_current: &dyn Fn() -> bool,
    check_after_reservation: bool,
    before_publish: &mut dyn FnMut(&str, &std::path::Path) -> anyhow::Result<CandidateReservation>,
) -> anyhow::Result<(PathBuf, String)> {
    let dir = notes_dir();
    let mut staged = stage_new_note(&dir, content)?;
    loop {
        let slug = unique_slug(title);
        let path = dir.join(format!("{slug}.md"));
        anyhow::ensure!(is_current(), "Note write superseded");
        if let CandidateReservation::Occupied = before_publish(&slug, &path)? {
            continue;
        }
        if check_after_reservation {
            anyhow::ensure!(is_current(), "Note write superseded");
        }
        match staged.persist_noclobber(&path) {
            Ok(_) => return Ok((path, slug)),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => staged = error.file,
            Err(error) => return Err(error.error.into()),
        }
    }
}

/// Read an exact existing slug from the canonical directory; aliases are never
/// treated as identity. The optional path binds an already displayed row.
pub fn read_note_exact_if(
    slug: &str,
    expected_path: Option<&std::path::Path>,
    is_current: impl Fn() -> bool,
) -> anyhow::Result<Option<Note>> {
    let _mutation = NOTE_MUTATION_LOCK.lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    anyhow::ensure!(is_current(), "Note read superseded");
    let notes = load_notes()?;
    anyhow::ensure!(is_current(), "Note read superseded");
    let mut matches = notes.into_iter().filter(|note| note.slug == slug);
    let Some(note) = matches.next() else { return Ok(None); };
    if matches.next().is_some() || expected_path.is_some_and(|path| note.path != path) { return Ok(None); }
    anyhow::ensure!(is_current(), "Note read superseded");
    Ok(Some(note))
}

/// Prepare one selected stock `note rm` result for checked removal.
///
/// The search projection remains in-memory. The caller supplies the exact
/// Action, Notes-cache row and cache revision already bound to the selected
/// result; this worker-side boundary verifies only that row and captures its
/// full path, content and native file identity. Aliases are filtering/display
/// data only and never become removal identities.
pub fn prepare_checked_note_removal_if(
    action: &Action,
    note: &Note,
    cache_version: u64,
    is_current: impl Fn() -> bool,
) -> anyhow::Result<CheckedNoteRemovalRow> {
    #[cfg(not(windows))]
    {
        let _ = (action, note, cache_version, is_current);
        anyhow::bail!("Checked note removal requires Windows handle verification")
    }

    #[cfg(windows)]
    {
        prepare_checked_note_removal_windows(action, note, cache_version, &is_current)
    }
}

/// Commit exactly one checked stock note removal.
///
/// `before_effect` is the caller's final authority claim. The current-state
/// predicate is checked again immediately after that claim and before the
/// held file is marked for deletion. A committed delete whose cache refresh
/// fails is returned as a distinct outcome so callers do not retry it.
pub fn remove_checked_note_with_effect(
    row: CheckedNoteRemovalRow,
    is_current: impl Fn() -> bool,
    before_effect: impl Fn() -> bool,
) -> anyhow::Result<CheckedNoteRemovalOutcome> {
    #[cfg(not(windows))]
    {
        let _ = (row, is_current, before_effect);
        anyhow::bail!("Checked note removal requires Windows handle verification")
    }

    #[cfg(windows)]
    {
        remove_checked_note_windows(row, &is_current, &before_effect)
    }
}

#[cfg(windows)]
fn prepare_checked_note_removal_windows(
    action: &Action,
    note: &Note,
    cache_version: u64,
    is_current: &dyn Fn() -> bool,
) -> anyhow::Result<CheckedNoteRemovalRow> {
    use crate::archive::transfer_native::{
        TransferIo,
    };
    use crate::file_operations::ScanCancellation;

    anyhow::ensure!(is_current(), "Note removal preparation was superseded");
    anyhow::ensure!(action == &note_remove_action(note), "Selected Action is not this note's stock Remove result");
    let _mutation = NOTE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    anyhow::ensure!(is_current(), "Note removal preparation was superseded");
    verify_note_removal_cache_candidate(note, cache_version)?;

    let notes_path = notes_dir();
    let configured_path = std::path::absolute(&notes_path)?;
    let (directory, proof) = open_note_removal_directory(&configured_path, &notes_path)?;
    let leaf = note_removal_leaf(&note.slug)?;
    ensure_note_source_path(&note.path, &proof, &leaf)?;
    anyhow::ensure!(is_current(), "Note removal preparation was superseded");
    let file = directory
        .open_read(leaf.as_os_str())
        .map_err(|error| anyhow::anyhow!("open checked note {}: {error:?}", note.slug))?;
    let file_path = crate::file_operations::final_path_for_handle_verbatim(file.file())
        .with_context(|| format!("resolve checked note {}", note.slug))?;
    let expected_path = proof.resolved_path.join(&leaf);
    anyhow::ensure!(
        note_removal_handle_path_is_exact(&file_path, &proof.resolved_path, &leaf)
            && file_path == expected_path,
        "Note path changed while preparing removal");
    let io = TransferIo::new(ScanCancellation::new());
    anyhow::ensure!(transfer_file_matches_content(&io, &file, note.content.as_bytes(), is_current)?,
        "Note content changed while preparing removal");
    let metadata = file.file().metadata()?;
    use std::os::windows::fs::MetadataExt;
    let file_identity = NoteRemovalFileIdentity {
        file_id: file.identity(),
        creation_time: metadata.creation_time(),
    };
    anyhow::ensure!(is_current(), "Note removal preparation was superseded");
    verify_note_removal_cache_candidate(note, cache_version)?;
    let mut verified_note = note.clone();
    verified_note.path = file_path;
    Ok(CheckedNoteRemovalRow {
        action: action.clone(),
        receipt: NoteRemovalReceipt {
            note: verified_note,
            directory: proof,
            file_identity,
        },
    })
}

#[cfg(windows)]
fn remove_checked_note_windows(
    row: CheckedNoteRemovalRow,
    is_current: &dyn Fn() -> bool,
    before_effect: &dyn Fn() -> bool,
) -> anyhow::Result<CheckedNoteRemovalOutcome> {
    use crate::archive::transfer_native::TransferIo;
    use crate::file_operations::ScanCancellation;

    let receipt = row.receipt;
    let _mutation = NOTE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    anyhow::ensure!(is_current(), "Note removal was superseded");

    let notes_path = notes_dir();
    let configured_path = std::path::absolute(&notes_path)?;
    anyhow::ensure!(notes_path == receipt.directory.notes_path,
        "Notes directory spelling changed since the Remove result was shown");
    anyhow::ensure!(configured_path == receipt.directory.configured_path,
        "Notes directory changed since the Remove result was shown");
    let (directory, current_proof) = open_note_removal_directory(&configured_path, &notes_path)?;
    anyhow::ensure!(current_proof.identities == receipt.directory.identities
        && current_proof.resolved_path == receipt.directory.resolved_path,
        "Notes directory changed since the Remove result was shown");

    let leaf = note_removal_leaf(&receipt.note.slug)?;
    verify_note_removal_cache(&receipt, &leaf)?;

    let relocation = directory
        .open_move_relocation(leaf.as_os_str(), receipt.file_identity.file_id, true)
        .map_err(|error| anyhow::anyhow!("open checked note for removal: {error:?}"))?;
    let actual_identity = relocation.identity();
    use std::os::windows::fs::MetadataExt;
    anyhow::ensure!(
        actual_identity == receipt.file_identity.file_id
            && relocation.file().metadata()?.creation_time() == receipt.file_identity.creation_time,
        "Note file was replaced since the Remove result was shown"
    );
    let file_path = crate::file_operations::final_path_for_handle_verbatim(relocation.file())
        .context("resolve held note before removal")?;
    anyhow::ensure!(
        note_removal_handle_path_is_exact(&file_path, &receipt.directory.resolved_path, &leaf)
            && file_path == receipt.note.path,
        "Note path changed since the Remove result was shown");
    let transfer = relocation
        .data_file()
        .ok_or_else(|| anyhow::anyhow!("checked note removal did not retain verified content access"))?;
    let io = TransferIo::new(ScanCancellation::new());
    anyhow::ensure!(transfer_file_matches_content(&io, transfer, receipt.note.content.as_bytes(), is_current)?,
        "Note content changed since the Remove result was shown");

    // Recheck only the selected exact cache identity with the held target.
    // Unrelated notes may have arrived since this row was prepared; the
    // post-commit reload below preserves them in the canonical cache.
    verify_note_removal_cache(&receipt, &leaf)?;
    anyhow::ensure!(is_current(), "Note removal was superseded");
    anyhow::ensure!(before_effect(), "Note removal authority was revoked");
    anyhow::ensure!(is_current(), "Note removal was superseded");
    anyhow::ensure!(
        note_removal_directory_is_still_configured(&receipt.directory),
        "Notes directory changed before removal"
    );
    verify_note_removal_cache(&receipt, &leaf)?;
    anyhow::ensure!(is_current(), "Note removal was superseded");
    let disposition = relocation.mark_delete_pending();
    drop(relocation);
    let disposition_uncertain = match disposition {
        Ok(()) => None,
        Err(error) if error.unconfirmed_name_effect() => Some(format!(
            "native disposition reported an unconfirmed effect: {error:?}"
        )),
        Err(error) => return Err(anyhow::anyhow!("delete checked note: {error:?}")),
    };
    if let Some(disposition) = disposition_uncertain {
        let observation = confirm_note_removal_absence(&directory, &leaf).err();
        let error = match observation {
            Some(observation) => anyhow::anyhow!(
                "{disposition}; could not prove the exact note name absent: {observation:#}"
            ),
            None => anyhow::anyhow!(
                "{disposition}; the exact note name is currently absent, but the deleting actor is unknown"
            ),
        };
        return Ok(CheckedNoteRemovalOutcome::EffectUncertain {
            note: receipt.note,
            error,
        });
    }
    if let Err(observation) = confirm_note_removal_absence(&directory, &leaf) {
        return Ok(CheckedNoteRemovalOutcome::EffectUncertain {
            note: receipt.note,
            error: observation.context("note removal effect is uncertain; inspect Notes before retrying"),
        });
    }

    let removed = receipt.note;
    if !note_removal_directory_is_still_configured(&receipt.directory) {
        return Ok(CheckedNoteRemovalOutcome::CommittedButCachePublicationFailed {
            removed,
            cache_error: anyhow::anyhow!("note was removed from disk, but the Notes directory changed before cache publication"),
        });
    }
    let next_notes = match load_notes_in_dir(
        &receipt.directory.resolved_path,
        &receipt.directory.notes_path,
    ) {
        Ok(notes) => notes,
        Err(cache_error) => {
            return Ok(CheckedNoteRemovalOutcome::CommittedButCachePublicationFailed {
                removed,
                cache_error: cache_error.context("note was removed from disk, but current Notes could not be reloaded"),
            });
        }
    };
    if !note_removal_directory_is_still_configured(&receipt.directory) {
        return Ok(CheckedNoteRemovalOutcome::CommittedButCachePublicationFailed {
            removed,
            cache_error: anyhow::anyhow!("note was removed from disk, but the Notes directory changed during reload"),
        });
    }
    let reappeared = next_notes
        .iter()
        .find(|note| note.slug == removed.slug)
        .cloned();
    match publish_note_cache(next_notes).context("note was removed from disk, but the updated cache could not be published") {
        Ok(_) => match reappeared {
            Some(current) => Ok(CheckedNoteRemovalOutcome::CommittedButNameReappeared {
                removed,
                current,
            }),
            None => Ok(CheckedNoteRemovalOutcome::Removed(removed)),
        },
        Err(cache_error) => Ok(CheckedNoteRemovalOutcome::CommittedButCachePublicationFailed {
            removed,
            cache_error,
        }),
    }
}

#[cfg(windows)]
fn open_note_removal_directory(
    configured_path: &std::path::Path,
    notes_path: &std::path::Path,
) -> anyhow::Result<(
    crate::archive::transfer_native::TransferDirectory,
    NoteRemovalDirectoryProof,
)> {
    use crate::archive::transfer_native::TransferDirectory;

    anyhow::ensure!(
        std::path::absolute(notes_path)? == configured_path,
        "Notes path spelling changed while resolving its configured location"
    );
    let (root_path, components) = crate::archive::transfer_native::split_local_absolute_path(configured_path)
        .map_err(|error| anyhow::anyhow!("validate Notes directory path: {error:?}"))?;
    let mut directory = TransferDirectory::open_root(&root_path)
        .map_err(|error| anyhow::anyhow!("open Notes volume root: {error:?}"))?;
    let mut identities = vec![directory.identity()];
    for component in &components {
        directory = directory
            .open_child(component.as_os_str())
            .map_err(|error| anyhow::anyhow!("open Notes directory component: {error:?}"))?;
        identities.push(directory.identity());
    }
    directory
        .verify_identity()
        .map_err(|error| anyhow::anyhow!("verify Notes directory chain: {error:?}"))?;
    let resolved_path = crate::file_operations::final_path_for_handle_verbatim(directory.file())
        .context("resolve verified Notes directory")?;
    anyhow::ensure!(
        note_removal_directory_path_is_exact(configured_path, &resolved_path),
        "Notes directory path resolved through a case-distinct component"
    );
    Ok((
        directory,
        NoteRemovalDirectoryProof {
            notes_path: notes_path.to_owned(),
            configured_path: configured_path.to_owned(),
            resolved_path,
            identities,
        },
    ))
}

#[cfg(windows)]
fn note_removal_directory_is_still_configured(proof: &NoteRemovalDirectoryProof) -> bool {
    let notes_path = notes_dir();
    notes_path == proof.notes_path
        && std::path::absolute(&notes_path)
            .ok()
            .is_some_and(|path| path == proof.configured_path)
}

#[cfg(windows)]
fn note_removal_leaf(slug: &str) -> anyhow::Result<std::ffi::OsString> {
    use std::path::Component;

    anyhow::ensure!(
        !slug.is_empty()
            && !slug.chars().any(|character| {
                matches!(character, ':' | '\\' | '/' | '\0' | '*' | '?' | '"' | '<' | '>' | '|')
            })
            && !slug.ends_with('.')
            && !slug.ends_with(' '),
        "Note slug is not a canonical file identity"
    );
    let mut components = std::path::Path::new(slug).components();
    anyhow::ensure!(matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none(),
        "Note slug is not a canonical file identity");
    let leaf = std::ffi::OsString::from(format!("{slug}.md"));
    anyhow::ensure!(std::path::Path::new(&leaf).file_stem().and_then(|stem| stem.to_str()) == Some(slug),
        "Note slug is not a canonical file identity");
    Ok(leaf)
}

#[cfg(windows)]
fn ensure_note_source_path(
    path: &std::path::Path,
    proof: &NoteRemovalDirectoryProof,
    leaf: &std::ffi::OsStr,
) -> anyhow::Result<()> {
    let absolute = std::path::absolute(path)?;
    anyhow::ensure!(absolute == proof.configured_path.join(leaf),
        "Note path is outside the canonical Notes directory");
    Ok(())
}

#[cfg(windows)]
fn verify_note_removal_cache_candidate(note: &Note, expected_version: u64) -> anyhow::Result<()> {
    let cache = CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("note cache lock poisoned while preparing removal"))?;
    let version = NOTE_VERSION.load(Ordering::SeqCst);
    anyhow::ensure!(version == expected_version, "Notes changed since the selected Remove result was projected");
    let mut exact = cache.notes.iter().filter(|cached| cached.slug == note.slug);
    let Some(cached) = exact.next() else {
        anyhow::bail!("Selected note is no longer in the Notes cache");
    };
    anyhow::ensure!(exact.next().is_none(), "Note slug is ambiguous in the current Notes cache");
    anyhow::ensure!(cached == note, "Selected note changed since the Remove result was projected");
    Ok(())
}

#[cfg(windows)]
fn verify_note_removal_cache(
    receipt: &NoteRemovalReceipt,
    leaf: &std::ffi::OsStr,
) -> anyhow::Result<()> {
    let cache = CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("note cache lock poisoned while rechecking removal"))?;
    let mut exact = cache.notes.iter().filter(|note| note.slug == receipt.note.slug);
    let Some(note) = exact.next() else {
        anyhow::bail!("Note changed or was removed; reopen the result before removing it");
    };
    anyhow::ensure!(exact.next().is_none(), "Note slug is ambiguous in the current Notes store");
    ensure_note_source_path(&note.path, &receipt.directory, leaf)?;
    anyhow::ensure!(
        note.content == receipt.note.content
            && note.title == receipt.note.title
            && note.aliases == receipt.note.aliases,
        "Note changed since the Remove result was shown"
    );
    Ok(())
}

#[cfg(windows)]
fn confirm_note_removal_absence(
    directory: &crate::archive::transfer_native::TransferDirectory,
    leaf: &std::ffi::OsStr,
) -> anyhow::Result<()> {
    match directory.open_relative_metadata(leaf) {
        Ok(_file) => anyhow::bail!("the requested note name remains present or a case-insensitive sibling prevents absence proof"),
        Err(error) if crate::archive::transfer_native::is_missing_relative_leaf(&error) => Ok(()),
        Err(error) => Err(anyhow::anyhow!("could not confirm note name absence: {error:?}")),
    }
}

#[cfg(windows)]
fn note_removal_handle_path_is_exact(
    path: &std::path::Path,
    verified_parent: &std::path::Path,
    leaf: &std::ffi::OsStr,
) -> bool {
    path.parent() == Some(verified_parent) && path.file_name() == Some(leaf)
}

#[cfg(windows)]
fn note_removal_directory_path_is_exact(
    configured_path: &std::path::Path,
    resolved_path: &std::path::Path,
) -> bool {
    use std::path::{Component, Prefix};

    let mut configured_components = configured_path.components();
    let mut resolved_components = resolved_path.components();
    let configured_drive = match configured_components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive.to_ascii_uppercase(),
            _ => return false,
        },
        _ => return false,
    };
    let resolved_drive = match resolved_components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive.to_ascii_uppercase(),
            _ => return false,
        },
        _ => return false,
    };
    if configured_drive != resolved_drive
        || !matches!(configured_components.next(), Some(Component::RootDir))
        || !matches!(resolved_components.next(), Some(Component::RootDir))
    {
        return false;
    }

    loop {
        match (configured_components.next(), resolved_components.next()) {
            (Some(Component::Normal(configured)), Some(Component::Normal(resolved)))
                if configured == resolved => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

#[cfg(windows)]
fn transfer_file_matches_content(
    io: &crate::archive::transfer_native::TransferIo,
    file: &crate::archive::transfer_native::TransferFile,
    expected: &[u8],
    is_current: &dyn Fn() -> bool,
) -> anyhow::Result<bool> {
    let metadata = file.file().metadata()?;
    if metadata.len() != expected.len() as u64 {
        return Ok(false);
    }
    let mut offset = 0_usize;
    while offset < expected.len() {
        anyhow::ensure!(is_current(), "Note content verification was superseded");
        let requested = (expected.len() - offset).min(64 * 1024);
        let (bytes, read) = io.read_at(file, offset as u64, requested)?;
        if read == 0 || read > requested || bytes[..read] != expected[offset..offset + read] {
            return Ok(false);
        }
        offset += read;
    }
    Ok(true)
}

/// Write a Quick Notes draft under the canonical note mutation lock.
pub fn write_quick_note_if(
    draft: QuickNoteDraft<'_>,
    is_current: impl Fn() -> bool,
) -> anyhow::Result<QuickNoteWrite> {
    let _mutation = NOTE_MUTATION_LOCK.lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    anyhow::ensure!(is_current(), "Note write superseded");
    let mut notes = load_notes()?;
    let creating = matches!(&draft, QuickNoteDraft::New(_));
    let full_editor = matches!(&draft, QuickNoteDraft::Editor { .. });
    let (path, slug, content) = match draft {
        QuickNoteDraft::New(text) => {
            anyhow::ensure!(!text.trim().is_empty(), "Text required");
            let title = text.lines().next().unwrap_or("untitled");
            let mut note = note_from_persisted_content(PathBuf::new(), String::new(), text.to_owned());
            note.title = title.to_owned();
            note.alias = None;
            let content = note_content_for_persistence(&note);
            let (path, slug) = create_note_noclobber(&notes, title, &content, &is_current)?;
            (path, slug, content)
        }
        QuickNoteDraft::Edit { original, content } | QuickNoteDraft::Editor { original, content } => {
            if !full_editor { anyhow::ensure!(!content.trim().is_empty(), "Text required"); }
            let matches: Vec<_> = notes.iter().filter(|note| note.slug == original.slug && note.path == original.path).collect();
            anyhow::ensure!(matches.len() == 1 && matches[0].content == original.content, "Note changed or was removed; reopen it before saving");
            let expected = original.content.as_bytes();
            let path = original.path.clone();
            let slug = original.slug.clone();
            let mut note = original.clone();
            note.content = content.to_owned();
            if full_editor {
                if let Some(title) = content.lines().next().and_then(|line| line.strip_prefix("# ")) { note.title = title.to_owned(); }
            } else {
                note.title = content.lines().next().unwrap_or(&note.title).to_owned();
            }
            let content = note_content_for_persistence(&note);
            crate::common::atomic_file::save_atomic_if(&path, content.as_bytes(), || {
                std::fs::read(&path).is_ok_and(|bytes| bytes == expected) && is_current()
            })?;
            notes.retain(|note| note.path != path);
            (path, slug, content)
        }
    };
    let note = note_from_persisted_content(path, slug, content);
    if creating {
        notes = match reload_after_create(&note) {
            Ok(notes) => notes,
            Err(cache_error) => return Ok(QuickNoteWrite::Committed { note, cache_error: cache_error.context("reload notes after committed create") }),
        };
    } else { notes.push(note.clone()); }
    match publish_note_cache(notes) {
        Ok(_) => Ok(QuickNoteWrite::Published(note)),
        Err(cache_error) => Ok(QuickNoteWrite::Committed { note, cache_error }),
    }
}

fn save_note_locked(
    note: &mut Note,
    overwrite: bool,
    existing_notes: Vec<Note>,
) -> anyhow::Result<bool> {
    let dir = notes_dir();
    std::fs::create_dir_all(&dir)?;
    let existing_slugs: HashSet<String> = existing_notes
        .iter()
        .filter(|existing| {
            (note.path.as_os_str().is_empty() || existing.path != note.path)
                && (note.slug.is_empty() || existing.slug != note.slug)
        })
        .map(|existing| existing.slug.clone())
        .collect();

    let slug = if note.slug.is_empty() {
        reset_slug_lookup();
        for existing in &existing_slugs {
            register_slug(existing);
        }
        unique_slug(&note.title)
    } else {
        note.slug.clone()
    };
    let path = dir.join(format!("{slug}.md"));
    if existing_slugs.contains(&slug) && note.path != path && !overwrite {
        return Ok(false);
    }
    if path.exists() && note.path != path && !overwrite {
        return Ok(false);
    }
    let content = note_content_for_persistence(note);
    let mut aliases = extract_aliases(&content);
    if let Some(alias) = &note.alias
        && !aliases.iter().any(|a| a.eq_ignore_ascii_case(alias))
    {
        aliases.insert(0, alias.clone());
    }
    aliases = dedup_aliases(aliases);
    let alias = aliases.first().cloned();
    let tags = extract_tags(&content);
    let entity_refs = extract_entity_refs(&content);
    let path_changed = !note.path.as_os_str().is_empty() && note.path != path;
    let overwritten_destination = if path_changed && path.exists() {
        Some(
            std::fs::read(&path)
                .with_context(|| format!("snapshot overwritten note {}", path.display()))?,
        )
    } else {
        None
    };
    persist_note_file(&path, content.as_bytes())
        .with_context(|| format!("save note {}", path.display()))?;
    if path_changed
        && let Err(error) = remove_note_file(&note.path)
            .with_context(|| format!("remove renamed note {}", note.path.display()))
    {
        let rollback = match overwritten_destination {
            Some(bytes) => crate::common::atomic_file::save_atomic(&path, &bytes)
                .with_context(|| format!("restore overwritten note {}", path.display())),
            None => std::fs::remove_file(&path)
                .with_context(|| format!("remove rolled-back note {}", path.display())),
        };
        return match rollback {
            Ok(()) => Err(error),
            Err(rollback) => Err(error.context(format!("rollback failed: {rollback:#}"))),
        };
    }
    let committed = note_from_persisted_content(path.clone(), slug.clone(), content);
    let mut next_notes = existing_notes;
    next_notes.retain(|existing| existing.path != note.path && existing.slug != slug);
    next_notes.push(committed);
    publish_note_cache(next_notes).with_context(|| {
        format!("note {slug:?} was committed to disk, but its updated cache could not be published")
    })?;
    note.path = path;
    note.slug = slug;
    note.aliases = aliases;
    note.alias = alias;
    note.tags = tags;
    note.entity_refs = entity_refs;
    Ok(true)
}

pub fn save_note(note: &mut Note, overwrite: bool) -> anyhow::Result<bool> {
    let _mutation = NOTE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    let notes = load_notes()?;
    save_note_locked(note, overwrite, notes)
}

/// Replace one existing note's content using its latest on-disk identity.
pub fn save_note_content(identity: &str, content: &str) -> anyhow::Result<Option<Note>> {
    let _mutation = NOTE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    let notes = load_notes()?;
    let Some(mut note) = notes
        .iter()
        .find(|note| {
            note.slug == identity
                || note
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(identity))
        })
        .cloned()
    else {
        return Ok(None);
    };
    note.content = content.to_string();
    note.title = content.lines().next().unwrap_or(&note.title).to_string();
    save_note_locked(&mut note, true, notes)?;
    Ok(Some(note))
}

/// Append content to one existing note using its latest on-disk contents.
pub fn append_note_content(identity: &str, suffix: &str) -> anyhow::Result<Option<Note>> {
    let _mutation = NOTE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    let notes = load_notes()?;
    let Some(mut note) = notes
        .iter()
        .find(|note| {
            note.slug == identity
                || note
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(identity))
        })
        .cloned()
    else {
        return Ok(None);
    };
    note.content.push_str(suffix);
    save_note_locked(&mut note, true, notes)?;
    Ok(Some(note))
}

/// Replace the complete notes directory with `notes`.
///
/// This destructive whole-store helper is retained for internal fixture/setup
/// compatibility. Interactive mutations must use `save_note` or
/// `remove_note_by_identity` so a stale snapshot cannot prune newer notes.
pub fn save_notes(notes: &[Note]) -> anyhow::Result<()> {
    let _mutation = NOTE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    let dir = notes_dir();
    std::fs::create_dir_all(&dir)?;
    let original_notes = load_notes()?;
    let original_files = original_notes
        .iter()
        .map(|note| {
            std::fs::read(&note.path)
                .with_context(|| format!("snapshot note {}", note.path.display()))
                .map(|bytes| (note.path.clone(), bytes))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;

    reset_slug_lookup();
    for n in notes {
        if !n.slug.is_empty() {
            register_slug(&n.slug);
        }
    }
    let mut expected = HashSet::new();
    let mut prepared = Vec::with_capacity(notes.len());
    for note in notes {
        let slug = if note.slug.is_empty() {
            unique_slug(&note.title)
        } else {
            note.slug.clone()
        };
        let path = dir.join(format!("{slug}.md"));
        if !expected.insert(path.clone()) {
            anyhow::bail!("duplicate note slug {slug}");
        }
        let content = note_content_for_persistence(note);
        let committed = note_from_persisted_content(path.clone(), slug, content.clone());
        prepared.push((path, content.into_bytes(), committed));
    }

    let restore = |changed_paths: &HashSet<PathBuf>| -> anyhow::Result<()> {
        for path in changed_paths {
            if !original_files.iter().any(|(original, _)| original == path) && path.exists() {
                std::fs::remove_file(path)
                    .with_context(|| format!("remove rolled-back note {}", path.display()))?;
            }
        }
        for (path, bytes) in &original_files {
            crate::common::atomic_file::save_atomic(path, bytes)
                .with_context(|| format!("restore note {}", path.display()))?;
        }
        Ok(())
    };

    let mut changed_paths = HashSet::new();
    for (path, bytes, _) in &prepared {
        changed_paths.insert(path.clone());
        if let Err(error) =
            persist_note_file(path, bytes).with_context(|| format!("save note {}", path.display()))
        {
            let rollback = restore(&changed_paths);
            return match rollback {
                Ok(()) => Err(error),
                Err(rollback) => Err(error.context(format!("rollback failed: {rollback:#}"))),
            };
        }
    }

    for (path, _) in &original_files {
        if !expected.contains(path)
            && let Err(error) = std::fs::remove_file(path)
                .with_context(|| format!("remove stale note {}", path.display()))
        {
            let rollback = restore(&changed_paths);
            return match rollback {
                Ok(()) => Err(error),
                Err(rollback) => Err(error.context(format!("rollback failed: {rollback:#}"))),
            };
        }
    }
    publish_note_cache(
        prepared
            .into_iter()
            .map(|(_, _, committed)| committed)
            .collect(),
    )
    .context("notes were written to disk, but the updated cache could not be published")?;
    Ok(())
}

pub fn append_note(title: &str, content: &str) -> anyhow::Result<()> {
    let mut note = Note {
        title: title.to_string(),
        path: PathBuf::new(),
        content: content.to_string(),
        tags: extract_tags(content),
        links: extract_links(content),
        slug: String::new(),
        alias: None,
        aliases: Vec::new(),
        entity_refs: extract_entity_refs(content),
    };
    save_note(&mut note, true).map(|_| ())
}

pub fn remove_note_by_identity(identity: &str) -> anyhow::Result<Option<Note>> {
    let _mutation = NOTE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    let notes = load_notes()?;
    let Some(note) = notes.iter().find(|note| {
        note.slug == identity
            || note
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(identity))
    }) else {
        return Ok(None);
    };
    let removed = note.clone();
    std::fs::remove_file(&removed.path)
        .with_context(|| format!("remove note {}", removed.path.display()))?;
    let mut next_notes = notes;
    next_notes.retain(|note| note.path != removed.path);
    publish_note_cache(next_notes).with_context(|| {
        format!(
            "note {identity:?} was removed from disk, but the updated cache could not be published"
        )
    })?;
    Ok(Some(removed))
}

struct NoteReloadCoordinator {
    wake: SyncSender<()>,
    shutting_down: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl NoteReloadCoordinator {
    fn start(
        mut reload: impl FnMut() -> anyhow::Result<()> + Send + 'static,
    ) -> std::io::Result<Self> {
        let (wake, receiver) = sync_channel(1);
        let shutting_down = Arc::new(AtomicBool::new(false));
        let worker_shutdown = Arc::clone(&shutting_down);
        let worker = thread::Builder::new()
            .name("notes-reload".into())
            .spawn(move || {
                while receiver.recv().is_ok() {
                    if worker_shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    while receiver.try_recv().is_ok() {}
                    if let Err(error) = reload() {
                        tracing::error!(%error, "notes watcher retained last-good cache");
                    }
                }
            })?;
        Ok(Self {
            wake,
            shutting_down,
            worker: Some(worker),
        })
    }

    fn requester(&self) -> SyncSender<()> {
        self.wake.clone()
    }

    fn request(requester: &SyncSender<()>) {
        match requester.try_send(()) {
            Ok(()) | Err(TrySendError::Full(())) | Err(TrySendError::Disconnected(())) => {}
        }
    }
}

impl Drop for NoteReloadCoordinator {
    fn drop(&mut self) {
        self.shutting_down.store(true, Ordering::Release);
        let _ = self.wake.try_send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct NoteWatcher {
    watcher: Option<RecommendedWatcher>,
    coordinator: Option<NoteReloadCoordinator>,
}

impl Drop for NoteWatcher {
    fn drop(&mut self) {
        // Unregister native callbacks before stopping their owned consumer.
        self.watcher.take();
        self.coordinator.take();
    }
}

pub struct NotePlugin {
    matcher: SkimMatcherV2,
    data: Arc<Mutex<NoteCache>>,
    templates: Arc<Mutex<HashMap<String, String>>>,
    external_open: NoteExternalOpen,
    backlinks_enabled: bool,
    aliases_enabled: bool,
    templates_enabled: bool,
    #[allow(dead_code)]
    watcher: Option<NoteWatcher>,
}

impl NotePlugin {
    #[cfg(test)]
    pub(crate) fn fixture_for_authoring_search(notes: &[(&str, &str, &str)]) -> Self {
        let notes = notes
            .iter()
            .map(|(title, slug, content)| Note {
                title: (*title).to_owned(),
                path: PathBuf::new(),
                content: (*content).to_owned(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: (*slug).to_owned(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            })
            .collect();
        Self {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::from_notes(notes))),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        }
    }

    pub fn new() -> Self {
        Self::new_with_wake(|_| {})
    }

    /// Construct the canonical watcher with a coalescible notification after
    /// an external change publishes a new note revision.
    pub fn new_with_wake(wake: impl Fn(Result<(), String>) + Send + 'static) -> Self {
        let mut refresh_failed = match refresh_cache() {
            Ok(()) => false,
            Err(error) => { wake(Err(format!("{error:#}"))); true }
        };
        let _ = refresh_template_cache();
        let data = CACHE.clone();
        let templates = TEMPLATE_CACHE.clone();
        let dir = notes_dir();
        let _ = std::fs::create_dir_all(&dir);
        let watch_target = dir.clone();
        let coordinator = NoteReloadCoordinator::start(move || {
            let before = note_version();
            match refresh_cache() {
                Ok(()) => { if refresh_failed || note_version() != before { wake(Ok(())); } refresh_failed = false; Ok(()) }
                Err(error) => { refresh_failed = true; wake(Err(format!("{error:#}"))); Err(error) }
            }
        }).ok();
        let requester = coordinator.as_ref().map(NoteReloadCoordinator::requester);
        #[cfg(test)]
        let release = crate::performance::track_c_watcher_lifecycle::capture(
            crate::performance::track_c_watcher_lifecycle::HandlerKind::NotePlugin,
            &watch_target,
        );
        #[cfg(test)]
        let release_registration = release.as_ref().map(|sentinel| sentinel.registration());
        let watcher = RecommendedWatcher::new(
            move |res: notify::Result<notify::Event>| match res {
                Ok(event)
                    if matches!(
                        event.kind,
                        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
                    ) && crate::common::json_watch::event_targets_path(
                        &event,
                        &watch_target,
                        true,
                    ) && let Some(requester) = &requester =>
                {
                    #[cfg(test)]
                    let _keep_handler_release = &release;
                    NoteReloadCoordinator::request(requester);
                }
                Ok(_) => {
                    #[cfg(test)]
                    let _keep_handler_release = &release;
                }
                Err(error) => {
                    #[cfg(test)]
                    let _keep_handler_release = &release;
                    tracing::error!(%error, "notes watcher notification failed");
                }
            },
            Config::default(),
        )
        .ok();
        let watcher = watcher.and_then(|mut watcher| {
            watcher
                .watch(&dir, RecursiveMode::NonRecursive)
                .or_else(|_| {
                    dir.parent()
                        .map(|p| watcher.watch(p, RecursiveMode::NonRecursive))
                        .unwrap_or(Ok(()))
                })
                .is_ok()
                .then_some(watcher)
        });
        #[cfg(test)]
        if watcher.is_some()
            && let Some(registration) = release_registration
        {
            registration.registered();
        }
        let watcher = match (watcher, coordinator) {
            (Some(watcher), Some(coordinator)) => Some(NoteWatcher {
                watcher: Some(watcher),
                coordinator: Some(coordinator),
            }),
            _ => None,
        };
        Self {
            matcher: SkimMatcherV2::default(),
            data,
            templates,
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher,
        }
    }

    fn template_list_actions(&self, filter: &str) -> Vec<Action> {
        if let Ok(tpl) = self.templates.lock() {
            return tpl
                .keys()
                .filter(|name| {
                    if filter.is_empty() {
                        true
                    } else {
                        self.matcher.fuzzy_match(name, filter).is_some()
                    }
                })
                .map(|name| {
                    let mut action = encoded_note_new_action("", Some(name));
                    action.label = name.clone();
                    action.action = "query:note new ".into();
                    action
                })
                .collect();
        }
        Vec::new()
    }
}

impl Default for NotePlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NoteRelationshipCommand {
    Backlinks,
    Links,
    Mentions,
}

impl NoteRelationshipCommand {
    pub fn query_name(self) -> &'static str {
        match self {
            Self::Backlinks => "backlinks",
            Self::Links => "links",
            Self::Mentions => "mentions",
        }
    }

    fn label_badge(self) -> &'static str {
        match self {
            Self::Backlinks => "[backlink]",
            Self::Links => "[outgoing link]",
            Self::Mentions => "[mention]",
        }
    }

    fn empty_label(self, note_title: &str) -> String {
        match self {
            Self::Backlinks => format!("No backlinks for {note_title}"),
            Self::Links => format!("No outgoing links for {note_title}"),
            Self::Mentions => format!("No mentions for {note_title}"),
        }
    }
}

fn note_fuzzy_match_ci(matcher: &SkimMatcherV2, haystack: &str, needle: &str) -> bool {
    matcher.fuzzy_match(haystack, needle).is_some()
        || matcher
            .fuzzy_match(&haystack.to_lowercase(), &needle.to_lowercase())
            .is_some()
}

fn note_matches_title_or_alias(matcher: &SkimMatcherV2, note: &Note, filter: &str) -> bool {
    note_fuzzy_match_ci(matcher, &note.title, filter)
        || note_fuzzy_match_ci(matcher, &note.slug, filter)
        || note
            .alias
            .as_ref()
            .is_some_and(|a| note_fuzzy_match_ci(matcher, a, filter))
        || note
            .aliases
            .iter()
            .any(|a| note_fuzzy_match_ci(matcher, a, filter))
}

pub fn note_remove_action(note: &Note) -> Action {
    Action {
        label: format!("Remove {}", note.alias.as_ref().unwrap_or(&note.title)),
        desc: "Note".into(),
        action: format!("note:remove:{}", note.slug),
        args: None,
    }
}

fn note_query_action(command: NoteRelationshipCommand, query: &str) -> Action {
    Action {
        label: format!("{} for {}", command.query_name(), query),
        desc: "Note".into(),
        action: format!("query:note {}", command.query_name()),
        args: Some(serde_json::json!({ "query": query }).to_string()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteNewPayload {
    pub slug: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

pub const NOTE_NEW_JSON_PREFIX: &str = "note:new-json:";

pub fn encode_note_new_payload(payload: &NoteNewPayload) -> anyhow::Result<String> {
    let json = serde_json::to_vec(payload)?;
    Ok(format!(
        "{NOTE_NEW_JSON_PREFIX}{}",
        URL_SAFE_NO_PAD.encode(json)
    ))
}

pub fn decode_note_new_payload(encoded: &str) -> anyhow::Result<NoteNewPayload> {
    let bytes = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|err| anyhow::anyhow!("invalid note new payload base64: {err}"))?;
    serde_json::from_slice(&bytes)
        .map_err(|err| anyhow::anyhow!("invalid note new payload json: {err}"))
}

fn encoded_note_new_action(slug: &str, template: Option<&str>) -> Action {
    Action {
        label: String::new(),
        desc: "Note".into(),
        action: format!("note:new:{}", urlencoding::encode(slug)),
        args: template.map(|name| serde_json::json!({ "template": name }).to_string()),
    }
}

fn templates_disabled_action() -> Action {
    Action {
        label: "Note templates are disabled in settings".into(),
        desc: "Note".into(),
        action: "note:templates_disabled".into(),
        args: None,
    }
}

fn relationship_entity_action(
    command: NoteRelationshipCommand,
    notes: &[Note],
    todos: &[crate::plugins::todo::TodoEntry],
    entity: EntityKey,
) -> Action {
    let link = LinkRef {
        target_type: entity.entity_type,
        target_id: entity.entity_id,
        anchor: None,
        display_text: None,
    };
    let mut action = format_link_row(notes, todos, &link, command.query_name());
    action.label = format!("{} {}", command.label_badge(), action.label);
    action
}

/// Project stock relationships off the shared Note lock, using only the
/// caller's captured Todo rows. Return the exact Notes used for resolution.
pub fn note_relationship_search_snapshot(
    command: NoteRelationshipCommand,
    args: &str,
    backlinks_enabled: bool,
    todos: &[crate::plugins::todo::TodoEntry],
) -> anyhow::Result<(u64, Vec<Note>, Vec<Action>)> {
    let (version, notes) = note_cache_snapshot_with_version()?;
    let resolver = NoteCache::resolution_cache(notes);
    let rows = relationship_actions_with_todos(command, &resolver, args, backlinks_enabled, Some(todos));
    Ok((version, resolver.notes, rows))
}

fn relationship_actions(
    command: NoteRelationshipCommand,
    guard: &NoteCache,
    args: &str,
    backlinks_enabled: bool,
) -> Vec<Action> {
    relationship_actions_with_todos(command, guard, args, backlinks_enabled, None)
}

fn relationship_actions_with_todos(
    command: NoteRelationshipCommand,
    guard: &NoteCache,
    args: &str,
    backlinks_enabled: bool,
    captured: Option<&[crate::plugins::todo::TodoEntry]>,
) -> Vec<Action> {
    if matches!(
        command,
        NoteRelationshipCommand::Backlinks | NoteRelationshipCommand::Mentions
    ) && !backlinks_enabled
    {
        return vec![Action {
            label: "Note backlinks are disabled in settings".into(),
            desc: "Note".into(),
            action: "query:note".into(),
            args: None,
        }];
    }

    if args.is_empty() {
        let mut actions = vec![Action {
            label: format!("Usage: note {} <query>", command.query_name()),
            desc: "Usage".into(),
            action: format!("query:note {} ", command.query_name()),
            args: None,
        }];
        actions.extend(
            guard
                .notes
                .iter()
                .map(|n| note_query_action(command, &format!("slug:{}", n.slug))),
        );
        return actions;
    }

    let note = match resolve_target(guard, args) {
        NoteTarget::Resolved(slug) => guard.notes.iter().find(|n| n.slug == slug),
        NoteTarget::Ambiguous(slugs) => {
            let mut actions = vec![Action {
                label: format!("Ambiguous note query \"{args}\" ({} matches)", slugs.len()),
                desc: "Note".into(),
                action: format!("query:note {} ", command.query_name()),
                args: None,
            }];
            actions.extend(
                slugs
                    .into_iter()
                    .take(8)
                    .map(|slug| note_query_action(command, &format!("slug:{slug}"))),
            );
            return actions;
        }
        NoteTarget::Broken => None,
    };

    let Some(note) = note else {
        return vec![Action {
            label: format!("No note found for \"{args}\""),
            desc: "Note".into(),
            action: format!("query:note {} ", command.query_name()),
            args: None,
        }];
    };

    let stock;
    let todos = if let Some(captured) = captured {
        captured
    } else {
        stock = TODO_DATA.read().map(|g| g.clone()).unwrap_or_default();
        &stock
    };
    let index = build_index_from_notes_and_todos(&guard.notes, todos);
    let source = EntityKey::new(LinkTarget::Note, note.slug.clone());
    let mut actions = Vec::new();

    if matches!(command, NoteRelationshipCommand::Links) {
        actions.extend(index.get_forward_links(&source).into_iter().map(|link| {
            relationship_entity_action(
                NoteRelationshipCommand::Links,
                &guard.notes,
                todos,
                EntityKey::new(link.target_type, link.target_id),
            )
        }));
        if backlinks_enabled {
            actions.extend(
                index
                    .get_backlinks(
                        &source,
                        crate::linking::BacklinkFilters {
                            linked_todos: true,
                            related_notes: true,
                            mentions: true,
                        },
                    )
                    .into_iter()
                    .map(|entity| {
                        let row_command = if entity.entity_type == LinkTarget::Note {
                            NoteRelationshipCommand::Backlinks
                        } else {
                            NoteRelationshipCommand::Mentions
                        };
                        relationship_entity_action(row_command, &guard.notes, todos, entity)
                    }),
            );
        }
    }

    if matches!(
        command,
        NoteRelationshipCommand::Backlinks | NoteRelationshipCommand::Mentions
    ) {
        let filters = match command {
            NoteRelationshipCommand::Backlinks => crate::linking::BacklinkFilters {
                linked_todos: false,
                related_notes: true,
                mentions: false,
            },
            NoteRelationshipCommand::Mentions => crate::linking::BacklinkFilters {
                linked_todos: true,
                related_notes: true,
                mentions: true,
            },
            NoteRelationshipCommand::Links => unreachable!(),
        };
        actions.extend(
            index
                .get_backlinks(&source, filters)
                .into_iter()
                .map(|entity| relationship_entity_action(command, &guard.notes, todos, entity)),
        );
    }

    if actions.is_empty() {
        actions.push(Action {
            label: command.empty_label(&note.title),
            desc: "Note".into(),
            action: format!("note:open:{}", note.slug),
            args: None,
        });
    }

    actions
}

fn note_meta_wrap_links_actions(
    matcher: &SkimMatcherV2,
    guard: &NoteCache,
    filter: &str,
) -> Vec<Action> {
    if filter.is_empty() {
        return vec![Action {
            label: "Usage: note meta wrap-links <note>".into(),
            desc: "Usage".into(),
            action: "query:note meta wrap-links ".into(),
            args: None,
        }];
    }

    guard
        .notes
        .iter()
        .filter(|n| note_matches_title_or_alias(matcher, n, filter))
        .map(|n| Action {
            label: format!("Wrap plain links in {}", n.title),
            desc: "Note".into(),
            action: format!("note:meta:wrap-links:{}", n.slug),
            args: None,
        })
        .collect()
}

fn note_command_action(label: &str, action: &str) -> Action {
    Action {
        label: label.into(),
        desc: "Note".into(),
        action: action.into(),
        args: None,
    }
}

/// The stock completion that enters the direct Notes removal query.
pub fn note_remove_command_action() -> Action {
    note_command_action("note rm", "query:note rm ")
}

/// Canonical Notes command completions, including the optional feature gates.
pub fn note_command_suggestions(
    backlinks_enabled: bool,
    aliases_enabled: bool,
    templates_enabled: bool,
) -> Vec<Action> {
    let mut commands = vec![
        quick_notes_command(),
        note_command_action("note new", "query:note new "),
        note_command_action("note add", "query:note add "),
        note_command_action("note create", "query:note create "),
        note_command_action("note open", "query:note open "),
        note_command_action("note list", "query:note list"),
        note_command_action("note search", "query:note search "),
        note_command_action("note tag", "query:note tag"),
        note_command_action("note tags", "query:note tags"),
        note_command_action("note graph", "query:note graph"),
        note_command_action("note today", "query:note today"),
        note_command_action("note link", "query:note link "),
        note_command_action("note links", "query:note links "),
        note_command_action("note meta", "query:note meta"),
        note_command_action("note meta wrap-links", "query:note meta wrap-links "),
        note_command_action("note meta wrap-links <note>", "query:note meta wrap-links "),
        note_remove_command_action(),
        note_command_action("note reload", "note:reload"),
        note_command_action("notes unused", "note:unused_assets"),
    ];
    if backlinks_enabled {
        commands.extend([
            note_command_action("note backlinks", "query:note backlinks "),
            note_command_action("note mentions", "query:note mentions "),
        ]);
    }
    if aliases_enabled {
        commands.extend([
            note_command_action("note alias", "query:note alias "),
            note_command_action("note aliases", "query:note aliases"),
        ]);
    }
    if templates_enabled {
        commands.extend([
            note_command_action("note templates", "query:note templates"),
            note_command_action("note template list", "query:note template list"),
            note_command_action("note template new", "query:note template new "),
            note_command_action("note template edit", "query:note template edit "),
            note_command_action("note template open", "query:note template open "),
            note_command_action("note template rm", "query:note template rm "),
        ]);
    }
    commands
}

/// Stock bare Notes results, also available before the Notes watcher starts.
pub fn note_root_actions(backlinks_enabled: bool, templates_enabled: bool) -> Vec<Action> {
    let mut commands = vec![
        quick_notes_action(),
        note_command_action("note search", "query:note search "),
        note_command_action("note list", "query:note list"),
        note_command_action("note tag", "query:note tag"),
        note_command_action("note graph", "query:note graph"),
    ];
    if backlinks_enabled {
        commands.extend([
            note_command_action("note backlinks", "query:note backlinks "),
            note_command_action("note links", "query:note links "),
            note_command_action("note meta", "query:note meta"),
            note_command_action("note meta wrap-links", "query:note meta wrap-links "),
            note_command_action("note meta wrap-links <note>", "query:note meta wrap-links "),
            note_command_action("note mentions", "query:note mentions "),
        ]);
    } else {
        commands.extend([
            note_command_action("note links", "query:note links "),
            note_command_action("note meta", "query:note meta"),
            note_command_action("note meta wrap-links", "query:note meta wrap-links "),
            note_command_action("note meta wrap-links <note>", "query:note meta wrap-links "),
        ]);
    }
    if templates_enabled {
        commands.push(note_command_action(
            "note templates",
            "query:note templates",
        ));
    }
    commands.extend([
        note_command_action("note new", "query:note new "),
        note_command_action("note add", "query:note add "),
        note_command_action("note open", "query:note open "),
        note_command_action("note today", "query:note today"),
        note_command_action("note link", "query:note link "),
        note_remove_command_action(),
        note_command_action("note reload", "note:reload"),
        note_command_action("notes unused", "note:unused_assets"),
    ]);
    commands
}

pub fn note_suggestions_for_query_prefix(
    rest: &str,
    backlinks_enabled: bool,
    aliases_enabled: bool,
    templates_enabled: bool,
) -> Vec<Action> {
    let prefix = format!("note {}", rest.trim()).to_lowercase();
    note_command_suggestions(backlinks_enabled, aliases_enabled, templates_enabled)
        .into_iter()
        .filter(|a| a.label.to_lowercase().starts_with(&prefix))
        .collect()
}

/// The stock bare query opens Quick Notes; typed note operations remain separate.
pub fn quick_notes_action() -> Action {
    Action { label: "note: edit notes".into(), desc: "Note".into(), action: "note:dialog".into(), args: None }
}

pub fn quick_notes_command() -> Action {
    note_command_action("note", "query:note")
}

fn note_search_parts(query: &str) -> Option<(&str, &str, &str)> {
    let trimmed = query.trim();
    let rest = crate::common::strip_prefix_ci(trimmed, "notes")
        .or_else(|| crate::common::strip_prefix_ci(trimmed, "note"))?
        .trim();
    let (command, args) = rest.split_once(' ').unwrap_or((rest, ""));
    Some((rest, command, args.trim()))
}

/// Match the stock command boundary, including its literal space after the verb.
pub fn note_relationship_args(query: &str) -> Option<(NoteRelationshipCommand, &str)> {
    let (_, command, args) = note_search_parts(query)?;
    let kind = if command.eq_ignore_ascii_case("backlinks") {
        NoteRelationshipCommand::Backlinks
    } else if command.eq_ignore_ascii_case("mentions") {
        NoteRelationshipCommand::Mentions
    } else {
        return None;
    };
    Some((kind, args))
}

impl NotePlugin {
    /// Search the installed cache with the caller's current feature preferences.
    pub fn search_with_settings(&self, query: &str, settings: &NotePluginSettings) -> Vec<Action> {
        if let Some((rest, command, args)) = note_search_parts(query) {
            if rest.is_empty() {
                return note_root_actions(settings.backlinks_enabled, settings.templates_enabled);
            }

            let cmd = command.to_ascii_lowercase();

            let guard = match self.data.lock() {
                Ok(g) => g,
                Err(_) => return Vec::new(),
            };

            match cmd.as_str() {
                "reload" if args.is_empty() => {
                    return vec![Action {
                        label: "Reload notes".into(),
                        desc: "Note".into(),
                        action: "note:reload".into(),
                        args: None,
                    }];
                }
                "new" | "add" | "create" if !args.is_empty() => {
                    let mut title = args;
                    let mut template = None;
                    if let Some(idx) = args.to_ascii_lowercase().find("--template") {
                        let (t, rest) = args.split_at(idx);
                        title = t.trim();
                        let name = rest["--template".len()..].trim();
                        if !name.is_empty() {
                            template = Some(name.to_string());
                        }
                    }
                    if !title.is_empty() {
                        let slug = slugify(title);
                        if template.is_some() && !settings.templates_enabled {
                            return vec![templates_disabled_action()];
                        }
                        let mut action = encoded_note_new_action(&slug, template.as_deref());
                        action.label = format!("New note {title}");
                        return vec![Action {
                            label: format!("New note {title}"),
                            ..action
                        }];
                    }
                }
                "open" => {
                    let filter = args;
                    return guard
                        .notes
                        .iter()
                        .filter(|n| note_matches_title_or_alias(&self.matcher, n, filter))
                        .map(|n| Action {
                            label: n.alias.as_ref().unwrap_or(&n.title).clone(),
                            desc: "Note".into(),
                            action: format!("note:open:{}", n.slug),
                            args: None,
                        })
                        .collect();
                }
                "list" => {
                    let mut filters = parse_query_filters(args, &["@", "#", "tag:"]);
                    filters.include_tags = filters
                        .include_tags
                        .into_iter()
                        .map(|tag| tag.to_lowercase())
                        .collect();
                    filters.exclude_tags = filters
                        .exclude_tags
                        .into_iter()
                        .map(|tag| tag.to_lowercase())
                        .collect();
                    let text_filter = filters.remaining_tokens.join(" ");
                    return guard
                        .notes
                        .iter()
                        .filter(|n| {
                            let tag_ok = if filters.include_tags.is_empty() {
                                true
                            } else {
                                filters
                                    .include_tags
                                    .iter()
                                    .all(|tag| n.tags.iter().any(|t| t.contains(tag)))
                            };
                            let exclude_ok = !filters
                                .exclude_tags
                                .iter()
                                .any(|tag| n.tags.iter().any(|t| t.contains(tag)));
                            let text_ok = if text_filter.is_empty() {
                                true
                            } else {
                                let matches =
                                    note_matches_title_or_alias(&self.matcher, n, &text_filter);
                                if filters.negate_text {
                                    !matches
                                } else {
                                    matches
                                }
                            };
                            tag_ok && exclude_ok && text_ok
                        })
                        .map(|n| Action {
                            label: n.alias.as_ref().unwrap_or(&n.title).clone(),
                            desc: "Note".into(),
                            action: format!("note:open:{}", n.slug),
                            args: None,
                        })
                        .collect();
                }
                "search" => {
                    let filter = args.to_lowercase();
                    return guard
                        .index
                        .iter()
                        .zip(guard.notes.iter())
                        .filter(|(text, _)| filter.is_empty() || text.contains(&filter))
                        .map(|(_, n)| Action {
                            label: n.alias.as_ref().unwrap_or(&n.title).clone(),
                            desc: "Note".into(),
                            action: format!("note:open:{}", n.slug),
                            args: None,
                        })
                        .collect();
                }
                "tags" | "tag" => {
                    let mut filter = args.trim();
                    if let Some(stripped) = filter.strip_prefix("tag:") {
                        filter = stripped.trim();
                    }
                    if let Some(stripped) = filter
                        .strip_prefix('#')
                        .or_else(|| filter.strip_prefix('@'))
                    {
                        filter = stripped.trim();
                    }

                    let mut counts: HashMap<String, (String, usize)> = HashMap::new();
                    for note in &guard.notes {
                        for tag in &note.tags {
                            let key = tag.to_lowercase();
                            let entry = counts.entry(key).or_insert((tag.clone(), 0));
                            entry.1 += 1;
                        }
                    }

                    let mut tags: Vec<(String, usize)> = counts.into_values().collect();

                    if !filter.is_empty() {
                        tags.retain(|(tag, _)| self.matcher.fuzzy_match(tag, filter).is_some());
                    }

                    tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

                    return tags
                        .into_iter()
                        .map(|(t, count)| Action {
                            label: format!("#{t} ({count})"),
                            desc: "Note".into(),
                            action: format!("query:note list #{t}"),
                            args: None,
                        })
                        .collect();
                }
                "graph" => {
                    let mut filters = parse_query_filters(args, &["@", "#", "tag:"]);
                    filters.include_tags = filters
                        .include_tags
                        .into_iter()
                        .map(|tag| tag.to_lowercase())
                        .collect();
                    let root = filters.remaining_tokens.first().cloned();
                    let args = serde_json::json!({
                        "include_tags": filters.include_tags,
                        "root": root,
                    });
                    return vec![Action {
                        label: "Open note graph".into(),
                        desc: "Note".into(),
                        action: "note:graph_dialog".into(),
                        args: Some(args.to_string()),
                    }];
                }
                "today" => {
                    let slug = Local::now().format("%Y-%m-%d").to_string();
                    let tmpl = settings
                        .templates_enabled
                        .then_some(())
                        .and_then(|_| self.templates.lock().ok())
                        .and_then(|t| {
                            if t.contains_key("today") {
                                Some("today")
                            } else if t.contains_key("default") {
                                Some("default")
                            } else {
                                None
                            }
                        });
                    let action = encoded_note_new_action(&slug, tmpl);
                    let title = slug.replace('-', " ");
                    let mut actions = vec![Action {
                        label: format!("Create {title}"),
                        ..action
                    }];
                    if !args.is_empty() {
                        actions.push(Action {
                            label: format!(
                                "Ignored trailing arguments for note today: {}",
                                args.trim()
                            ),
                            desc: "Note".into(),
                            action: "query:note today".into(),
                            args: None,
                        });
                    }
                    return actions;
                }
                "backlinks" => {
                    return relationship_actions(
                        NoteRelationshipCommand::Backlinks,
                        &guard,
                        args,
                        settings.backlinks_enabled,
                    );
                }
                "mentions" => {
                    return relationship_actions(
                        NoteRelationshipCommand::Mentions,
                        &guard,
                        args,
                        settings.backlinks_enabled,
                    );
                }
                "links" | "link" => {
                    return relationship_actions(
                        NoteRelationshipCommand::Links,
                        &guard,
                        args,
                        settings.backlinks_enabled,
                    );
                }
                "meta" => {
                    if args.is_empty() {
                        return note_suggestions_for_query_prefix(
                            rest,
                            settings.backlinks_enabled,
                            settings.aliases_enabled,
                            settings.templates_enabled,
                        );
                    }

                    let mut meta_parts = args.splitn(2, ' ');
                    let subcmd = meta_parts.next().unwrap_or("");
                    let note_filter = meta_parts.next().unwrap_or("").trim();

                    if subcmd == "wrap-links" {
                        return note_meta_wrap_links_actions(&self.matcher, &guard, note_filter);
                    }

                    let suggestions = note_suggestions_for_query_prefix(
                        rest,
                        settings.backlinks_enabled,
                        settings.aliases_enabled,
                        settings.templates_enabled,
                    );
                    if !suggestions.is_empty() {
                        return suggestions;
                    }

                    return note_command_suggestions(
                        settings.backlinks_enabled,
                        settings.aliases_enabled,
                        settings.templates_enabled,
                    );
                }
                "rm" => {
                    let filter = args;
                    return guard
                        .notes
                        .iter()
                        .filter(|n| note_matches_title_or_alias(&self.matcher, n, filter))
                        .map(note_remove_action)
                        .collect();
                }
                "unused" if args.is_empty() => {
                    return vec![Action {
                        label: "notes unused".into(),
                        desc: "Note".into(),
                        action: "note:unused_assets".into(),
                        args: None,
                    }];
                }
                "templates" => {
                    if !settings.templates_enabled {
                        return Vec::new();
                    }
                    return self.template_list_actions(args);
                }
                "alias" | "aliases" => {
                    if !settings.aliases_enabled {
                        return Vec::new();
                    }
                    if args.is_empty() {
                        return note_suggestions_for_query_prefix(
                            rest,
                            settings.backlinks_enabled,
                            settings.aliases_enabled,
                            settings.templates_enabled,
                        );
                    }
                    let filter = args;
                    let mut actions = Vec::new();
                    for note in &guard.notes {
                        for alias in &note.aliases {
                            if filter.is_empty()
                                || note_fuzzy_match_ci(&self.matcher, alias, filter)
                            {
                                actions.push(Action {
                                    label: format!("{alias} → {}", note.title),
                                    desc: "Note".into(),
                                    action: format!("note:open:{}", note.slug),
                                    args: None,
                                });
                            }
                        }
                    }
                    return actions;
                }
                "template" => {
                    if !settings.templates_enabled {
                        return Vec::new();
                    }
                    let mut template_parts = args.splitn(2, ' ');
                    let subcmd = template_parts.next().unwrap_or("");
                    let name_filter = template_parts.next().unwrap_or("").trim();
                    if !subcmd.is_empty()
                        && !["list", "new", "edit", "open", "rm"].contains(&subcmd)
                    {
                        let suggestions = note_suggestions_for_query_prefix(
                            rest,
                            settings.backlinks_enabled,
                            settings.aliases_enabled,
                            settings.templates_enabled,
                        );
                        if !suggestions.is_empty() {
                            return suggestions;
                        }
                    }
                    if matches!(subcmd, "" | "list") {
                        return self.template_list_actions(name_filter);
                    }
                    if matches!(subcmd, "new" | "edit" | "open" | "rm") {
                        let label = if name_filter.is_empty() {
                            format!("note template {subcmd} <name>")
                        } else {
                            format!("note template {subcmd} {name_filter}")
                        };
                        return vec![Action {
                            label,
                            desc: "Note".into(),
                            action: format!("note:template:{subcmd}"),
                            args: (!name_filter.is_empty())
                                .then(|| serde_json::json!({ "name": name_filter }).to_string()),
                        }];
                    }
                }
                _ => {}
            }

            let suggestions = note_suggestions_for_query_prefix(
                rest,
                settings.backlinks_enabled,
                settings.aliases_enabled,
                settings.templates_enabled,
            );
            if !suggestions.is_empty() {
                return suggestions;
            }
        }

        Vec::new()
    }
}

impl Plugin for NotePlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        self.search_with_settings(query, &NotePluginSettings {
            external_open: self.external_open,
            backlinks_enabled: self.backlinks_enabled,
            aliases_enabled: self.aliases_enabled,
            templates_enabled: self.templates_enabled,
        })
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Notes (prefix: `note`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        note_command_suggestions(
            self.backlinks_enabled,
            self.aliases_enabled,
            self.templates_enabled,
        )
    }

    fn default_settings(&self) -> Option<serde_json::Value> {
        serde_json::to_value(NotePluginSettings::default()).ok()
    }

    fn apply_settings(&mut self, value: &serde_json::Value) {
        if let Ok(cfg) = serde_json::from_value::<NotePluginSettings>(value.clone()) {
            self.external_open = cfg.external_open;
            self.backlinks_enabled = cfg.backlinks_enabled;
            self.aliases_enabled = cfg.aliases_enabled;
            self.templates_enabled = cfg.templates_enabled;
        }
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, value: &mut serde_json::Value) {
        let mut cfg: NotePluginSettings = serde_json::from_value(value.clone()).unwrap_or_default();
        egui::ComboBox::from_label("Open externally")
            .selected_text(match cfg.external_open {
                NoteExternalOpen::Neither => "Neither",
                NoteExternalOpen::Powershell => "Powershell",
                NoteExternalOpen::Notepad => "Notepad",
                NoteExternalOpen::Wezterm => "WezTerm",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut cfg.external_open, NoteExternalOpen::Neither, "Neither");
                ui.selectable_value(
                    &mut cfg.external_open,
                    NoteExternalOpen::Powershell,
                    "Powershell",
                );
                ui.selectable_value(&mut cfg.external_open, NoteExternalOpen::Notepad, "Notepad");
                ui.selectable_value(&mut cfg.external_open, NoteExternalOpen::Wezterm, "WezTerm");
            });
        ui.checkbox(&mut cfg.backlinks_enabled, "Enable backlinks");
        ui.checkbox(&mut cfg.aliases_enabled, "Enable aliases");
        ui.checkbox(&mut cfg.templates_enabled, "Enable templates");
        match serde_json::to_value(&cfg) {
            Ok(v) => *value = v,
            Err(e) => tracing::error!("failed to serialize note settings: {e}"),
        }
        self.external_open = cfg.external_open;
        self.backlinks_enabled = cfg.backlinks_enabled;
        self.aliases_enabled = cfg.aliases_enabled;
        self.templates_enabled = cfg.templates_enabled;
    }

    fn query_prefixes(&self) -> &[&str] {
        &["note", "notes"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::path::PathBuf;

    fn set_notes(notes: Vec<Note>) -> NoteCache {
        let mut guard = CACHE.lock().expect("note cache lock poisoned");
        let next = NoteCache::from_notes(notes);
        let original = std::mem::replace(&mut *guard, next);
        if original.notes != guard.notes {
            bump_note_version();
        }
        original
    }

    fn restore_cache(original: NoteCache) {
        let mut guard = CACHE.lock().expect("note cache lock poisoned");
        let changed = guard.notes != original.notes;
        *guard = original;
        if changed {
            bump_note_version();
        }
    }

    fn test_note(title: &str, slug: &str, content: &str) -> Note {
        let aliases = extract_aliases(content);
        Note {
            title: title.into(),
            path: PathBuf::new(),
            content: content.into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: slug.into(),
            alias: aliases.first().cloned(),
            aliases,
            entity_refs: Vec::new(),
        }
    }

    fn test_plugin_with_notes(notes: Vec<Note>) -> (NotePlugin, Arc<Mutex<NoteCache>>) {
        let data = Arc::new(Mutex::new(NoteCache::from_notes(notes)));
        (
            NotePlugin {
                matcher: SkimMatcherV2::default(),
                data: data.clone(),
                templates: TEMPLATE_CACHE.clone(),
                external_open: NoteExternalOpen::Wezterm,
                backlinks_enabled: true,
                aliases_enabled: true,
                templates_enabled: true,
                watcher: None,
            },
            data,
        )
    }

    #[test]
    fn note_search_with_live_settings_does_not_mutate_installed_features() {
        let (mut plugin, _) = test_plugin_with_notes(vec![test_note(
            "Alpha", "alpha", "# Alpha\nAliases: shared one, shared two",
        )]);
        let disabled = NotePluginSettings {
            backlinks_enabled: false,
            aliases_enabled: false,
            templates_enabled: false,
            ..Default::default()
        };
        for query in ["note", "note aliases shared", "note new example --template today"] {
            let stock = plugin.search(query);
            assert!(!stock.is_empty());
            assert_ne!(plugin.search_with_settings(query, &disabled), stock);
            assert_eq!(plugin.search_with_settings(query, &NotePluginSettings::default()), stock);
            assert_eq!(plugin.search(query), stock);
        }
        plugin.apply_settings(&serde_json::to_value(&disabled).unwrap());
        assert!(plugin.search("note aliases shared").is_empty());
        assert_eq!(plugin.search_with_settings("note aliases shared", &NotePluginSettings::default()).len(), 2);
        assert!(plugin.search("note aliases shared").is_empty());
    }

    static TEMPLATE_ENV_LOCK: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));
    static NOTES_ENV_LOCK: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

    struct NotesDirEnvGuard(Option<std::ffi::OsString>);

    impl NotesDirEnvGuard {
        fn set(path: &std::path::Path) -> Self {
            let previous = std::env::var_os("ML_NOTES_DIR");
            unsafe { std::env::set_var("ML_NOTES_DIR", path) };
            Self(previous)
        }
    }

    impl Drop for NotesDirEnvGuard {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                unsafe { std::env::set_var("ML_NOTES_DIR", previous) };
            } else {
                unsafe { std::env::remove_var("ML_NOTES_DIR") };
            }
        }
    }

    struct NoteReloadHookGuard;

    impl Drop for NoteReloadHookGuard {
        fn drop(&mut self) {
            NOTE_RELOAD_BEFORE_PUBLISH_HOOK_ARMED.store(false, Ordering::Release);
            NOTE_RELOAD_BEFORE_PUBLISH_HOOK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
        }
    }

    fn pause_note_reload_before_publish(
        hook: impl FnOnce() + Send + 'static,
    ) -> NoteReloadHookGuard {
        *NOTE_RELOAD_BEFORE_PUBLISH_HOOK
            .lock()
            .expect("note reload hook lock poisoned") = Some(Box::new(hook));
        NOTE_RELOAD_BEFORE_PUBLISH_HOOK_ARMED.store(true, Ordering::Release);
        NoteReloadHookGuard
    }

    struct NoteSnapshotHookGuard;

    impl Drop for NoteSnapshotHookGuard {
        fn drop(&mut self) {
            NOTE_SNAPSHOT_AFTER_REVISION_HOOK_ARMED.store(false, Ordering::Release);
            NOTE_SNAPSHOT_AFTER_REVISION_HOOK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
        }
    }

    fn pause_note_snapshot_after_revision(
        hook: impl FnOnce(u64) + Send + 'static,
    ) -> NoteSnapshotHookGuard {
        *NOTE_SNAPSHOT_AFTER_REVISION_HOOK
            .lock()
            .expect("note snapshot hook lock poisoned") = Some(Box::new(hook));
        NOTE_SNAPSHOT_AFTER_REVISION_HOOK_ARMED.store(true, Ordering::Release);
        NoteSnapshotHookGuard
    }

    struct ReleaseOnDrop(Option<std::sync::mpsc::Sender<()>>);

    impl ReleaseOnDrop {
        fn release(&mut self) {
            if let Some(sender) = self.0.take() {
                let _ = sender.send(());
            }
        }
    }

    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            self.release();
        }
    }

    struct JoinOnDrop<T>(Option<std::thread::JoinHandle<T>>);

    impl<T> JoinOnDrop<T> {
        fn join(mut self) -> std::thread::Result<T> {
            self.0.take().expect("test worker handle is present").join()
        }
    }

    impl<T> Drop for JoinOnDrop<T> {
        fn drop(&mut self) {
            if let Some(worker) = self.0.take() {
                let _ = worker.join();
            }
        }
    }

    #[test]
    fn note_reload_coordinator_coalesces_bursts_to_one_pending_reload() {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker_calls = Arc::clone(&calls);
        let coordinator = NoteReloadCoordinator::start(move || {
            worker_calls.fetch_add(1, Ordering::SeqCst);
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            Ok(())
        })
        .unwrap();
        let requester = coordinator.requester();

        NoteReloadCoordinator::request(&requester);
        started_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        for _ in 0..100 {
            NoteReloadCoordinator::request(&requester);
        }
        release_tx.send(()).unwrap();
        started_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        release_tx.send(()).unwrap();
        drop(requester);
        drop(coordinator);

        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn note_reload_coordinator_processes_recovery_after_failed_reload() {
        let (outcome_tx, outcome_rx) = std::sync::mpsc::channel();
        let attempt = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker_attempt = Arc::clone(&attempt);
        let coordinator = NoteReloadCoordinator::start(move || {
            let attempt = worker_attempt.fetch_add(1, Ordering::SeqCst);
            let success = attempt > 0;
            outcome_tx.send(success).unwrap();
            if success {
                Ok(())
            } else {
                anyhow::bail!("injected unreadable notes directory")
            }
        })
        .unwrap();
        let requester = coordinator.requester();

        NoteReloadCoordinator::request(&requester);
        assert!(
            !outcome_rx
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap()
        );
        NoteReloadCoordinator::request(&requester);
        assert!(
            outcome_rx
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap()
        );
        drop(requester);
        drop(coordinator);
        assert_eq!(attempt.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn note_reload_coordinator_shutdown_joins_and_drops_worker_state() {
        struct DropSignal(std::sync::mpsc::Sender<()>);
        impl Drop for DropSignal {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }

        let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
        let signal = DropSignal(dropped_tx);
        let coordinator = NoteReloadCoordinator::start(move || {
            let _ = &signal;
            Ok(())
        })
        .unwrap();

        drop(coordinator);
        dropped_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("coordinator drop must join and release worker-owned state");
    }

    #[test]
    fn saves_png_assets_with_safe_names_and_collision_suffixes() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let notes = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(notes.path());
        let timestamp = Local
            .with_ymd_and_hms(2026, 8, 25, 16, 21, 45)
            .single()
            .unwrap()
            + chrono::Duration::milliseconds(123);

        let mut first_image = image::RgbaImage::new(2, 2);
        first_image.put_pixel(0, 0, image::Rgba([1, 2, 3, 4]));
        first_image.put_pixel(1, 1, image::Rgba([250, 100, 50, 255]));

        let current_name = save_note_image_asset(&first_image).unwrap();
        assert!(
            Regex::new(r"^note-image-\d{8}-\d{6}\.\d{3}\.png$")
                .unwrap()
                .is_match(&current_name)
        );
        assert!(notes.path().join("assets").join(current_name).is_file());

        let first_name = save_note_image_asset_at(&first_image, timestamp).unwrap();
        assert_eq!(first_name, "note-image-20260825-162145.123.png");
        let first_path = notes.path().join("assets").join(&first_name);
        let decoded = image::open(&first_path).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (2, 2));
        assert_eq!(*decoded.get_pixel(0, 0), image::Rgba([1, 2, 3, 4]));
        assert_eq!(*decoded.get_pixel(1, 1), image::Rgba([250, 100, 50, 255]));

        let replacement = image::RgbaImage::from_pixel(1, 1, image::Rgba([9, 8, 7, 6]));
        let second_name = save_note_image_asset_at(&replacement, timestamp).unwrap();
        assert_eq!(second_name, "note-image-20260825-162145.123-2.png");
        assert!(notes.path().join("assets").join(second_name).is_file());
        assert_eq!(
            *image::open(first_path).unwrap().to_rgba8().get_pixel(0, 0),
            image::Rgba([1, 2, 3, 4])
        );

        let third_name = save_note_image_asset_at(&replacement, timestamp).unwrap();
        assert_eq!(third_name, "note-image-20260825-162145.123-3.png");
        assert!(notes.path().join("assets").join(third_name).is_file());

        let precreated_timestamp = timestamp + chrono::Duration::seconds(1);
        let assets = notes.path().join("assets");
        std::fs::write(
            assets.join("note-image-20260825-162146.123.png"),
            b"existing one",
        )
        .unwrap();
        std::fs::write(
            assets.join("note-image-20260825-162146.123-2.png"),
            b"existing two",
        )
        .unwrap();
        let allocated = save_note_image_asset_at(&replacement, precreated_timestamp).unwrap();
        assert_eq!(allocated, "note-image-20260825-162146.123-3.png");
        assert_eq!(
            std::fs::read(assets.join("note-image-20260825-162146.123.png")).unwrap(),
            b"existing one"
        );
    }

    #[test]
    fn asset_directory_creation_failure_leaves_no_partial_png() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let fixture = tempfile::tempdir().unwrap();
        let notes_file = fixture.path().join("not-a-directory");
        std::fs::write(&notes_file, "fixture").unwrap();
        let _env = NotesDirEnvGuard::set(&notes_file);
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 4]));

        let error = save_note_image_asset(&image).unwrap_err();
        assert!(error.to_string().contains("create note assets directory"));
        assert!(std::fs::read_dir(fixture.path()).unwrap().all(|entry| {
            entry
                .unwrap()
                .path()
                .extension()
                .and_then(|ext| ext.to_str())
                != Some("png")
        }));
    }

    fn set_note_save_hook(
        hook: impl Fn(&std::path::Path, &[u8]) -> anyhow::Result<()> + Send + Sync + 'static,
    ) {
        *NOTE_SAVE_HOOK.lock().expect("note save hook lock poisoned") = Some(Box::new(hook));
    }

    fn clear_note_save_hook() {
        *NOTE_SAVE_HOOK.lock().expect("note save hook lock poisoned") = None;
    }

    fn set_note_remove_hook(
        hook: impl Fn(&std::path::Path) -> anyhow::Result<()> + Send + Sync + 'static,
    ) {
        *NOTE_REMOVE_HOOK
            .lock()
            .expect("note remove hook lock poisoned") = Some(Box::new(hook));
    }

    fn clear_note_remove_hook() {
        *NOTE_REMOVE_HOOK
            .lock()
            .expect("note remove hook lock poisoned") = None;
    }

    fn set_template_save_hook(
        hook: impl Fn(&std::path::Path, &[u8]) -> anyhow::Result<()> + Send + Sync + 'static,
    ) {
        *TEMPLATE_SAVE_HOOK
            .lock()
            .expect("template save hook lock poisoned") = Some(Box::new(hook));
    }

    fn clear_template_save_hook() {
        *TEMPLATE_SAVE_HOOK
            .lock()
            .expect("template save hook lock poisoned") = None;
    }

    fn assert_no_bak_files(dir: &std::path::Path) {
        assert!(std::fs::read_dir(dir).unwrap().all(|entry| {
            entry
                .unwrap()
                .path()
                .extension()
                .is_none_or(|ext| ext != "bak")
        }));
    }

    fn with_template_dir<T>(test: impl FnOnce(&std::path::Path) -> T) -> T {
        let _lock = TEMPLATE_ENV_LOCK
            .lock()
            .expect("template env lock poisoned");
        let dir = tempfile::tempdir().expect("tempdir");
        let template_dir = dir.path().join("templates");
        let prev = std::env::var("ML_NOTE_TEMPLATES_DIR").ok();
        unsafe { std::env::set_var("ML_NOTE_TEMPLATES_DIR", &template_dir) };
        let original_templates = TEMPLATE_CACHE
            .lock()
            .expect("template cache lock poisoned")
            .clone();

        let result = test(&template_dir);

        if let Some(prev) = prev {
            unsafe { std::env::set_var("ML_NOTE_TEMPLATES_DIR", prev) };
        } else {
            unsafe { std::env::remove_var("ML_NOTE_TEMPLATES_DIR") };
        }
        *TEMPLATE_CACHE.lock().expect("template cache lock poisoned") = original_templates;
        result
    }

    #[test]
    fn extract_entity_refs_parses_link_note_urls_like_action_links() {
        let refs = extract_entity_refs(
            "See link://note/alpha and link://note/beta#section and link://note/gamma?x=1.",
        );

        assert_eq!(
            refs,
            vec![
                EntityRef::new(EntityKind::Note, "alpha", None),
                EntityRef::new(EntityKind::Note, "beta", None),
                EntityRef::new(EntityKind::Note, "gamma", None),
            ]
        );
    }

    #[test]
    fn note_cache_links_include_wiki_links_and_link_note_mentions() {
        let content = "# Beta\n\n[[Alpha]] link://note/alpha";
        let mut beta_note = test_note("Beta", "beta", content);
        beta_note.entity_refs = extract_entity_refs(content);
        let cache = NoteCache::from_notes(vec![test_note("Alpha", "alpha", "# Alpha"), beta_note]);

        let beta = cache
            .notes
            .iter()
            .find(|note| note.slug == "beta")
            .expect("beta note");

        assert_eq!(beta.links, vec!["alpha"]);
        assert!(
            beta.entity_refs
                .iter()
                .any(|entity| { entity.kind == EntityKind::Note && entity.id == "alpha" })
        );
    }

    #[test]
    fn note_templates_ignore_non_markdown_files() {
        with_template_dir(|dir| {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("daily.md"), "# Daily").unwrap();
            std::fs::write(dir.join("scratch.txt"), "ignore me").unwrap();

            reload_templates().unwrap();

            assert_eq!(list_templates().unwrap(), vec!["daily"]);
            assert_eq!(get_template("daily"), Some("# Daily".into()));
            assert_eq!(get_template("scratch"), None);
        });
    }

    #[test]
    fn note_templates_missing_directory_returns_empty_and_creates_directory() {
        with_template_dir(|dir| {
            assert!(!dir.exists());

            assert_eq!(list_templates().unwrap(), Vec::<String>::new());

            assert!(dir.exists());
            assert!(dir.is_dir());
        });
    }

    #[test]
    fn note_template_helpers_reject_path_traversal_names() {
        with_template_dir(|_| {
            for name in [
                "../secret",
                "folder/name",
                r"folder\name",
                "..",
                "/tmp/secret",
            ] {
                assert!(template_path(name).is_err(), "{name} should be rejected");
                assert!(
                    save_template(name, "content").is_err(),
                    "{name} should be rejected"
                );
                assert!(delete_template(name).is_err(), "{name} should be rejected");
                assert_eq!(get_template(name), None, "{name} should not resolve");
            }
        });
    }

    #[test]
    fn note_template_helpers_trim_names_for_crud_operations() {
        with_template_dir(|dir| {
            save_template("  meeting  ", "# Meeting").unwrap();

            assert_eq!(list_templates().unwrap(), vec!["meeting"]);
            assert_eq!(get_template(" meeting "), Some("# Meeting".into()));
            assert!(dir.join("meeting.md").exists());

            delete_template(" meeting ").unwrap();
            assert_eq!(list_templates().unwrap(), Vec::<String>::new());
            assert!(!dir.join("meeting.md").exists());
        });
    }

    #[test]
    fn note_template_checked_delete_refuses_changed_and_missing_preimages() {
        with_template_dir(|dir| {
            save_template("meeting", "first").unwrap();
            let path = dir.join("meeting.md");
            std::fs::write(&path, "other").unwrap();
            assert!(!delete_template_if_unchanged("meeting", "first").unwrap());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "other");
            assert_eq!(get_template("meeting").as_deref(), Some("first"));
            assert!(delete_template_if_unchanged("meeting", "other").unwrap());
            assert!(!delete_template_if_unchanged("meeting", "other").unwrap());
            assert!(get_template("meeting").is_none());
        });
    }

    #[test]
    fn failed_template_save_preserves_destination_and_committed_cache() {
        with_template_dir(|dir| {
            save_template("meeting", "# Original").unwrap();
            set_template_save_hook(|_, _| anyhow::bail!("deterministic template save failure"));

            let result = save_template("meeting", "# Updated");
            clear_template_save_hook();

            assert!(result.is_err());
            assert_eq!(
                std::fs::read_to_string(dir.join("meeting.md")).unwrap(),
                "# Original"
            );
            assert_eq!(get_template("meeting"), Some("# Original".into()));
        });
    }

    #[test]
    fn note_template_name_validation_matches_command_helper() {
        assert_eq!(validate_template_name(" daily ").unwrap(), "daily");
        assert!(validate_template_name("").is_err());
        assert!(validate_template_name("nested/template").is_err());
        assert!(validate_template_name(r"nested\template").is_err());
        assert!(validate_template_name("../template").is_err());
    }

    #[test]
    fn note_templates_command_still_lists_cached_templates() {
        let templates = Arc::new(Mutex::new(HashMap::from([
            ("daily".to_string(), "# Daily".to_string()),
            ("meeting".to_string(), "# Meeting".to_string()),
        ])));
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::default())),
            templates,
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let mut actions = plugin.search("note templates");
        actions.sort_by(|a, b| a.label.cmp(&b.label));

        let labels: Vec<&str> = actions.iter().map(|a| a.label.as_str()).collect();
        let action_values: Vec<&str> = actions.iter().map(|a| a.action.as_str()).collect();
        assert_eq!(labels, vec!["daily", "meeting"]);
        assert_eq!(action_values, vec!["query:note new ", "query:note new "]);
        let args: Vec<String> = actions.iter().filter_map(|a| a.args.clone()).collect();
        assert_eq!(
            args,
            vec![
                serde_json::json!({ "template": "daily" }).to_string(),
                serde_json::json!({ "template": "meeting" }).to_string(),
            ]
        );
    }

    #[test]
    fn note_template_list_command_matches_legacy_templates_command() {
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::default())),
            templates: Arc::new(Mutex::new(HashMap::from([
                ("daily".to_string(), "# Daily".to_string()),
                ("meeting".to_string(), "# Meeting".to_string()),
            ]))),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let mut legacy = plugin.search("note templates");
        let mut list = plugin.search("note template list");
        legacy.sort_by(|a, b| a.label.cmp(&b.label));
        list.sort_by(|a, b| a.label.cmp(&b.label));

        assert_eq!(
            legacy.iter().map(|a| &a.label).collect::<Vec<_>>(),
            list.iter().map(|a| &a.label).collect::<Vec<_>>()
        );
        assert_eq!(
            list.iter().map(|a| a.action.as_str()).collect::<Vec<_>>(),
            vec!["query:note new ", "query:note new "]
        );
    }

    #[test]
    fn missing_note_template_name_is_encoded_as_requested_template() {
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::default())),
            templates: Arc::new(Mutex::new(HashMap::new())),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let actions = plugin.search("note new Missing Template Note --template absent");

        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].label, "New note Missing Template Note");
        assert_eq!(actions[0].action, "note:new:missing-template-note");
        let expected_args = serde_json::json!({ "template": "absent" }).to_string();
        assert_eq!(actions[0].args.as_deref(), Some(expected_args.as_str()));
    }

    #[test]
    fn note_common_query_prefixes_return_command_suggestions() {
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::default())),
            templates: Arc::new(Mutex::new(HashMap::new())),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        for (query, expected_label) in [
            ("note op", "note open"),
            ("note li", "note list"),
            ("note se", "note search"),
            ("note ta", "note tags"),
            ("note gr", "note graph"),
            ("note lin", "note links"),
            ("note m", "note meta"),
            ("note meta", "note meta"),
            ("note meta", "note meta wrap-links"),
            ("note meta wrap", "note meta wrap-links"),
            ("note back", "note backlinks"),
            ("note templ", "note templates"),
            ("note template l", "note template list"),
            ("note template n", "note template new"),
            ("note tod", "note today"),
            ("note alia", "note alias"),
            ("note aliases", "note aliases"),
        ] {
            let labels: Vec<String> = plugin.search(query).into_iter().map(|a| a.label).collect();
            assert!(
                labels.iter().any(|label| label == expected_label),
                "{query:?} should suggest {expected_label:?}; got {labels:?}"
            );
        }
    }

    #[test]
    fn note_commands_include_aliases_template_list_and_template_new() {
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::default())),
            templates: Arc::new(Mutex::new(HashMap::new())),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let commands = plugin.commands();
        let labels: HashSet<&str> = commands.iter().map(|a| a.label.as_str()).collect();
        let actions: HashSet<&str> = commands.iter().map(|a| a.action.as_str()).collect();

        assert!(labels.contains("note alias"));
        assert!(labels.contains("note aliases"));
        assert!(labels.contains("note meta"));
        assert!(labels.contains("note meta wrap-links"));
        assert!(labels.contains("note meta wrap-links <note>"));
        assert!(labels.contains("note template list"));
        assert!(labels.contains("note new"));
        assert!(actions.contains("query:note alias "));
        assert!(actions.contains("query:note aliases"));
        assert!(actions.contains("query:note meta"));
        assert!(actions.contains("query:note meta wrap-links "));
        assert!(actions.contains("query:note template list"));
        assert!(actions.contains("query:note new "));
    }

    #[test]
    fn note_command_suggestions_respect_feature_gates() {
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::default())),
            templates: Arc::new(Mutex::new(HashMap::from([(
                "daily".to_string(),
                "# Daily".to_string(),
            )]))),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: false,
            aliases_enabled: false,
            templates_enabled: false,
            watcher: None,
        };

        let command_labels: Vec<String> = plugin.commands().into_iter().map(|a| a.label).collect();
        assert!(
            !command_labels
                .iter()
                .any(|label| label.contains("backlink"))
        );
        assert!(!command_labels.iter().any(|label| label.contains("alias")));
        assert!(
            !command_labels
                .iter()
                .any(|label| label.contains("template"))
        );

        assert!(plugin.search("note back").is_empty());
        assert!(plugin.search("note alia").is_empty());
        assert!(plugin.search("note templ").is_empty());
        assert!(
            plugin.search("note backlinks target")[0]
                .label
                .contains("backlinks are disabled")
        );
        assert!(plugin.search("note aliases").is_empty());
        assert!(plugin.search("note templates").is_empty());
    }

    #[test]
    fn note_template_suggestions_hide_when_templates_disabled() {
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::default())),
            templates: Arc::new(Mutex::new(HashMap::from([(
                "daily".to_string(),
                "# Daily".to_string(),
            )]))),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: false,
            watcher: None,
        };

        assert!(
            !plugin
                .search("note")
                .iter()
                .any(|a| a.label.contains("template"))
        );
        assert!(
            !plugin
                .commands()
                .iter()
                .any(|a| a.label.contains("template"))
        );
        assert!(plugin.search("note templates").is_empty());
    }

    #[test]
    fn note_new_template_returns_noop_when_templates_disabled() {
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::default())),
            templates: Arc::new(Mutex::new(HashMap::new())),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: false,
            watcher: None,
        };

        let actions = plugin.search("note new Quarterly Plan --template fancy:name with spaces");

        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].label, "Note templates are disabled in settings");
        assert_eq!(actions[0].action, "note:templates_disabled");
    }

    #[test]
    fn note_new_template_uses_json_payload_for_arbitrary_template_names() {
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(NoteCache::default())),
            templates: Arc::new(Mutex::new(HashMap::new())),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let actions = plugin.search("note new Quarterly Plan --template fancy:name with spaces");

        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, "note:new:quarterly-plan");
        let expected_args = serde_json::json!({ "template": "fancy:name with spaces" }).to_string();
        assert_eq!(actions[0].args.as_deref(), Some(expected_args.as_str()));
    }

    #[test]
    fn note_new_payload_round_trips_arbitrary_template_text() {
        let template = "colon: slash/ backslash\\ unicode☃\nnewline \"quotes\"";
        let payload = NoteNewPayload {
            slug: "unicode-note".into(),
            template: Some(template.into()),
        };

        let action = encode_note_new_payload(&payload).expect("encode note payload");

        assert!(action.starts_with(NOTE_NEW_JSON_PREFIX));
        let encoded = action.strip_prefix(NOTE_NEW_JSON_PREFIX).unwrap();
        let decoded = decode_note_new_payload(encoded).expect("decode note payload");
        assert_eq!(decoded, payload);
        assert!(!encoded.contains(':'));
        assert!(!encoded.contains('/'));
        assert!(!encoded.contains('\\'));
        assert!(!encoded.contains(char::is_whitespace));
        assert!(!encoded.contains('\n'));
        assert!(!encoded.contains('"'));
    }

    #[test]
    fn expand_template_variables_replaces_all_supported_variables() {
        let now = chrono::FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2026, 6, 24, 7, 8, 9)
            .unwrap();
        let expanded = expand_template_variables(
            "{{title}}|{{slug}}|{{date}}|{{datetime}}|{{year}}|{{month}}|{{day}}|{{time}}",
            "Daily Notes",
            "daily-notes",
            now,
        );

        assert_eq!(
            expanded,
            "Daily Notes|daily-notes|daily-notes|2026-06-24 07:08:09|2026|06|24|07:08:09"
        );
    }

    #[test]
    fn expand_template_variables_preserves_title_and_date_compatibility() {
        let now = chrono::FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(1999, 1, 2, 3, 4, 5)
            .unwrap();

        assert_eq!(
            expand_template_variables("# {{title}}\nDate: {{date}}", "My Note", "my-note", now),
            "# My Note\nDate: my-note"
        );
    }

    #[test]
    fn extract_alias_parses_single_alias() {
        let content = "# Alpha\nAlias: Display Name\n\nBody";
        assert_eq!(extract_alias(content), Some("Display Name".into()));
        assert_eq!(extract_aliases(content), vec!["Display Name"]);
    }

    #[test]
    fn extract_aliases_parses_comma_separated_aliases() {
        let content = "# Alpha\nAliases: foo, bar, baz\n\nBody";
        assert_eq!(extract_aliases(content), vec!["foo", "bar", "baz"]);
    }

    #[test]
    fn extract_aliases_includes_old_single_alias_and_dedups_case_insensitively() {
        let content = "# Alpha\nAlias: Foo\nAliases: foo, Bar, FOO\n\nBody";
        assert_eq!(extract_aliases(content), vec!["Foo", "Bar"]);
    }

    #[test]
    fn note_alias_resolution_is_case_insensitive_and_supports_all_aliases() {
        let cache = NoteCache::from_notes(vec![test_note(
            "Alpha",
            "alpha",
            "# Alpha\nAlias: Primary\nAliases: Second, Third\n\nBody",
        )]);

        assert_eq!(
            resolve_target(&cache, "primary"),
            NoteTarget::Resolved("alpha".into())
        );
        assert_eq!(
            resolve_target(&cache, "SECOND"),
            NoteTarget::Resolved("alpha".into())
        );
        assert_eq!(
            resolve_target(&cache, "third"),
            NoteTarget::Resolved("alpha".into())
        );
    }

    #[test]
    fn duplicate_alias_resolution_is_ambiguous() {
        let (plugin, data) = test_plugin_with_notes(vec![
            test_note("Alpha", "alpha", "# Alpha\nAlias: Shared\n\nBody"),
            test_note("Beta", "beta", "# Beta\nAliases: shared, Other\n\nBody"),
        ]);

        let cache = data.lock().expect("note cache lock poisoned");
        let mut resolved_slugs = match resolve_target(&cache, "SHARED") {
            NoteTarget::Ambiguous(slugs) => slugs,
            other => panic!("expected ambiguous alias resolution, got {other:?}"),
        };
        resolved_slugs.sort();
        assert_eq!(
            resolved_slugs,
            vec!["alpha".to_string(), "beta".to_string()]
        );
        drop(cache);

        let open_actions = plugin.search("note open Shared");
        let mut open_slugs: Vec<&str> = open_actions
            .iter()
            .map(|action| action.action.as_str())
            .collect();
        open_slugs.sort_unstable();
        assert_eq!(open_slugs, vec!["note:open:alpha", "note:open:beta"]);
    }

    #[test]
    fn note_conflicting_display_labels_matches_snapshot_reference() {
        let notes = vec![
            test_note(
                "Current",
                "current",
                "# Current\nAliases: Self only, Éclair, 東京\n\nBody",
            ),
            test_note(
                "Duplicate first",
                "duplicate-source",
                "# Duplicate first\nAlias: Shared first\nAliases: Shared\n\nBody",
            ),
            test_note(
                "Duplicate second",
                "duplicate-source",
                "# Duplicate second\nAlias: Shared second\nAliases: shared\n\nBody",
            ),
            test_note(
                "Ambiguous",
                "ambiguous-source",
                "# Ambiguous\nAlias: Ambiguous primary\nAliases: SHARED, ÉCLAIR, 東京\n\nBody",
            ),
        ];
        let _cache_guard = publish_note_cache_for_test(notes);
        let captured_revision = note_version();

        let observer = NoteAliasConflictQueryTestObserver::begin();
        let (revision, duplicate_labels) =
            note_alias_conflict_display_labels("  SHARED  ", "current")
                .expect("healthy cache query succeeds");
        assert_eq!(revision, captured_revision);
        assert_eq!(
            duplicate_labels,
            Some(vec![
                "Shared first (Duplicate first · duplicate-source)".to_string(),
                "Shared second (Duplicate second · duplicate-source)".to_string(),
                "Ambiguous primary (Ambiguous · ambiguous-source)".to_string(),
            ])
        );

        let (unicode_revision, unicode_labels) =
            note_alias_conflict_display_labels("  ÉCLAIR  ", "current")
                .expect("Unicode alias query succeeds");
        assert_eq!(unicode_revision, captured_revision);
        assert_eq!(
            unicode_labels,
            Some(vec![
                "Ambiguous primary (Ambiguous · ambiguous-source)".to_string()
            ])
        );
        assert_eq!(
            note_alias_conflict_display_labels(" Self only ", "current")
                .expect("self-only query succeeds"),
            (captured_revision, None)
        );
        assert_eq!(
            note_alias_conflict_display_labels(" Self only ", "unsaved-current-slug")
                .expect("changed draft slug remains eligible"),
            (
                captured_revision,
                Some(vec!["Self only (Current · current)".to_string()])
            )
        );

        let observed = observer.snapshot();
        assert_eq!(observed.calls, 4);
        assert_eq!(observed.successes, 4);
        assert_eq!(observed.failures, 0);
        assert_eq!(observed.candidate_entries, 2 + 2 + 1 + 1);
        assert_eq!(observed.candidate_slugs_examined, 2 + 2 + 1 + 1);
        assert_eq!(observed.notes_visited, 12);
        assert_eq!(observed.labels_returned, 5);
        drop(observer);
    }

    #[test]
    fn note_conflicting_display_labels_holds_one_generation_across_publication() {
        let initial = vec![test_note(
            "Published old",
            "published-old",
            "# Published old\nAlias: Shared\n\nBody",
        )];
        let replacement = vec![test_note(
            "Published new",
            "published-new",
            "# Published new\nAlias: Shared\n\nBody",
        )];
        let _cache_guard = publish_note_cache_for_test(initial);
        let initial_revision = note_version();

        std::thread::scope(|scope| {
            let (query_entered_tx, query_entered_rx) = std::sync::mpsc::channel();
            let (release_query_tx, release_query_rx) = std::sync::mpsc::channel();
            let hook_completed = Arc::new(AtomicBool::new(false));
            let query_hook_completed = Arc::clone(&hook_completed);
            let query = scope.spawn(move || {
                NOTE_ALIAS_CONFLICT_QUERY_TEST_HOOK.with(|slot| {
                    *slot.borrow_mut() = Some(Box::new(move || {
                        let notified = query_entered_tx.send(()).is_ok();
                        let released = release_query_rx
                            .recv_timeout(std::time::Duration::from_secs(3))
                            .is_ok();
                        query_hook_completed.store(notified && released, Ordering::Release);
                    }));
                });
                note_alias_conflict_display_labels("Shared", "current")
            });
            let mut release_query = ReleaseOnDrop(Some(release_query_tx));
            query_entered_rx
                .recv_timeout(std::time::Duration::from_secs(3))
                .expect("query reached its under-lock checkpoint");

            let (publisher_blocked_tx, publisher_blocked_rx) = std::sync::mpsc::channel();
            let publisher = scope.spawn(move || {
                let blocked = matches!(CACHE.try_lock(), Err(std::sync::TryLockError::WouldBlock));
                let notified = publisher_blocked_tx.send(blocked).is_ok();
                let published = publish_note_cache(replacement);
                (notified, published)
            });
            assert!(
                publisher_blocked_rx
                    .recv_timeout(std::time::Duration::from_secs(3))
                    .expect("publisher checks lock while query is paused"),
                "the query holds CACHE across its revision and ordered note traversal"
            );

            release_query.release();
            let (query_revision, labels) = query
                .join()
                .expect("query worker does not panic")
                .expect("query returns a coherent result");
            assert!(hook_completed.load(Ordering::Acquire));
            assert_eq!(query_revision, initial_revision);
            assert_eq!(
                labels,
                Some(vec!["Shared (Published old · published-old)".to_string()])
            );
            let (publisher_notified, published) =
                publisher.join().expect("publisher worker does not panic");
            assert!(publisher_notified);
            assert!(published.expect("replacement publication succeeds"));
        });

        let (published_revision, published_labels) =
            note_alias_conflict_display_labels("Shared", "current")
                .expect("query sees the fully published replacement generation");
        assert!(published_revision > initial_revision);
        assert_eq!(
            published_labels,
            Some(vec!["Shared (Published new · published-new)".to_string()])
        );
    }

    #[test]
    fn note_search_and_open_include_all_aliases() {
        let (plugin, _) = test_plugin_with_notes(vec![
            test_note(
                "Alpha",
                "alpha",
                "# Alpha\nAlias: Primary\nAliases: Second, Third\n\nBody",
            ),
            test_note("Beta", "beta", "# Beta\n\nBody"),
        ]);

        let search_labels: Vec<String> = plugin
            .search("note search third")
            .into_iter()
            .map(|a| a.label)
            .collect();
        assert_eq!(search_labels, vec!["Primary"]);

        let open_labels: Vec<String> = plugin
            .search("note open Second")
            .into_iter()
            .map(|a| a.label)
            .collect();
        assert_eq!(open_labels, vec!["Primary"]);
    }

    #[test]
    fn note_cache_snapshot_is_read_only_copy() {
        let original = set_notes(vec![Note {
            title: "Alpha".into(),
            path: PathBuf::new(),
            content: "# Alpha".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "alpha".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        }]);

        let mut snapshot = note_cache_snapshot();
        snapshot[0].title = "Mutated".into();
        let fresh = note_cache_snapshot();
        assert_eq!(fresh[0].title, "Alpha");

        restore_cache(original);
    }

    #[test]
    fn note_cache_snapshot_reflects_refresh_cache() {
        use std::fs;
        use tempfile::tempdir;

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let original = set_notes(Vec::new());
        let initial_version = note_version();

        fs::write(
            dir.path().join("one.md"),
            "# One

Body",
        )
        .unwrap();
        refresh_cache().unwrap();
        let (first_version, first) = note_cache_snapshot_with_version().unwrap();
        assert_eq!(first_version, initial_version + 1);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].slug, "one");
        refresh_cache().unwrap();
        assert_eq!(note_version(), first_version);

        fs::write(
            dir.path().join("two.md"),
            "# Two

Body",
        )
        .unwrap();
        refresh_cache().unwrap();
        let (second_version, second) = note_cache_snapshot_with_version().unwrap();
        assert_eq!(second_version, first_version + 1);
        assert_eq!(second.len(), 2);
        assert!(second.iter().any(|n| n.slug == "two"));

        restore_cache(original);
    }

    #[test]
    fn note_cache_retains_unreadable_reload_then_recovers_without_duplicate_version() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let original = set_notes(Vec::new());
        let initial_version = note_version();
        std::fs::write(dir.path().join("one.md"), "# One\n\nBody").unwrap();
        refresh_cache().unwrap();
        let (committed_version, committed) = note_cache_snapshot_with_version().unwrap();
        assert_eq!(committed_version, initial_version + 1);

        let unreadable = dir.path().join("broken.md");
        std::fs::create_dir(&unreadable).unwrap();
        assert!(refresh_cache().is_err());
        let (failed_reload_version, failed_reload_notes) =
            note_cache_snapshot_with_version().unwrap();
        assert_eq!(failed_reload_notes, committed);
        assert_eq!(failed_reload_version, committed_version);

        std::fs::remove_dir(unreadable).unwrap();
        std::fs::write(dir.path().join("two.md"), "# Two\n\nBody").unwrap();
        refresh_cache().unwrap();
        let (recovered_version, recovered_notes) = note_cache_snapshot_with_version().unwrap();
        assert_eq!(recovered_notes.len(), 2);
        assert_eq!(recovered_version, committed_version + 1);
        refresh_cache().unwrap();
        assert_eq!(note_version(), recovered_version);

        restore_cache(original);
    }

    #[test]
    fn note_backlink_count_matches_resolved_unique_sources_without_note_clones() {
        let _cache = publish_note_cache_for_test(vec![
            test_note(
                "Target Title",
                "target-title",
                "# Target Title\nAlias: Target Alias\nAliases: Secondary Target\n",
            ),
            test_note(
                "Source One",
                "source-one",
                "# Source One\n[[Target Title]] [[Target Alias]]\n",
            ),
            test_note(
                "Source Two",
                "source-two",
                "# Source Two\n[[Secondary Target]]\n",
            ),
        ]);

        assert_eq!(note_backlink_count("target-title").unwrap(), 2);
        assert_eq!(note_backlinks("target-title").len(), 2);
        assert_eq!(note_backlink_count("missing-target").unwrap(), 0);
    }

    #[test]
    fn note_cache_publishes_alias_title_body_tag_and_backlink_changes_once() {
        use std::fs;
        use tempfile::tempdir;

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let _original_cache = publish_note_cache_for_test(Vec::new());
        let initial_version = note_version();
        let alpha_path = dir.path().join("alpha.md");
        let beta_path = dir.path().join("beta.md");

        fs::write(
            &alpha_path,
            "# Primary Title\nAlias: Primary Alias\nAliases: Secondary Alias, Old Alias\n\n#oldtag\n[[Beta Target]]\nBody before",
        )
        .unwrap();
        fs::write(&beta_path, "# Beta Target\n\nTarget body").unwrap();
        refresh_cache().unwrap();
        let first_version = initial_version + 1;
        let (published_version, first_notes) = note_cache_snapshot_with_version().unwrap();
        assert_eq!(published_version, first_version);
        assert_eq!(first_notes.len(), 2);
        assert_eq!(
            resolve_note_query("Primary Alias"),
            NoteTarget::Resolved("alpha".into())
        );
        assert_eq!(
            resolve_note_query("Secondary Alias"),
            NoteTarget::Resolved("alpha".into())
        );
        assert_eq!(
            resolve_note_query("Primary Title"),
            NoteTarget::Resolved("alpha".into())
        );
        assert_eq!(available_tags(), vec!["oldtag"]);
        assert_eq!(
            note_backlinks("beta")
                .iter()
                .map(|note| note.slug.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha"]
        );

        refresh_cache().unwrap();
        assert_eq!(note_version(), first_version, "equal reloads are no-ops");

        fs::write(
            &alpha_path,
            "# Renamed Title\nAlias: Renamed Alias\nAliases: Secondary Alias, Fresh Alias\n\n#newtag\n[[Beta Target]]\nBody after",
        )
        .unwrap();
        refresh_cache().unwrap();
        let second_version = first_version + 1;
        assert_eq!(note_version(), second_version);
        assert_eq!(resolve_note_query("Primary Alias"), NoteTarget::Broken);
        assert_eq!(
            resolve_note_query("Renamed Alias"),
            NoteTarget::Resolved("alpha".into())
        );
        assert_eq!(resolve_note_query("Old Alias"), NoteTarget::Broken);
        assert_eq!(
            resolve_note_query("Fresh Alias"),
            NoteTarget::Resolved("alpha".into())
        );
        assert_eq!(resolve_note_query("Primary Title"), NoteTarget::Broken);
        assert_eq!(
            resolve_note_query("Renamed Title"),
            NoteTarget::Resolved("alpha".into())
        );
        assert_eq!(available_tags(), vec!["newtag"]);
        let (changed_version, changed_notes) = note_cache_snapshot_with_version().unwrap();
        assert_eq!(changed_version, second_version);
        let alpha = changed_notes
            .iter()
            .find(|note| note.slug == "alpha")
            .unwrap();
        assert!(alpha.content.contains("Body after"));
        assert_eq!(
            note_backlinks("beta")
                .iter()
                .map(|note| note.slug.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha"]
        );

        fs::write(
            &alpha_path,
            "# Renamed Title\nAlias: Renamed Alias\nAliases: Secondary Alias, Another Secondary\n\n#newtag\n[[Beta Target]]\nBody after",
        )
        .unwrap();
        refresh_cache().unwrap();
        let third_version = second_version + 1;
        assert_eq!(
            note_version(),
            third_version,
            "secondary alias changes publish once"
        );
        assert_eq!(resolve_note_query("Fresh Alias"), NoteTarget::Broken);
        assert_eq!(
            resolve_note_query("Another Secondary"),
            NoteTarget::Resolved("alpha".into())
        );
        refresh_cache().unwrap();
        assert_eq!(
            note_version(),
            third_version,
            "unchanged secondary aliases do not republish"
        );
    }

    #[test]
    fn note_cache_append_delete_and_noop_identity_revisions() {
        use std::fs;
        use tempfile::tempdir;

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let _original_cache = publish_note_cache_for_test(Vec::new());
        let path = dir.path().join("alpha.md");
        let original_content = "# Alpha\nAlias: Primary\nAliases: Secondary\n\n#tag\nBody";
        fs::write(&path, original_content).unwrap();
        refresh_cache().unwrap();
        let initial_version = note_version();

        save_note_content("alpha", original_content)
            .unwrap()
            .unwrap();
        assert_eq!(
            note_version(),
            initial_version,
            "saving identical content is a no-op"
        );

        let appended = append_note_content("Secondary", "\nAppended body")
            .unwrap()
            .expect("secondary alias resolves the appended note");
        assert!(appended.content.ends_with("Appended body"));
        let appended_version = initial_version + 1;
        assert_eq!(note_version(), appended_version);
        assert!(
            note_cache_snapshot_with_version().unwrap().1[0]
                .content
                .ends_with("Appended body")
        );

        let removed = remove_note_by_identity("Secondary")
            .unwrap()
            .expect("secondary alias resolves the note to delete");
        assert_eq!(removed.slug, "alpha");
        assert_eq!(note_version(), appended_version + 1);
        assert!(note_cache_snapshot_with_version().unwrap().1.is_empty());
        assert!(remove_note_by_identity("Secondary").unwrap().is_none());
        assert_eq!(
            note_version(),
            appended_version + 1,
            "missing identity is a no-op"
        );
    }

    #[test]
    fn note_cache_reload_serializes_with_save_after_loading_disk_state() {
        use std::fs;
        use std::sync::mpsc;
        use std::time::Duration;
        use tempfile::tempdir;

        const TIMEOUT: Duration = Duration::from_secs(3);
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let _original_cache = publish_note_cache_for_test(Vec::new());
        let path = dir.path().join("alpha.md");
        fs::write(&path, "# Alpha\n\nInitial body").unwrap();
        refresh_cache().unwrap();
        let initial_version = note_version();
        fs::write(&path, "# Alpha\n\nExternal edit").unwrap();

        let (loaded_tx, loaded_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let _reload_hook = pause_note_reload_before_publish(move || {
            let _ = loaded_tx.send(());
            let _ = release_rx.recv_timeout(TIMEOUT);
        });
        let reload = JoinOnDrop(Some(std::thread::spawn(refresh_cache)));
        let mut release_reload = ReleaseOnDrop(Some(release_tx));
        loaded_rx
            .recv_timeout(TIMEOUT)
            .expect("reload reached the pre-publication seam");
        assert!(matches!(
            NOTE_MUTATION_LOCK.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));

        let (save_contended_tx, save_contended_rx) = mpsc::channel();
        let save = JoinOnDrop(Some(std::thread::spawn(move || {
            let contended = matches!(
                NOTE_MUTATION_LOCK.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            );
            let _ = save_contended_tx.send(contended);
            save_note_content("alpha", "# Alpha\n\nSaved after reload")
        })));
        assert!(
            save_contended_rx
                .recv_timeout(TIMEOUT)
                .expect("save worker observed reload ownership")
        );

        release_reload.release();
        reload.join().expect("reload thread did not panic").unwrap();
        save.join()
            .expect("save thread did not panic")
            .unwrap()
            .expect("save found the reloaded note");

        let (version, notes) = note_cache_snapshot_with_version().unwrap();
        assert_eq!(version, initial_version + 2);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].content, "# Alpha\n\nSaved after reload");
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "# Alpha\n\nSaved after reload"
        );
    }

    #[test]
    fn note_cache_versioned_snapshot_pairs_revision_and_notes_during_publication() {
        use std::sync::mpsc;
        use std::time::Duration;

        const TIMEOUT: Duration = Duration::from_secs(3);
        let _original_cache = publish_note_cache_for_test(vec![test_note(
            "Old title",
            "old-note",
            "# Old title\n\nOld body",
        )]);
        let old_pair = note_cache_snapshot_with_version().unwrap();
        let (version_read_tx, version_read_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let _snapshot_hook = pause_note_snapshot_after_revision(move |version| {
            let _ = version_read_tx.send(version);
            let _ = release_rx.recv_timeout(TIMEOUT);
        });
        let reader = JoinOnDrop(Some(std::thread::spawn(note_cache_snapshot_with_version)));
        let mut release_snapshot = ReleaseOnDrop(Some(release_tx));
        assert_eq!(
            version_read_rx
                .recv_timeout(TIMEOUT)
                .expect("snapshot reached the locked revision seam"),
            old_pair.0
        );
        assert!(matches!(
            CACHE.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));

        let (writer_contended_tx, writer_contended_rx) = mpsc::channel();
        let writer = JoinOnDrop(Some(std::thread::spawn(move || {
            let contended = matches!(CACHE.try_lock(), Err(std::sync::TryLockError::WouldBlock));
            let _ = writer_contended_tx.send(contended);
            publish_note_cache(vec![test_note(
                "New title",
                "new-note",
                "# New title\n\nNew body",
            )])
        })));
        assert!(
            writer_contended_rx
                .recv_timeout(TIMEOUT)
                .expect("writer observed snapshot ownership")
        );

        release_snapshot.release();
        assert_eq!(
            reader
                .join()
                .expect("snapshot reader did not panic")
                .unwrap(),
            old_pair
        );
        assert!(writer.join().expect("cache writer did not panic").unwrap());
        let new_pair = note_cache_snapshot_with_version().unwrap();
        assert_eq!(new_pair.0, old_pair.0 + 1);
        assert_eq!(new_pair.1.len(), 1);
        assert_eq!(new_pair.1[0].slug, "new-note");
    }

    #[test]
    fn note_cache_fixture_guard_restores_after_equal_install_then_change() {
        let _outer_guard = publish_note_cache_for_test(vec![test_note(
            "Fixture title",
            "fixture-note",
            "# Fixture title\n\nFixture body",
        )]);
        let original_pair = note_cache_snapshot_with_version().unwrap();
        let fixture_guard = publish_note_cache_for_test(original_pair.1.clone());
        assert_eq!(
            note_version(),
            original_pair.0,
            "equal fixture install is a no-op"
        );

        assert!(publish_note_cache(Vec::new()).unwrap());
        assert_eq!(note_version(), original_pair.0 + 1);
        drop(fixture_guard);

        let restored_pair = note_cache_snapshot_with_version().unwrap();
        assert_eq!(restored_pair.0, original_pair.0 + 2);
        assert_eq!(restored_pair.1, original_pair.1);
    }

    #[test]
    fn extract_tags_supports_hash_and_at_tags() {
        let content = "Notes about @UI and #Release.\n```\n#code-tag\n```\n";
        let tags = extract_tags(content);
        assert_eq!(tags, vec!["release", "ui"]);
    }

    #[test]
    fn note_list_supports_hash_and_at_tags() {
        let original = set_notes(vec![
            Note {
                title: "Alpha".into(),
                path: PathBuf::new(),
                content: "Working on @testing and #ui updates.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "alpha".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Beta".into(),
                path: PathBuf::new(),
                content: "Planning @testing coverage.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "beta".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Gamma".into(),
                path: PathBuf::new(),
                content: "Wrap up #ui and #chore items.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "gamma".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);

        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let list_testing = plugin.search("note list @testing");
        let labels_testing: Vec<&str> = list_testing.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_testing, vec!["Alpha", "Beta"]);

        let list_testing_hash = plugin.search("note list #testing");
        let labels_testing_hash: Vec<&str> =
            list_testing_hash.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_testing_hash, vec!["Alpha", "Beta"]);

        let list_both = plugin.search("note list @testing @ui");
        let labels_both: Vec<&str> = list_both.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_both, vec!["Alpha"]);

        let list_both_hash = plugin.search("note list #testing #ui");
        let labels_both_hash: Vec<&str> = list_both_hash.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_both_hash, vec!["Alpha"]);

        restore_cache(original);
    }

    #[test]
    fn note_list_supports_partial_tag_filters() {
        let original = set_notes(vec![
            Note {
                title: "Alpha".into(),
                path: PathBuf::new(),
                content: "Review #testing and #ui-kit changes.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "alpha".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Beta".into(),
                path: PathBuf::new(),
                content: "Follow up on #testing checklist.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "beta".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Gamma".into(),
                path: PathBuf::new(),
                content: "Finalize #ui rollout.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "gamma".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);

        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let list_test = plugin.search("note list #test");
        let labels_test: Vec<&str> = list_test.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_test, vec!["Alpha", "Beta"]);

        let list_ui = plugin.search("note list @ui");
        let labels_ui: Vec<&str> = list_ui.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_ui, vec!["Alpha", "Gamma"]);

        let list_not_ui = plugin.search("note list !#ui");
        let labels_not_ui: Vec<&str> = list_not_ui.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_not_ui, vec!["Beta"]);

        restore_cache(original);
    }

    #[test]
    fn note_tag_lists_tags_and_drills_into_list() {
        let original = set_notes(vec![
            Note {
                title: "Alpha".into(),
                path: PathBuf::new(),
                content: "Working on @testing and #ui updates.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "alpha".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Beta".into(),
                path: PathBuf::new(),
                content: "Planning @testing coverage.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "beta".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Gamma".into(),
                path: PathBuf::new(),
                content: "Wrap up #ui and #chore items.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "gamma".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);

        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let tags = plugin.search("note tag");
        let labels: Vec<&str> = tags.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, vec!["#testing (2)", "#ui (2)", "#chore (1)"]);
        let actions: Vec<&str> = tags.iter().map(|a| a.action.as_str()).collect();
        assert_eq!(
            actions,
            vec![
                "query:note list #testing",
                "query:note list #ui",
                "query:note list #chore"
            ]
        );

        let tags_ui = plugin.search("note tag @ui");
        let labels_ui: Vec<&str> = tags_ui.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_ui, vec!["#ui (2)"]);

        let tags_ui_hash = plugin.search("note tag #ui");
        let labels_ui_hash: Vec<&str> = tags_ui_hash.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_ui_hash, vec!["#ui (2)"]);

        let tags_ui_tag = plugin.search("note tag tag:ui");
        let labels_ui_tag: Vec<&str> = tags_ui_tag.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_ui_tag, vec!["#ui (2)"]);

        // Verify that the drill action uses `note list`.
        assert_eq!(tags_ui[0].action, "query:note list #ui");

        restore_cache(original);
    }

    #[test]
    fn note_tags_alias_is_not_exposed_in_commands() {
        let original = set_notes(vec![
            Note {
                title: "Alpha".into(),
                path: PathBuf::new(),
                content: "Working on @testing and #ui updates.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "alpha".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Beta".into(),
                path: PathBuf::new(),
                content: "Planning @testing coverage.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "beta".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);

        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let tags = plugin.search("note tag");
        let tags_alias = plugin.search("note tags");
        let labels: Vec<&str> = tags.iter().map(|a| a.label.as_str()).collect();
        let labels_alias: Vec<&str> = tags_alias.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_alias, labels);

        let commands = plugin.commands();
        assert!(commands.iter().any(|a| a.label == "note tags"));

        restore_cache(original);
    }

    #[test]
    fn note_search_matches_content_substring() {
        let original = set_notes(vec![
            Note {
                title: "Alpha".into(),
                path: PathBuf::new(),
                content: "The cat naps on the keyboard.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "alpha".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Beta".into(),
                path: PathBuf::new(),
                content: "No pets here.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "beta".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);

        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let matches = plugin.search("note search cat");
        let labels: Vec<&str> = matches.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, vec!["Alpha"]);

        restore_cache(original);
    }

    #[test]
    fn note_meta_wrap_links_suggests_and_matches_aliases_with_canonical_slugs() {
        let original = set_notes(vec![
            Note {
                title: "Roadmap".into(),
                path: PathBuf::new(),
                content: String::new(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "roadmap".into(),
                alias: Some("Plan".into()),
                aliases: vec!["Plan".into()],
                entity_refs: Vec::new(),
            },
            Note {
                title: "Roadmap Archive".into(),
                path: PathBuf::new(),
                content: String::new(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "roadmap-archive".into(),
                alias: Some("Old Plan".into()),
                aliases: vec!["Old Plan".into()],
                entity_refs: Vec::new(),
            },
        ]);
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let empty = plugin.search("note meta wrap-links");
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].action, "query:note meta wrap-links ");

        let roadmap = plugin.search("note meta wrap-links roadmap");
        let roadmap_actions: Vec<&str> = roadmap.iter().map(|a| a.action.as_str()).collect();
        assert_eq!(
            roadmap_actions,
            vec![
                "note:meta:wrap-links:roadmap",
                "note:meta:wrap-links:roadmap-archive",
            ]
        );
        assert!(
            roadmap
                .iter()
                .any(|a| a.label == "Wrap plain links in Roadmap")
        );

        let alias = plugin.search("note meta wrap-links old plan");
        assert_eq!(alias.len(), 1);
        assert_eq!(alias[0].label, "Wrap plain links in Roadmap Archive");
        assert_eq!(alias[0].action, "note:meta:wrap-links:roadmap-archive");

        let invalid = plugin.search("note meta unknown");
        let invalid_labels: HashSet<&str> = invalid.iter().map(|a| a.label.as_str()).collect();
        assert!(invalid_labels.contains("note meta"));
        assert!(invalid_labels.contains("note links"));
        assert!(invalid_labels.contains("note open"));

        restore_cache(original);
    }

    #[test]
    fn note_links_lists_forward_and_back_links_for_note() {
        let alpha_content = "See [[Beta Note]] and [[Gamma Note]].";
        let delta_content = "Reference [[Beta Note]].";
        let original = set_notes(vec![
            Note {
                title: "Alpha".into(),
                path: PathBuf::new(),
                content: alpha_content.into(),
                tags: Vec::new(),
                links: extract_links(alpha_content),
                slug: "alpha".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Beta Note".into(),
                path: PathBuf::new(),
                content: "Backlink target.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "beta-note".into(),
                alias: Some("Second".into()),
                aliases: vec!["Second".into()],
                entity_refs: Vec::new(),
            },
            Note {
                title: "Delta".into(),
                path: PathBuf::new(),
                content: delta_content.into(),
                tags: Vec::new(),
                links: extract_links(delta_content),
                slug: "delta".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Gamma Note".into(),
                path: PathBuf::new(),
                content: "Gamma note content.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "gamma-note".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);

        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let links = plugin.search("note links Second");
        assert!(
            links
                .iter()
                .any(|a| a.label.contains("[backlink]") && a.label.contains("type=note"))
        );
        assert!(links.iter().any(|a| a.action.starts_with("note:open:")));

        restore_cache(original);
    }

    #[test]
    fn note_links_ambiguous_query_returns_candidates() {
        let original = set_notes(vec![
            Note {
                title: "Roadmap".into(),
                path: PathBuf::new(),
                content: String::new(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "roadmap-a".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Roadmap".into(),
                path: PathBuf::new(),
                content: String::new(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "roadmap-b".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };
        let links = plugin.search("note links Roadmap");
        assert!(
            links
                .iter()
                .any(|a| a.label.starts_with("Ambiguous note query"))
        );
        assert!(links.iter().any(|a| {
            a.action == "query:note links"
                && a.args
                    .as_deref()
                    .is_some_and(|args| args.contains("slug:roadmap-a"))
        }));
        assert!(links.iter().any(|a| {
            a.action == "query:note links"
                && a.args
                    .as_deref()
                    .is_some_and(|args| args.contains("slug:roadmap-b"))
        }));
        restore_cache(original);
    }

    #[test]
    fn note_relationship_commands_resolve_alias_title_and_slug() {
        let alpha_content = "See [[Beta Note]].";
        let delta_content = "Reference [[Beta Note]].";
        let original = set_notes(vec![
            Note {
                title: "Alpha".into(),
                path: PathBuf::new(),
                content: alpha_content.into(),
                tags: Vec::new(),
                links: extract_links(alpha_content),
                slug: "alpha".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Beta Note".into(),
                path: PathBuf::new(),
                content: "Backlink target.".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "beta-note".into(),
                alias: Some("Second".into()),
                aliases: vec!["Second".into()],
                entity_refs: Vec::new(),
            },
            Note {
                title: "Delta".into(),
                path: PathBuf::new(),
                content: delta_content.into(),
                tags: Vec::new(),
                links: extract_links(delta_content),
                slug: "delta".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);

        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: true,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let links = plugin.search("note links alpha");
        assert_eq!(links.len(), 1);
        assert!(links[0].label.contains("[outgoing link]"));
        assert_eq!(links[0].action, "note:open:beta-note");

        let backlinks = plugin.search("note backlinks Second");
        let backlink_actions: Vec<&str> = backlinks.iter().map(|a| a.action.as_str()).collect();
        assert_eq!(backlink_actions, vec!["note:open:alpha", "note:open:delta"]);
        assert!(backlinks.iter().all(|a| a.label.contains("[backlink]")));

        let mentions = plugin.search("note mentions Beta Note");
        assert!(mentions.iter().all(|a| a.label.contains("[mention]")));
        assert!(mentions.iter().any(|a| a.action == "note:open:alpha"));

        restore_cache(original);
    }

    #[test]
    fn note_backlinks_command_respects_disabled_setting() {
        let original = set_notes(vec![Note {
            title: "Target".into(),
            path: PathBuf::new(),
            content: String::new(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "target".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        }]);
        let plugin = NotePlugin {
            matcher: SkimMatcherV2::default(),
            data: CACHE.clone(),
            templates: TEMPLATE_CACHE.clone(),
            external_open: NoteExternalOpen::Wezterm,
            backlinks_enabled: false,
            aliases_enabled: true,
            templates_enabled: true,
            watcher: None,
        };

        let backlinks = plugin.search("note backlinks target");
        assert_eq!(backlinks.len(), 1);
        assert_eq!(
            backlinks[0].label,
            "Note backlinks are disabled in settings"
        );

        restore_cache(original);
    }

    #[test]
    fn resolve_target_handles_duplicate_titles_with_slug_or_path() {
        let original = set_notes(vec![
            Note {
                title: "Roadmap".into(),
                path: PathBuf::from("/tmp/alpha-roadmap.md"),
                content: String::new(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "roadmap-alpha".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Roadmap".into(),
                path: PathBuf::from("/tmp/team/beta-roadmap.md"),
                content: String::new(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "roadmap-beta".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Beta Roadmap".into(),
                path: PathBuf::from("/tmp/alt/beta-roadmap.md"),
                content: String::new(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "beta-roadmap-copy".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);

        assert!(matches!(
            resolve_note_query("Roadmap"),
            NoteTarget::Ambiguous(_)
        ));
        assert_eq!(
            resolve_note_query("roadmap-beta"),
            NoteTarget::Resolved("roadmap-beta".into())
        );
        assert_eq!(
            resolve_note_query("slug:roadmap-beta"),
            NoteTarget::Resolved("roadmap-beta".into())
        );
        assert_eq!(
            resolve_note_query("path:team/beta-roadmap.md"),
            NoteTarget::Resolved("roadmap-beta".into())
        );
        assert!(matches!(
            resolve_note_query("path:beta-roadmap.md"),
            NoteTarget::Ambiguous(slugs)
                if slugs == vec!["beta-roadmap-copy".to_string(), "roadmap-beta".to_string()]
        ));

        restore_cache(original);
    }

    #[test]
    fn backlinks_index_uses_resolved_title_links() {
        let original = set_notes(vec![
            Note {
                title: "Main".into(),
                path: PathBuf::new(),
                content: "Link to [[Target]].".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "main".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Target".into(),
                path: PathBuf::new(),
                content: "target".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "target".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ]);

        let backlinks = note_backlinks("target");
        assert_eq!(backlinks.len(), 1);
        assert_eq!(backlinks[0].slug, "main");

        restore_cache(original);
    }

    #[test]
    fn save_existing_note_succeeds_without_overwrite() {
        use std::fs;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let prev = std::env::var("ML_NOTES_DIR").ok();
        unsafe { std::env::set_var("ML_NOTES_DIR", dir.path()) };

        let path = dir.path().join("alpha.md");
        fs::write(&path, "# Alpha\n\nold").unwrap();
        refresh_cache().unwrap();

        let mut note = Note {
            title: "Alpha".into(),
            path: path.clone(),
            content: "# Alpha\n\nupdated".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "alpha".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        };

        let saved = save_note(&mut note, false).unwrap();
        assert!(saved);
        assert_eq!(fs::read_to_string(path).unwrap(), "# Alpha\n\nupdated");

        if let Some(p) = prev {
            unsafe { std::env::set_var("ML_NOTES_DIR", p) };
        } else {
            unsafe { std::env::remove_var("ML_NOTES_DIR") };
        }
    }

    #[test]
    fn save_as_new_generates_unique_slug_from_cache() {
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let prev = std::env::var("ML_NOTES_DIR").ok();
        unsafe { std::env::set_var("ML_NOTES_DIR", dir.path()) };

        std::fs::write(dir.path().join("alpha.md"), "# Alpha\n\nbody").unwrap();
        refresh_cache().unwrap();

        let mut note = Note {
            title: "Alpha".into(),
            path: PathBuf::new(),
            content: "Body".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: String::new(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        };

        let saved = save_note(&mut note, false).unwrap();
        assert!(saved);
        assert_eq!(note.slug, "alpha-1");
        assert!(dir.path().join("alpha-1.md").exists());

        if let Some(p) = prev {
            unsafe { std::env::set_var("ML_NOTES_DIR", p) };
        } else {
            unsafe { std::env::remove_var("ML_NOTES_DIR") };
        }
    }

    #[test]
    fn checked_quick_note_add_and_stale_edit_preserve_disk_bytes() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let existing = dir.path().join("alpha.md");
        std::fs::write(&existing, b"# Alpha\n\noriginal").unwrap();
        let original = load_notes().unwrap().remove(0);
        let created = match write_quick_note_if(QuickNoteDraft::New("Alpha\nbody"), || true).unwrap() {
            QuickNoteWrite::Published(note) | QuickNoteWrite::Committed { note, .. } => note,
        };
        assert_ne!(created.path, existing);
        assert_eq!(std::fs::read(&existing).unwrap(), b"# Alpha\n\noriginal");
        assert_eq!(std::fs::read(&created.path).unwrap(), b"# Alpha\n\nAlpha\nbody");
        std::fs::write(&existing, b"# Alpha\n\nexternal").unwrap();
        assert!(write_quick_note_if(QuickNoteDraft::Edit { original: &original, content: "changed" }, || true).is_err());
        assert_eq!(std::fs::read(&existing).unwrap(), b"# Alpha\n\nexternal");
    }

    #[test]
    fn checked_quick_note_preserves_metadata_bytes_and_late_guards() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let source = "# Title\r\n  Aliases: alternate\r\nbody\r\n";
        let calls = std::cell::Cell::new(0);
        let collision = dir.path().join("title.md");
        let result = write_quick_note_if(QuickNoteDraft::New(source), || {
            let next = calls.get() + 1;
            calls.set(next);
            if next == 2 { std::fs::write(&collision, b"# Competing note\n\nforeign").unwrap(); }
            true
        }).unwrap();
        let note = match result {
            QuickNoteWrite::Published(note) | QuickNoteWrite::Committed { note, .. } => note,
        };
        assert_ne!(note.path, collision);
        assert_eq!(std::fs::read(&collision).unwrap(), b"# Competing note\n\nforeign");
        assert_eq!(std::fs::read(&note.path).unwrap(), source.as_bytes());
        let cached = CACHE.lock().unwrap();
        assert!(cached.notes.iter().any(|candidate| candidate.path == collision));
        assert!(cached.notes.iter().any(|candidate| candidate.path == note.path));
        drop(cached);
        let calls = std::cell::Cell::new(0);
        assert!(write_quick_note_if(QuickNoteDraft::Edit { original: &note, content: "changed" }, || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        }).is_err());
        assert!(calls.get() >= 2);
        assert_eq!(std::fs::read(&note.path).unwrap(), source.as_bytes());
    }

    #[test]
    fn checked_full_editor_uses_exact_identity_and_stock_title_rule() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let path = dir.path().join("alpha.md");
        std::fs::write(&path, "# Alpha\nAlias: old\nbody").unwrap();
        let original = read_note_exact_if("alpha", Some(&path), || true).unwrap().unwrap();
        assert!(read_note_exact_if("old", None, || true).unwrap().is_none());
        assert!(read_note_exact_if("alpha", Some(&dir.path().join("other.md")), || true).unwrap().is_none());
        let saved = match write_quick_note_if(QuickNoteDraft::Editor { original: &original, content: "plain body" }, || true).unwrap() {
            QuickNoteWrite::Published(note) | QuickNoteWrite::Committed { note, .. } => note,
        };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Alpha\nAlias: old\n\nplain body");
        assert_eq!(saved.alias.as_deref(), Some("old"));
        assert!(write_quick_note_if(QuickNoteDraft::Editor { original: &original, content: "later" }, || true).is_err());
    }

    #[test]
    fn checked_full_editor_alias_edit_persists_the_new_primary_and_preserves_legacy_bytes() {
        use crate::notes_markdown::alias_metadata::{
            add_alias_metadata, remove_alias_metadata, rename_alias_metadata,
        };

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let path = dir.path().join("parity-anchor.md");
        let source = "# Parity Anchor\nAlias: Cedar Alias\nAliases: Cedar Alias, Café Renamed, MUX witness\n\nBody";
        let expected = "# Parity Anchor\nAlias: Café Renamed\nAliases: Café Renamed, MUX witness, Cedar Jump Witness\n\nBody";
        let legacy = "# Parity Anchor\nAlias: Cedar Alias\n\nBody\n";
        for (before, edited, after) in [
            (source, rename_alias_metadata(source, "Cedar Alias", "Cedar Jump Witness"), expected),
            (legacy, add_alias_metadata(legacy, "CEDAR ALIAS"), legacy),
            (legacy, remove_alias_metadata(legacy, "Cedar Alias"), "# Parity Anchor\n\nBody\n"),
        ] {
            std::fs::write(&path, before).unwrap();
            let mut original = read_note_exact_if("parity-anchor", Some(&path), || true).unwrap().unwrap();
            sync_edited_aliases(&mut original, &edited);
            assert_eq!(original.content, before);
            let written = write_quick_note_if(
                QuickNoteDraft::Editor { original: &original, content: &edited }, || true,
            ).unwrap();
            let saved = match written {
                QuickNoteWrite::Published(note) | QuickNoteWrite::Committed { note, .. } => note,
            };
            assert_eq!(std::fs::read_to_string(&path).unwrap(), after);
            assert_eq!(saved.aliases, extract_aliases(after));
            assert_eq!(saved.alias, extract_alias(after));
        }
    }

    #[test]
    fn prepared_note_uses_stock_heading_aliases_and_frozen_template_variables() {
        let now = chrono::FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2026, 6, 24, 7, 8, 9)
            .unwrap();
        let prepared = prepare_new_note(
            "2026-06-24",
            Some("# {{title}}\nAlias: first\nAliases: second, FIRST\n\n{{date}} {{datetime}} {{time}}"),
            now,
        );
        assert_eq!(prepared.slug(), "2026-06-24");
        let draft = prepared.draft();
        assert_eq!(draft.title, "2026 06 24");
        assert_eq!(draft.content, "# 2026 06 24\nAlias: first\nAliases: second, FIRST\n\n2026-06-24 2026-06-24 07:08:09 07:08:09");
        assert_eq!(draft.alias.as_deref(), Some("first"));
        assert_eq!(draft.aliases, vec!["first".to_owned(), "second".to_owned()]);
        assert!(draft.path.as_os_str().is_empty() && draft.slug.is_empty());

        let no_heading = prepare_new_note("daily-note", Some("Body {{year}}"), now);
        assert_eq!(no_heading.draft().content, "# daily note\n\nBody 2026");
        let plain = prepare_new_note("daily-note", None, now);
        assert_eq!(plain.draft().content, "# daily note\n\n");
    }

    #[test]
    fn prepared_note_resolves_existing_before_frozen_draft_without_writing() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let prepared = prepare_new_note("daily-note", Some("# Custom\n\n{{time}}"), chrono::Local::now());
        let draft = match resolve_prepared_new_note_if(&prepared, || true).unwrap() {
            CheckedNewNote::Draft(note) => note,
            CheckedNewNote::Existing(_) => panic!("expected a draft"),
        };
        assert_eq!(&draft, prepared.draft());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        std::fs::write(dir.path().join("other.md"), "# Other\nAlias: daily-note\n\nbody").unwrap();
        let existing = match resolve_prepared_new_note_if(&prepared, || true).unwrap() {
            CheckedNewNote::Existing(note) => note,
            CheckedNewNote::Draft(_) => panic!("expected existing note"),
        };
        assert_eq!(existing.slug, "other");
        std::fs::write(dir.path().join("daily-note.md"), "# Daily note\n\nbody").unwrap();
        assert!(resolve_prepared_new_note_if(&prepared, || true).is_err());
        assert!(resolve_prepared_new_note_if(&prepared, || false).is_err());
    }

    #[test]
    fn checked_plain_new_resolves_existing_primary_alias_or_pathless_draft() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let draft = match resolve_plain_new_note_if("fresh-note", || true).unwrap() {
            CheckedNewNote::Draft(note) => note,
            CheckedNewNote::Existing(_) => panic!("expected a draft"),
        };
        assert_eq!(draft.title, "fresh note");
        assert_eq!(draft.content, "# fresh note\n\n");
        assert!(draft.path.as_os_str().is_empty() && draft.slug.is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        std::fs::write(dir.path().join("alpha.md"), "# Alpha\nAlias: alternate\n\nbody").unwrap();
        for slug in ["alpha", "alternate"] {
            let note = match resolve_plain_new_note_if(slug, || true).unwrap() {
                CheckedNewNote::Existing(note) => note,
                CheckedNewNote::Draft(_) => panic!("expected existing note"),
            };
            assert_eq!(note.slug, "alpha");
        }
        std::fs::write(dir.path().join("alternate.md"), "# Other\n\nbody").unwrap();
        assert!(resolve_plain_new_note_if("alternate", || true).is_err());
        assert!(resolve_plain_new_note_if("fresh-note", || false).is_err());
        assert!(resolve_plain_new_note_if("../outside", || true).is_err());
    }

    #[test]
    #[cfg(windows)]
    fn editor_first_save_reviews_case_collision_and_never_overwrites_a_changed_target() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let draft = prepare_new_note("fresh", None, Local::now()).into_draft();
        let content = "# Alpha\n\nmy draft";
        let target = dir.path().join("alpha.MD");
        std::fs::write(&target, b"another note").unwrap();
        let save = |choice| write_editor_first_note_if(&draft, content, choice, || true, |_, _| Ok(()));
        let review = || match save(EditorSaveChoice::Ask).unwrap() {
            EditorFirstSave::Conflict(review) => review,
            _ => panic!("occupied unindexed name must be reviewed"),
        };
        let first = review();
        assert_eq!(std::fs::read(&target).unwrap(), b"another note");
        assert!(write_editor_first_note_if(
            &draft, "different draft", EditorSaveChoice::Overwrite(first.clone()), || true, |_, _| Ok(())
        ).is_err());
        std::fs::write(&target, b"changed in place").unwrap();
        assert!(save(EditorSaveChoice::Overwrite(first)).is_err_and(|error| error.is::<RefreshNoteConflict>()));
        let other = review();
        std::fs::rename(&target, dir.path().join("old-file")).unwrap();
        std::fs::write(&target, b"changed in place").unwrap();
        assert!(save(EditorSaveChoice::Overwrite(other)).is_err_and(|error| error.is::<RefreshNoteConflict>()));
        assert_eq!(std::fs::read(&target).unwrap(), b"changed in place");
        let separate = review();
        let EditorFirstSave::Written(QuickNoteWrite::Published(saved)) =
            save(EditorSaveChoice::SaveAsNew(separate)).unwrap() else { panic!("expected separate note") };
        assert_eq!(saved.slug, "alpha-1");
        assert_eq!(std::fs::read_to_string(&saved.path).unwrap(), content);
        assert_eq!(std::fs::read(&target).unwrap(), b"changed in place");
    }

    #[test]
    fn editor_first_save_as_new_reuses_vacated_slug_and_retries_late_occupants() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        for late_occupant in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let notes = dir.path().join("notes");
            let _env = NotesDirEnvGuard::set(&notes);
            let draft = prepare_new_note("fresh", None, Local::now()).into_draft();
            let content = "# Alpha\n\nmy draft";
            let target = notes.join("alpha.md");
            // Create the original conflict after the inventory scan so this
            // exercises the actual no-clobber path on any filesystem.
            let EditorFirstSave::Conflict(review) = write_editor_first_note_if(
                &draft, content, EditorSaveChoice::Ask, || true, |_, path| {
                    std::fs::write(path, b"reviewed")?;
                    Ok(())
                },
            ).unwrap() else { panic!("expected conflict") };
            let moved = dir.path().join("reviewed.md");
            std::fs::rename(&target, &moved).unwrap();
            let mut reserved = Vec::new();
            let EditorFirstSave::Written(QuickNoteWrite::Published(saved)) = write_editor_first_note_if(
                &draft, content, EditorSaveChoice::SaveAsNew(review), || true, |slug, path| {
                    reserved.push(slug.to_owned());
                    if late_occupant && path == target {
                        std::fs::write(path, b"new occupant")?;
                    }
                    Ok(())
                },
            ).unwrap() else { panic!("expected published note") };
            assert_eq!(std::fs::read(&moved).unwrap(), b"reviewed");
            assert_eq!(std::fs::read(&saved.path).unwrap(), content.as_bytes());
            if late_occupant {
                assert_eq!(reserved, ["alpha", "alpha-1"]);
                assert_eq!(saved.slug, "alpha-1");
                assert_eq!(std::fs::read(&target).unwrap(), b"new occupant");
            } else {
                assert_eq!(reserved, ["alpha"]);
                assert_eq!(saved.slug, "alpha");
                assert_eq!(saved.path, target);
            }
        }
    }

    #[test]
    fn editor_first_save_as_new_retries_only_an_occupied_editor_destination() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let draft = prepare_new_note("fresh", None, Local::now()).into_draft();
        let content = "# Alpha\n\nmy draft";
        let target = dir.path().join("alpha.md");
        let EditorFirstSave::Conflict(review) = write_editor_first_note_if(
            &draft, content, EditorSaveChoice::Ask, || true, |_, path| {
                std::fs::write(path, b"reviewed")?;
                Ok(())
            },
        ).unwrap() else { panic!("expected conflict") };
        std::fs::remove_file(&target).unwrap();
        let failed = write_editor_first_note_if(
            &draft, content, EditorSaveChoice::SaveAsNew(review.clone()), || true, |slug, _| {
                assert_eq!(slug, "alpha");
                anyhow::bail!("draft ownership lost")
            },
        );
        assert!(failed.is_err_and(|error| error.to_string() == "draft ownership lost"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        let mut reserved = Vec::new();
        let EditorFirstSave::Written(QuickNoteWrite::Published(saved)) = write_editor_first_note_if(
            &draft, content, EditorSaveChoice::SaveAsNew(review), || true, |slug, _| {
                reserved.push(slug.to_owned());
                anyhow::ensure!(slug != "alpha", EditorDestinationOccupied(slug.to_owned()));
                Ok(())
            },
        ).unwrap() else { panic!("expected published note") };
        assert_eq!(reserved, ["alpha", "alpha-1"]);
        assert!(!target.exists());
        assert_eq!(saved.slug, "alpha-1");
        assert_eq!(std::fs::read(&saved.path).unwrap(), content.as_bytes());
    }

    #[test]
    #[cfg(windows)]
    fn editor_first_save_outside_publication_preserves_both_occupants() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let draft = prepare_new_note("fresh", None, Local::now()).into_draft();
        let target = dir.path().join("alpha.MD");
        std::fs::write(&target, b"reviewed").unwrap();
        let EditorFirstSave::Conflict(receipt) = write_editor_first_note_if(
            &draft, "# Alpha\n\nnew", EditorSaveChoice::Ask, || true, |_, _| Ok(())
        ).unwrap() else { panic!("expected conflict") };
        let current = std::cell::Cell::new(true);
        let failed = editor_save::replace_reviewed(&receipt, &|| current.get(), || current.set(false));
        assert!(failed.is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"reviewed");
        let error = editor_save::replace_reviewed(&receipt, &|| true, || {
            std::fs::write(&target, b"outside save").unwrap();
        }).unwrap_err();
        assert_eq!(std::fs::read(&target).unwrap(), b"outside save");
        let backup = dir.path().join("alpha.MD.note-backup");
        assert_eq!(std::fs::read(&backup).unwrap(), b"reviewed");
        assert!(error.is::<RefreshNoteConflict>());
        assert!(format!("{error:#}").contains(&backup.display().to_string()));
        let EditorFirstSave::Conflict(next) = write_editor_first_note_if(
            &draft, "# Alpha\n\nnew", EditorSaveChoice::Ask, || true, |_, _| Ok(())
        ).unwrap() else { panic!("expected fresh conflict") };
        assert!(editor_save::replace_reviewed(&next, &|| true, || panic!("must not displace")).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"outside save");
        assert_eq!(std::fs::read(&backup).unwrap(), b"reviewed");
    }

    #[test]
    #[cfg(windows)]
    fn editor_first_save_confirmed_and_configured_overwrite_publish_the_actual_candidate() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        for always in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let _env = NotesDirEnvGuard::set(dir.path());
            let draft = prepare_new_note("fresh", None, Local::now()).into_draft();
            let content = "# Alpha\n\nmy draft";
            let target = dir.path().join("alpha.MD");
            std::fs::write(&target, b"other").unwrap();
            let save = |choice| write_editor_first_note_if(&draft, content, choice, || true, |slug, path| {
                assert_eq!(slug, "alpha");
                assert_eq!(path, dir.path().join("alpha.md"));
                Ok(())
            });
            let choice = if always {
                EditorSaveChoice::AlwaysOverwrite
            } else {
                let EditorFirstSave::Conflict(receipt) = save(EditorSaveChoice::Ask).unwrap()
                    else { panic!("expected review") };
                EditorSaveChoice::Overwrite(receipt)
            };
            let EditorFirstSave::Written(QuickNoteWrite::Published(saved)) = save(choice).unwrap()
                else { panic!("expected published overwrite") };
            assert_eq!(saved.path, dir.path().join("alpha.md"));
            assert_eq!(std::fs::read_to_string(&saved.path).unwrap(), content);
            assert!(CACHE.lock().unwrap().notes.contains(&saved));
            let EditorFirstSave::Written(QuickNoteWrite::Published(duplicate)) =
                write_editor_first_note_if(&draft, content, EditorSaveChoice::Ask, || true, |_, _| Ok(())).unwrap()
                else { panic!("indexed duplicates should receive a suffix") };
            assert_eq!(duplicate.slug, "alpha-1");
        }
    }

    #[test]
    fn checked_plain_new_first_save_handles_late_collision_and_promotes_identity() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let draft = match resolve_plain_new_note_if("initial", || true).unwrap() {
            CheckedNewNote::Draft(note) => note,
            CheckedNewNote::Existing(_) => panic!("expected a draft"),
        };
        let source = "# Renamed\r\n\r\nfull body\r\n";
        let collision = dir.path().join("renamed.md");
        let calls = std::cell::Cell::new(0);
        let saved = match write_plain_new_note_if(&draft, source, || {
            let next = calls.get() + 1; calls.set(next);
            if next == 2 { std::fs::write(&collision, b"# Competing note\n\nindependent").unwrap(); }
            true
        }).unwrap() {
            QuickNoteWrite::Published(note) | QuickNoteWrite::Committed { note, .. } => note,
        };
        assert_eq!(std::fs::read(&collision).unwrap(), b"# Competing note\n\nindependent");
        assert_eq!(saved.slug, "renamed-1");
        assert_eq!(saved.title, "Renamed");
        assert_eq!(std::fs::read(&saved.path).unwrap(), source.as_bytes());
        let cached = CACHE.lock().unwrap();
        assert!(cached.notes.iter().any(|note| note.path == collision));
        assert!(cached.notes.iter().any(|note| note.path == saved.path));
        drop(cached);
        assert!(write_plain_new_note_if(&saved, "again", || true).is_err());
        let updated = match write_quick_note_if(QuickNoteDraft::Editor { original: &saved, content: "# Renamed\n\nupdated" }, || true).unwrap() {
            QuickNoteWrite::Published(note) | QuickNoteWrite::Committed { note, .. } => note,
        };
        assert_eq!(updated.path, saved.path);
        assert_eq!(std::fs::read(&updated.path).unwrap(), b"# Renamed\n\nupdated");
    }

    #[test]
    fn link_new_reuses_uncached_existing_name_and_skips_its_own_note() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let path = dir.path().join("already-created.md");
        let content = "# Café Plan\n\nOther writer's content";
        std::fs::write(&path, content).unwrap();
        assert!(matches!(resolve_note_query("Café Plan"), NoteTarget::Broken));

        let prepare = |target: &str| Ok(format!("[[{target}]]"));
        assert_eq!(
            resolve_or_create_named_note_link_if("  Café Plan  ", "source", || true, prepare).unwrap(),
            Some("[[Café Plan]]".into())
        );
        assert_eq!(
            resolve_or_create_named_note_link_if("Café Plan", "already-created", || true, prepare).unwrap(),
            None
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), content);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn link_new_keeps_first_live_cached_match_for_ambiguous_titles() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        for slug in ["left", "right"] {
            std::fs::write(dir.path().join(format!("{slug}.md")), "# Shared name").unwrap();
        }
        let mut cached = load_notes().unwrap();
        cached.reverse();
        let expected = cached[0].slug.clone();
        let mut stale = cached[0].clone();
        stale.slug = "deleted".into();
        cached.insert(0, stale);
        let _cache = publish_note_cache_for_test(cached);
        assert!(matches!(
            resolve_note_query("Shared name"),
            NoteTarget::Ambiguous(slugs) if slugs.first().is_some_and(|slug| slug == "deleted")
        ));
        assert_eq!(
            resolve_or_create_named_note_link_if("Shared name", "source", || true, |slug| Ok(slug.to_owned())).unwrap(),
            Some(expected)
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn link_new_publishes_reserved_unicode_name_only_while_source_is_current() {
        use std::cell::Cell;

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let name = "Café Plan";
        let expected = slugify(name);
        let preparations = Cell::new(0);
        let result = resolve_or_create_named_note_link_if(
            name,
            "source",
            || preparations.get() < 2,
            |_| {
                preparations.set(preparations.get() + 1);
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(preparations.get(), 2);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        let target = resolve_or_create_named_note_link_if(name, "source", || true, |slug| Ok(slug.to_owned())).unwrap();
        assert_eq!(target.as_deref(), Some(expected.as_str()));
        let notes = load_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, name);
        assert_eq!(notes[0].slug, expected);
    }

    #[test]
    fn checked_plain_new_reserves_the_actual_unique_path_before_publication() {
        use std::cell::{Cell, RefCell};

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let draft = match resolve_plain_new_note_if("initial", || true).unwrap() {
            CheckedNewNote::Draft(note) => note,
            CheckedNewNote::Existing(_) => panic!("expected a draft"),
        };
        let collision = dir.path().join("renamed.md");
        let checks = Cell::new(0);
        let reservations = RefCell::new(Vec::<(String, PathBuf, bool)>::new());
        let saved = match write_plain_new_note_if_with_reservation(
            &draft,
            "# Renamed\n\ncontent",
            || {
                let next = checks.get() + 1;
                checks.set(next);
                if next == 2 {
                    std::fs::write(&collision, b"# Competing note\n\noriginal").unwrap();
                }
                true
            },
            |slug, path| {
                reservations
                    .borrow_mut()
                    .push((slug.to_owned(), path.to_owned(), path.exists()));
                Ok(())
            },
        )
        .unwrap()
        {
            QuickNoteWrite::Published(note) | QuickNoteWrite::Committed { note, .. } => note,
        };

        let reservations = reservations.into_inner();
        assert_eq!(reservations.len(), 2);
        assert_eq!(reservations[0], ("renamed".into(), collision.clone(), true));
        assert_eq!(reservations[1], (saved.slug.clone(), saved.path.clone(), false));
        assert_eq!(saved.slug, "renamed-1");
        assert!(saved.path.exists());
        assert_eq!(std::fs::read(&collision).unwrap(), b"# Competing note\n\noriginal");
    }

    #[test]
    fn checked_plain_new_reservation_rejection_leaves_retargeted_slug_unpublished() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let draft = match resolve_plain_new_note_if("alpha", || true).unwrap() {
            CheckedNewNote::Draft(note) => note,
            CheckedNewNote::Existing(_) => panic!("expected an Alpha draft"),
        };

        let beta_path = dir.path().join("beta.md");
        let result = write_plain_new_note_if_with_reservation(
            &draft,
            "# Beta\n\nretitled Alpha draft",
            || true,
            |slug, path| {
                assert_eq!(slug, "beta");
                assert_eq!(path, beta_path.as_path());
                anyhow::bail!("Beta is still owned by an open editor")
            },
        );

        assert!(result.is_err());
        assert!(!beta_path.exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn checked_plain_new_committed_cache_failure_keeps_promotable_identity() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let _cache = publish_note_cache_for_test(Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let draft = match resolve_plain_new_note_if("initial", || true).unwrap() {
            CheckedNewNote::Draft(note) => note,
            CheckedNewNote::Existing(_) => panic!("expected a draft"),
        };
        let saved = match write_plain_new_note_with_publish(&draft, "plain body", || true, |_| Err(anyhow::anyhow!("cache unavailable"))).unwrap() {
            QuickNoteWrite::Committed { note, cache_error } => { assert!(cache_error.to_string().contains("cache unavailable")); note },
            QuickNoteWrite::Published(_) => panic!("expected committed receipt"),
        };
        assert_eq!(saved.slug, "initial");
        assert_eq!(std::fs::read(&saved.path).unwrap(), b"# initial\n\nplain body");
        let promoted = match write_quick_note_if(QuickNoteDraft::Editor { original: &saved, content: "# initial\n\nnext" }, || true).unwrap() {
            QuickNoteWrite::Published(note) | QuickNoteWrite::Committed { note, .. } => note,
        };
        assert_eq!(promoted.path, saved.path);
        assert!(!dir.path().join("initial-1.md").exists());
    }

    #[test]
    fn checked_plain_new_denies_revoked_save_and_unreadable_store() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let draft = match resolve_plain_new_note_if("untouched", || true).unwrap() {
            CheckedNewNote::Draft(note) => note,
            CheckedNewNote::Existing(_) => panic!("expected a draft"),
        };
        let calls = std::cell::Cell::new(0);
        assert!(write_plain_new_note_if(&draft, &draft.content, || { calls.set(calls.get() + 1); calls.get() == 1 }).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let invalid = dir.path().join("not-directory");
        std::fs::write(&invalid, b"original").unwrap();
        let _bad_env = NotesDirEnvGuard::set(&invalid);
        assert!(resolve_plain_new_note_if("new-note", || true).is_err());
        assert_eq!(std::fs::read(&invalid).unwrap(), b"original");
    }

    #[test]
    fn save_note_renames_slug_and_path() {
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let prev = std::env::var("ML_NOTES_DIR").ok();
        unsafe { std::env::set_var("ML_NOTES_DIR", dir.path()) };

        let old_path = dir.path().join("alpha.md");
        std::fs::write(&old_path, "# Alpha\n\nbody").unwrap();
        refresh_cache().unwrap();
        let version_before_save = note_version();

        let mut note = Note {
            title: "Alpha renamed".into(),
            path: old_path.clone(),
            content: "Body".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "alpha-renamed".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        };

        let saved = save_note(&mut note, false).unwrap();
        assert!(saved);
        assert_eq!(note_version(), version_before_save + 1);
        assert!(!old_path.exists());
        assert_eq!(note.path, dir.path().join("alpha-renamed.md"));
        assert!(note.path.exists());

        if let Some(p) = prev {
            unsafe { std::env::set_var("ML_NOTES_DIR", p) };
        } else {
            unsafe { std::env::remove_var("ML_NOTES_DIR") };
        }
    }

    #[test]
    fn save_note_failed_atomic_write_preserves_existing_note_without_backup() {
        use std::fs;
        use tempfile::tempdir;

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempdir().unwrap();
        let prev = std::env::var("ML_NOTES_DIR").ok();
        unsafe { std::env::set_var("ML_NOTES_DIR", dir.path()) };

        let path = dir.path().join("alpha.md");
        fs::write(&path, "# Alpha\n\noriginal").unwrap();
        refresh_cache().unwrap();
        let version_before_save = note_version();
        set_note_save_hook(|_path, _bytes| anyhow::bail!("deterministic save failure"));

        let mut note = Note {
            title: "Alpha".into(),
            path: path.clone(),
            content: "# Alpha\n\nupdated".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "alpha".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        };
        let draft_before_save = note.clone();
        let cache_before_save = note_cache_snapshot();

        let result = save_note(&mut note, true);
        clear_note_save_hook();

        assert!(result.is_err());
        assert_eq!(note, draft_before_save);
        assert_eq!(note_cache_snapshot(), cache_before_save);
        assert_eq!(note_version(), version_before_save);
        assert_eq!(fs::read_to_string(&path).unwrap(), "# Alpha\n\noriginal");
        assert_no_bak_files(dir.path());

        if let Some(p) = prev {
            unsafe { std::env::set_var("ML_NOTES_DIR", p) };
        } else {
            unsafe { std::env::remove_var("ML_NOTES_DIR") };
        }
    }

    #[test]
    fn save_note_rename_keeps_old_file_when_new_atomic_write_fails() {
        use std::fs;
        use tempfile::tempdir;

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempdir().unwrap();
        let prev = std::env::var("ML_NOTES_DIR").ok();
        unsafe { std::env::set_var("ML_NOTES_DIR", dir.path()) };

        let old_path = dir.path().join("alpha.md");
        let new_path = dir.path().join("alpha-renamed.md");
        fs::write(&old_path, "# Alpha\n\noriginal").unwrap();
        refresh_cache().unwrap();
        let version_before_save = note_version();
        set_note_save_hook(|_path, _bytes| anyhow::bail!("deterministic save failure"));

        let mut note = Note {
            title: "Alpha renamed".into(),
            path: old_path.clone(),
            content: "# Alpha renamed\n\nupdated".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "alpha-renamed".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        };

        let result = save_note(&mut note, true);
        clear_note_save_hook();

        assert!(result.is_err());
        assert_eq!(note.path, old_path);
        assert_eq!(
            fs::read_to_string(&old_path).unwrap(),
            "# Alpha\n\noriginal"
        );
        assert_eq!(note_version(), version_before_save);
        assert!(!new_path.exists());
        assert_no_bak_files(dir.path());

        if let Some(p) = prev {
            unsafe { std::env::set_var("ML_NOTES_DIR", p) };
        } else {
            unsafe { std::env::remove_var("ML_NOTES_DIR") };
        }
    }

    #[test]
    fn save_note_rename_delete_failure_restores_overwritten_destination_and_cache() {
        use std::fs;
        use tempfile::tempdir;

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());

        let old_path = dir.path().join("alpha.md");
        let destination_path = dir.path().join("beta.md");
        fs::write(&old_path, "# Alpha\n\noriginal alpha").unwrap();
        fs::write(&destination_path, "# Beta\n\noriginal beta").unwrap();
        refresh_cache().unwrap();
        let version_before_save = note_version();
        let cache_before_save = note_cache_snapshot();
        set_note_remove_hook(|_path| anyhow::bail!("deterministic remove failure"));

        let mut note = Note {
            title: "Beta replacement".into(),
            path: old_path.clone(),
            content: "# Beta replacement\n\nupdated".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "beta".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        };
        let draft_before_save = note.clone();

        let result = save_note(&mut note, true);
        clear_note_remove_hook();

        assert!(result.is_err());
        assert_eq!(note, draft_before_save);
        assert_eq!(note_cache_snapshot(), cache_before_save);
        assert_eq!(note_version(), version_before_save);
        assert_eq!(
            fs::read_to_string(old_path).unwrap(),
            "# Alpha\n\noriginal alpha"
        );
        assert_eq!(
            fs::read_to_string(destination_path).unwrap(),
            "# Beta\n\noriginal beta"
        );
        assert_no_bak_files(dir.path());
    }

    #[test]
    fn save_notes_failed_write_rolls_back_the_whole_note_set() {
        use std::fs;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tempfile::tempdir;

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempdir().unwrap();
        let prev = std::env::var("ML_NOTES_DIR").ok();
        unsafe { std::env::set_var("ML_NOTES_DIR", dir.path()) };

        let stale_path = dir.path().join("stale.md");
        fs::write(&stale_path, "# Stale\n\nkeep me").unwrap();
        refresh_cache().unwrap();
        let version_before_save = note_version();
        let cache_before_save = note_cache_snapshot();
        let writes = Arc::new(AtomicUsize::new(0));
        let hook_writes = writes.clone();
        set_note_save_hook(move |path, bytes| {
            let write_number = hook_writes.fetch_add(1, Ordering::SeqCst);
            if write_number == 0 {
                crate::common::atomic_file::save_atomic(path, bytes)
            } else {
                anyhow::bail!("deterministic save failure")
            }
        });

        let notes = vec![
            Note {
                title: "Alpha".into(),
                path: PathBuf::new(),
                content: "# Alpha\n\nnew".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "alpha".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
            Note {
                title: "Beta".into(),
                path: PathBuf::new(),
                content: "# Beta\n\nnew".into(),
                tags: Vec::new(),
                links: Vec::new(),
                slug: "beta".into(),
                alias: None,
                aliases: Vec::new(),
                entity_refs: Vec::new(),
            },
        ];

        let result = save_notes(&notes);
        clear_note_save_hook();

        assert!(result.is_err());
        assert_eq!(writes.load(Ordering::SeqCst), 2);
        assert_eq!(
            fs::read_to_string(&stale_path).unwrap(),
            "# Stale\n\nkeep me"
        );
        assert!(!dir.path().join("alpha.md").exists());
        assert!(!dir.path().join("beta.md").exists());
        assert_eq!(note_cache_snapshot(), cache_before_save);
        assert_eq!(note_version(), version_before_save);
        assert_no_bak_files(dir.path());

        if let Some(p) = prev {
            unsafe { std::env::set_var("ML_NOTES_DIR", p) };
        } else {
            unsafe { std::env::remove_var("ML_NOTES_DIR") };
        }
    }

    #[test]
    fn committed_single_note_save_does_not_depend_on_a_post_commit_reload() {
        use std::fs;
        use tempfile::tempdir;

        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let path = dir.path().join("alpha.md");
        let other_path = dir.path().join("beta.md");
        fs::write(&path, "# Alpha\n\noriginal").unwrap();
        fs::write(&other_path, "# Beta\n\nkeep cached").unwrap();
        refresh_cache().unwrap();
        let version_before_save = note_version();

        let hook_other_path = other_path.clone();
        set_note_save_hook(move |path, bytes| {
            crate::common::atomic_file::save_atomic(path, bytes)?;
            fs::write(&hook_other_path, [0xff, 0xfe])?;
            Ok(())
        });

        let saved = save_note_content("alpha", "# Alpha\n\nupdated");
        clear_note_save_hook();

        let saved = saved.unwrap().unwrap();
        assert_eq!(saved.slug, "alpha");
        assert_eq!(note_version(), version_before_save + 1);
        assert_eq!(fs::read_to_string(path).unwrap(), "# Alpha\n\nupdated");
        let cached = note_cache_snapshot();
        assert!(
            cached
                .iter()
                .any(|note| note.content == "# Alpha\n\nupdated")
        );
        assert!(
            cached
                .iter()
                .any(|note| note.content == "# Beta\n\nkeep cached")
        );
    }

    #[test]
    fn stale_single_note_edit_retains_a_newer_concurrent_addition() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());

        let mut alpha = test_note("Alpha", "alpha", "# Alpha\n\noriginal");
        save_note(&mut alpha, true).unwrap();
        let stale_alpha = load_notes().unwrap().remove(0);

        let mut beta = test_note("Beta", "beta", "# Beta\n\nadded later");
        save_note(&mut beta, true).unwrap();
        save_note_content(&stale_alpha.slug, "# Alpha\n\nedited from stale dialog")
            .unwrap()
            .unwrap();

        let notes = load_notes().unwrap();
        assert_eq!(notes.len(), 2);
        assert!(notes.iter().any(|note| {
            note.slug == "alpha" && note.content.contains("edited from stale dialog")
        }));
        assert!(
            notes
                .iter()
                .any(|note| note.slug == "beta" && note.content.contains("added later"))
        );
    }

    #[test]
    fn identity_delete_retains_notes_added_after_the_callers_snapshot() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());

        let mut alpha = test_note("Alpha", "alpha", "# Alpha\n\nremove me");
        save_note(&mut alpha, true).unwrap();
        let _stale_snapshot = load_notes().unwrap();
        let mut beta = test_note("Beta", "beta", "# Beta\n\nkeep me");
        save_note(&mut beta, true).unwrap();

        let removed = remove_note_by_identity("alpha").unwrap().unwrap();

        assert_eq!(removed.slug, "alpha");
        let notes = load_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].slug, "beta");
        assert_eq!(note_cache_snapshot()[0].slug, "beta");
    }

    #[test]
    fn unused_asset_removal_rechecks_references_and_authority() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let directory = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(directory.path());
        let asset = assets_dir().join("selected.png");
        std::fs::write(&asset, b"synthetic image bytes").unwrap();
        assert_eq!(checked_unused_assets().unwrap(), vec!["selected.png"]);
        std::fs::write(
            directory.path().join("reference.md"),
            "# Reference\n\n![Selected](assets/selected.png|300)\n",
        ).unwrap();
        assert!(remove_unused_asset_if("selected.png", || true).is_err());
        assert!(asset.is_file());
        std::fs::write(directory.path().join("reference.md"), "# Reference\n").unwrap();
        assert!(remove_unused_asset_if("selected.png", || false).is_err());
        assert!(asset.is_file());
        remove_unused_asset_if("selected.png", || true).unwrap();
        assert!(!asset.exists());
    }

    #[cfg(windows)]
    fn checked_remove_row(filter: &str, slug: &str) -> CheckedNoteRemovalRow {
        let (version, notes) = note_cache_snapshot_with_version().unwrap();
        let (plugin, _) = test_plugin_with_notes(notes.clone());
        let action = plugin
            .search(&format!("note rm {filter}"))
            .into_iter()
            .find(|action| action.action == format!("note:remove:{slug}"))
            .expect("stock Remove action exists");
        let note = notes
            .iter()
            .find(|note| note.slug == slug)
            .expect("stock Remove action has a canonical note row");
        prepare_checked_note_removal_if(&action, note, version, || true).unwrap()
    }

    #[cfg(windows)]
    fn write_checked_remove_fixture(dir: &std::path::Path) {
        std::fs::write(dir.join("target.md"), "# Target\n\nremove this note\n").unwrap();
        std::fs::write(
            dir.join("alias-owner.md"),
            "# Unrelated Note\nAlias: Target\n\nkeep this sibling\n",
        )
        .unwrap();
        refresh_cache().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn checked_remove_requires_the_exact_leaf_case() {
        let parent = std::path::Path::new(r"\\?\C:\Notes");
        let leaf = std::ffi::OsStr::new("target.md");

        assert!(note_removal_handle_path_is_exact(
            &parent.join("target.md"),
            parent,
            leaf,
        ));
        assert!(!note_removal_handle_path_is_exact(
            &parent.join("Target.md"),
            parent,
            leaf,
        ));
    }

    #[cfg(windows)]
    #[test]
    fn checked_remove_rejects_a_case_distinct_notes_directory_component() {
        assert!(note_removal_directory_path_is_exact(
            std::path::Path::new(r"C:\Notes\Subfolder"),
            std::path::Path::new(r"\\?\c:\Notes\Subfolder"),
        ));
        assert!(!note_removal_directory_path_is_exact(
            std::path::Path::new(r"C:\Notes\subfolder"),
            std::path::Path::new(r"\\?\C:\Notes\Subfolder"),
        ));
    }

    #[cfg(windows)]
    #[test]
    fn checked_remove_uses_exact_slug_when_filter_matches_another_notes_alias() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let _original_cache = publish_note_cache_for_test(Vec::new());
        write_checked_remove_fixture(dir.path());

        let (version, notes) = note_cache_snapshot_with_version().unwrap();
        let (plugin, _) = test_plugin_with_notes(notes.clone());
        let projected = plugin.search("note rm Target");
        assert!(projected
            .iter()
            .any(|action| action.action == "note:remove:alias-owner"));
        let target_action = projected
            .into_iter()
            .find(|action| action.action == "note:remove:target")
            .expect("slug row is projected separately from alias matches");
        assert_eq!(target_action.label, "Remove Target");
        let target_note = notes.iter().find(|note| note.slug == "target").unwrap();
        let target = prepare_checked_note_removal_if(&target_action, target_note, version, || true)
            .unwrap();
        let mut late_sibling = test_note("Late Sibling", "late-sibling", "# Late Sibling\n\nkeep this new sibling");
        save_note(&mut late_sibling, true).unwrap();
        match remove_checked_note_with_effect(target, || true, || true).unwrap() {
            CheckedNoteRemovalOutcome::Removed(note) => assert_eq!(note.slug, "target"),
            CheckedNoteRemovalOutcome::CommittedButCachePublicationFailed { .. } => {
                panic!("fixture cache publication should succeed")
            }
            CheckedNoteRemovalOutcome::EffectUncertain { .. } => {
                panic!("the held-target disposition should be confirmed")
            }
            CheckedNoteRemovalOutcome::CommittedButNameReappeared { .. } => {
                panic!("the exact note name should remain absent")
            }
        }

        assert!(!dir.path().join("target.md").exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("alias-owner.md")).unwrap(),
            "# Unrelated Note\nAlias: Target\n\nkeep this sibling\n"
        );
        let notes = load_notes().unwrap();
        assert_eq!(notes.len(), 2);
        assert!(notes.iter().any(|note| note.slug == "alias-owner"));
        assert!(notes.iter().any(|note| note.slug == "late-sibling"));
        assert_eq!(note_cache_snapshot().len(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn checked_remove_rejects_changed_target_and_preserves_sibling() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let _original_cache = publish_note_cache_for_test(Vec::new());
        write_checked_remove_fixture(dir.path());
        let row = checked_remove_row("Target", "target");

        let changed = "# Target\n\nchanged outside the checked editor\n";
        std::fs::write(dir.path().join("target.md"), changed).unwrap();
        assert!(remove_checked_note_with_effect(row, || true, || true).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("target.md")).unwrap(),
            changed
        );
        assert!(dir.path().join("alias-owner.md").exists());
        assert!(std::fs::read_to_string(dir.path().join("alias-owner.md"))
            .unwrap()
            .contains("keep this sibling"));
    }

    #[cfg(windows)]
    #[test]
    fn checked_remove_rejects_replaced_target_and_preserves_sibling() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let _original_cache = publish_note_cache_for_test(Vec::new());
        write_checked_remove_fixture(dir.path());
        let row = checked_remove_row("Target", "target");

        let original_path = dir.path().join("target.md");
        std::fs::rename(&original_path, dir.path().join("target-moved.md")).unwrap();
        std::fs::write(&original_path, "# Target\n\nremove this note\n").unwrap();
        assert!(remove_checked_note_with_effect(row, || true, || true).is_err());
        assert_eq!(
            std::fs::read_to_string(&original_path).unwrap(),
            "# Target\n\nremove this note\n"
        );
        assert!(dir.path().join("target-moved.md").exists());
        assert!(std::fs::read_to_string(dir.path().join("alias-owner.md"))
            .unwrap()
            .contains("keep this sibling"));
    }

    #[cfg(windows)]
    #[test]
    fn checked_remove_rechecks_revoked_authority_before_commit() {
        let _lock = NOTES_ENV_LOCK.lock().expect("notes env lock poisoned");
        let dir = tempfile::tempdir().unwrap();
        let _env = NotesDirEnvGuard::set(dir.path());
        let _original_cache = publish_note_cache_for_test(Vec::new());
        write_checked_remove_fixture(dir.path());
        let row = checked_remove_row("Target", "target");
        let active = std::cell::Cell::new(true);
        let claim_called = std::cell::Cell::new(false);

        assert!(remove_checked_note_with_effect(
            row,
            || active.get(),
            || {
                claim_called.set(true);
                active.set(false);
                true
            },
        )
        .is_err());
        assert!(claim_called.get());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("target.md")).unwrap(),
            "# Target\n\nremove this note\n"
        );
        assert!(std::fs::read_to_string(dir.path().join("alias-owner.md"))
            .unwrap()
            .contains("keep this sibling"));
    }
}

/// Formats the local timestamp inserted by Quick Notes.
pub fn format_note_timestamp(time: chrono::DateTime<chrono::Local>) -> String {
    time.format("%Y-%m-%d %H:%M:%S").to_string()
}
