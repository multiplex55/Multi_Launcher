use crate::actions::Action;
use crate::common::json_watch::{JsonWatcher, watch_json};
use crate::common::lru::LruCache;
use crate::common::persistence::{LoadState, PersistenceError, read_bytes, save_json_atomic};
use crate::plugin::Plugin;
use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::sync::atomic::{AtomicU64, Ordering};

pub const BOOKMARKS_FILE: &str = "bookmarks.json";

static BOOKMARK_CACHE: Lazy<Arc<Mutex<LruCache<String, Vec<Action>>>>> =
    Lazy::new(|| Arc::new(Mutex::new(LruCache::new(64))));
static BOOKMARK_CACHE_EPOCH: AtomicU64 = AtomicU64::new(0);
static BOOKMARKS_TRANSACTION: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));
static LIVE_BOOKMARKS: Lazy<super::live_snapshot::LiveSnapshotRegistry<BookmarkEntry>> =
    Lazy::new(super::live_snapshot::LiveSnapshotRegistry::new);

#[cfg(test)]
fn invalidate_bookmark_cache() {
    if let Ok(mut cache) = BOOKMARK_CACHE.lock() {
        BOOKMARK_CACHE_EPOCH.fetch_add(1, Ordering::AcqRel);
        cache.clear();
    } else { BOOKMARK_CACHE_EPOCH.fetch_add(1, Ordering::AcqRel); }
}

fn publish_bookmarks(path: &str, entries: &[BookmarkEntry]) {
    if let Ok(mut cache) = BOOKMARK_CACHE.lock() {
        LIVE_BOOKMARKS.publish(path, entries);
        BOOKMARK_CACHE_EPOCH.fetch_add(1, Ordering::AcqRel);
        cache.clear();
    } else {
        LIVE_BOOKMARKS.publish(path, entries);
        BOOKMARK_CACHE_EPOCH.fetch_add(1, Ordering::AcqRel);
    }
}

