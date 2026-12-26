//! Browser tab search and switching on Windows using UI Automation.
//!
//! The plugin enumerates `TabItem` elements exposed by browsers via the
//! Windows UI Automation (UIA) tree. This currently works reliably with
//! Chromium-based browsers such as Microsoft Edge and Google Chrome; other
//! browsers may not expose their tabs as `TabItem` controls and will therefore
//! not appear in search results.
//!
//! GPUI restricts enumeration to verified browser windows. The legacy plugin
//! retains its desktop-wide UIA search. Tabs in
//! minimized or non‑UIA compliant windows might be missed, and changes in a
//! browser's accessibility implementation could break enumeration.
//!
//! When activation patterns like `SelectionItem` or `Invoke` are missing or
//! fail, the plugin falls back to simulating a mouse click on the tab's center.
//! This requires the window to be visible and may briefly move the cursor before
//! restoring its position.
//!
//! The plugin is Windows-only; on other platforms it returns no results.
use crate::actions::Action;
use crate::plugin::{Plugin, PluginSearchUpdates};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct BrowserTabsPlugin {
    recalc_each_query: bool,
    cache: imp::BrowserTabsCache,
    last_forced_refresh: Mutex<Option<Instant>>,
}

pub use imp::{BrowserTabReceipt, SelectionError};

mod imp {
    mod checked_switch;
    use super::*;
    pub use checked_switch::SelectionError;
    use once_cell::sync::Lazy;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
    use std::sync::{Mutex, Weak};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};
    use tracing::{error, warn};

    const CACHE_TTL: Duration = Duration::from_secs(2);
    static PRODUCTION_ENUMERATION_ACTIVE: AtomicBool = AtomicBool::new(false);

    struct ProductionEnumerationGuard(&'static AtomicBool);

    impl Drop for ProductionEnumerationGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    #[derive(Clone, Debug)]
    pub(super) struct TabInfo {
        pub(super) window: Option<WindowNativeIdentity>,
        pub(super) title: String,
        pub(super) url: String,
        pub(super) runtime_id: Vec<i32>,
    }

    trait TabProvider: Send + 'static {
        fn enumerate(&mut self) -> Vec<TabInfo>;
    }

    enum ProductionTabProvider {
        LegacyDesktop,
        BrowserWindows,
    }

    impl TabProvider for ProductionTabProvider {
        fn enumerate(&mut self) -> Vec<TabInfo> {
            if PRODUCTION_ENUMERATION_ACTIVE
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return Vec::new();
            }
            let _guard = ProductionEnumerationGuard(&PRODUCTION_ENUMERATION_ACTIVE);
            enumerate_tabs(self)
        }
    }

    struct CacheState {
        tabs: Arc<Vec<TabInfo>>,
        published_ticket: Option<u64>,
        last_refresh: Instant,
        in_flight: bool,
        in_flight_ticket: Option<u64>,
        refresh_disabled: bool,
        messages: Vec<String>,
        shutting_down: bool,
    }

    struct Shared {
        state: Mutex<CacheState>,
        publication: Mutex<()>,
        wake: SyncSender<()>,
        updates: Arc<PluginSearchUpdates>,
    }

    static CURRENT: Lazy<Mutex<Weak<Shared>>> = Lazy::new(|| Mutex::new(Weak::new()));

    pub(super) struct BrowserTabsCache {
        shared: Arc<Shared>,
        worker: Mutex<Option<JoinHandle<()>>>,
    }

    impl BrowserTabsCache {
        pub(super) fn start(updates: Arc<PluginSearchUpdates>) -> Self {
            let cache = Self::start_with_provider(ProductionTabProvider::LegacyDesktop, updates);
            if let Ok(mut current) = CURRENT.lock() {
                *current = Arc::downgrade(&cache.shared);
            }
            cache
        }

        pub(super) fn scoped(updates: Arc<PluginSearchUpdates>) -> Self {
            Self::start_with_provider(ProductionTabProvider::BrowserWindows, updates)
        }

        fn start_with_provider(
            provider: impl TabProvider,
            updates: Arc<PluginSearchUpdates>,
        ) -> Self {
            let (wake, receiver) = sync_channel(1);
            let shared = Arc::new(Shared {
                state: Mutex::new(CacheState {
                    tabs: Arc::new(Vec::new()),
                    published_ticket: None,
                    last_refresh: Instant::now() - Duration::from_secs(60),
                    in_flight: false,
                    in_flight_ticket: None,
                    refresh_disabled: false,
                    shutting_down: false,
                    messages: Vec::new(),
                }),
                publication: Mutex::new(()),
                wake,
                updates,
            });
            let worker_shared = Arc::clone(&shared);
            let worker = thread::Builder::new()
                .name("browser-tabs-refresh".into())
                .spawn(move || {
                    let cleanup = Arc::clone(&worker_shared);
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        run_worker(receiver, worker_shared, provider)
                    }));
                    terminate_worker(&cleanup);
                })
                .expect("start Browser Tabs refresh worker");
            Self {
                shared,
                worker: Mutex::new(Some(worker)),
            }
        }

        pub(super) fn cached_actions(&self, filter: &str, force: bool) -> Vec<Action> {
            if let Some(ticket) = self.request_refresh(force) {
                crate::plugin::record_search_refresh_ticket("browser_tabs", ticket);
            }
            self.snapshot(filter)
        }

        pub(super) fn snapshot(&self, filter: &str) -> Vec<Action> {
            let tabs = self
                .shared
                .state
                .lock()
                .map(|state| Arc::clone(&state.tabs))
                .unwrap_or_default();
            materialize_actions(&tabs, filter)
        }

        pub(super) fn request_refresh(&self, force: bool) -> Option<u64> {
            request_shared(&self.shared, force)
        }

        pub(super) fn clear(&self) {
            clear_shared(&self.shared);
        }

        pub(super) fn take_messages(&self) -> Vec<String> {
            self.shared
                .state
                .lock()
                .map(|mut state| std::mem::take(&mut state.messages))
                .unwrap_or_default()
        }

        pub(super) fn install_snapshot(&self, tabs: Vec<TabInfo>) {
            let _publication = self.shared.publication.lock().ok();
            if let Ok(mut state) = self.shared.state.lock() {
                state.tabs = Arc::new(tabs);
                state.published_ticket = None;
                state.last_refresh = Instant::now();
                state.in_flight = false;
                if let Some(ticket) = state.in_flight_ticket.take() {
                    self.shared.updates.cancel_ticket("browser_tabs", ticket);
                }
                state.refresh_disabled = true;
            }
        }
    }

    impl Drop for BrowserTabsCache {
        fn drop(&mut self) {
            {
                let _publication = self.shared.publication.lock().ok();
                if let Ok(mut state) = self.shared.state.lock() {
                    state.shutting_down = true;
                    if let Some(ticket) = state.in_flight_ticket.take() {
                        self.shared.updates.cancel_ticket("browser_tabs", ticket);
                    }
                }
            }
            let _ = self.shared.wake.try_send(());
            if let Ok(worker) = self.worker.get_mut()
                && let Some(worker) = worker.take()
            {
                // UI Automation FindAll has no cancellation or timeout API. Shutdown is owned and
                // deterministic once an in-progress provider call returns. Reap away from egui so
                // plugin removal cannot block the UI, while acknowledging that Windows cannot
                // preempt a UIA call that is itself hung.
                if worker.is_finished() {
                    let _ = worker.join();
                } else {
                    let _ = thread::Builder::new()
                        .name("browser-tabs-reaper".into())
                        .spawn(move || {
                            let _ = worker.join();
                        });
                }
            }
        }
    }

    fn run_worker(receiver: Receiver<()>, shared: Arc<Shared>, mut provider: impl TabProvider) {
        while receiver.recv().is_ok() {
            let requested = {
                let Ok(state) = shared.state.lock() else {
                    break;
                };
                if state.shutting_down {
                    break;
                }
                let Some(ticket) = state.in_flight_ticket else {
                    continue;
                };
                ticket
            };
            let result = catch_unwind(AssertUnwindSafe(|| provider.enumerate()));
            let panicked = result.is_err();
            let Ok(_publication) = shared.publication.lock() else {
                break;
            };
            let ticket = if let Ok(mut state) = shared.state.lock() {
                if state.shutting_down {
                    break;
                }
                if state.in_flight_ticket != Some(requested) {
                    // Clear revoked this result. A new ticket may already be queued.
                    continue;
                }
                state.in_flight = false;
                if let Ok(tabs) = result {
                    state.tabs = Arc::new(tabs);
                    state.published_ticket = Some(requested);
                    state.last_refresh = Instant::now();
                    state.messages.push("Tab cache refreshed".into());
                } else {
                    state.refresh_disabled = true;
                    state
                        .messages
                        .push("Tab cache refresh stopped unexpectedly".into());
                    error!("browser tab provider panicked");
                }
                state.in_flight_ticket.take()
            } else {
                None
            };
            if let Some(ticket) = ticket {
                if panicked {
                    shared.updates.cancel_ticket("browser_tabs", ticket);
                } else {
                    shared.updates.publish_ticket("browser_tabs", ticket);
                }
            }
            if panicked {
                break;
            }
        }
    }

    fn terminate_worker(shared: &Shared) {
        let _publication = shared
            .publication
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ticket = {
            let mut state = shared
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.in_flight = false;
            state.refresh_disabled = true;
            state.in_flight_ticket.take()
        };
        if let Some(ticket) = ticket {
            shared.updates.cancel_ticket("browser_tabs", ticket);
        }
    }
    fn matches_filter(tab: &TabInfo, filter: &str) -> bool {
        !tab.runtime_id.is_empty()
            && (filter.is_empty()
                || tab.title.to_lowercase().contains(filter)
                || tab.url.to_lowercase().contains(filter))
    }

    fn tab_action(tab: &TabInfo) -> Action {
        let id = tab
            .runtime_id
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join("_");
        Action {
            label: format!("Switch to {}", tab.title),
            desc: if tab.url.is_empty() {
                "Browser Tab".into()
            } else {
                tab.url.clone()
            },
            action: format!("tab:switch:{id}"),
            args: None,
        }
    }

    fn materialize_actions(tabs: &[TabInfo], filter: &str) -> Vec<Action> {
        tabs.iter()
            .filter(|tab| matches_filter(tab, filter))
            .map(tab_action)
            .collect()
    }

    /// Immutable source row. Keeping the publication alive cannot keep the
    /// provider alive or make a superseded snapshot current again.
    #[derive(Clone)]
    pub struct BrowserTabReceipt {
        owner: Weak<Shared>,
        publication: Arc<Vec<TabInfo>>,
        index: usize,
        target: WindowNativeIdentity,
    }

    impl BrowserTabReceipt {
        pub fn target(&self) -> WindowNativeIdentity {
            self.target
        }

        pub fn action(&self) -> Action {
            tab_action(&self.publication[self.index])
        }

        pub fn same_source(&self, other: &Self) -> bool {
            Weak::ptr_eq(&self.owner, &other.owner)
                && Arc::ptr_eq(&self.publication, &other.publication)
                && self.index == other.index
                && self.target == other.target
        }

        pub fn is_current(&self) -> bool {
            self.with_current(|| true)
        }

        fn with_current(&self, claim: impl FnOnce() -> bool) -> bool {
            let Some(shared) = self.owner.upgrade() else {
                return false;
            };
            let Ok(_publication) = shared.publication.lock() else {
                return false;
            };
            let current = shared.state.lock().is_ok_and(|state| {
                !state.shutting_down && Arc::ptr_eq(&state.tabs, &self.publication)
            });
            current && claim()
        }

        fn handoff_after_selection(
            &self,
            claim: impl FnOnce() -> bool,
            activate: impl FnOnce() -> bool,
        ) -> bool {
            // Commit the distinct foreground effect against the same publication.
            // The native activation backend can re-enter is_current after release.
            self.with_current(claim) && activate()
        }

        /// Worker-only. Both one-shot claims must be nonblocking and must not
        /// re-enter this cache. Native handoff runs outside the publication lock.
        pub fn select(
            &self,
            action: &Action,
            claim: impl FnOnce() -> bool,
            claim_handoff: impl FnOnce() -> bool,
            handoff: impl FnOnce() -> bool,
        ) -> Result<(), SelectionError> {
            if self.action() != *action || !self.is_current() {
                return Err(SelectionError::Changed);
            }
            checked_switch::select_tab(
                self.target,
                &self.publication[self.index].runtime_id,
                || self.with_current(claim),
                || self.handoff_after_selection(claim_handoff, handoff),
            )?;
            if !self.is_current() {
                return Err(SelectionError::Unconfirmed);
            }
            Ok(())
        }
    }

    impl BrowserTabsCache {
        pub(super) fn publication_ticket(&self) -> Option<u64> {
            self.shared.state.lock().ok()?.published_ticket
        }

        /// Resolve only the admitted census. An empty successful census is
        /// terminal too, and a later refresh cannot satisfy an older waiter.
        pub(super) fn terminal_rows(&self, ticket: u64, filter: &str)
            -> Option<Option<Vec<(Action, BrowserTabReceipt)>>> {
            let _publication = self.shared.publication.lock().ok()?;
            if !self.shared.updates.ticket_resolved("browser_tabs", ticket) { return None; }
            let current = self.shared.state.lock().ok().is_some_and(|state|
                !state.shutting_down && state.published_ticket == Some(ticket));
            Some(current.then(|| self.checked_rows(filter)))
        }

        pub(super) fn projected_rows(&self, filter: &str) -> (Option<u64>, Vec<(Action, BrowserTabReceipt)>) {
            let Ok(_publication) = self.shared.publication.lock() else { return (None, Vec::new()); };
            (self.publication_ticket(), self.checked_rows(filter))
        }

        pub(super) fn checked_rows(&self, filter: &str) -> Vec<(Action, BrowserTabReceipt)> {
            let Ok(state) = self.shared.state.lock() else {
                return Vec::new();
            };
            let publication = state.tabs.clone();
            drop(state);
            // Runtime IDs are the stock wire format. Reject collisions even
            // when the current query hides a second row with the same ID.
            let mut ids = std::collections::HashMap::new();
            for row in publication.iter() {
                *ids.entry(row.runtime_id.as_slice()).or_insert(0usize) += 1;
            }
            publication
                .iter()
                .enumerate()
                .filter_map(|(index, row)| {
                    let target = row.window?;
                    if !matches_filter(row, filter) || ids[row.runtime_id.as_slice()] != 1 {
                        return None;
                    }
                    Some((
                        tab_action(row),
                        BrowserTabReceipt {
                            owner: Arc::downgrade(&self.shared),
                            publication: publication.clone(),
                            index,
                            target,
                        },
                    ))
                })
                .collect()
        }
    }

    fn current() -> Option<Arc<Shared>> {
        CURRENT.lock().ok()?.upgrade()
    }

    pub(super) fn take_current_messages() -> Vec<String> {
        let Some(shared) = current() else {
            return Vec::new();
        };
        shared
            .state
            .lock()
            .map(|mut state| std::mem::take(&mut state.messages))
            .unwrap_or_default()
    }

    pub(super) fn rebuild_current() {
        if let Some(shared) = current() {
            request_shared(&shared, true);
        }
    }

    fn request_shared(shared: &Shared, force: bool) -> Option<u64> {
        let _publication = shared.publication.lock().ok()?;
        let Ok(mut state) = shared.state.lock() else {
            return None;
        };
        if state.shutting_down
            || state.refresh_disabled
            || (!force && state.last_refresh.elapsed() <= CACHE_TTL)
        {
            return None;
        }
        let ticket = shared.updates.schedule_or_join("browser_tabs");
        if !ticket.start {
            return Some(ticket.id);
        }
        state.in_flight = true;
        state.in_flight_ticket = Some(ticket.id);
        // A queued wake from a revoked request can service its successor.
        if let Err(std::sync::mpsc::TrySendError::Disconnected(_)) = shared.wake.try_send(()) {
            state.in_flight = false;
            state.in_flight_ticket = None;
            state.refresh_disabled = true;
            drop(state);
            shared.updates.cancel_ticket("browser_tabs", ticket.id);
            return None;
        }
        Some(ticket.id)
    }

    fn clear_shared(shared: &Shared) {
        let Ok(_publication) = shared.publication.lock() else {
            return;
        };
        let ticket = if let Ok(mut state) = shared.state.lock() {
            state.tabs = Arc::new(Vec::new());
            state.published_ticket = None;
            state.last_refresh = Instant::now() - Duration::from_secs(60);
            state.messages.push("Tab cache cleared".into());
            state.in_flight = false;
            state.in_flight_ticket.take()
        } else {
            return;
        };
        if let Some(ticket) = ticket {
            shared.updates.cancel_ticket("browser_tabs", ticket);
        } else {
            shared.updates.notify("browser_tabs");
        }
    }

    pub(super) fn clear_current() {
        if let Some(shared) = current() {
            clear_shared(&shared);
        }
    }

    static LAST_ENUM_ERR: Lazy<Mutex<Instant>> =
        Lazy::new(|| Mutex::new(Instant::now() - Duration::from_secs(60)));

    fn log_enum_error(msg: &str, err: windows::core::Error) {
        if let Ok(mut last) = LAST_ENUM_ERR.lock()
            && last.elapsed() > Duration::from_secs(30)
        {
            error!(?err, "BrowserTabsPlugin: {msg}");
            *last = Instant::now();
        }
    }

    use crate::window_catalog::{WindowNativeIdentity, native_window_identity};
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::UI::Accessibility::{
        IUIAutomation, IUIAutomationCondition, IUIAutomationElement, UIA_CONTROLTYPE_ID,
    };

    const BROWSER_CLASS: &str = "Chrome_WidgetWin_1";

    fn supported_browser(class: &str, path: &str) -> bool {
        let exe = path.rsplit(['\\', '/']).next().unwrap_or_default();
        class == BROWSER_CLASS
            && (exe.eq_ignore_ascii_case("chrome.exe") || exe.eq_ignore_ascii_case("msedge.exe"))
    }

    fn browser_identity(hwnd: HWND) -> Option<WindowNativeIdentity> {
        use crate::multi_manager::win::{window_class_name, window_process_path};
        use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, IsWindowVisible};
        let handle = hwnd.0 as usize;
        let native = native_window_identity(handle)?;
        let class = window_class_name(handle)?;
        if !unsafe { IsWindowVisible(hwnd) }.as_bool()
            || unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd
            || class != BROWSER_CLASS
            || !supported_browser(&class, &window_process_path(handle)?)
            || native_window_identity(handle)? != native
        {
            return None;
        }
        Some(native)
    }

    fn top_level_handles() -> Vec<HWND> {
        use windows::Win32::UI::WindowsAndMessaging::EnumWindows;
        unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> BOOL {
            // EnumWindows calls synchronously with the vector supplied below.
            unsafe { &mut *(param.0 as *mut Vec<HWND>) }.push(hwnd);
            BOOL(1)
        }
        let mut handles = Vec::new();
        let param = LPARAM((&mut handles as *mut Vec<HWND>) as isize);
        if let Err(error) = unsafe { EnumWindows(Some(collect), param) } {
            log_enum_error("EnumWindows failed", error);
            return Vec::new();
        }
        handles
    }

    fn enumerate_tabs(scope: &ProductionTabProvider) -> Vec<TabInfo> {
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        };
        use windows::Win32::UI::Accessibility::*;
        use windows::core::VARIANT;

        let mut out = Vec::new();
        unsafe {
            if let Err(e) = CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() {
                log_enum_error("CoInitializeEx failed", e);
                return out;
            }
            let automation = match CoCreateInstance::<_, IUIAutomation>(
                &CUIAutomation,
                None,
                CLSCTX_INPROC_SERVER,
            ) {
                Ok(value) => value,
                Err(e) => {
                    log_enum_error("CoCreateInstance(IUIAutomation) failed", e);
                    CoUninitialize();
                    return out;
                }
            };
            let cond = match automation.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_TabItemControlTypeId.0),
            ) {
                Ok(value) => value,
                Err(e) => {
                    warn!(?e, "BrowserTabsPlugin: CreatePropertyCondition failed");
                    drop(automation);
                    CoUninitialize();
                    return out;
                }
            };
            match scope {
                ProductionTabProvider::LegacyDesktop => match automation.GetRootElement() {
                    Ok(root) => collect_tabs(&automation, &root, &cond, None, &mut out),
                    Err(e) => log_enum_error("GetRootElement failed", e),
                },
                ProductionTabProvider::BrowserWindows => {
                    for hwnd in top_level_handles() {
                        let Some(identity) = browser_identity(hwnd) else {
                            continue;
                        };
                        let Ok(root) = automation.ElementFromHandle(hwnd) else {
                            continue;
                        };
                        if root.CurrentNativeWindowHandle().ok() != Some(hwnd)
                            || root.CurrentProcessId().ok() != Some(identity.pid as i32)
                            || browser_identity(hwnd) != Some(identity)
                        {
                            continue;
                        }
                        let start = out.len();
                        collect_tabs(&automation, &root, &cond, Some(identity), &mut out);
                        if browser_identity(hwnd) != Some(identity) {
                            out.truncate(start);
                        }
                    }
                }
            }
            drop(cond);
            drop(automation);
            CoUninitialize();
        }
        out
    }

    struct ChromeNode {
        pid: i32,
        kind: UIA_CONTROLTYPE_ID,
        class: String,
        verified_root: bool,
    }

    // Chromium Views exports the class name separately from the localized Name.
    // Require the native Tab and its tab-list region, then prove the rest of the
    // raw ancestry reaches this exact window without passing through web content.
    fn trusted_tab_path(pid: i32, path: impl Iterator<Item = ChromeNode>) -> bool {
        use windows::Win32::UI::Accessibility::*;
        let mut strip = false;
        for (depth, node) in path.take(32).enumerate() {
            if node.pid != pid || node.kind == UIA_DocumentControlTypeId {
                return false;
            }
            if node.verified_root {
                return strip;
            }
            if depth == 0 {
                if node.kind != UIA_TabItemControlTypeId || node.class != "Tab" {
                    return false;
                }
            } else if node.kind == UIA_TabControlTypeId {
                if strip
                    || !matches!(
                        node.class.as_str(),
                        "TabStripRegionView" | "HorizontalTabStripRegionView"
                    )
                {
                    return false;
                }
                strip = true;
            } else if node.kind == UIA_TabItemControlTypeId
                || matches!(
                    node.class.as_str(),
                    "WebView" | "ContentsContainerView" | "Chrome_RenderWidgetHostHWND"
                )
            {
                return false;
            }
        }
        false
    }

    fn is_browser_tab(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        element: &IUIAutomationElement,
        expected: WindowNativeIdentity,
    ) -> bool {
        // Walk the raw tree so a filtered control view cannot skip a Document.
        // Any unavailable property, disconnection or incomplete path fails closed.
        unsafe {
            let Ok(walker) = automation.RawViewWalker() else {
                return false;
            };
            let mut current = Some(element.clone());
            let path = std::iter::from_fn(|| {
                let node = current.take()?;
                let verified_root = automation.CompareElements(&node, root).ok()?.as_bool();
                if verified_root {
                    if node.CurrentNativeWindowHandle().ok()?.0 as usize != expected.hwnd {
                        return None;
                    }
                } else {
                    current = Some(walker.GetParentElement(&node).ok()?);
                }
                Some(ChromeNode {
                    pid: node.CurrentProcessId().ok()?,
                    kind: node.CurrentControlType().ok()?,
                    class: node.CurrentClassName().ok()?.to_string(),
                    verified_root,
                })
            });
            trusted_tab_path(expected.pid as i32, path)
                && native_window_identity(expected.hwnd) == Some(expected)
        }
    }

    fn collect_tabs(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        cond: &IUIAutomationCondition,
        identity: Option<WindowNativeIdentity>,
        out: &mut Vec<TabInfo>,
    ) {
        use windows::Win32::UI::Accessibility::*;
        use windows::core::BSTR;
        unsafe {
            let tabs = match root.FindAll(TreeScope_Subtree, cond) {
                Ok(value) => value,
                Err(e) => {
                    warn!(?e, "BrowserTabsPlugin: FindAll failed");
                    return;
                }
            };
            let count = match tabs.Length() {
                Ok(value) => value,
                Err(e) => {
                    warn!(?e, "BrowserTabsPlugin: tabs.Length failed");
                    return;
                }
            };
            for i in 0..count {
                let elem = match tabs.GetElement(i) {
                    Ok(value) => value,
                    Err(e) => {
                        warn!(?e, "BrowserTabsPlugin: GetElement failed");
                        continue;
                    }
                };
                if let Some(expected) = identity {
                    if native_window_identity(expected.hwnd) != Some(expected) {
                        return;
                    }
                    if !is_browser_tab(automation, root, &elem, expected) {
                        continue;
                    }
                }
                let title = elem.CurrentName().unwrap_or_default().to_string();
                let mut url = String::new();
                if let Ok(value) =
                    elem.GetCurrentPropertyValue(UIA_LegacyIAccessibleValuePropertyId)
                    && let Ok(bstr) = BSTR::try_from(&value)
                {
                    url = bstr.to_string();
                }
                if let Some(runtime_id) = checked_switch::runtime_id(&elem) {
                    out.push(TabInfo {
                        window: identity,
                        title,
                        url,
                        runtime_id,
                    });
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::mpsc::{Sender, TryRecvError, channel};

        struct ControlledProvider {
            started: Sender<()>,
            release: Receiver<Vec<TabInfo>>,
        }

        struct DropControlledProvider {
            started: Sender<()>,
            release: Receiver<Vec<TabInfo>>,
            finished: Sender<()>,
        }

        impl TabProvider for DropControlledProvider {
            fn enumerate(&mut self) -> Vec<TabInfo> {
                self.started.send(()).unwrap();
                let tabs = self.release.recv().unwrap();
                self.finished.send(()).unwrap();
                tabs
            }
        }

        impl TabProvider for ControlledProvider {
            fn enumerate(&mut self) -> Vec<TabInfo> {
                self.started.send(()).unwrap();
                self.release.recv().unwrap()
            }
        }

        #[test]
        fn gesture_census_resolves_only_its_exact_publication() {
            let (started_tx, started_rx) = channel();
            let (release_tx, release_rx) = channel();
            let (wake_tx, wake_rx) = channel();
            let updates = Arc::new(PluginSearchUpdates::default());
            updates.set_repaint_callback(Arc::new(move || { let _ = wake_tx.send(()); }));
            let cache = BrowserTabsCache::start_with_provider(
                ControlledProvider { started: started_tx, release: release_rx }, updates,
            );
            let first = cache.request_refresh(false).unwrap();
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(cache.terminal_rows(first, "docs").is_none());
            release_tx.send(Vec::new()).unwrap();
            wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(cache.terminal_rows(first, "docs").unwrap().unwrap().is_empty());

            let cancelled = cache.request_refresh(true).unwrap();
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            cache.clear();
            wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(cache.terminal_rows(cancelled, "docs").unwrap().is_none());
            let next = cache.request_refresh(true).unwrap();
            release_tx.send(Vec::new()).unwrap();
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            release_tx.send(vec![TabInfo {
                window: Some(WindowNativeIdentity { hwnd: 17, pid: 19, tid: 23 }),
                title: "Docs".into(), url: String::new(), runtime_id: vec![1, 2],
            }]).unwrap();
            wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(cache.terminal_rows(first, "docs").unwrap().is_none());
            assert!(cache.terminal_rows(cancelled, "docs").unwrap().is_none());
            let (_, receipt) = cache.terminal_rows(next, "docs").unwrap().unwrap().pop().unwrap();
            let (_, same) = cache.checked_rows("docs").pop().unwrap();
            assert!(receipt.same_source(&same));
            cache.clear();
            assert!(!receipt.is_current());
            assert!(cache.terminal_rows(next, "docs").unwrap().is_none());
        }

        #[test]
        fn checked_rows_reject_collisions_replacement_forgery_and_retired_owner() {
            let cache = BrowserTabsCache::start_with_provider(
                PanicProvider,
                Arc::new(PluginSearchUpdates::default()),
            );
            let row = |hwnd, title: &str| TabInfo {
                window: Some(WindowNativeIdentity {
                    hwnd,
                    pid: 19,
                    tid: 23,
                }),
                title: title.into(),
                url: "https://example.test/docs".into(),
                runtime_id: vec![17, -3],
            };
            cache.install_snapshot(vec![row(1, "First"), row(2, "Other")]);
            assert!(cache.checked_rows("first").is_empty());
            cache.install_snapshot(vec![row(1, "First")]);
            let (mut action, receipt) = cache.checked_rows("docs").pop().unwrap();
            assert_eq!(action.action, "tab:switch:17_-3");
            assert_eq!(receipt.target().hwnd, 1);
            assert!(receipt.is_current());
            action.label.push('!');
            assert_eq!(
                receipt.select(
                    &action,
                    || panic!("forged claim"),
                    || panic!("forged activation claim"),
                    || panic!("forged handoff")
                ),
                Err(SelectionError::Changed)
            );
            cache.install_snapshot(vec![row(2, "First")]);
            assert!(!receipt.with_current(|| panic!("replaced claim")));
            let (_, replacement) = cache.checked_rows("").pop().unwrap();
            assert_eq!(receipt.action(), replacement.action());
            assert_ne!(receipt.target(), replacement.target());
            // Selection and readback may already have completed when Clear
            // arrives. The independent foreground claim must still fail.
            assert!(replacement.with_current(|| true));
            cache.clear();
            assert!(!replacement.handoff_after_selection(
                || panic!("claimed a retired publication"),
                || panic!("activated a retired publication")
            ));
            assert!(!replacement.is_current());
            cache.install_snapshot(vec![row(1, "First")]);
            let (_, last) = cache.checked_rows("").pop().unwrap();
            assert!(!last.handoff_after_selection(|| false, || panic!("revoked handoff")));
            assert!(last.handoff_after_selection(|| true, || last.is_current()));
            drop(cache);
            assert!(!last.is_current());
        }

        #[test]
        fn same_process_document_cannot_impersonate_the_browser_tab_strip() {
            use windows::Win32::UI::Accessibility::*;
            let node = |kind, class: &str, verified_root| ChromeNode {
                pid: 400,
                kind,
                class: class.into(),
                verified_root,
            };
            let tab = || node(UIA_TabItemControlTypeId, "Tab", false);
            let strip = || node(UIA_TabControlTypeId, "HorizontalTabStripRegionView", false);
            let root = || node(UIA_WindowControlTypeId, BROWSER_CLASS, true);
            let document = node(UIA_DocumentControlTypeId, "", false);
            assert!(trusted_tab_path(400, [tab(), strip(), root()].into_iter()));
            assert!(!trusted_tab_path(
                400,
                [tab(), strip(), document, root()].into_iter()
            ));
            let generic = node(UIA_TabControlTypeId, "TabControl", false);
            assert!(!trusted_tab_path(400, [tab(), generic, root()].into_iter()));
            assert!(!trusted_tab_path(400, [tab(), strip()].into_iter()));
            assert!(!trusted_tab_path(400, [tab(), root()].into_iter()));
        }

        #[test]
        fn scoped_browser_requires_matching_executable_and_window_class() {
            assert!(supported_browser(BROWSER_CLASS, r"C:\Browser\Chrome.EXE"));
            assert!(supported_browser(BROWSER_CLASS, r"C:\Browser\msedge.exe"));
            assert!(!supported_browser(
                BROWSER_CLASS,
                r"C:\Browser\otherchrome.exe"
            ));
            assert!(!supported_browser(
                "CabinetWClass",
                r"C:\Browser\chrome.exe"
            ));
            assert!(!supported_browser(BROWSER_CLASS, ""));
        }

        #[test]
        fn clear_revokes_exact_ticket_and_keeps_other_instance_untouched() {
            let (started_tx, started_rx) = channel();
            let (release_tx, release_rx) = channel();
            let (wake_tx, wake_rx) = channel();
            let updates = Arc::new(PluginSearchUpdates::default());
            updates.set_repaint_callback(Arc::new(move || wake_tx.send(()).unwrap()));
            let plugin = BrowserTabsPlugin {
                recalc_each_query: false,
                cache: BrowserTabsCache::start_with_provider(
                    ControlledProvider {
                        started: started_tx,
                        release: release_rx,
                    },
                    Arc::clone(&updates),
                ),
                last_forced_refresh: Mutex::new(None),
            };
            let other = BrowserTabsCache::start_with_provider(
                PanicProvider,
                Arc::new(PluginSearchUpdates::default()),
            );
            let tab = |id| TabInfo {
                window: None,
                title: format!("Docs {id}"),
                url: String::new(),
                runtime_id: vec![id],
            };
            other.install_snapshot(vec![tab(7)]);
            let (rows, first) = plugin.search_tabs("tab Docs");
            assert!(rows.is_empty());
            let first = first.unwrap();
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(plugin.rebuild_tabs(), Some(first));
            plugin.clear_tabs();
            wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(updates.ticket_resolved("browser_tabs", first));
            assert!(plugin.cached_tab_actions("").is_empty());
            assert_eq!(updates.active_ticket("browser_tabs"), None);
            let next = plugin.rebuild_tabs().unwrap();
            assert_ne!(next, first);
            release_tx.send(vec![tab(1)]).unwrap();
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(plugin.cached_tab_actions("").is_empty());
            assert_eq!(updates.active_ticket("browser_tabs"), Some(next));
            assert_eq!(updates.published_ticket("browser_tabs"), None);
            assert_eq!(plugin.take_tab_messages(), ["Tab cache cleared"]);
            release_tx.send(vec![tab(2)]).unwrap();
            wake_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(updates.published_ticket("browser_tabs"), Some(next));
            assert_eq!(plugin.cached_tab_actions("DOCS")[0].action, "tab:switch:2");
            assert_eq!(other.snapshot("")[0].action, "tab:switch:7");
            assert_eq!(updates.generation(), 2);
        }

        #[test]
        fn refresh_is_nonblocking_single_flight_notifies_and_shuts_down() {
            let (started_tx, started_rx) = channel();
            let (release_tx, release_rx) = channel();
            let (repaint_tx, repaint_rx) = channel();
            let updates = Arc::new(PluginSearchUpdates::default());
            updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
            let cache = BrowserTabsCache::start_with_provider(
                ControlledProvider {
                    started: started_tx,
                    release: release_rx,
                },
                Arc::clone(&updates),
            );
            assert!(cache.cached_actions("", false).is_empty());
            let ticket = updates.active_ticket("browser_tabs").unwrap();
            started_rx.recv().unwrap();
            assert!(cache.cached_actions("", true).is_empty());
            assert_eq!(updates.active_ticket("browser_tabs"), Some(ticket));
            assert!(matches!(started_rx.try_recv(), Err(TryRecvError::Empty)));
            release_tx
                .send(vec![TabInfo {
                    window: None,
                    title: "Documentation".into(),
                    url: "https://example.test/docs".into(),
                    runtime_id: vec![1, 2],
                }])
                .unwrap();
            repaint_rx.recv().unwrap();
            assert_eq!(updates.generation(), 1);
            assert_eq!(updates.active_ticket("browser_tabs"), None);
            assert_eq!(updates.published_ticket("browser_tabs"), Some(ticket));
            let actions = cache.cached_actions("doc", false);
            assert_eq!(actions.len(), 1);
            assert_eq!(actions[0].action, "tab:switch:1_2");
            assert_eq!(updates.active_ticket("browser_tabs"), None);
            drop(cache);
        }

        #[test]
        fn populated_snapshot_filters_without_discovery() {
            let updates = Arc::new(PluginSearchUpdates::default());
            let cache = BrowserTabsCache::start_with_provider(
                ControlledProvider {
                    started: channel().0,
                    release: channel().1,
                },
                updates,
            );
            cache.install_snapshot(vec![TabInfo {
                window: None,
                title: "Release notes".into(),
                url: "https://example.test/release".into(),
                runtime_id: vec![7],
            }]);
            assert_eq!(cache.cached_actions("release", false).len(), 1);
            drop(cache);
        }

        #[test]
        fn explicit_rebuild_acquires_publishes_and_notifies_ticket() {
            let (started_tx, started_rx) = channel();
            let (release_tx, release_rx) = channel();
            let (repaint_tx, repaint_rx) = channel();
            let updates = Arc::new(PluginSearchUpdates::default());
            updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
            let cache = BrowserTabsCache::start_with_provider(
                ControlledProvider {
                    started: started_tx,
                    release: release_rx,
                },
                Arc::clone(&updates),
            );
            let ticket = cache.request_refresh(true).unwrap();
            assert_eq!(updates.active_ticket("browser_tabs"), Some(ticket));
            started_rx.recv().unwrap();
            release_tx.send(Vec::new()).unwrap();
            repaint_rx.recv().unwrap();
            assert_eq!(updates.published_ticket("browser_tabs"), Some(ticket));
            assert!(updates.ticket_resolved("browser_tabs", ticket));
            drop(cache);
        }

        #[test]
        fn drop_while_blocked_resolves_ticket_and_suppresses_stale_publication() {
            let (started_tx, started_rx) = channel();
            let (release_tx, release_rx) = channel();
            let (finished_tx, finished_rx) = channel();
            let (repaint_tx, repaint_rx) = channel();
            let updates = Arc::new(PluginSearchUpdates::default());
            updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
            let cache = BrowserTabsCache::start_with_provider(
                DropControlledProvider {
                    started: started_tx,
                    release: release_rx,
                    finished: finished_tx,
                },
                Arc::clone(&updates),
            );
            assert!(cache.cached_actions("", false).is_empty());
            started_rx.recv().unwrap();
            drop(cache);
            repaint_rx.recv().unwrap();
            release_tx
                .send(vec![TabInfo {
                    window: None,
                    title: "stale".into(),
                    url: String::new(),
                    runtime_id: vec![9],
                }])
                .unwrap();
            finished_rx.recv().unwrap();
            while Arc::strong_count(&updates) > 1 {
                std::thread::yield_now();
            }
            assert_eq!(updates.generation(), 1);
            assert!(matches!(repaint_rx.try_recv(), Err(TryRecvError::Empty)));
        }

        struct PanicProvider;

        impl TabProvider for PanicProvider {
            fn enumerate(&mut self) -> Vec<TabInfo> {
                panic!("controlled browser tab provider panic")
            }
        }

        #[test]
        fn provider_panic_resolves_ticket_and_disables_rearming() {
            let (repaint_tx, repaint_rx) = channel();
            let updates = Arc::new(PluginSearchUpdates::default());
            updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
            let cache = BrowserTabsCache::start_with_provider(PanicProvider, Arc::clone(&updates));

            cache.cached_actions("", false);
            repaint_rx.recv().unwrap();
            let state = cache.shared.state.lock().unwrap();
            assert!(state.refresh_disabled);
            assert!(!state.in_flight);
            drop(state);
            assert_eq!(updates.active_ticket("browser_tabs"), None);
            let generation = updates.generation();
            for _ in 0..4 {
                cache.cached_actions("", false);
            }
            assert_eq!(updates.generation(), generation);
            assert!(matches!(repaint_rx.try_recv(), Err(TryRecvError::Empty)));
        }

        #[test]
        fn disconnected_request_channel_cancels_once_and_stays_terminal() {
            let (wake, receiver) = sync_channel(1);
            drop(receiver);
            let (repaint_tx, repaint_rx) = channel();
            let updates = Arc::new(PluginSearchUpdates::default());
            updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
            let cache = BrowserTabsCache {
                shared: Arc::new(Shared {
                    state: Mutex::new(CacheState {
                        tabs: Arc::new(Vec::new()),
                        published_ticket: None,
                        last_refresh: Instant::now() - Duration::from_secs(60),
                        in_flight: false,
                        in_flight_ticket: None,
                        refresh_disabled: false,
                        messages: Vec::new(),
                        shutting_down: false,
                    }),
                    publication: Mutex::new(()),
                    wake,
                    updates: Arc::clone(&updates),
                }),
                worker: Mutex::new(None),
            };

            cache.cached_actions("", false);
            repaint_rx.recv().unwrap();
            let generation = updates.generation();
            for _ in 0..4 {
                cache.cached_actions("", false);
            }
            assert!(cache.shared.state.lock().unwrap().refresh_disabled);
            assert_eq!(updates.generation(), generation);
            assert!(matches!(repaint_rx.try_recv(), Err(TryRecvError::Empty)));
        }
        #[test]
        fn recalc_each_query_coalesces_many_consumer_filters_per_cache_epoch() {
            let (started_tx, started_rx) = channel();
            let (release_tx, release_rx) = channel();
            let updates = Arc::new(PluginSearchUpdates::default());
            let plugin = super::super::BrowserTabsPlugin {
                recalc_each_query: true,
                cache: BrowserTabsCache::start_with_provider(
                    ControlledProvider {
                        started: started_tx,
                        release: release_rx,
                    },
                    Arc::clone(&updates),
                ),
                last_forced_refresh: Mutex::new(None),
            };

            assert!(plugin.search("tab docs").is_empty());
            started_rx.recv().unwrap();
            release_tx
                .send(vec![TabInfo {
                    window: None,
                    title: "Docs".into(),
                    url: "https://example.test/docs".into(),
                    runtime_id: vec![1],
                }])
                .unwrap();
            while updates.generation() == 0 {
                std::thread::yield_now();
            }

            // Launcher notifier requery repeats the exact query.
            assert_eq!(plugin.search("tab docs").len(), 1);
            // PluginHome uses this exact helper to materialize its pinned search preview.
            assert_eq!(
                crate::dashboard::widgets::plugin_home::search_plugin_actions(&plugin, "tab docs")
                    .len(),
                1
            );
            assert!(matches!(started_rx.try_recv(), Err(TryRecvError::Empty)));

            for index in 0..40 {
                let _ = plugin.search(&format!("tab consumer-{index}"));
            }
            assert!(matches!(started_rx.try_recv(), Err(TryRecvError::Empty)));
        }
    }
}

impl BrowserTabsPlugin {
    /// One scoped worker per enabled GPUI provider. The callback should only
    /// enqueue a wake, since it can run on the worker or during cancellation.
    pub fn for_gpui(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(wake);
        Self {
            recalc_each_query: false,
            cache: imp::BrowserTabsCache::scoped(updates),
            last_forced_refresh: Mutex::new(None),
        }
    }

    /// Admit a full launcher query and return its exact refresh ticket, even
    /// when the worker has already finished by the time the caller receives it.
    pub fn search_tabs(&self, query: &str) -> (Vec<Action>, Option<u64>) {
        let (actions, tickets) =
            crate::plugin::capture_search_refresh_tickets(|| self.search(query));
        (
            actions,
            tickets
                .into_iter()
                .find_map(|(source, ticket)| (source == "browser_tabs").then_some(ticket)),
        )
    }

    /// Passive readback after a wake or Clear. Only an admitted search_tabs
    /// query or explicit rebuild should initiate browser discovery.
    pub fn cached_tab_actions(&self, filter: &str) -> Vec<Action> {
        self.cache.snapshot(&filter.trim().to_lowercase())
    }

    pub fn checked_tab_rows(&self, filter: &str) -> Vec<(Action, BrowserTabReceipt)> {
        self.cache.checked_rows(&filter.trim().to_lowercase())
    }

    pub fn projected_tab_rows(&self, filter: &str) -> (Option<u64>, Vec<(Action, BrowserTabReceipt)>) {
        self.cache.projected_rows(&filter.trim().to_lowercase())
    }

    pub fn tab_publication_ticket(&self) -> Option<u64> { self.cache.publication_ticket() }

    pub fn terminal_tab_rows(&self, ticket: u64, filter: &str)
        -> Option<Option<Vec<(Action, BrowserTabReceipt)>>> {
        self.cache.terminal_rows(ticket, &filter.trim().to_lowercase())
    }

    pub fn rebuild_tabs(&self) -> Option<u64> {
        self.cache.request_refresh(true)
    }

    pub fn clear_tabs(&self) {
        self.cache.clear();
    }

    pub fn take_tab_messages(&self) -> Vec<String> {
        self.cache.take_messages()
    }

    pub(crate) fn with_updates(updates: Arc<PluginSearchUpdates>) -> Self {
        Self {
            recalc_each_query: false,
            cache: imp::BrowserTabsCache::start(updates),
            last_forced_refresh: Mutex::new(None),
        }
    }

    #[doc(hidden)]
    pub fn with_cached_tabs_for_benchmark(
        tabs: impl IntoIterator<Item = (String, String, Vec<i32>)>,
    ) -> Self {
        let plugin = Self::default();
        plugin.cache.install_snapshot(
            tabs.into_iter()
                .map(|(title, url, runtime_id)| imp::TabInfo {
                    window: None,
                    title,
                    url,
                    runtime_id,
                })
                .collect(),
        );
        plugin
    }
}

impl Default for BrowserTabsPlugin {
    fn default() -> Self {
        Self::with_updates(Arc::new(PluginSearchUpdates::default()))
    }
}

impl Plugin for BrowserTabsPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        const PREFIX: &str = "tab";
        let trimmed = query.trim();
        let rest = match crate::common::strip_prefix_ci(trimmed, PREFIX) {
            Some(r) => r.trim(),
            None => return Vec::new(),
        };

        if rest.eq_ignore_ascii_case("clear") {
            return vec![Action {
                label: "Clear tab cache".into(),
                desc: "Remove cached browser tabs".into(),
                action: "tab:clear".into(),
                args: None,
            }];
        }
        if rest.eq_ignore_ascii_case("cache") {
            return vec![Action {
                label: "Rebuild tab cache".into(),
                desc: "Enumerate browser tabs".into(),
                action: "tab:cache".into(),
                args: None,
            }];
        }

        let filter = rest.to_lowercase();

        let force = self.recalc_each_query
            && self
                .last_forced_refresh
                .lock()
                .map(|mut last| {
                    const FORCE_COOLDOWN: Duration = Duration::from_secs(2);
                    let due = last.is_none_or(|instant| instant.elapsed() >= FORCE_COOLDOWN);
                    if due {
                        *last = Some(Instant::now());
                    }
                    due
                })
                .unwrap_or(false);
        self.cache.cached_actions(&filter, force)
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Switch between browser tabs (prefix: `tab`). Uses UI Automation and may simulate a mouse click when activation patterns are unsupported"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "tab".into(),
                desc: "Browser tabs".into(),
                action: "query:tab ".into(),
                args: None,
            },
            Action {
                label: "tab cache".into(),
                desc: "Rebuild browser tab cache".into(),
                action: "tab:cache".into(),
                args: None,
            },
            Action {
                label: "tab clear".into(),
                desc: "Clear browser tab cache".into(),
                action: "tab:clear".into(),
                args: None,
            },
        ]
    }

    fn default_settings(&self) -> Option<serde_json::Value> {
        serde_json::to_value(BrowserTabsPluginSettings {
            recalc_each_query: self.recalc_each_query,
        })
        .ok()
    }

    fn apply_settings(&mut self, value: &serde_json::Value) {
        if let Ok(cfg) = serde_json::from_value::<BrowserTabsPluginSettings>(value.clone()) {
            self.recalc_each_query = cfg.recalc_each_query;
            if let Ok(last) = self.last_forced_refresh.get_mut() {
                *last = None;
            }
        }
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, value: &mut serde_json::Value) {
        let mut cfg: BrowserTabsPluginSettings =
            serde_json::from_value(value.clone()).unwrap_or_default();
        let response = ui.checkbox(
            &mut cfg.recalc_each_query,
            "Recalculate cache on each query",
        );
        crate::settings_editor::render::observe_scoped_settings_navigation_response(
            ui,
            &response,
            "plugin.browser_tabs.recalculate_each_query",
            crate::gui::jump_mode::TargetKind::Checkbox,
        );
        ui.label(
            "If UI Automation can't activate a tab, a mouse click is simulated and the cursor may briefly move",
        );
        self.recalc_each_query = cfg.recalc_each_query;
        if let Ok(v) = serde_json::to_value(&cfg) {
            *value = v;
        } else {
            tracing::error!("failed to serialize browser tabs settings");
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct BrowserTabsPluginSettings {
    #[serde(default)]
    pub recalc_each_query: bool,
}

pub fn take_cache_messages() -> Vec<String> {
    imp::take_current_messages()
}

pub fn rebuild_cache() {
    imp::rebuild_current();
}

pub fn clear_cache() {
    imp::clear_current();
}