fn insert_cached_if_current(cache: &Mutex<LruCache<String, Vec<Action>>>, epoch: u64, key: String, result: Vec<Action>) {
    if let Ok(mut cache) = cache.lock() && BOOKMARK_CACHE_EPOCH.load(Ordering::Acquire) == epoch {
        cache.insert(key, result);
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct BookmarkEntry {
    pub url: String,
    #[serde(default)]
    pub alias: Option<String>,
}

pub struct BookmarksPlugin {
    path: String,
    matcher: SkimMatcherV2,
    data: Arc<Mutex<Vec<BookmarkEntry>>>,
    cache: Arc<Mutex<LruCache<String, Vec<Action>>>>,
    #[allow(dead_code)]
    watcher: Option<JsonWatcher>,
}

impl BookmarksPlugin {
    /// Return the one live record with this exact URL. Duplicate URLs cannot
    /// authorize authoring, even when their aliases differ.
    pub fn unique_search_target(&self, url: &str) -> Option<BookmarkEntry> {
        let entries = self.data.lock().ok()?;
        unique_bookmark_target(&entries, url)
    }

    /// Snapshot current aliases for the requested Search targets.
    pub fn search_aliases_lc(
        &self,
        targets: &std::collections::HashSet<&str>,
    ) -> std::collections::HashMap<String, Option<String>> {
        self.data
            .lock()
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| targets.contains(entry.url.as_str()))
                    .map(|entry| {
                        (
                            entry.url.clone(),
                            entry.alias.as_ref().map(|alias| alias.to_lowercase()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Construct a new `BookmarksPlugin` with a fuzzy matcher.
    pub fn new() -> Self {
        Self::new_for_path(BOOKMARKS_FILE)
    }

    fn new_for_path(path: &str) -> Self {
        Self::new_for_path_with_wake(path, None)
    }

    /// Reuse the canonical watcher while notifying a retained frontend of valid reloads.
    pub fn new_with_wake(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::new_for_path_with_wake(BOOKMARKS_FILE, Some(wake))
    }

    pub fn new_for_path_with_wake(path: &str, wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        let data = {
            let _transaction = bookmarks_transaction_guard();
            let startup = match load_bookmarks(path) {
                Ok(bookmarks) => Some(bookmarks),
                Err(error) => {
                    tracing::error!(%error, "bookmark startup retained invalid persisted file");
                    None
                }
            };
            if let Ok(mut cache) = BOOKMARK_CACHE.lock() {
                let rehydrating = startup.is_some();
                let data = LIVE_BOOKMARKS.get_or_create(path, startup);
                if rehydrating { BOOKMARK_CACHE_EPOCH.fetch_add(1, Ordering::AcqRel); cache.clear(); }
                data
            } else {
                BOOKMARK_CACHE_EPOCH.fetch_add(1, Ordering::AcqRel);
                LIVE_BOOKMARKS.get_or_create(path, startup)
            }
        };
        let cache = BOOKMARK_CACHE.clone();
        let data_clone = data.clone();
        let path = path.to_string();
        let watcher = watch_json(&path, {
            let path = path.clone();
            let cache_clone = cache.clone();
            move || {
                match reload_bookmark_snapshot(&path, &data_clone, &cache_clone) {
                    Ok(true) => { if let Some(wake) = &wake { wake(); } }
                    Ok(false) => {}
                    Err(error) => tracing::error!(%error, "invalid bookmark reload retained last-good state"),
                }
            }
        })
        .ok();
        Self {
            path: path.clone(),
            matcher: SkimMatcherV2::default(),
            data,
            cache,
            watcher,
        }
    }

    /// Refresh the shared last-good snapshot without replacing its watcher.
    pub fn refresh_from_persisted(&self) -> anyhow::Result<bool> {
        reload_bookmark_snapshot(&self.path, &self.data, &self.cache)
    }

    fn search_internal(&self, trimmed: &str) -> Vec<Action> {
        let query = parse_bookmark_query(trimmed);
        match query {
            BookmarkQuery::Dialog | BookmarkQuery::Add(_) | BookmarkQuery::Rejected => {
                project_bookmark_query(query, &[], &self.matcher)
            }
            BookmarkQuery::Remove(_) | BookmarkQuery::List(_) => {
                let guard = match self.data.lock() {
                    Ok(guard) => guard,
                    Err(_) => return Vec::new(),
                };
                project_bookmark_query(query, &guard, &self.matcher)
            }
        }
    }
}

fn unique_bookmark_target(entries: &[BookmarkEntry], url: &str) -> Option<BookmarkEntry> {
    let mut matches = entries.iter().filter(|entry| entry.url == url);
    let entry = matches.next()?;
    matches.next().is_none().then(|| entry.clone())
}

#[derive(Clone, Copy)]
enum BookmarkQuery<'a> {
    Dialog,
    Add(&'a str),
    Remove(&'a str),
    List(&'a str),
    Rejected,
}

fn parse_bookmark_query(query: &str) -> BookmarkQuery<'_> {
    let trimmed = query.trim();
    if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "bm")
        && (rest.trim().is_empty() || rest.trim().eq_ignore_ascii_case("add"))
    {
        return BookmarkQuery::Dialog;
    }
    if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "bm add ") {
        let url = rest.trim();
        if !url.is_empty() {
            return BookmarkQuery::Add(url);
        }
    }
    if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "bm rm") {
        return BookmarkQuery::Remove(rest.trim());
    }
    if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "bm list") {
        return BookmarkQuery::List(rest.trim());
    }
    match crate::common::strip_prefix_ci(trimmed, "bm") {
        Some(rest) => BookmarkQuery::List(rest.trim()),
        None => BookmarkQuery::Rejected,
    }
}

fn bookmark_search_row(entry: &BookmarkEntry) -> (&str, &str, &str) {
    (
        entry.alias.as_deref().unwrap_or(&entry.url),
        "Bookmark",
        &entry.url,
    )
}

/// Check the full read-only Search row against the currently persisted data.
pub fn bookmark_search_result_is_current(path: &str, action: &Action) -> anyhow::Result<bool> {
    Ok(load_bookmarks(path)?.iter().any(|entry| {
        let (label, desc, target) = bookmark_search_row(entry);
        action.label == label
            && action.desc == desc
            && action.action == target
            && action.args.is_none()
    }))
}

fn project_bookmark_query(
    query: BookmarkQuery<'_>,
    entries: &[BookmarkEntry],
    matcher: &SkimMatcherV2,
) -> Vec<Action> {
    let (filter, remove) = match query {
        BookmarkQuery::Dialog => return vec![Action {
            label: "bm: add bookmark".into(),
            desc: "Bookmark".into(),
            action: "bookmark:dialog".into(),
            args: None,
        }],
        BookmarkQuery::Add(url) => {
            let norm = normalize_url(url);
            return vec![Action {
                label: format!("Add bookmark {norm}"),
                desc: "Bookmark".into(),
                action: format!("bookmark:add:{norm}"),
                args: None,
            }];
        }
        BookmarkQuery::Rejected => return Vec::new(),
        BookmarkQuery::Remove(filter) => (filter, true),
        BookmarkQuery::List(filter) => (filter, false),
    };
    entries
        .iter()
        .filter(|entry| {
            matcher.fuzzy_match(&entry.url, filter).is_some()
                || entry
                    .alias
                    .as_ref()
                    .map(|alias| matcher.fuzzy_match(alias, filter).is_some())
                    .unwrap_or(false)
        })
        .map(|entry| {
            if remove {
                Action {
                    label: format!("Remove bookmark {}", entry.url),
                    desc: "Bookmark".into(),
                    action: format!("bookmark:remove:{}", entry.url),
                    args: None,
                }
            } else {
                let (label, desc, target) = bookmark_search_row(entry);
                Action {
                    label: label.to_owned(),
                    desc: desc.to_owned(),
                    action: target.to_owned(),
                    args: None,
                }
            }
        })
        .collect()
}

/// Project a bookmark query against borrowed entries in provider order.
pub(crate) fn query_bookmark_entries(query: &str, entries: &[BookmarkEntry]) -> Vec<Action> {
    project_bookmark_query(
        parse_bookmark_query(query),
        entries,
        &SkimMatcherV2::default(),
    )
}

fn normalize_url(url: &str) -> String {
    let mut out = url.trim().to_string();
    if out.starts_with("http://") {
        out = out.replacen("http://", "https://", 1);
    } else if !out.starts_with("https://") {
        out = format!("https://{out}");
    }
    if let Some(rest) = out.strip_prefix("https://") {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        if !host.starts_with("www.") && !host.contains('.') {
            let host = format!("www.{host}");
            out = if path.is_empty() {
                format!("https://{host}")
            } else {
                format!("https://{host}/{path}")
            };
        }
    }
    out
}

/// Load bookmarks from `path`.
///
/// Returns an empty list if the file does not exist or is empty.
pub fn load_bookmarks(path: &str) -> anyhow::Result<Vec<BookmarkEntry>> {
    match load_bookmarks_typed(path)? {
        LoadState::Missing | LoadState::Empty => Ok(Vec::new()),
        LoadState::Loaded(bookmarks) => Ok(bookmarks),
    }
}

pub fn load_bookmarks_typed(
    path: impl AsRef<Path>,
) -> Result<LoadState<Vec<BookmarkEntry>>, PersistenceError> {
    let path = path.as_ref();
    match read_bytes(path)? {
        LoadState::Missing => Ok(LoadState::Missing),
        LoadState::Empty => Ok(LoadState::Empty),
        LoadState::Loaded(bytes) => {
            if let Ok(bookmarks) = serde_json::from_slice::<Vec<BookmarkEntry>>(&bytes) {
                return Ok(LoadState::Loaded(bookmarks));
            }
            serde_json::from_slice::<Vec<String>>(&bytes)
                .map(|legacy| {
                    LoadState::Loaded(
                        legacy
                            .into_iter()
                            .map(|url| BookmarkEntry { url, alias: None })
                            .collect(),
                    )
                })
                .map_err(|source| PersistenceError::MalformedJson {
                    path: path.to_path_buf(),
                    source,
                })
        }
    }
}

/// Save the provided `bookmarks` to `path` in JSON format.
pub fn save_bookmarks(path: &str, bookmarks: &[BookmarkEntry]) -> anyhow::Result<()> {
    let replacement = bookmarks.to_vec();
    update_bookmarks(path, move |current| {
        *current = replacement;
        Ok(true)
    })
    .map(|_| ())
}

pub fn update_bookmarks(
    path: &str,
    mutate: impl FnOnce(&mut Vec<BookmarkEntry>) -> anyhow::Result<bool>,
) -> anyhow::Result<Vec<BookmarkEntry>> {
    update_bookmarks_with_save(path, mutate, |path, bookmarks| {
        save_json_atomic(path, bookmarks).map_err(Into::into)
    })
}

fn update_bookmarks_with_save(
    path: &str,
    mutate: impl FnOnce(&mut Vec<BookmarkEntry>) -> anyhow::Result<bool>,
    save: impl FnOnce(&str, &[BookmarkEntry]) -> anyhow::Result<()>,
) -> anyhow::Result<Vec<BookmarkEntry>> {
    let _transaction = bookmarks_transaction_guard();
    let mut bookmarks = load_bookmarks(path)?;
    if mutate(&mut bookmarks)? {
        save(path, &bookmarks)?;
        publish_bookmarks(path, &bookmarks);
    }
    Ok(bookmarks)
}

fn bookmarks_transaction_guard() -> MutexGuard<'static, ()> {
    BOOKMARKS_TRANSACTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Resolve an exact emitted Bookmark Search row to its unique raw record.
pub fn checked_bookmark_search_entry(path: &str, action: &Action, removing: bool) -> anyhow::Result<BookmarkEntry> {
    let entries = load_bookmarks(path)?;
    let mut matches = entries.iter().filter(|entry| {
        let expected = if removing {
            Action { label: format!("Remove bookmark {}", entry.url), desc: "Bookmark".into(), action: format!("bookmark:remove:{}", entry.url), args: None }
        } else {
            let (label, desc, target) = bookmark_search_row(entry);
            Action { label: label.into(), desc: desc.into(), action: target.into(), args: None }
        };
        expected == *action
    });
    let entry = matches.next().ok_or_else(|| anyhow::anyhow!("Bookmark result is stale; refresh Search."))?;
    if matches.next().is_some() || entries.iter().filter(|other| other.url == entry.url).count() != 1 {
        anyhow::bail!("Bookmark is ambiguous; resolve duplicate entries first.");
    }
    Ok(entry.clone())
}

fn checked_bookmark_mutate(path: &str, current: impl Fn() -> bool,
    mutate: impl FnOnce(&mut Vec<BookmarkEntry>) -> anyhow::Result<bool>) -> anyhow::Result<Vec<BookmarkEntry>> {
    use std::cell::Cell;
    use std::io::ErrorKind;
    let target = Path::new(path);
    let _transaction = bookmarks_transaction_guard();
    let read = || -> std::io::Result<Option<Vec<u8>>> {
        match std::fs::read(target) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    };
    anyhow::ensure!(current(), "Bookmark operation was superseded.");
    let observed = read()?;
    let mut entries = match observed.as_deref() {
        None => Vec::new(),
        Some(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => Vec::new(),
        Some(bytes) => match serde_json::from_slice::<Vec<BookmarkEntry>>(bytes) {
            Ok(entries) => entries,
            Err(_) => serde_json::from_slice::<Vec<String>>(bytes)?.into_iter()
                .map(|url| BookmarkEntry { url, alias: None }).collect(),
        },
    };
    if !mutate(&mut entries)? {
        anyhow::ensure!(current() && read()? == observed && current(), "Bookmark store changed or operation was superseded; refresh and retry.");
        return Ok(entries);
    }
    let bytes = serde_json::to_vec_pretty(&entries)?; let denied = Cell::new(false);
    let write = crate::common::atomic_file::save_atomic_if(target, &bytes, || {
        let valid = current() && read().is_ok_and(|latest| latest == observed) && current();
        if !valid { denied.set(true); } valid
    });
    anyhow::ensure!(!denied.get(), "Bookmark store changed or operation was superseded; refresh and retry.");
    write?; publish_bookmarks(path, &entries); Ok(entries)
}

pub enum CheckedBookmarkMutation { SetAlias(String), Remove }

/// Mutate exactly the reviewed raw URL and full record; never normalize an existing record.
pub fn checked_bookmark_update(path: &str, expected: &BookmarkEntry, mutation: CheckedBookmarkMutation,
    current: impl Fn() -> bool) -> anyhow::Result<Vec<BookmarkEntry>> {
    let expected = expected.clone();
    checked_bookmark_mutate(path, current, move |entries| {
        let mut matching = entries.iter().enumerate().filter(|(_, entry)| entry.url == expected.url);
        let (index, entry) = matching.next().ok_or_else(|| anyhow::anyhow!("Bookmark was removed; refresh Search."))?;
        if matching.next().is_some() || *entry != expected { anyhow::bail!("Bookmark changed or is ambiguous; refresh Search."); }
        let alias = match mutation { CheckedBookmarkMutation::Remove => { entries.remove(index); return Ok(true); }, CheckedBookmarkMutation::SetAlias(value) => value };
        let alias = (!alias.is_empty()).then_some(alias);
        if entries[index].alias == alias { return Ok(false); }
        entries[index].alias = alias; Ok(true)
    })
}

/// Normalize a newly authored URL using stock rules. `None` preserves a saved alias.
pub fn checked_add_bookmark(path: &str, url: &str, alias: Option<&str>, current: impl Fn() -> bool) -> anyhow::Result<Vec<BookmarkEntry>> {
    anyhow::ensure!(!url.trim().is_empty(), "Enter a bookmark URL.");
    let fixed = normalize_url(url); let alias = alias.map(str::to_owned);
    checked_bookmark_mutate(path, current, move |entries| {
        let mut matching = entries.iter().enumerate().filter(|(_, entry)| entry.url == fixed);
        if let Some((index, _)) = matching.next() {
            if matching.next().is_some() { anyhow::bail!("Bookmark is ambiguous; resolve duplicate entries first."); }
            let Some(alias) = alias else { return Ok(false); };
            let alias = (!alias.is_empty()).then_some(alias);
            if entries[index].alias == alias { return Ok(false); }
            entries[index].alias = alias; return Ok(true);
        }
        entries.push(BookmarkEntry { url: fixed, alias: alias.filter(|value| !value.is_empty()) }); Ok(true)
    })
}

/// Append a new bookmark `url` to the file at `path`.
///
/// The URL is normalized and duplicates are ignored when no alias update was requested.
pub fn append_bookmark(path: &str, url: &str) -> anyhow::Result<()> {
    append_bookmark_with_alias(path, url, None)
}

pub fn append_bookmark_with_alias(
    path: &str,
    url: &str,
    alias: Option<&str>,
) -> anyhow::Result<()> {
    let fixed = normalize_url(url);
    let requested_alias = alias.map(|value| {
        if value.is_empty() {
            None
        } else {
            Some(value.to_owned())
        }
    });
    update_bookmarks(path, move |list| {
        if let Some(bookmark) = list.iter_mut().find(|bookmark| bookmark.url == fixed) {
            let Some(alias) = requested_alias.clone() else {
                return Ok(false);
            };
            if bookmark.alias == alias {
                return Ok(false);
            }
            bookmark.alias = alias;
            return Ok(true);
        }
        list.push(BookmarkEntry {
            url: fixed,
            alias: requested_alias.flatten(),
        });
        Ok(true)
    })?;
    Ok(())
}

/// Remove the bookmark matching `url` from the file at `path`.
pub fn remove_bookmark(path: &str, url: &str) -> anyhow::Result<()> {
    let fixed = normalize_url(url);
    update_bookmarks(path, move |list| {
        let Some(pos) = list.iter().position(|bookmark| bookmark.url == fixed) else {
            return Ok(false);
        };
        list.remove(pos);
        Ok(true)
    })?;
    Ok(())
}

/// Set or clear the alias of a bookmark.
///
/// Passing an empty `alias` removes the existing alias.
pub fn set_alias(path: &str, url: &str, alias: &str) -> anyhow::Result<()> {
    let fixed = normalize_url(url);
    let alias = alias.to_owned();
    update_bookmarks(path, move |list| {
        let Some(item) = list.iter_mut().find(|bookmark| bookmark.url == fixed) else {
            return Ok(false);
        };
        let updated = if alias.is_empty() { None } else { Some(alias) };
        if item.alias == updated {
            return Ok(false);
        }
        item.alias = updated;
        Ok(true)
    })?;
    Ok(())
}

fn reload_bookmark_snapshot(
    path: &str,
    data: &Arc<Mutex<Vec<BookmarkEntry>>>,
    cache: &Arc<Mutex<LruCache<String, Vec<Action>>>>,
) -> anyhow::Result<bool> {
    let _transaction = bookmarks_transaction_guard();
    let bookmarks = match load_bookmarks_typed(path)? {
        LoadState::Missing => {
            anyhow::bail!("bookmarks file was removed; retaining last-good state")
        }
        LoadState::Empty => Vec::new(),
        LoadState::Loaded(bookmarks) => bookmarks,
    };
    if let Ok(mut cache) = cache.lock() {
        if let Ok(mut current) = data.lock() {
            if *current == bookmarks { return Ok(false); }
            *current = bookmarks;
        }
        BOOKMARK_CACHE_EPOCH.fetch_add(1, Ordering::AcqRel);
        cache.clear();
    } else {
        if let Ok(mut current) = data.lock() { *current = bookmarks; }
        BOOKMARK_CACHE_EPOCH.fetch_add(1, Ordering::AcqRel);
    }
    Ok(true)
}

impl Default for BookmarksPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl BookmarksPlugin {
    /// Capture read-only results and their backing records under the same lock.
    pub fn search_with_bookmark_page(&self, query: &str) -> (Vec<Action>, Option<Arc<[BookmarkEntry]>>) {
        let parsed = parse_bookmark_query(query.trim());
        if !matches!(parsed, BookmarkQuery::List(_)) {
            return (self.search(query), None);
        }
        let Ok(entries) = self.data.lock() else {
            return (Vec::new(), None);
        };
        let rows = project_bookmark_query(parsed, &entries, &self.matcher);
        let page = (!rows.is_empty()).then(|| Arc::from(entries.as_slice()));
        (rows, page)
    }
}

impl Plugin for BookmarksPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        let trimmed = query.trim();
        let key = trimmed.to_string();
        if let Ok(mut cache) = self.cache.lock()
            && let Some(res) = cache.get(&key).cloned()
        {
            return res;
        }

        let epoch = BOOKMARK_CACHE_EPOCH.load(Ordering::Acquire);
        let result = self.search_internal(trimmed);

        insert_cached_if_current(&self.cache, epoch, key, result.clone());

        result
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Return bookmarked URLs (prefix: `bm`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "bm".into(),
                desc: "Bookmark".into(),
                action: "query:bm ".into(),
                args: None,
            },
            Action {
                label: "bm add".into(),
                desc: "Bookmark".into(),
                action: "query:bm add ".into(),
                args: None,
            },
            Action {
                label: "bm rm".into(),
                desc: "Bookmark".into(),
                action: "query:bm rm ".into(),
                args: None,
            },
            Action {
                label: "bm list".into(),
                desc: "Bookmark".into(),
                action: "query:bm list".into(),
                args: None,
            },
        ]
    }

    fn query_prefixes(&self) -> &[&str] {
        &["bm"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::time::{Duration, Instant};

    static TEST_MUTEX: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

    fn bookmark(url: &str, alias: Option<&str>) -> BookmarkEntry {
        BookmarkEntry {
            url: url.into(),
            alias: alias.map(str::to_owned),
        }
    }

    #[test]
    fn checked_bookmarks_preserve_raw_siblings_and_reject_stale_and_corrupt() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap(); let path = dir.path().join("bookmarks.json"); let store = path.to_str().unwrap();
        let raw = bookmark("http://example.com", Some("legacy"));
        let secure = bookmark("https://example.com", Some("secure"));
        save_bookmarks(store, &[raw.clone(), secure.clone()]).unwrap();
        let row = query_bookmark_entries("bm rm example", &[raw.clone(), secure.clone()]).remove(0);
        assert_eq!(checked_bookmark_search_entry(store, &row, true).unwrap(), raw);
        checked_bookmark_update(store, &raw, CheckedBookmarkMutation::Remove, || true).unwrap();
        assert_eq!(load_bookmarks(store).unwrap(), vec![secure.clone()]);
        assert!(checked_bookmark_update(store, &raw, CheckedBookmarkMutation::Remove, || true).is_err());
        checked_add_bookmark(store, "http://example.com", None, || true).unwrap();
        assert_eq!(load_bookmarks(store).unwrap(), vec![secure.clone()]);
        checked_add_bookmark(store, "http://example.com", Some(""), || true).unwrap();
        assert_eq!(load_bookmarks(store).unwrap()[0].alias, None);
        save_bookmarks(store, &[secure.clone(), secure.clone()]).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(checked_bookmark_update(store, &secure, CheckedBookmarkMutation::Remove, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::write(&path, b"{broken").unwrap();
        assert!(checked_add_bookmark(store, "other.example", None, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
    }

    #[test]
    fn checked_bookmark_rejects_external_change_at_commit() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap(); let path = dir.path().join("bookmarks.json"); let store = path.to_str().unwrap();
        let entry = bookmark("http://example.com", Some("old")); save_bookmarks(store, &[entry.clone()]).unwrap();
        let external = serde_json::to_vec_pretty(&vec![bookmark("https://other.example", None)]).unwrap();
        let calls = std::cell::Cell::new(0);
        let result = checked_bookmark_update(store, &entry, CheckedBookmarkMutation::Remove, || {
            let count = calls.get() + 1; calls.set(count);
            if count == 2 { std::fs::write(&path, &external).unwrap(); }
            true
        });
        assert!(result.is_err()); assert_eq!(std::fs::read(&path).unwrap(), external);
    }

    #[test]
    fn recreate_rehydrates_and_invalidates_warmed_bookmark_cache() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap(); let path = dir.path().join("bookmarks.json"); let store = path.to_str().unwrap();
        save_bookmarks(store, &[bookmark("https://old.example", None)]).unwrap();
        let first = BookmarksPlugin::new_for_path(store);
        assert!(first.search("bm list").iter().any(|row| row.action == "https://old.example"));
        drop(first);
        std::fs::write(&path, serde_json::to_vec(&vec![bookmark("https://new.example", None)]).unwrap()).unwrap();
        let second = BookmarksPlugin::new_for_path(store);
        let rows = second.search("bm list");
        assert!(rows.iter().any(|row| row.action == "https://new.example"));
        assert!(!rows.iter().any(|row| row.action == "https://old.example"));
    }

    #[test]
    fn invalidation_blocks_late_bookmark_cache_insertion() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let cache = Mutex::new(LruCache::new(4));
        let epoch = BOOKMARK_CACHE_EPOCH.load(Ordering::Acquire);
        invalidate_bookmark_cache();
        insert_cached_if_current(&cache, epoch, "bm x".into(), vec![Action { label: "old".into(), desc: String::new(), action: "old".into(), args: None }]);
        assert!(cache.lock().unwrap().get(&"bm x".to_owned()).is_none());
    }

    #[test]
    fn search_alias_snapshot_tracks_current_live_bookmark_rows() {
        let data = Arc::new(Mutex::new(vec![bookmark(
            "https://example.com",
            Some("Old"),
        )]));
        let plugin = BookmarksPlugin {
            path: String::new(),
            matcher: SkimMatcherV2::default(),
            data: Arc::clone(&data),
            cache: Arc::new(Mutex::new(LruCache::new(4))),
            watcher: None,
        };
        let targets = std::collections::HashSet::from(["https://example.com"]);
        assert_eq!(
            plugin
                .search_aliases_lc(&targets)
                .get("https://example.com"),
            Some(&Some("old".into()))
        );
        data.lock().unwrap()[0].alias = Some("Work".into());
        assert_eq!(
            plugin
                .search_aliases_lc(&targets)
                .get("https://example.com"),
            Some(&Some("work".into()))
        );
    }

    #[test]
    fn borrowed_query_preserves_live_shapes_order_and_stored_urls() {
        let entries = vec![
            bookmark("http://first.example/path", Some("Shared First")),
            bookmark("https://second.example", Some("Shared Second")),
            bookmark("https://plain.example", None),
        ];
        let plugin = BookmarksPlugin {
            path: String::new(),
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(entries.clone())),
            cache: Arc::new(Mutex::new(LruCache::new(4))),
            watcher: None,
        };
        for query in [
            "bm", "bm ", "BM add", "bm add http://example", "bm list shared",
            "bm rm shared", "bm first.example", "bmlist shared", "other",
        ] {
            assert_eq!(
                query_bookmark_entries(query, &entries),
                plugin.search_internal(query.trim()),
                "{query}"
            );
        }
        assert_eq!(query_bookmark_entries("bm ", &entries)[0].action, "bookmark:dialog");
        assert_eq!(
            query_bookmark_entries("BM ADD http://example", &entries)[0].action,
            "bookmark:add:https://www.example"
        );
        let listed = query_bookmark_entries("bm list shared", &entries);
        assert_eq!(
            listed.iter().map(|a| a.action.as_str()).collect::<Vec<_>>(),
            vec!["http://first.example/path", "https://second.example"]
        );
        assert_eq!(listed[0].label, "Shared First");
        let removed = query_bookmark_entries("bm rm shared", &entries);
        assert_eq!(removed[0].action, "bookmark:remove:http://first.example/path");
        assert_eq!(removed[1].action, "bookmark:remove:https://second.example");
        assert_eq!(
            query_bookmark_entries("bm first.example", &entries)[0].action,
            "http://first.example/path"
        );
        assert_eq!(
            query_bookmark_entries("bm plain.example", &entries)[0].label,
            "https://plain.example"
        );
        assert!(query_bookmark_entries("other", &entries).is_empty());
    }

    #[test]
    fn data_free_queries_do_not_require_bookmark_lock() {
        let data = Arc::new(Mutex::new(Vec::new()));
        let poisoned = Arc::clone(&data);
        let _ = std::thread::spawn(move || {
            let _guard = poisoned.lock().unwrap();
            panic!("poison test lock");
        })
        .join();
        let plugin = BookmarksPlugin {
            path: String::new(),
            matcher: SkimMatcherV2::default(),
            data,
            cache: Arc::new(Mutex::new(LruCache::new(4))),
            watcher: None,
        };
        assert_eq!(plugin.search_internal("bm")[0].action, "bookmark:dialog");
        assert_eq!(
            plugin.search_internal("bm add example")[0].action,
            "bookmark:add:https://www.example"
        );
        assert!(plugin.search_internal("other").is_empty());
        assert!(plugin.search_internal("bm list").is_empty());
    }

    #[test]
    fn current_bookmark_search_row_uses_exact_persisted_and_legacy_projection() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let path = path.to_str().unwrap();
        let entry = bookmark("https://example.com/file.exe", Some("Alias"));
        std::fs::write(path, serde_json::to_vec(&vec![entry.clone()]).unwrap()).unwrap();
        let row = query_bookmark_entries("bm list", &[entry])[0].clone();
        assert!(bookmark_search_result_is_current(path, &row).unwrap());
        for changed in [
            Action {
                label: "changed".into(),
                ..row.clone()
            },
            Action {
                desc: "changed".into(),
                ..row.clone()
            },
            Action {
                action: "changed".into(),
                ..row.clone()
            },
            Action {
                args: Some(String::new()),
                ..row.clone()
            },
        ] {
            assert!(!bookmark_search_result_is_current(path, &changed).unwrap());
        }
        std::fs::write(path, br#"["https://legacy.example"]"#).unwrap();
        assert!(!bookmark_search_result_is_current(path, &row).unwrap());
        let legacy = query_bookmark_entries("bm list", &[bookmark("https://legacy.example", None)])
            [0]
        .clone();
        assert!(bookmark_search_result_is_current(path, &legacy).unwrap());
        std::fs::write(path, "[]").unwrap();
        assert!(!bookmark_search_result_is_current(path, &legacy).unwrap());
        std::fs::write(path, "{broken").unwrap();
        assert!(bookmark_search_result_is_current(path, &legacy).is_err());
        assert!(
            bookmark_search_result_is_current(directory.path().to_str().unwrap(), &legacy).is_err()
        );
    }

    #[test]
    fn typed_load_preserves_missing_empty_structured_legacy_and_errors() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.json");
        assert_eq!(load_bookmarks_typed(&missing).unwrap(), LoadState::Missing);

        let empty = directory.path().join("empty.json");
        std::fs::write(&empty, " \r\n\t").unwrap();
        assert_eq!(load_bookmarks_typed(&empty).unwrap(), LoadState::Empty);

        let structured = directory.path().join("structured.json");
        let expected = vec![bookmark("https://example.com", Some("Example"))];
        std::fs::write(&structured, serde_json::to_vec(&expected).unwrap()).unwrap();
        assert_eq!(
            load_bookmarks_typed(&structured).unwrap(),
            LoadState::Loaded(expected.clone())
        );
        let saved = directory.path().join("saved.json");
        save_bookmarks(saved.to_str().unwrap(), &expected).unwrap();
        assert_eq!(
            std::fs::read_to_string(saved).unwrap(),
            serde_json::to_string_pretty(&expected).unwrap()
        );

        let legacy = directory.path().join("legacy.json");
        std::fs::write(&legacy, br#"["https://legacy.example"]"#).unwrap();
        assert_eq!(
            load_bookmarks_typed(&legacy).unwrap(),
            LoadState::Loaded(vec![bookmark("https://legacy.example", None)])
        );

        let malformed = directory.path().join("malformed.json");
        std::fs::write(&malformed, "{broken").unwrap();
        assert!(matches!(
            load_bookmarks_typed(&malformed).unwrap_err(),
            PersistenceError::MalformedJson { .. }
        ));
        assert!(matches!(
            load_bookmarks_typed(directory.path()).unwrap_err(),
            PersistenceError::Read { .. }
        ));
    }

    #[test]
    fn malformed_file_rejects_add_remove_and_alias_without_changing_bytes() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let invalid = b"not bookmark JSON";
        std::fs::write(&path, invalid).unwrap();
        let path = path.to_str().unwrap();

        assert!(append_bookmark(path, "example.com").is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);
        assert!(remove_bookmark(path, "example.com").is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);
        assert!(set_alias(path, "example.com", "alias").is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);
    }

    #[test]
    fn concurrent_adds_both_survive() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = Arc::new(
            directory
                .path()
                .join("bookmarks.json")
                .to_string_lossy()
                .into_owned(),
        );
        let barrier = Arc::new(Barrier::new(3));
        let first = {
            let path = Arc::clone(&path);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                append_bookmark(&path, "first.example").unwrap();
            })
        };
        let second = {
            let path = Arc::clone(&path);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                append_bookmark(&path, "second.example").unwrap();
            })
        };

        barrier.wait();
        first.join().unwrap();
        second.join().unwrap();
        let committed = load_bookmarks(&path).unwrap();
        assert_eq!(committed.len(), 2);
        assert!(committed.iter().any(|entry| entry.url.contains("first")));
        assert!(committed.iter().any(|entry| entry.url.contains("second")));
    }

    #[test]
    fn add_with_alias_updates_existing_entry_in_one_transaction() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let path = path.to_str().unwrap();

        append_bookmark_with_alias(path, "example.com", Some("first")).unwrap();
        append_bookmark_with_alias(path, "example.com", Some("updated")).unwrap();

        assert_eq!(
            load_bookmarks(path).unwrap(),
            vec![bookmark("https://example.com", Some("updated"))]
        );
    }

    #[test]
    fn failed_save_retains_destination_and_cache() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let original = vec![bookmark("https://committed.example", None)];
        std::fs::write(&path, serde_json::to_vec_pretty(&original).unwrap()).unwrap();
        let key = "cached".to_string();
        let cached = vec![Action {
            label: "cached".into(),
            desc: String::new(),
            action: "cached:action".into(),
            args: None,
        }];
        BOOKMARK_CACHE
            .lock()
            .unwrap()
            .insert(key.clone(), cached.clone());

        let result = update_bookmarks_with_save(
            path.to_str().unwrap(),
            |bookmarks| {
                bookmarks.push(bookmark("https://uncommitted.example", None));
                Ok(true)
            },
            |_path, _bookmarks| anyhow::bail!("deterministic save failure"),
        );

        assert!(result.is_err());
        assert_eq!(load_bookmarks(path.to_str().unwrap()).unwrap(), original);
        assert_eq!(
            BOOKMARK_CACHE.lock().unwrap().get(&key).cloned(),
            Some(cached)
        );
    }

    #[test]
    fn invalid_reload_retains_last_good_then_valid_reload_recovers() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let initial = vec![bookmark("https://initial.example", None)];
        let data = Arc::new(Mutex::new(initial.clone()));
        let cache = Arc::new(Mutex::new(LruCache::new(4)));
        std::fs::write(&path, "invalid").unwrap();

        assert!(reload_bookmark_snapshot(path.to_str().unwrap(), &data, &cache).is_err());
        assert_eq!(*data.lock().unwrap(), initial);

        std::fs::remove_file(&path).unwrap();
        assert!(reload_bookmark_snapshot(path.to_str().unwrap(), &data, &cache).is_err());
        assert_eq!(*data.lock().unwrap(), initial);

        let recovered = vec![bookmark("https://recovered.example", Some("Recovered"))];
        std::fs::write(&path, serde_json::to_vec_pretty(&recovered).unwrap()).unwrap();
        assert!(reload_bookmark_snapshot(path.to_str().unwrap(), &data, &cache).unwrap());
        assert!(!reload_bookmark_snapshot(path.to_str().unwrap(), &data, &cache).unwrap());
        assert_eq!(*data.lock().unwrap(), recovered);
    }

    #[test]
    fn committed_mutation_is_visible_to_all_instances_without_watcher_delivery() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let path = path.to_str().unwrap();
        save_bookmarks(path, &[]).unwrap();
        let first = BookmarksPlugin::new_for_path(path);
        let second = BookmarksPlugin::new_for_path(path);

        append_bookmark_with_alias(path, "example.com", Some("Immediate")).unwrap();

        for plugin in [&first, &second] {
            assert!(plugin.search("bm Immediate").iter().any(|action| {
                action.action == "https://example.com" && action.label == "Immediate"
            }));
        }
    }

    #[test]
    fn native_watcher_retains_invalid_and_removed_then_recovers_valid_snapshot() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bookmarks.json");
        let path_text = path.to_str().unwrap();
        let initial = vec![bookmark("https://initial.example", Some("Initial"))];
        save_bookmarks(path_text, &initial).unwrap();
        let plugin = BookmarksPlugin::new_for_path(path_text);
        let (notify_tx, notify_rx) = std::sync::mpsc::channel();
        let _probe = watch_json(&path, move || {
            let _ = notify_tx.send(());
        })
        .unwrap();

        crate::common::atomic_file::save_atomic(&path, b"invalid").unwrap();
        notify_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("malformed replacement should notify");
        assert!(
            plugin
                .search("bm Initial")
                .iter()
                .any(|a| a.label == "Initial")
        );

        while notify_rx.try_recv().is_ok() {}
        std::fs::remove_file(&path).unwrap();
        notify_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("removal should notify");
        assert!(
            plugin
                .search("bm Initial")
                .iter()
                .any(|a| a.label == "Initial")
        );

        while notify_rx.try_recv().is_ok() {}
        let recovered = vec![bookmark("https://recovered.example", Some("Recovered"))];
        crate::common::persistence::save_json_atomic(&path, &recovered).unwrap();
        notify_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("valid atomic replacement should notify");
        let deadline = Instant::now() + Duration::from_secs(3);
        while !plugin
            .search("bm Recovered")
            .iter()
            .any(|action| action.label == "Recovered")
        {
            assert!(
                Instant::now() < deadline,
                "valid watcher reload did not publish"
            );
            std::thread::yield_now();
        }
    }
}
