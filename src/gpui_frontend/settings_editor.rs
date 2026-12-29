//! Attached presentation for the retained, typed Settings editor.
use super::*;

pub(super) mod jump;

pub(super) fn checkbox_content(label: &'static str, checked: bool, cx: &App) -> Div {
    let palette = appearance::current(cx).palette;
    div().flex().items_center().gap_2()
        .child(CheckboxIndicator::new().checked(checked).size(px(16.0)).rounded(px(3.0))
            .border_1().border_color(appearance::to_hsla(palette.control_border))
            .bg(appearance::to_hsla(palette.control_fill))
            .when(checked, |indicator| indicator.bg(appearance::to_hsla(palette.accent))
                .text_color(appearance::to_hsla(palette.primary_text)))
            .flex().items_center().justify_center().text_size(px(13.)).line_height(px(14.))
            .child(if checked { "✓" } else { "" }))
        .child(Label::new(label))
}

pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::Settings;
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 480.0,
    height: 360.0,
};
pub(super) const FLOATING_MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 8192.0,
    height: 8192.0,
};
pub(super) const FLOATING_WIDTH: f32 = 640.0;
const SETTINGS_RESIZE_HANDLE_SIZE: f32 = 26.0;
const SETTINGS_TITLE_HEIGHT: f32 = 43.0;
const SETTINGS_COMPACT_TITLE: PreferredWindowSize = PreferredWindowSize {
    width: 149.0,
    height: SETTINGS_TITLE_HEIGHT,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsOpenOrigin {
    Search,
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsPresentation {
    Attached,
    Popout,
}

#[derive(Clone)]
pub(super) struct SettingsShellReceipt {
    mount: utility_mount::MountReceipt,
    pub window: WindowId,
    pub native: NativeWindow,
    pub presentation: SettingsPresentation,
}

impl SettingsShellReceipt {
    pub(super) fn mount(&self) -> &utility_mount::MountReceipt {
        &self.mount
    }
}

impl SettingsShellReceipt {
    fn matches(&self, other: &Self) -> bool {
        self.mount.matches(&other.mount)
            && self.window == other.window
            && self.native == other.native
            && self.presentation == other.presentation
    }

    pub(super) fn is_current(&self, editor: &SettingsEditorState) -> bool {
        self.mount.is_current()
            && editor
                .mount
                .as_ref()
                .is_some_and(|current| current.matches(&self.mount))
            && editor.presentation == Some(self.presentation)
    }

    pub(super) fn native(&self) -> NativeWindow {
        self.native
    }

    pub(super) fn matches_exact(&self, other: &Self) -> bool {
        self.matches(other)
    }

    pub(super) fn candidate(
        source: &Self,
        window: WindowId,
        native: NativeWindow,
        presentation: SettingsPresentation,
    ) -> Self {
        Self {
            mount: source.mount.clone(),
            window,
            native,
            presentation,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct SettingsHostOwner {
    current: Arc<Mutex<Option<SettingsShellReceipt>>>,
}

impl SettingsHostOwner {
    fn install(&self, receipt: SettingsShellReceipt) {
        *self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(receipt);
    }

    fn retire(&self) {
        *self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    pub(super) fn operation(
        &self,
        section: EntityId,
        section_mount: utility_mount::MountReceipt,
        attempt: u64,
        visibility_revision: u64,
        window: WindowId,
    ) -> Option<SettingsOperationReceipt> {
        let shell = self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()?;
        (shell.mount.is_current() && shell.window == window).then_some(SettingsOperationReceipt {
            shell,
            section,
            section_mount,
            attempt,
            visibility_revision,
        })
    }

    pub(super) fn matches(&self, receipt: &SettingsShellReceipt) -> bool {
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|current| current.matches(receipt))
    }

    pub(super) fn receipt(&self) -> Option<SettingsShellReceipt> {
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[derive(Clone)]
pub(super) struct SettingsOperationReceipt {
    shell: SettingsShellReceipt,
    section: EntityId,
    section_mount: utility_mount::MountReceipt,
    attempt: u64,
    visibility_revision: u64,
}

impl SettingsOperationReceipt {
    pub(super) fn section_attempt_current(
        &self,
        section_mount: &utility_mount::MountReceipt,
        attempt: u64,
    ) -> bool {
        self.shell.mount.is_current()
            && self.section_mount.is_current()
            && self.section_mount.matches(section_mount)
            && self.attempt == attempt
    }

    pub(super) fn session_current(
        &self,
        section: EntityId,
        section_mount: &utility_mount::MountReceipt,
        attempt: u64,
    ) -> bool {
        self.section_attempt_current(section_mount, attempt)
            && self.section == section
    }

    pub(super) fn host_current(
        &self,
        owner: &SettingsHostOwner,
        section: EntityId,
        section_mount: &utility_mount::MountReceipt,
        attempt: u64,
        window: WindowId,
    ) -> bool {
        self.session_current(section, section_mount, attempt)
            && self.shell.window == window
            && owner.matches(&self.shell)
    }

    pub(super) fn shell_receipt(&self) -> &SettingsShellReceipt {
        &self.shell
    }

    pub(super) fn visibility_revision(&self) -> u64 {
        self.visibility_revision
    }

    pub(super) fn visible_current(
        &self,
        root_visibility: &RootVisibility,
        section: EntityId,
        section_mount: &utility_mount::MountReceipt,
        attempt: u64,
        window: WindowId,
    ) -> bool {
        self.session_current(section, section_mount, attempt)
            && self.shell.window == window
            && root_visibility.active.load(Ordering::Acquire)
            && root_visibility.visible.load(Ordering::Acquire)
            && root_visibility.request_revision.load(Ordering::Acquire)
                == self.visibility_revision
            && current_foreground_identity() == Some(self.shell.native.identity)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MainSection {
    Hotkeys,
    PasteSequences,
    LauncherWindow,
    SearchResults,
    ActionsFeedback,
    Omni,
    Screenshot,
    ColorPicker,
    Calculator,
    Stopwatch,
    Diff,
    Shell,
    History,
    MkMacro,
    BrowserTabs,
    Radial,
    MouseGestures,
    Notes,
    FileSearch,
    Mouse,
    VirtualDesktop,
    Network,
    ClipboardModify,
    Dashboard,
}

impl MainSection {
    pub(super) const ORDER: [Self; 24] = [
        Self::Hotkeys, Self::PasteSequences, Self::LauncherWindow, Self::SearchResults,
        Self::ActionsFeedback, Self::Omni, Self::Screenshot, Self::ColorPicker,
        Self::Calculator, Self::Stopwatch, Self::Diff, Self::Shell, Self::History, Self::MkMacro, Self::BrowserTabs, Self::Radial, Self::MouseGestures, Self::Notes, Self::FileSearch, Self::Mouse, Self::VirtualDesktop, Self::Network, Self::ClipboardModify, Self::Dashboard,
    ];

    fn index(self) -> usize {
        self as usize
    }

    fn default_open(self) -> bool {
        use multi_launcher::settings_editor::catalog::MainSettingsSection as Stock;
        match self {
            Self::Hotkeys => Stock::Hotkeys,
            Self::PasteSequences => Stock::PasteSequences,
            Self::LauncherWindow => Stock::LauncherWindow,
            Self::SearchResults => Stock::SearchResults,
            Self::ActionsFeedback => Stock::ActionsFeedback,
            Self::Dashboard => Stock::Dashboard,
            Self::Radial => Stock::Radial,
            Self::Omni | Self::Screenshot | Self::ColorPicker | Self::Calculator | Self::Stopwatch | Self::Diff | Self::Shell | Self::History | Self::MkMacro
            | Self::VirtualDesktop | Self::Network | Self::BrowserTabs | Self::MouseGestures | Self::Notes | Self::FileSearch | Self::Mouse | Self::ClipboardModify => Stock::Plugins,
        }.default_open()
    }

    fn top_level(self) -> Option<multi_launcher::settings_editor::catalog::MainSettingsSection> {
        use multi_launcher::settings_editor::catalog::MainSettingsSection as Stock;
        Some(match self {
            Self::Hotkeys => Stock::Hotkeys,
            Self::PasteSequences => Stock::PasteSequences,
            Self::LauncherWindow => Stock::LauncherWindow,
            Self::SearchResults => Stock::SearchResults,
            Self::ActionsFeedback => Stock::ActionsFeedback,
            Self::Dashboard => Stock::Dashboard,
            Self::Radial => Stock::Radial,
            _ => return None,
        })
    }

    fn plugin_name(self) -> Option<&'static str> {
        Some(match self {
            Self::Omni => "omni_search",
            Self::Screenshot => "screenshot",
            Self::ColorPicker => "color_picker",
            Self::Calculator => "calculator",
            Self::Stopwatch => "stopwatch",
            Self::Diff => "diff",
            Self::Shell => "shell",
            Self::History => "history",
            Self::MkMacro => "mkmacro",
            Self::BrowserTabs => "browser_tabs",
            Self::VirtualDesktop => "virtual_desktop",
            Self::Network => "network",
            Self::MouseGestures => "mouse_gestures",
            Self::Notes => "notes",
            Self::ClipboardModify => "clipboard_modify",
            Self::FileSearch => "file_search",
            Self::Mouse => "mouse",
            _ => return None,
        })
    }

    pub(super) fn is_plugin(self) -> bool {
        self.plugin_name().is_some()
    }

    fn plugin_order() -> impl Iterator<Item = Self> {
        multi_launcher::plugin::builtin_plugin_ids().iter().filter_map(|name| {
            Self::ORDER.into_iter().find(|section| section.plugin_name() == Some(*name))
        })
    }

    pub(super) fn scroll_item(self, present: impl Fn(Self) -> bool) -> Option<usize> {
        use multi_launcher::settings_editor::catalog::MainSettingsSection as Stock;
        if !present(self) { return None; }
        let top = self.top_level().unwrap_or(Stock::Plugins);
        Stock::ALL.into_iter().filter(|top| {
            *top == Stock::Plugins || Self::ORDER.into_iter().any(|s| s.top_level() == Some(*top) && present(s))
        }).position(|section| section == top).map(|index| index + 2)
    }
}

#[derive(Clone, Copy)]
struct RenderedSettingsBody {
    window: WindowId,
    revision: u64,
    dashboard_item: usize,
}

type RenderedDisclosure = std::rc::Rc<std::cell::Cell<Option<RenderedSettingsBody>>>;

#[derive(Clone)]
struct SettingsDisclosure {
    expanded: [bool; MainSection::ORDER.len()],
    plugins_open: bool,
    plugins_expanded: bool,
    revision: u64,
    rendered: RenderedDisclosure,
    section_bounds: std::rc::Rc<std::cell::RefCell<[Option<SectionBounds>; MainSection::ORDER.len()]>>,
}

#[derive(Clone, Copy)]
struct SectionBounds {
    window: WindowId,
    revision: u64,
    presence: [bool; MainSection::ORDER.len()],
    bounds: Bounds<Pixels>,
}

impl Default for SettingsDisclosure {
    fn default() -> Self {
        Self {
            expanded: MainSection::ORDER.map(MainSection::default_open),
            plugins_open: false,
            plugins_expanded: false,
            revision: 1,
            rendered: Default::default(),
            section_bounds: Default::default(),
        }
    }
}

impl SettingsDisclosure {
    fn actions_save_visible(&self, available: bool) -> bool {
        available && self.expanded[MainSection::ActionsFeedback.index()]
    }

    fn change(&mut self, next: [bool; MainSection::ORDER.len()]) -> bool {
        if next == self.expanded { return false; }
        self.expanded = next;
        self.revision = self.revision.wrapping_add(1).max(1);
        true
    }

    fn set(&mut self, section: MainSection, expanded: bool) -> bool {
        let mut next = self.expanded;
        next[section.index()] = expanded;
        let open_parent = section.is_plugin() && expanded && !self.plugins_open;
        if open_parent { self.plugins_open = true; }
        let changed = self.change(next);
        if open_parent && !changed { self.advance(); }
        changed || open_parent
    }

    fn advance(&mut self) {
        self.revision = self.revision.wrapping_add(1).max(1);
    }

    fn set_plugins_open(&mut self, open: bool) -> bool {
        if self.plugins_open == open { return false; }
        self.plugins_open = open;
        self.advance();
        true
    }

    fn set_top_level(&mut self, open: bool) -> bool {
        let mut next = self.expanded;
        for section in MainSection::ORDER.into_iter().filter(|section| !section.is_plugin()) {
            next[section.index()] = open;
        }
        let parent_changed = self.plugins_open != open;
        self.plugins_open = open;
        let changed = self.change(next);
        if parent_changed && !changed { self.advance(); }
        changed || parent_changed
    }

    fn toggle_plugins(&mut self, present: [bool; MainSection::ORDER.len()]) {
        self.plugins_expanded = !self.plugins_expanded;
        for section in MainSection::plugin_order().filter(|section| present[section.index()]) {
            self.expanded[section.index()] = self.plugins_expanded;
        }
        self.advance();
    }
}

#[derive(Default)]
pub(super) struct SettingsEditorState {
    pub open: bool,
    theme_page: bool,
    pub status: Option<String>,
    pub restart_status: Option<String>,
    attached_collapsed: bool,
    owner: utility_mount::MountOwner,
    mount: Option<utility_mount::MountReceipt>,
    presentation: Option<SettingsPresentation>,
    host: SettingsHostOwner,
    jump: Option<jump::PanelJump>,
    disclosure: SettingsDisclosure,
    section_focus: Option<[FocusHandle; MainSection::ORDER.len()]>,
    plugins_focus: Option<FocusHandle>,
    playback_reveal: Option<PlaybackSectionReveal>,
    utility_size_selected: Option<UtilityToolKey>,
    utility_size_picker_open: bool,
    utility_size_revision: u64,
    utility_size_error: Option<(UtilityToolKey, String)>,
}

#[derive(Clone)]
struct PlaybackSectionReveal {
    entry: settings_host::EntryReceipt,
    item: usize,
}

pub(super) struct DashboardHandoff {
    pub settings_mount: floating_workspace::MountIdentity,
    pub dashboard_entity: EntityId,
    pub dashboard_mount: utility_mount::MountReceipt,
    pub return_focus: FocusHandle,
    pub visibility_revision: u64,
    pub native_identity: Option<ForegroundIdentity>,
    pub focus_intent_epoch: u64,
}

impl SettingsEditorState {
    pub(super) fn showing_theme(&self) -> bool {
        self.theme_page
    }

    pub(super) fn show_theme(&mut self, theme: bool) -> bool {
        if self.theme_page == theme { return false; }
        self.theme_page = theme;
        self.jump = None;
        self.playback_reveal = None;
        self.disclosure.advance();
        true
    }

    fn mouse_disclosure_current(&self, mount: floating_workspace::MountIdentity, shell: &SettingsShellReceipt, disclosure: u64) -> bool {
        self.is_current(mount) && shell.is_current(self) && self.host.matches(shell)
            && !self.attached_collapsed() && self.disclosure_revision() == disclosure
            && self.section_expanded(MainSection::Mouse)
    }
    pub(super) fn attach(
        &mut self,
        window: WindowId,
        native: NativeWindow,
    ) -> floating_workspace::MountIdentity {
        let mount = self.owner.attach();
        let identity = floating_workspace::MountIdentity {
            generation: mount.generation(),
            session_epoch: mount.owner_identity(),
        };
        let receipt = SettingsShellReceipt {
            mount: mount.clone(),
            window,
            native,
            presentation: SettingsPresentation::Attached,
        };
        self.mount = Some(mount);
        self.presentation = Some(SettingsPresentation::Attached);
        self.jump = None;
        self.host.install(receipt);
        self.open = true;
        identity
    }

    pub(super) fn retire(&mut self) {
        self.jump = None;
        self.theme_page = false;
        self.open = false;
        self.status = None;
        self.restart_status = None;
        self.attached_collapsed = false;
        self.owner.retire();
        self.mount = None;
        self.presentation = None;
        self.host.retire();
        self.disclosure = SettingsDisclosure::default();
        self.section_focus = None;
        self.plugins_focus = None;
        self.playback_reveal = None;
        self.utility_size_selected = None;
        self.utility_size_picker_open = false;
        self.utility_size_revision = 0;
        self.utility_size_error = None;
    }

    pub(super) fn reveal_section(&mut self, section: MainSection) -> bool {
        self.disclosure.set(section, true)
    }

    pub(super) fn queue_playback_reveal(&mut self, entry: settings_host::EntryReceipt, item: usize) {
        self.playback_reveal = Some(PlaybackSectionReveal { entry, item });
    }

    pub(super) fn section_expanded(&self, section: MainSection) -> bool {
        !self.theme_page && self.disclosure.expanded[section.index()]
            && (!section.is_plugin() || self.disclosure.plugins_open)
    }

    pub(super) fn section_scroll_bounds(
        &self, window: WindowId, revision: u64, section: MainSection,
        presence: [bool; MainSection::ORDER.len()],
    ) -> Option<Bounds<Pixels>> {
        self.disclosure.section_bounds.borrow()[section.index()]
            .filter(|measured| measured.window == window && measured.revision == revision && measured.presence == presence)
            .map(|measured| measured.bounds)
    }

    pub(super) fn attached_collapsed(&self) -> bool {
        self.attached_collapsed
    }

    pub(super) fn set_attached_collapsed(&mut self, collapsed: bool) -> bool {
        if self.attached_collapsed == collapsed {
            return false;
        }
        self.jump = None;
        self.attached_collapsed = collapsed;
        true
    }

    pub(super) fn disclosure_revision(&self) -> u64 {
        self.disclosure.revision
    }

    pub(super) fn disclosure_rendered(&self, window: WindowId, revision: u64) -> bool {
        self.dashboard_scroll_item(window, revision).is_some()
    }

    pub(super) fn dashboard_scroll_item(&self, window: WindowId, revision: u64) -> Option<usize> {
        self.disclosure.rendered.get()
            .filter(|rendered| rendered.window == window && rendered.revision == revision)
            .map(|rendered| rendered.dashboard_item)
    }

    pub(super) fn mount_identity(&self) -> Option<floating_workspace::MountIdentity> {
        let mount = self.mount.as_ref()?;
        Some(floating_workspace::MountIdentity {
            generation: mount.generation(),
            session_epoch: mount.owner_identity(),
        })
    }

    pub(super) fn is_current(&self, identity: floating_workspace::MountIdentity) -> bool {
        self.open
            && self.mount.as_ref().is_some_and(|mount| {
                mount.is_current()
                    && mount.generation() == identity.generation
                    && mount.owner_identity() == identity.session_epoch
            })
    }

    pub(super) fn host_owner(&self) -> SettingsHostOwner {
        self.host.clone()
    }

    pub(super) fn shell_receipt(&self) -> Option<SettingsShellReceipt> {
        self.host
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(super) fn replace_host(
        &mut self,
        window: WindowId,
        native: NativeWindow,
        presentation: SettingsPresentation,
    ) -> Option<SettingsShellReceipt> {
        let mount = self.mount.as_ref()?.clone();
        let receipt = SettingsShellReceipt {
            mount,
            window,
            native,
            presentation,
        };
        self.presentation = Some(presentation);
        self.jump = None;
        self.host.install(receipt.clone());
        Some(receipt)
    }
}

fn gesture_section_present<'a>(
    installed: impl Iterator<Item = &'a dyn multi_launcher::plugin::Plugin>,
    enabled: Option<&HashSet<String>>,
) -> bool {
    const NAME: &str = "mouse_gestures";
    enabled.is_none_or(|names| names.contains(NAME))
        && installed.into_iter().any(|plugin| plugin.name() == NAME)
}

/// A plain Open action belongs to the rendered Settings disclosure. It has
/// neither a search query nor a gesture control to reveal.
#[derive(Clone)]
pub(super) struct GestureSectionOrigin {
    pub(super) shell: SettingsShellReceipt,
    mount: floating_workspace::MountIdentity,
    disclosure: u64,
    visibility: u64,
    owner: std::sync::Weak<multi_launcher::plugins::mouse_gestures::GpuiGestureOwner>,
}

impl GestureSectionOrigin {
    pub(super) fn current(&self, root: &RootWindow) -> bool {
        !root.restart_admission.is_fenced()
            && !root.settings_host.transition_pending()
            && !root.settings_host.recovery_pending()
            && root.root_visibility.is_current(self.visibility, true)
            && root.settings_editor.gesture_disclosure_current(self.mount, &self.shell, self.disclosure)
            && root.settings_section_present(MainSection::MouseGestures)
            && root.gesture_owner.as_ref().is_some_and(|owner| self.owner.ptr_eq(&Arc::downgrade(owner)))
            && match self.shell.presentation {
                SettingsPresentation::Attached => {
                    root.native_window == Some(self.shell.native)
                        && root.root_window.is_some_and(|host| host.window_id() == self.shell.window)
                        && root.floating_workspace.is_mounted(FLOATING_KEY, self.mount)
                        && json_utility::native_host_current(
                            &root.root_visibility, self.visibility, Some(self.shell.native), false,
                        )
                }
                SettingsPresentation::Popout => {
                    root.settings_host.native_host_current(&self.shell, self.shell.window)
                        && checked_hash_popup_visible(self.shell.native)
                }
            }
    }
}

impl SettingsEditorState {
    fn gesture_disclosure_current(
        &self, mount: floating_workspace::MountIdentity, shell: &SettingsShellReceipt, disclosure: u64,
    ) -> bool {
        self.is_current(mount)
            && shell.is_current(self)
            && self.host.matches(shell)
            && !self.attached_collapsed()
            && self.disclosure_revision() == disclosure
            && self.section_expanded(MainSection::MouseGestures)
    }
}

impl RootWindow {
    pub(super) fn settings_section_present(&self, section: MainSection) -> bool {
        if let Some(name) = section.plugin_name()
            && name != "notes"
            && self.enabled_plugins.as_ref().is_some_and(|plugins| !plugins.contains(name))
        {
            return false;
        }
        match section {
            MainSection::Hotkeys => self.settings_hotkey.is_some(),
            MainSection::LauncherWindow | MainSection::SearchResults => self.settings_search.is_some(),
            MainSection::ActionsFeedback | MainSection::PasteSequences => self.settings_actions.is_some(),
            MainSection::Omni => self.settings_omni.is_some(),
            MainSection::Screenshot => self.settings_screenshot.is_some(),
            MainSection::ColorPicker => self.settings_color_picker.is_some(),
            MainSection::Calculator => self.settings_calculator.is_some(),
            MainSection::Stopwatch => self.settings_stopwatch.is_some(),
            MainSection::Diff => self.settings_diff.is_some(),
            MainSection::Shell => self.settings_shell.is_some(),
            MainSection::History => self.settings_history.is_some(),
            MainSection::MkMacro => self.settings_mkmacro.is_some(),
            MainSection::VirtualDesktop => self.settings_virtual_desktop.is_some(),
            MainSection::Network => self.settings_network.is_some(),
            MainSection::BrowserTabs => self.settings_browser_tabs.is_some(),
            MainSection::Radial => self.settings_radial.is_some(),
            MainSection::FileSearch => self.settings_file_search.is_some(),
            MainSection::MouseGestures => gesture_section_present(
                self.search_catalog.providers.plugins(), self.enabled_plugins.as_ref(),
            ),
            MainSection::Notes | MainSection::ClipboardModify => self.settings_actions.is_some(),
            MainSection::Mouse => self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("mouse")),
            MainSection::Dashboard => true,
        }
    }

    // Keep a mounted editor reachable until its pending operation or draft is
    // resolved, even if the plugin is disabled in another window.
    pub(super) fn settings_section_visible(&self, section: MainSection, cx: &App) -> bool {
        if self.settings_section_present(section) { return true; }
        match section {
            MainSection::ClipboardModify => self.settings_actions.as_ref().is_some_and(|v| v.read(cx).clipboard_draft_pending()),
            MainSection::Omni => self.settings_omni.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::Screenshot => self.settings_screenshot.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::ColorPicker => self.settings_color_picker.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty(cx)),
            MainSection::Calculator => self.settings_calculator.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::Stopwatch => self.settings_stopwatch.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty(cx)),
            MainSection::Diff => self.settings_diff.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::Shell => self.settings_shell.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::History => self.settings_history.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::MkMacro => self.settings_mkmacro.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::BrowserTabs => self.settings_browser_tabs.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::VirtualDesktop => self.settings_virtual_desktop.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::Network => self.settings_network.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            MainSection::FileSearch => self.settings_file_search.as_ref().is_some_and(|v| v.read(cx).busy() || v.read(cx).dirty()),
            _ => false,
        }
    }

    pub(super) fn settings_interaction_current(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        let Some(shell) = self.settings_editor.shell_receipt() else { return false; };
        !self.settings_footer.busy()
            && self.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)
            && match shell.presentation {
                SettingsPresentation::Attached => {
                    self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                }
                SettingsPresentation::Popout => {
                    window.is_window_active()
                        && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                        && current_foreground_identity() == Some(shell.native.identity)
                }
            }
    }

    pub(super) fn settings_shell_session_current(
        &self,
        receipt: &SettingsShellReceipt,
    ) -> bool {
        self.settings_editor.open
            && receipt.mount.is_current()
            && self
                .settings_editor
                .mount
                .as_ref()
                .is_some_and(|mount| mount.matches(&receipt.mount))
    }

    pub(super) fn settings_shell_host_current(
        &self,
        receipt: &SettingsShellReceipt,
        window: WindowId,
        cx: &App,
    ) -> bool {
        let shell_is_current = match receipt.presentation {
            SettingsPresentation::Attached => {
                self.root_window
                    .is_some_and(|current| current.window_id() == window)
                    && self.native_window == Some(receipt.native)
                    && self.settings_editor.mount_identity().is_some_and(|mount| {
                        self.floating_workspace.is_mounted(FLOATING_KEY, mount)
                            && !self.settings_mount_suspended_by_dashboard(mount, cx)
                    })
                    && json_utility::native_host_current(
                        &self.root_visibility,
                        self.root_visibility.request_revision.load(Ordering::Acquire),
                        Some(receipt.native),
                        false,
                    )
            }
            SettingsPresentation::Popout => {
                self.settings_host.native_host_current(receipt, window)
                    && json_utility::native_host_current(
                        &self.root_visibility,
                        self.root_visibility.request_revision.load(Ordering::Acquire),
                        Some(receipt.native),
                        true,
                    )
            }
        };
        self.settings_shell_session_current(receipt)
            && receipt.is_current(&self.settings_editor)
            && self.settings_editor.host.matches(receipt)
            && receipt.window == window
            && shell_is_current
            && native_window_is_valid(receipt.native)
    }

    pub(super) fn capture_settings_operation(
        &self,
        section: EntityId,
        section_mount: utility_mount::MountReceipt,
        attempt: u64,
        window: WindowId,
        cx: &App,
    ) -> Option<SettingsOperationReceipt> {
        // A painted control can deliver one last click after staging begins.
        // Do not admit new work against the source shell while its controls
        // are being frozen and transferred. Existing receipts continue to
        // use the separate settlement predicates below.
        if !self.settings_editor.open || self.settings_host.transition_pending() || self.settings_footer.busy() {
            return None;
        }
        let shell = self.settings_editor.shell_receipt()?;
        if !self.settings_shell_host_current(&shell, window, cx) {
            return None;
        }
        let native = shell.native;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !json_utility::native_host_current(
            &self.root_visibility,
            revision,
            Some(native),
            shell.presentation == SettingsPresentation::Popout,
        ) {
            return None;
        }
        self.settings_editor.host.operation(
            section,
            section_mount,
            attempt,
            revision,
            window,
        )
    }

    pub(super) fn settings_operation_session_current(
        &self,
        receipt: &SettingsOperationReceipt,
        section: EntityId,
        section_mount: &utility_mount::MountReceipt,
        attempt: u64,
    ) -> bool {
        self.settings_editor.open
            && self
                .settings_editor
                .mount
                .as_ref()
                .is_some_and(|mount| mount.matches(receipt.shell_receipt().mount()))
            && receipt.session_current(section, section_mount, attempt)
    }

    pub(super) fn settings_operation_host_current(
        &self,
        receipt: &SettingsOperationReceipt,
        section: EntityId,
        section_mount: &utility_mount::MountReceipt,
        attempt: u64,
        window: WindowId,
        cx: &App,
    ) -> bool {
        self.settings_operation_session_current(receipt, section, section_mount, attempt)
            && receipt.host_current(
                &self.settings_editor.host,
                section,
                section_mount,
                attempt,
                window,
            )
            && self.settings_shell_host_current(receipt.shell_receipt(), window, cx)
    }

    pub(super) fn settings_operation_visible_current(
        &self,
        receipt: &SettingsOperationReceipt,
        section: EntityId,
        section_mount: &utility_mount::MountReceipt,
        attempt: u64,
        window: WindowId,
        cx: &App,
    ) -> bool {
        self.settings_operation_host_current(
            receipt,
            section,
            section_mount,
            attempt,
            window,
            cx,
        ) && match receipt.shell_receipt().presentation {
            SettingsPresentation::Attached => {
                receipt.visible_current(
                    &self.root_visibility,
                    section,
                    section_mount,
                    attempt,
                    window,
                ) && json_utility::native_host_current(
                    &self.root_visibility,
                    receipt.visibility_revision(),
                    Some(receipt.shell_receipt().native),
                    false,
                )
            }
            SettingsPresentation::Popout => {
                receipt.session_current(section, section_mount, attempt)
                    && receipt.shell_receipt().window == window
                    && self.settings_shell_host_current(
                        receipt.shell_receipt(),
                        window,
                        cx,
                    )
                    && current_foreground_identity()
                        == Some(receipt.shell_receipt().native.identity)
            }
        }
    }
}

impl RootWindow {
    pub(super) fn settings_editor_panel(
        &mut self,
        mount: floating_workspace::MountIdentity,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
        cx: &mut Context<Self>,
    ) -> Option<SettingsEditorPanel> {
        if !self.settings_editor.is_current(mount) {
            return None;
        }
        let transitioning = self.settings_host.transition_pending()
            || self.settings_host.recovery_pending();
        let busy = transitioning || self.settings_footer.busy()
            || self.settings_theme.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_dashboard.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_search.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_actions.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_hotkey.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_omni.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_screenshot.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_color_picker.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_calculator.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_stopwatch.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_diff.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_shell.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_history.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_mkmacro.as_ref().is_some_and(|view| view.read(cx).busy())
            || [&self.settings_virtual_desktop, &self.settings_network].into_iter().any(|v| v.as_ref().is_some_and(|v| v.read(cx).busy()))
            || self.settings_browser_tabs.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_radial.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_file_search.as_ref().is_some_and(|view| view.read(cx).busy());
        let visible = !transitioning;
        let section_focus = self.settings_editor.section_focus
            .get_or_insert_with(|| std::array::from_fn(|_| cx.focus_handle())).clone();
        let plugins_focus = self.settings_editor.plugins_focus
            .get_or_insert_with(|| cx.focus_handle()).clone();
        let section_presence = MainSection::ORDER.map(|section| self.settings_section_visible(section, cx));
        let gestures = (visible && self.settings_section_present(MainSection::MouseGestures)).then(|| {
            let origin = self.gesture_owner.as_ref().and_then(|owner| {
                Some(GestureSectionOrigin {
                    shell: self.settings_editor.shell_receipt()?,
                    mount,
                    disclosure: self.settings_editor.disclosure_revision(),
                    visibility: self.root_visibility.request_revision.load(Ordering::Acquire),
                    owner: Arc::downgrade(owner),
                })
            });
            GestureSection { root: cx.weak_entity(), origin, small_text_size: metrics.small_text_size }
        });
        let (jump, jump_publisher) = self.begin_settings_jump(busy, section_presence, cx);
        let utility_sizes = (visible && self.settings_section_present(MainSection::LauncherWindow))
            .then(|| {
                let key = self.settings_editor.utility_size_selected
                    .or_else(|| UtilityToolKey::parse("action-sheet").ok())?;
                let shell = self.settings_editor.shell_receipt()?;
                let status = self.utility_size_store.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner).status(key);
                Some(UtilitySizesSection {
                    jump: jump.clone(),
                    root: cx.weak_entity(),
                    origin: UtilitySizesOrigin {
                        shell, mount, key,
                        disclosure: self.settings_editor.disclosure_revision(),
                        visibility: self.root_visibility.request_revision.load(Ordering::Acquire),
                        revision: self.settings_editor.utility_size_revision,
                    },
                    picker_open: self.settings_editor.utility_size_picker_open,
                    status,
                    error: self.settings_editor.utility_size_error.as_ref()
                        .filter(|(error_key, _)| *error_key == key).map(|(_, message)| message.clone()),
                })
            }).flatten();
        Some(SettingsEditorPanel {
            theme_page: self.settings_editor.showing_theme(),
            standalone_theme: self.settings_theme.as_ref().is_some_and(|view| {
                self.standalone_theme == Some(view.entity_id())
            }),
            footer_pending: self.settings_footer.busy(),
            footer_status: self.settings_footer.message(),
            jump,
            jump_publisher,
            gestures,
            utility_sizes,
            root: cx.entity().downgrade(),
            mount,
            navigation: visible.then(|| self.settings_navigation.clone()).flatten(),
            scroll: if transitioning {
                ScrollHandle::new()
            } else {
                self.settings_panel_scroll.clone()
            },
            search: visible.then(|| self.settings_search.clone()).flatten(),
            actions: visible.then(|| self.settings_actions.clone()).flatten(),
            dashboard: visible.then(|| self.settings_dashboard.clone()).flatten(),
            hotkey: visible.then(|| self.settings_hotkey.clone()).flatten(),
            playback_reveal: visible.then(|| self.settings_editor.playback_reveal.clone()).flatten()
                .filter(|reveal| reveal.entry.is_current()),
            disclosure: self.settings_editor.disclosure.clone(),
            section_focus,
            plugins_focus,
            section_presence,
            omni: visible.then(|| self.settings_omni.clone()).flatten(),
            screenshot: visible.then(|| self.settings_screenshot.clone()).flatten(),
            color_picker: visible.then(|| self.settings_color_picker.clone()).flatten(),
            calculator: visible.then(|| self.settings_calculator.clone()).flatten(),
            stopwatch: visible.then(|| self.settings_stopwatch.clone()).flatten(),
            diff: visible.then(|| self.settings_diff.clone()).flatten(),
            shell: visible.then(|| self.settings_shell.clone()).flatten(),
            history: visible.then(|| self.settings_history.clone()).flatten(),
            mkmacro: visible.then(|| self.settings_mkmacro.clone()).flatten(),
            theme: visible.then(|| self.settings_theme.clone()).flatten(),
            virtual_desktop: visible.then(|| self.settings_virtual_desktop.clone()).flatten(),
            network: visible.then(|| self.settings_network.clone()).flatten(),
            browser_tabs: visible.then(|| self.settings_browser_tabs.clone()).flatten(),
            radial: visible.then(|| self.settings_radial.clone()).flatten(),
            file_search: visible.then(|| self.settings_file_search.clone()).flatten(),
            mouse: (visible && self.settings_section_present(MainSection::Mouse)).then(|| MouseSection {
                root: cx.weak_entity(),
                origin: self.settings_editor.shell_receipt().map(|shell| MouseSectionOrigin {
                    shell, mount, disclosure: self.settings_editor.disclosure_revision(),
                    visibility: self.root_visibility.request_revision.load(Ordering::Acquire),
                }),
            }),
            busy,
            status: if transitioning {
                self.settings_editor.status.clone().or_else(|| Some("Moving Settings to the selected window…".to_owned()))
            } else {
                self.settings_editor.status.clone()
            },
            restart_status: self.settings_editor.restart_status.clone(),
            index_busy: transitioning || self.indexed_applications.busy(),
            index_status: self.indexed_applications.status.clone(),
            width: FLOATING_WIDTH,
            attached: self.settings_editor.presentation == Some(SettingsPresentation::Attached),
            metrics,
            palette,
            settings_owner_focus_handle: self.settings_owner_focus_handle.clone(),
            dashboard_focus: self.settings_dashboard_focus_handle.clone(),
            visibility_revision: self.root_visibility.request_revision.load(Ordering::Acquire),
        })
    }
}

pub(super) fn default_size(available: AppliedWindowSize) -> PreferredWindowSize {
    PreferredWindowSize {
        width: FLOATING_WIDTH,
        height: (available.height * 0.5).clamp(FLOATING_MIN_SIZE.height, 720.0),
    }
}

pub(super) fn owns_focus(
    pane: &FocusHandle,
    close: &FocusHandle,
    resize: &FocusHandle,
    window: &Window,
    cx: &App,
) -> bool {
    pane.contains_focused(window, cx) || close.is_focused(window) || resize.is_focused(window)
}

pub(super) fn contains_focus(
    pane: &FocusHandle,
    close: &FocusHandle,
    resize: &FocusHandle,
    target: &FocusHandle,
    window: &Window,
) -> bool {
    pane.contains(target, window)
        || close.contains(target, window)
        || resize.contains(target, window)
}

#[derive(IntoElement)]
struct MouseSection {
    root: WeakEntity<RootWindow>,
    origin: Option<MouseSectionOrigin>,
}

#[derive(Clone)]
pub(super) struct MouseSectionOrigin {
    pub(super) shell: SettingsShellReceipt,
    mount: floating_workspace::MountIdentity,
    disclosure: u64,
    visibility: u64,
}
impl MouseSectionOrigin {
    pub(super) fn current(&self, root: &RootWindow) -> bool {
        !root.restart_admission.is_fenced()
            && !root.settings_host.transition_pending()
            && !root.settings_host.recovery_pending()
            && root.root_visibility.is_current(self.visibility, true)
            && root.settings_editor.mouse_disclosure_current(self.mount, &self.shell, self.disclosure)
            && root.settings_section_present(MainSection::Mouse)
            && match self.shell.presentation {
                SettingsPresentation::Attached => root.native_window == Some(self.shell.native)
                    && root.root_window.is_some_and(|host| host.window_id() == self.shell.window)
                    && root.floating_workspace.is_mounted(FLOATING_KEY, self.mount)
                    && json_utility::native_host_current(&root.root_visibility, self.visibility, Some(self.shell.native), false),
                SettingsPresentation::Popout => root.settings_host.native_host_current(&self.shell, self.shell.window)
                    && checked_hash_popup_visible(self.shell.native),
            }
    }
}

impl RenderOnce for MouseSection {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().flex().flex_col().items_start()
            .child(Label::new("Configure mouse tools and coordinate display."))
            .child(Button::new("settings-open-mouse").small().label("Open Mouse Settings...").disabled(self.origin.is_none())
                .on_click(move |_, window, app| {
                    if let (Some(root), Some(origin)) = (self.root.upgrade(), self.origin.clone()) {
                        settings_navigation::MouseOpenRequest::Section(origin).dispatch(&root, window, app);
                    }
                }))
    }
}

#[derive(IntoElement)]
struct GestureSection {
    root: WeakEntity<RootWindow>,
    origin: Option<GestureSectionOrigin>,
    small_text_size: f32,
}

impl RenderOnce for GestureSection {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().flex().flex_col().items_start()
            .child(Label::new("Mouse gesture settings are managed in a dedicated dialog."))
            .child(div().mt(px(6.)).child(
                Button::new("settings-open-gesture-settings")
                    .small()
                    .label("Open Mouse Gesture Settings...")
                    .disabled(self.origin.is_none())
                    .on_click(move |_, window, app| {
                        let (Some(root), Some(origin)) = (self.root.upgrade(), self.origin.clone()) else {
                            return;
                        };
                        settings_navigation::GestureOpenRequest::Section(origin).dispatch(&root, window, app);
                    }),
            ))
            .child(div().mt(px(4.)).child(
                Label::new("Tip: you can also open this window via `mg settings`.")
                    .text_size(px(self.small_text_size)),
            ))
    }
}

#[derive(IntoElement)]
pub(super) struct SettingsEditorPanel {
    theme_page: bool,
    standalone_theme: bool,
    footer_pending: bool,
    footer_status: Option<String>,
    jump: Option<jump::PanelJump>,
    jump_publisher: Option<AnyElement>,
    gestures: Option<GestureSection>,
    mouse: Option<MouseSection>,
    utility_sizes: Option<UtilitySizesSection>,
    pub root: WeakEntity<RootWindow>,
    pub mount: floating_workspace::MountIdentity,
    pub navigation: Option<Entity<settings_navigation::SettingsNavigation>>,
    pub scroll: ScrollHandle,
    pub search: Option<Entity<settings_search::SearchSettings>>,
    pub actions: Option<Entity<settings_actions::ActionsSettings>>,
    pub dashboard: Option<Entity<settings_dashboard::DashboardSettingsView>>,
    pub omni: Option<Entity<settings_omni::SettingsOmni>>,
    pub screenshot: Option<Entity<settings_screenshot::ScreenshotSettings>>,
    pub color_picker: Option<Entity<settings_color_picker::ColorPickerSettings>>,
    pub calculator: Option<Entity<settings_calculator::CalculatorSettings>>,
    pub stopwatch: Option<Entity<settings_stopwatch::StopwatchSettings>>,
    pub diff: Option<Entity<settings_diff::DiffSettings>>,
    pub shell: Option<Entity<settings_shell::ShellSettings>>,
    pub history: Option<Entity<settings_history::HistorySettings>>,
    pub mkmacro: Option<Entity<settings_mkmacro::MkMacroSettings>>,
    pub theme: Option<Entity<theme_settings::ThemeSettingsEditor>>,
    pub browser_tabs: Option<Entity<settings_browser_tabs::BrowserTabsSettings>>,
    pub virtual_desktop: Option<Entity<settings_virtual_network::Section>>,
    pub network: Option<Entity<settings_virtual_network::Section>>,
    pub radial: Option<Entity<settings_radial::RadialSettings>>,
    pub file_search: Option<Entity<settings_file_search::FileSearchSection>>,
    pub hotkey: Option<Entity<settings_hotkey::SettingsHotkey>>,
    disclosure: SettingsDisclosure,
    playback_reveal: Option<PlaybackSectionReveal>,
    section_focus: [FocusHandle; MainSection::ORDER.len()],
    plugins_focus: FocusHandle,
    section_presence: [bool; MainSection::ORDER.len()],
    pub busy: bool,
    pub status: Option<String>,
    restart_status: Option<String>,
    pub index_busy: bool,
    pub index_status: Option<String>,
    pub width: f32,
    attached: bool,
    pub metrics: multi_launcher::gui::theme::ThemeMetrics,
    pub palette: multi_launcher::gui::theme::SemanticPalette,
    pub settings_owner_focus_handle: FocusHandle,
    pub dashboard_focus: FocusHandle,
    pub visibility_revision: u64,
}

fn disclosure_action_current(root: &RootWindow, mount: floating_workspace::MountIdentity, window: &mut Window, cx: &mut App) -> bool {
    root.settings_editor.is_current(mount) && !window.has_active_dialog(cx)
        && !root.restart_admission.is_fenced() && root.settings_interaction_current(window, cx)
}

fn utility_size_choices() -> impl Iterator<Item = &'static multi_launcher::settings::UtilitySizeChoice> {
    multi_launcher::settings::UTILITY_SIZE_CHOICES.iter()
        .chain(multi_launcher::settings::ADDITIONAL_UTILITY_SIZE_CHOICES.iter())
}

#[derive(Clone)]
struct UtilitySizesOrigin {
    shell: SettingsShellReceipt,
    mount: floating_workspace::MountIdentity,
    key: UtilityToolKey,
    disclosure: u64,
    visibility: u64,
    revision: u64,
}

impl UtilitySizesOrigin {
    fn current(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        #[cfg(windows)]
        if root.root_visibility.has_current_visibility_request() { return false; }
        root.settings_editor.is_current(self.mount)
            && self.shell.is_current(&root.settings_editor)
            && root.settings_editor.host.matches(&self.shell)
            && root.settings_editor.disclosure_revision() == self.disclosure
            && root.settings_editor.section_expanded(MainSection::LauncherWindow)
            && root.settings_section_present(MainSection::LauncherWindow)
            && root.settings_editor.utility_size_revision == self.revision
            && root.settings_editor.utility_size_selected
                .or_else(|| UtilityToolKey::parse("action-sheet").ok()) == Some(self.key)
            && !root.settings_host.transition_pending()
            && !root.settings_host.recovery_pending()
            && root.root_visibility.is_current(self.visibility, true)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && disclosure_action_current(root, self.mount, window, cx)
    }
}

#[derive(Clone, Copy)]
enum UtilitySizesAction {
    TogglePicker,
    Select(UtilityToolKey),
    Reset,
    Retry,
}

fn utility_size_actions(status: &multi_launcher::utility_size::UtilitySizeStatus) -> (bool, bool) {
    let available = status.pending_revision.is_none()
        && !matches!(status.preference, multi_launcher::settings::UtilitySizePreference::Unsupported);
    (available, available && status.failure.is_some())
}

impl RootWindow {
    fn utility_sizes_action(
        &mut self,
        origin: &UtilitySizesOrigin,
        action: UtilitySizesAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !origin.current(self, window, cx) { return; }
        match action {
            UtilitySizesAction::TogglePicker => {
                self.settings_editor.utility_size_picker_open = !self.settings_editor.utility_size_picker_open;
                self.settings_editor.utility_size_revision = self.settings_editor.utility_size_revision.wrapping_add(1);
            }
            UtilitySizesAction::Select(key) => {
                if !self.settings_editor.utility_size_picker_open { return; }
                self.settings_editor.utility_size_selected = Some(key);
                self.settings_editor.utility_size_picker_open = false;
                if let Some(jump) = self.settings_editor.panel_jump() {
                    jump.focus(jump::Role::UtilityPicker).focus(window, cx);
                }
                self.settings_editor.utility_size_revision = self.settings_editor.utility_size_revision.wrapping_add(1);
                self.settings_editor.utility_size_error = None;
            }
            UtilitySizesAction::Reset | UtilitySizesAction::Retry => {
                let Some(_permit) = self.restart_admission.admit() else { return; };
                let result = {
                    let mut store = self.utility_size_store.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let (reset, retry) = utility_size_actions(&store.status(origin.key));
                    match action {
                        UtilitySizesAction::Reset if reset => {
                            let sequence = self.hash_geometry_sequence.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
                            store.reset(origin.key, sequence).map(|_| ())
                        }
                        UtilitySizesAction::Retry if retry => store.retry_failed(),
                        _ => return,
                    }
                };
                match result {
                    Ok(()) => {
                        self.settings_editor.utility_size_error = None;
                        self.start_utility_size_ack_poll(cx);
                    }
                    Err(error) => self.settings_editor.utility_size_error = Some((origin.key, error)),
                }
            }
        }
        cx.notify();
    }
}

#[derive(IntoElement)]
struct UtilitySizesSection {
    jump: Option<jump::PanelJump>,
    root: WeakEntity<RootWindow>,
    origin: UtilitySizesOrigin,
    picker_open: bool,
    status: multi_launcher::utility_size::UtilitySizeStatus,
    error: Option<String>,
}

impl UtilitySizesSection {
    fn button(&self, id: &'static str, label: impl Into<SharedString>, action: UtilitySizesAction, enabled: bool) -> Button {
        let root = self.root.clone();
        let origin = self.origin.clone();
        Button::new(id).small().label(label).disabled(!enabled).on_click(move |_, window, app| {
            if let Some(root) = root.upgrade() {
                let _ = root.update(app, |root, cx| root.utility_sizes_action(&origin, action, window, cx));
            }
        })
    }
}

impl RenderOnce for UtilitySizesSection {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        use multi_launcher::settings::UtilitySizePreference;
        let label = utility_size_choices().find(|choice| choice.key == self.origin.key.as_str())
            .map_or("Select a utility", |choice| choice.label);
        let native_restore_only = utility_size_choices().find(|choice| choice.key == self.origin.key.as_str())
            .is_some_and(|choice| choice.native_restore_only);
        let (can_reset, can_retry) = utility_size_actions(&self.status);
        let description = match self.status.preference {
            UtilitySizePreference::Missing => "Default size: using this window's default.".to_owned(),
            UtilitySizePreference::Reset => "Default size: reset to this window's default.".to_owned(),
            UtilitySizePreference::Preferred(size) => format!("Saved size: {:.0} × {:.0} points.", size.width, size.height),
            UtilitySizePreference::Unsupported => "Saved size data is unsupported. This preference cannot be changed safely.".to_owned(),
        };
        let mut section = div().flex().flex_col().items_start().gap_2()
            .child(Label::new("Utility window sizes"))
            .child(jump::button(&self.jump, jump::Role::UtilityPicker, app,
                self.button("settings-utility-size-picker", label, UtilitySizesAction::TogglePicker, true)));
        if self.picker_open {
            let options = utility_size_choices().enumerate().filter_map(|(index, choice)| {
                let key = UtilityToolKey::parse(choice.key).ok()?;
                let root = self.root.clone();
                let origin = self.origin.clone();
                let option = Button::new(("settings-utility-size-choice", index)).small().label(choice.label)
                    .on_click(move |_, window, app| {
                        if let Some(root) = root.upgrade() {
                            let _ = root.update(app, |root, cx| root.utility_sizes_action(&origin, UtilitySizesAction::Select(key), window, cx));
                        }
                    });
                Some(jump::button(&self.jump, jump::Role::UtilityChoice(index, choice.key), app, option))
            });
            section = section.child(div().id("settings-utility-size-choices").flex().flex_col()
                .items_start().max_h(px(220.0)).overflow_y_scroll()
                // GPUI scrolls this list before bubbling the same wheel event to Settings.
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .children(options));
        }
        section = section.child(Label::new(description));
        if native_restore_only {
            section = section.child(Label::new("In-app dialogs remember resizing. Separate windows support restore and reset only."));
        }
        if self.status.pending_revision.is_some() {
            section = section.child(Label::new("Saving utility window size…"));
        }
        if let Some((_, error)) = &self.status.failure {
            section = section.child(Label::new(format!("Could not save this size: {error}")));
        }
        if let Some(error) = &self.error {
            section = section.child(Label::new(format!("Could not update this size: {error}")));
        }
        let reset = self.button("settings-utility-size-reset", "Reset size to default", UtilitySizesAction::Reset, can_reset);
        section = section.child(if can_reset {
            jump::button(&self.jump, jump::Role::UtilityReset, app, reset)
        } else { reset.into_any_element() });
        if self.status.failure.is_some() {
            let retry = self.button("settings-utility-size-retry", "Retry saving", UtilitySizesAction::Retry, can_retry);
            section = section.child(if can_retry {
                jump::button(&self.jump, jump::Role::UtilityRetry, app, retry)
            } else { retry.into_any_element() });
        }
        section
    }
}

fn settings_wheel_consumed(delta: ScrollDelta, line_height: Pixels, offset: Pixels, maximum: Pixels) -> bool {
    let pixels = delta.pixel_delta(line_height);
    // GPUI's vertical-only scroll surface uses X only when Y is zero.
    let delta = if pixels.y.is_zero() { pixels.x } else { pixels.y };
    if maximum.is_zero() {
        return false;
    }
    // GPUI has already added the wheel delta. Compare with the same forward
    // calculation from each edge so rounding cannot fabricate movement.
    if delta < Pixels::ZERO {
        offset > -maximum + delta
    } else if delta > Pixels::ZERO {
        offset < delta
    } else {
        false
    }
}

pub(super) fn settings_wheel_handoff(scroll: &ScrollHandle, delta: ScrollDelta, line_height: Pixels, cx: &mut App) {
    let offset = scroll.offset();
    let maximum = scroll.max_offset().y;
    scroll.set_offset(point(offset.x, px(offset.y.as_f32().clamp(-maximum.as_f32(), 0.0))));
    if settings_wheel_consumed(delta, line_height, offset.y, maximum) {
        cx.stop_propagation();
    }
}

fn playback_scroll_offset(viewport: Bounds<Pixels>, item: Bounds<Pixels>, max_offset: Pixels) -> Pixels {
    (viewport.top() - item.top()).clamp(-max_offset, Pixels::ZERO)
}

fn show_search_feedback(pending: bool, shared: bool, live_warning: bool) -> bool {
    !pending && (!shared || live_warning)
}

impl RenderOnce for SettingsEditorPanel {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        let reload_root = self.root.clone();
        let dashboard_root = self.root.clone();
        let settings_focus = self.settings_owner_focus_handle.clone();
        let dashboard_focus = self.dashboard_focus.clone();
        let navigation_id = self.navigation.as_ref().map(|view| view.entity_id());
        let mount = self.mount;
        let visibility_revision = self.visibility_revision;
        let cancel_root = self.root.clone();
        let restart_root = self.root.clone();
        let popout_root = self.root.clone();
        let popout_button = Button::new("settings-floating-popout")
            .label("Pop Out")
            .small()
            .disabled(self.busy)
            .on_click(move |_, window, app| {
                let _ = popout_root.update(app, |root, cx| root.start_settings_popout(window, cx));
            });
        if self.theme_page {
            let root = self.root.clone();
            return div().flex().flex_col().flex_1().min_h_0().min_w_0().gap_2()
                .when(!self.standalone_theme || self.attached, |panel| panel.child(div().flex().items_center().gap_2()
                    .when(!self.standalone_theme, |row| row.child(Button::new("theme-back-to-settings").small().label("Back to Settings")
                        .disabled(self.busy)
                        .on_click(move |_, window, app| {
                            let _ = root.update(app, |root, cx| {
                                if disclosure_action_current(root, mount, window, cx)
                                    && root.settings_editor.showing_theme()
                                    && !root.settings_transition_busy(cx)
                                {
                                    root.return_to_general_settings(window, cx);
                                }
                            });
                        })))
                    .when(self.attached, |row| row.child(popout_button))))
                .children(self.status.map(Label::new))
                .children(self.theme);
        }
        let cancel_mount = mount;
        let scroll = self.scroll.clone();
        let line_height = px(self.metrics.line_height);
        let commands = self.navigation.as_ref().map(|navigation| {
            let root = self.root.clone();
            let navigation = navigation.clone();
            div().id("settings-disclosure-commands").relative().flex().items_center().gap_2()
                .children([true, false].into_iter().map(|expanded| {
                    let root = root.clone();
                    let navigation = navigation.clone();
                    jump::button(&self.jump, jump::Role::ExpandAll(expanded), app,
                    Button::new(if expanded { "settings-expand-all" } else { "settings-collapse-all" })
                        .small().label(if expanded { "Expand all" } else { "Collapse all" })
                        .on_click(move |_, window, app| {
                            let _ = root.update(app, |root, cx| {
                                if !disclosure_action_current(root, mount, window, cx) { return; }
                                if root.settings_editor.disclosure.set_top_level(expanded) {
                                    if !expanded {
                                        navigation.update(cx, |navigation, cx| navigation.focus_filter(window, cx));
                                    }
                                    window.refresh();
                                    cx.notify();
                                }
                            });
                        }))
                }))
        });
        let projection = |projection| self.search.as_ref().map(|owner| {
            settings_search::SettingsProjection { owner: owner.clone(), projection }.into_any_element()
        });
        let playback_save = self.disclosure.expanded[MainSection::PasteSequences.index()]
            .then(|| self.actions.clone()).flatten()
            .map(|owner| settings_actions::PastePlaybackSave { owner });
        let show_actions_save = self.disclosure.actions_save_visible(self.actions.is_some());
        let compact = px(self.width).min(window.viewport_size().width) < px(600.0);
        let actions_owner = self.actions.as_ref().filter(|_| show_actions_save);
        let actions_save = actions_owner.map(|owner| settings_actions::ActionsSave { owner: owner.clone(), compact, jump: self.jump.clone() });
        let actions_save_status = actions_owner.filter(|_| self.footer_status.is_none() && !self.footer_pending)
            .map(|owner| settings_actions::ActionsSaveStatus { owner: owner.clone() });
        let search_save = self.search.as_ref().map(|owner| {
            settings_search::SharedSettingsSave { owner: owner.clone(), compact, jump: self.jump.clone() }
        });
        let search_save_status = self.search.as_ref().filter(|owner| {
            show_search_feedback(self.footer_pending, self.footer_status.is_some(), owner.read(app).footer_warning().is_some())
        }).map(|owner| {
            settings_search::SharedSettingsSaveStatus { owner: owner.clone() }
        });
        let clipboard_modify = self.actions.as_ref().map(|owner| settings_actions::ClipboardModifySettings { owner: owner.clone() }.into_any_element());
        let notes = self.actions.as_ref().map(|owner| settings_actions::NotesSettings { owner: owner.clone() }.into_any_element());
        let utility_sizes = self.utility_sizes;
        let dashboard_button = Button::new("settings-customize-dashboard")
                    .label("Customize Dashboard...")
                    .track_focus(&self.dashboard_focus)
                    .disabled(self.busy)
                    .on_click(move |event, window, app| {
                        let _ = dashboard_root.update(app, |root, cx| {
                            if root.settings_editor.shell_receipt().is_some_and(|shell| {
                                shell.presentation == SettingsPresentation::Popout
                                    && root.settings_shell_host_current(
                                        &shell,
                                        window.window_handle().window_id(),
                                        cx,
                                    )
                            }) {
                                #[cfg(windows)]
                                root.start_settings_dashboard_from_popup(window, cx);
                                #[cfg(not(windows))]
                                {
                                    root.settings_editor.status = Some("Native Settings actions are available on Windows only.".into());
                                    cx.notify();
                                }
                                return;
                            }
                            if !root.settings_editor.is_current(mount)
                                || !root.floating_workspace.is_mounted(FLOATING_KEY, mount)
                                || root
                                    .settings_navigation
                                    .as_ref()
                                    .map(|view| view.entity_id())
                                    != navigation_id
                                || !window.is_window_active()
                                || window.has_active_dialog(cx)
                                || root.restart_admission.is_fenced()
                                || !root.external_owner_is_current(
                                    window.focused(cx).as_ref(),
                                    window,
                                    cx,
                                )
                                || root
                                    .settings_search
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || root
                                    .settings_actions
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || root
                                    .settings_hotkey
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || root
                                    .settings_omni
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || root
                                    .settings_screenshot
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || root
                                    .settings_color_picker
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || root.settings_stopwatch.as_ref().is_some_and(|view| view.read(cx).busy())
                                || root.settings_diff.as_ref().is_some_and(|view| view.read(cx).busy())
                                || root.settings_history.as_ref().is_some_and(|view| view.read(cx).busy())
                                || root.settings_mkmacro.as_ref().is_some_and(|view| view.read(cx).busy())
                                || !root.native_window.is_some_and(|native| {
                                    current_foreground_identity() == Some(native.identity)
                                        && json_utility::native_host_current(
                                            &root.root_visibility,
                                            visibility_revision,
                                            Some(native),
                                            false,
                                        )
                                })
                            {
                                return;
                            }
                            let Some(_permit) = root.restart_admission.admit() else {
                                return;
                            };
                            if matches!(event, ClickEvent::Mouse(click) if click.up.button == MouseButton::Left) {
                                if !settings_focus.contains(&dashboard_focus, window) {
                                    return;
                                }
                                dashboard_focus.focus(window, cx);
                                if !dashboard_focus.is_focused(window)
                                    || !root.external_owner_is_current(Some(&dashboard_focus), window, cx)
                                {
                                    return;
                                }
                            }
                            if !settings_focus.contains_focused(window, cx) {
                                return;
                            }
                            root.open_dashboard_editor_from_attached_settings(mount, window, cx);
                            let dashboard = root.dashboard_editor.as_ref().and_then(|view| {
                                let editor = view.read(cx);
                                editor
                                    .open
                                    .then(|| (view.entity_id(), editor.mount_receipt()))
                            });
                            if let Some((dashboard_entity, dashboard_mount)) = dashboard {
                                root.settings_dashboard_handoff = Some(DashboardHandoff {
                                    settings_mount: mount,
                                    dashboard_entity,
                                    dashboard_mount,
                                    return_focus: root.query.focus_handle(cx),
                                    visibility_revision: root
                                        .root_visibility
                                        .request_revision
                                        .load(Ordering::Acquire),
                                    native_identity: root
                                        .native_window
                                        .map(|native| native.identity),
                                    focus_intent_epoch: root.settings_focus_intent_epoch,
                                });
                                cx.notify();
                            }
                        });
                    });
        let bodies: [Option<AnyElement>; MainSection::ORDER.len()] = [
            self.hotkey.map(IntoElement::into_any_element),
            self.actions.as_ref().map(|owner| settings_actions::PastePlaybackSettings { owner: owner.clone() }.into_any_element()),
            projection(settings_search::Projection::Launcher).map(|launcher| {
                div().flex().flex_col().gap_2()
                    .child(launcher)
                    .when_some(self.theme, |panel, _| {
                        let root = self.root.clone();
                        panel.child(jump::button(&self.jump, jump::Role::Theme, app,
                            Button::new("open-theme-settings").label("Open Theme Settings...")
                            .on_click(move |_, window, app| {
                                let _ = root.update(app, |root, cx| {
                                    if disclosure_action_current(root, mount, window, cx)
                                        && root.settings_editor.section_expanded(MainSection::LauncherWindow)
                                    {
                                        root.open_settings_theme_section(window, cx);
                                    }
                                });
                            })))
                    })
                    .when_some(utility_sizes, |panel, sizes| panel.child(sizes))
                    .into_any_element()
            }),
            projection(settings_search::Projection::Search),
            self.actions.map(IntoElement::into_any_element),
            self.omni.map(IntoElement::into_any_element),
            self.screenshot.map(IntoElement::into_any_element),
            self.color_picker.map(IntoElement::into_any_element),
            self.calculator.map(IntoElement::into_any_element),
            self.stopwatch.map(IntoElement::into_any_element),
            self.diff.map(IntoElement::into_any_element),
            self.shell.map(IntoElement::into_any_element),
            self.history.map(IntoElement::into_any_element),
            self.mkmacro.map(IntoElement::into_any_element),
            self.browser_tabs.map(IntoElement::into_any_element),
            self.radial.map(IntoElement::into_any_element),
            self.gestures.map(IntoElement::into_any_element),
            notes,
            self.file_search.map(IntoElement::into_any_element),
            self.mouse.map(IntoElement::into_any_element),
            self.virtual_desktop.map(IntoElement::into_any_element),
            self.network.map(IntoElement::into_any_element),
            clipboard_modify,
            Some(div().flex().flex_col().gap_2()
                .when_some(self.dashboard, |panel, view| panel.child(view))
                .child(div().flex().child(jump::field(self.jump.as_ref(), MainSection::Dashboard,
                    1000, TargetKind::Button, self.dashboard_focus, dashboard_button, app))).into_any_element()),
        ];
        use multi_launcher::settings_editor::catalog::MainSettingsSection as Stock;
        let mut bodies_by_section: Vec<Option<AnyElement>> =
            (0..MainSection::ORDER.len()).map(|_| None).collect();
        for (section, body) in MainSection::ORDER.into_iter().zip(bodies) {
            bodies_by_section[section.index()] = body;
        }
        let root = self.root.clone();
        let disclosure = self.disclosure.clone();
        let section_focus = self.section_focus.clone();
        let render_section = |section: MainSection, body: AnyElement| {
            let expanded = disclosure.expanded[section.index()];
            let root = root.clone();
            let focus = section_focus[section.index()].clone();
            let return_focus = focus.clone();
            let label = section.top_level().map_or_else(
                || if section == MainSection::Notes {
                    "Note settings".to_owned()
                } else {
                    format!("{} settings", section.plugin_name().unwrap_or_default())
                },
                |top| top.title().to_owned(),
            );
            let measured = disclosure.section_bounds.clone();
            let revision = disclosure.revision;
            let presence = self.section_presence;
            let heading = div().flex().on_children_prepainted(move |bounds, window, _| {
                if let Some(bounds) = bounds.into_iter().reduce(|a, b| a.union(&b)) {
                    measured.borrow_mut()[section.index()] = Some(SectionBounds {
                        window: window.window_handle().window_id(), revision, presence, bounds,
                    });
                }
            }).child(jump::button(&self.jump, jump::Role::Section(section), app,
                Button::new(("settings-section-heading", section.index())).ghost()
                    .when(section.is_plugin() || !expanded, |button| button.small())
                    .label(format!("{} {label}", if expanded { "▾" } else { "▸" }))
                    .accessibility_label(format!("{label}, {}", if expanded { "expanded" } else { "collapsed" }))
                    .track_focus(&focus)
                    .on_click(move |_, window, app| {
                        let _ = root.update(app, |root, cx| {
                            if !disclosure_action_current(root, mount, window, cx)
                                || !root.settings_section_visible(section, cx)
                                || root.settings_editor.section_expanded(section) != expanded
                                || (section.is_plugin() && !root.settings_editor.disclosure.plugins_open)
                            { return; }
                            if expanded { return_focus.focus(window, cx); }
                            root.settings_editor.disclosure.set(section, !expanded);
                            window.refresh();
                            cx.notify();
                        });
                    }),
            ));
            let description = section.top_level().map(Stock::description);
            div().id(("settings-section", section.index())).flex().flex_col()
                .child(heading)
                .when(expanded, |panel| panel
                    .when_some(description, |panel, description| panel.child(Label::new(description).text_sm()))
                    .child(body))
                .into_any_element()
        };
        let mut sections: Vec<(Option<MainSection>, AnyElement)> = Vec::new();
        for top in Stock::ALL {
            if top == Stock::Plugins {
                let open = disclosure.plugins_open;
                let expanded = disclosure.plugins_expanded;
                let root = self.root.clone();
                let toggle_root = self.root.clone();
                let focus = self.plugins_focus.clone();
                let return_focus = focus.clone();
                let present = self.section_presence;
                let children: Vec<_> = MainSection::plugin_order()
                    .filter(|section| *section != MainSection::Notes)
                    .chain(std::iter::once(MainSection::Notes))
                    .filter(|section| present[section.index()])
                    .filter_map(|section| bodies_by_section[section.index()].take()
                        .map(|body| render_section(section, body)))
                    .collect();
                let group = div().id("settings-plugin-sections").flex().flex_col()
                    .child(div().flex().child(jump::button(&self.jump, jump::Role::Plugins, app,
                        Button::new("settings-plugins-heading").ghost()
                        .when(!open, |button| button.small())
                        .label(format!("{} {}", if open { "▾" } else { "▸" }, top.title()))
                        .accessibility_label(format!("{}, {}", top.title(), if open { "expanded" } else { "collapsed" }))
                        .track_focus(&focus)
                        .on_click(move |_, window, app| {
                            let _ = root.update(app, |root, cx| {
                                if !disclosure_action_current(root, mount, window, cx)
                                    || root.settings_editor.disclosure.plugins_open != open
                                { return; }
                                if open { return_focus.focus(window, cx); }
                                root.settings_editor.disclosure.set_plugins_open(!open);
                                window.refresh();
                                cx.notify();
                            });
                        }))))
                    .when(open, |panel| panel
                        .child(Label::new(top.description()).text_sm())
                        .child(div().flex().child(jump::button(&self.jump, jump::Role::TogglePlugins, app,
                            Button::new("settings-toggle-plugin-sections").small()
                            .label(if expanded { "Collapse plugin sections" } else { "Expand plugin sections" })
                            .on_click(move |_, window, app| {
                                let _ = toggle_root.update(app, |root, cx| {
                                    if !disclosure_action_current(root, mount, window, cx)
                                        || !root.settings_editor.disclosure.plugins_open
                                        || root.settings_editor.disclosure.plugins_expanded != expanded
                                    { return; }
                                    let current = MainSection::ORDER.map(|section| root.settings_section_present(section));
                                    root.settings_editor.disclosure.toggle_plugins(current);
                                    window.refresh();
                                    cx.notify();
                                });
                            }))))
                        .children(children));
                sections.push((None, group.into_any_element()));
            } else if let Some(section) = MainSection::ORDER.into_iter().find(|s| s.top_level() == Some(top))
                && self.section_presence[section.index()]
                && let Some(body) = bodies_by_section[section.index()].take()
            {
                sections.push((Some(section), render_section(section, body)));
            }
        }
        let dashboard_item = self.navigation.is_some().then(|| {
            sections.iter().position(|(section, _)| *section == Some(MainSection::Dashboard))
                .map(|index| index + 2)
        }).flatten();
        let rendered = self.disclosure.rendered.clone();
        let revision = self.disclosure.revision;
        let reveal = self.playback_reveal;
        let reveal_root = self.root.clone();
        let reveal_scroll = self.scroll.clone();
        let content = div().on_children_prepainted(move |_, window, _| {
                let issued_host = window.window_handle().window_id();
                // Tracked scroll containers store child bounds on the handle.
                if let Some(dashboard_item) = dashboard_item.filter(|item| reveal_scroll.bounds_for_item(*item).is_some()) {
                    rendered.set(Some(RenderedSettingsBody { window: issued_host, revision, dashboard_item }));
                }
                let Some(reveal) = reveal.as_ref() else { return; };
                if !reveal.entry.is_current() {
                    return;
                }
                let reveal = reveal.clone();
                let Some(item) = reveal_scroll.bounds_for_item(reveal.item) else { return; };
                // ScrollHandle's indexed prepaint runs before it refreshes the
                // viewport bounds. Measure after this host has laid out its body.
                let offset = playback_scroll_offset(reveal_scroll.bounds(), item, reveal_scroll.max_offset().y);
                let root = reveal_root.clone();
                let scroll = reveal_scroll.clone();
                window.on_next_frame(move |window, app| {
                    let _ = root.update(app, |root, cx| {
                        if !reveal.entry.is_current()
                            || root.settings_editor.playback_reveal.is_none()
                            || !root.settings_editor.is_current(mount)
                            || !root.settings_editor.section_expanded(MainSection::PasteSequences)
                            || issued_host != window.window_handle().window_id()
                            || window.has_active_dialog(cx)
                            || root.restart_admission.is_fenced()
                            || root.settings_host.transition_pending()
                            || root.settings_host.cold_popout().is_some()
                            || !root.settings_editor.shell_receipt().is_some_and(|shell| {
                                root.settings_shell_host_current(&shell, issued_host, cx)
                            })
                        {
                            return;
                        }
                        root.settings_editor.playback_reveal = None;
                        scroll.set_offset(point(scroll.offset().x, offset));
                        window.refresh();
                        cx.notify();
                    });
                });
            });
        let scroll_body = content.id("settings-editor-content")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .gap_y(px(self.metrics.item_spacing_y))
            .w(px(self.width))
            .max_w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(move |event, _, cx| {
                settings_wheel_handoff(&scroll, event.delta, line_height, cx);
            })
            .p(px(self.metrics.panel_padding))
            .bg(appearance::to_hsla(self.palette.panel_surface))
            .rounded(px(self.metrics.corner_radius))
            .text_color(appearance::to_hsla(self.palette.primary_text))
            .text_size(px(self.metrics.body_text_size))
            .line_height(px(self.metrics.line_height))
            .when_some(self.navigation, |panel, navigation| panel.child(navigation))
            .when_some(commands, |panel, commands| panel.child(commands))
            .children(sections.into_iter().map(|(_, element)| element))
            .child(
                Button::new("settings-reload-application-index")
                    .label("Reload application index")
                    .disabled(self.index_busy || self.busy)
                    .on_click(move |_, window, app| {
                        let _ = reload_root.update(app, |root, cx| {
                            if root.settings_editor.is_current(mount)
                                && root.settings_editor.shell_receipt().is_some_and(|shell| {
                                    root.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)
                                })
                            {
                                root.reload_application_index(cx);
                            }
                        });
                    }),
            )
            .children(
                self.index_status
                    .map(|status| Label::new(status).id("settings-index-status")),
            )
            .children(
                self.status
                    .map(|status| Label::new(status).id("settings-save-status")),
            );
        let footer_padding = self.metrics.panel_padding;
        let save_root = self.root.clone();
        let save = jump::button(&self.jump, jump::Role::Save, app,
            Button::new("settings-save")
                .label(if self.footer_pending { "Saving…" } else { "Save" })
                .small()
                .disabled(self.busy)
                .on_click(move |_, window, app| settings_footer::save(&save_root, mount, window, app)),
        );
        let resize_clearance = if self.attached { SETTINGS_RESIZE_HANDLE_SIZE } else { 0.0 };
        let footer = div()
            .id("settings-editor-footer")
            .min_w(px(0.0))
            .max_w_full()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .border_t_1()
            .border_color(appearance::to_hsla(self.palette.control_border))
            .bg(appearance::to_hsla(self.palette.panel_surface))
            .pl(px(footer_padding))
            .pr(px(footer_padding + resize_clearance))
            .py_1()
            .when_some(search_save_status, |footer, status| footer.child(status))
            .when_some(actions_save_status, |footer, status| footer.child(status))
            .when_some(self.footer_status, |footer, status| {
                footer.child(div().id("settings-footer-status").max_h(px(72.)).overflow_y_scroll()
                    .child(Label::new(status).whitespace_normal()))
            })
            .child(
                div().w_full().min_w(px(0.0)).flex().flex_wrap().items_center().gap_2()
                .child(save)
                .when_some(search_save, |row, save| row.child(save))
                .when_some(actions_save, |row, save| row.child(save))
                .when_some(playback_save, |row, save| row.child(save))
                .child(
                    Button::new("settings-restart-in-egui")
                        .label("Restart in egui…")
                        .disabled(self.footer_pending)
                        .small()
                        .on_click(move |_, window, app| {
                            let _ = restart_root.update(app, |root, cx| {
                                if !root.settings_editor.is_current(mount) || root.settings_footer.busy() || window.has_active_dialog(cx) {
                                    return;
                                }
                                let Some(shell) = root.settings_editor.shell_receipt() else { return; };
                                if !root.settings_restart_source_current(&shell, window, cx) {
                                    return;
                                }
                                root.settings_editor.restart_status = None;
                                if !root.open_restart_confirmation(Some(shell), window, cx) {
                                    root.settings_editor.restart_status = root.restart_status.clone();
                                }
                                cx.notify();
                            });
                        }),
                )
                .child(jump::button(&self.jump, jump::Role::Cancel, app,
                    Button::new("settings-cancel")
                        .label("Cancel")
                        .small()
                        .disabled(self.busy)
                        .on_click(move |_, window, app| {
                            let closed_native = cancel_root.update(app, |root, cx| {
                                if root.settings_editor.is_current(cancel_mount)
                                    && root.settings_editor.shell_receipt().is_some_and(|shell| {
                                        root.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)
                                    })
                                {
                                    let native = root.settings_editor.shell_receipt().is_some_and(|shell| {
                                        shell.presentation == SettingsPresentation::Popout
                                            && shell.window == window.window_handle().window_id()
                                    });
                                    root.cancel_settings_editor(window, cx, true);
                                    native && root.settings_should_remove_native_now(window.window_handle().window_id())
                                } else {
                                    false
                                }
                            }).unwrap_or(false);
                            if closed_native {
                                window.remove_window();
                            }
                        }),
                ))
                .when(self.attached, |row| row.child(jump::button(&self.jump, jump::Role::PopOut, app, popout_button))),
            )
            .children(self.restart_status.map(|status| {
                div().id("settings-restart-status").max_h(px(88.0)).overflow_y_scroll()
                    .child(Label::new(status))
            }));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .w(px(self.width))
            .max_w_full()
            .child(scroll_body)
            .child(footer)
            .children(self.jump_publisher)
            // Retain scroll geometry and focus while excluding other edits,
            // including sections that were clean when Save was pressed.
            .when(self.footer_pending, |panel| panel.relative()
                .capture_key_down(|_: &KeyDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(div().absolute().inset_0().occlude()))
    }
}

pub(super) fn render_attached_frame(
    root: &mut RootWindow,
    mount: floating_workspace::MountIdentity,
    available: AppliedWindowSize,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
    cx: &mut Context<RootWindow>,
) -> Option<AnyElement> {
    if !root.settings_attached_frame_mode(mount)
        || !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
    {
        return None;
    }
    let collapsed = root.settings_editor.attached_collapsed();
    let workspace_origin = root.root_scroll.bounds().origin;
    let workspace = &mut root.floating_workspace;
    root.settings_host.sync_attached_size(root.settings_editor.showing_theme(), workspace);
    let preferred = workspace.preferred_size(FLOATING_KEY, default_size(available));
    let fitted = workspace.fit_client_window_with_compact_title(
        FLOATING_KEY,
        preferred,
        collapsed.then_some(SETTINGS_COMPACT_TITLE),
    )?;
    let title_capture = workspace.reserve_capture(FLOATING_KEY, mount, floating_workspace::PointerKind::Move)?;
    let resize_capture = workspace.reserve_capture(FLOATING_KEY, mount, floating_workspace::PointerKind::Resize)?;
    Some(AttachedFrame { root: cx.weak_entity(), mount, fitted, workspace_origin, collapsed, title_capture, resize_capture, metrics, palette }
        .into_any_element())
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    workspace_origin: Point<Pixels>,
    collapsed: bool,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.update(app, |root, cx| {
            if !root.settings_attached_frame_mode(self.mount)
                || !root.floating_workspace_mount_is_current(FLOATING_KEY, self.mount, cx)
            {
                return None;
            }
            let panel = root.settings_editor_panel(self.mount, self.metrics, self.palette, cx)?;
            Some(floating_frame(
                FLOATING_KEY, self.mount, self.fitted, self.workspace_origin, self.collapsed,
                self.title_capture, self.resize_capture,
                root.settings_owner_focus_handle.clone(), root.settings_close_focus_handle.clone(),
                root.settings_resize_focus_handle.clone(), panel, self.palette, self.metrics, window, cx,
            ))
        }).ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn floating_frame(
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    workspace_origin: Point<Pixels>,
    collapsed: bool,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    pane_focus: FocusHandle,
    close_focus: FocusHandle,
    resize_focus: FocusHandle,
    content: SettingsEditorPanel,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    window: &Window,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let title_payload = FloatingWorkspacePointerPayload {
        capture: title_capture,
        resize: None,
        geometry: if collapsed { fitted.drag_visible_size() } else { fitted },
    };
    let title_mouse_down = title_payload.clone();
    let title_drag = title_payload;
    let resize_payload = FloatingWorkspacePointerPayload {
        capture: resize_capture,
        resize: None,
        geometry: fitted,
    };
    let resize_mouse_down = resize_payload.clone();
    let resize_drag = resize_payload;
    let focused = owns_focus(&pane_focus, &close_focus, &resize_focus, window, cx);
    let close_button = Button::new("settings-floating-close")
        .label("×")
        .accessibility_label("Close Settings")
        .small()
        .ghost()
        .w(px(28.0))
        .px_0()
        .disabled(content.busy)
        .track_focus(&close_focus)
        .tab_index(0)
        .on_click(cx.listener(move |root, _, window, cx| {
            if root.settings_editor.is_current(mount)
                && !root.settings_transition_busy(cx)
                && root.floating_workspace.is_mounted(key, mount)
            {
                root.cancel_settings_editor(window, cx, true);
            }
        }));
    let collapse_button = Button::new("settings-floating-collapse")
        .label(if collapsed { "▸" } else { "▾" })
        .accessibility_label(if collapsed { "Expand Settings" } else { "Collapse Settings" })
        .small()
        .disabled(content.busy)
        .ghost()
        .w(px(28.0))
        .px_0()
        .on_click(cx.listener(move |root, _, window, cx| {
            if root.settings_attached_frame_mode(mount)
                && !root.settings_transition_busy(cx)
                && root.floating_workspace.is_mounted(key, mount)
            {
                let currently_collapsed = root.settings_editor.attached_collapsed();
                if root.settings_editor.set_attached_collapsed(!currently_collapsed) {
                    window.refresh();
                    cx.notify();
                }
            }
        }));
    let title_bar = div()
        .id("settings-floating-titlebar")
        .role(Role::Group)
        .aria_label("Settings title bar")
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(SETTINGS_TITLE_HEIGHT))
        .px(px(metrics.panel_padding))
        .gap_2()
        .when(collapsed, |title| title.px(px(4.0)).gap_1())
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(collapse_button)
        .child(
            div()
                .id("settings-floating-drag-region")
                .role(Role::Group)
                .aria_label("Settings title bar drag region")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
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
                .child(Label::new(if content.theme_page { "Theme Settings" } else { "Settings" })
                    .text_size(px(metrics.heading_text_size))),
        )
        .child(close_button);
    let resize_handle = div()
        .id("settings-floating-resize-handle")
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(SETTINGS_RESIZE_HANDLE_SIZE))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Settings window")
        .key_context("SettingsEditor")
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
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
    let body = div()
        .id("settings-floating-content")
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .overflow_hidden()
        .when(!collapsed, |body| body.child(content).child(resize_handle));
    floating_workspace::floating_frame(
        SharedString::from("settings-floating-frame"),
        "Settings floating window",
        fitted.relative_to(workspace_origin),
        appearance::to_hsla(palette.panel_surface),
        appearance::to_hsla(if focused {
            palette.focus
        } else {
            palette.control_border
        }),
        metrics.corner_radius,
        title_bar,
        body,
    )
    .track_focus(&pane_focus)
    .key_context("SettingsEditor")
    .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
        root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
    }))
    .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
        root.capture_root_pointer_down(cx);
    }))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |root, _, window, cx| {
            root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
        }),
    )
    .on_drag_move(cx.listener(
        move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(key, &payload, event.event.position, cx);
        },
    ))
    .into_any_element()
}

impl RootWindow {
    pub(super) fn sync_settings_dashboard_handoff(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(handoff) = self.settings_dashboard_handoff.as_ref() else {
            return;
        };
        let settings_mount = handoff.settings_mount;
        if self.dashboard_handoff_child_current(handoff, cx) {
            if self.settings_mount_suspended_by_dashboard(settings_mount, cx) {
                self.floating_workspace.unmount(FLOATING_KEY);
            } else if self.settings_editor.is_current(settings_mount) {
                self.floating_workspace.mount_preserving_focus(FLOATING_KEY, settings_mount);
            }
            return;
        }

        let Some(handoff) = self.settings_dashboard_handoff.take() else {
            return;
        };
        if self.settings_editor.is_current(handoff.settings_mount) {
            self.floating_workspace
                .mount(FLOATING_KEY, handoff.settings_mount);
            let child_returned_focus = self.dashboard_editor.as_ref().is_some_and(|view| {
                view.entity_id() == handoff.dashboard_entity
                    && view
                        .read(cx)
                        .closed_mount_owned_focus(&handoff.dashboard_mount)
            });
            let exact_return_owner = child_returned_focus
                && handoff.return_focus.is_focused(window)
                && window.is_window_active()
                && !window.has_active_dialog(cx)
                && self.external_owner_is_current(Some(&handoff.return_focus), window, cx)
                && self.settings_focus_intent_epoch == handoff.focus_intent_epoch
                && self
                    .root_visibility
                    .request_revision
                    .load(Ordering::Acquire)
                    == handoff.visibility_revision
                && handoff.native_identity.is_some_and(|identity| {
                    self.native_window
                        .is_some_and(|native| native.identity == identity)
                        && current_foreground_identity() == Some(identity)
                })
                && self.floating_workspace_host_is_current();
            if exact_return_owner {
                let root = cx.entity().downgrade();
                let settings_mount = handoff.settings_mount;
                let return_focus = handoff.return_focus.clone();
                let visibility_revision = handoff.visibility_revision;
                let native_identity = handoff.native_identity;
                let focus_epoch = handoff.focus_intent_epoch;
                window.defer(cx, move |window, app| {
                    let _ = root.update(app, |root, cx| {
                        if root.settings_dashboard_handoff.is_some()
                            || !root.settings_editor.is_current(settings_mount)
                            || !root
                                .floating_workspace
                                .is_mounted(FLOATING_KEY, settings_mount)
                            || root.settings_focus_intent_epoch != focus_epoch
                            || !return_focus.is_focused(window)
                            || !window.is_window_active()
                            || window.has_active_dialog(cx)
                            || !root.external_owner_is_current(Some(&return_focus), window, cx)
                            || root
                                .root_visibility
                                .request_revision
                                .load(Ordering::Acquire)
                                != visibility_revision
                            || !native_identity.is_some_and(|identity| {
                                root.native_window
                                    .is_some_and(|native| native.identity == identity)
                                    && current_foreground_identity() == Some(identity)
                            })
                            || !root.floating_workspace_host_is_current()
                        {
                            return;
                        }
                        root.settings_search_focus_handle.focus(window, cx);
                        cx.notify();
                    });
                });
            }
            cx.notify();
        }
    }

    pub(super) fn settings_mount_suspended_by_dashboard(
        &self,
        mount: floating_workspace::MountIdentity,
        cx: &App,
    ) -> bool {
        self.settings_dashboard_handoff
            .as_ref()
            .is_some_and(|handoff| {
                handoff.settings_mount == mount
                    && self.dashboard_handoff_child_current(handoff, cx)
                    && self.dashboard_editor.as_ref().is_some_and(|view| view.read(cx).rehosting)
            })
    }

    fn dashboard_handoff_child_current(&self, handoff: &DashboardHandoff, cx: &App) -> bool {
        self.dashboard_editor.as_ref().is_some_and(|view| {
            view.entity_id() == handoff.dashboard_entity
                && view.read(cx).mount_is_current(&handoff.dashboard_mount)
        })
    }

    pub(super) fn release_settings_dashboard_handoff(
        &mut self,
    ) -> Option<floating_workspace::MountIdentity> {
        let handoff = self.settings_dashboard_handoff.take()?;
        if !self.settings_editor.is_current(handoff.settings_mount) {
            return None;
        }
        self.floating_workspace
            .mount(FLOATING_KEY, handoff.settings_mount);
        Some(handoff.settings_mount)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_footer_suppresses_duplicate_outcomes_without_hiding_live_warnings() {
        assert!(super::show_search_feedback(false, false, false));
        assert!(!super::show_search_feedback(false, true, false));
        assert!(super::show_search_feedback(false, true, true));
        assert!(!super::show_search_feedback(true, false, false));
    }

    use super::{MainSection, SettingsEditorState, SettingsPresentation, default_size};
    use super::{Bounds, point, px, size};
    use crate::gpui_frontend::{AppliedWindowSize, ForegroundIdentity, NativeWindow, utility_mount};
    use gpui_kit::{EntityId, WindowId};

    #[::core::prelude::v1::test]
    fn actions_footer_requires_an_owner_and_its_own_expanded_section() {
        let mut disclosure = super::SettingsDisclosure::default();
        disclosure.set(MainSection::ActionsFeedback, false);
        disclosure.set(MainSection::PasteSequences, true);
        assert!(!disclosure.actions_save_visible(true));
        disclosure.set(MainSection::ActionsFeedback, true);
        assert!(!disclosure.actions_save_visible(false));
        assert!(disclosure.actions_save_visible(true));
        disclosure.set(MainSection::PasteSequences, false);
        assert!(disclosure.actions_save_visible(true));
        disclosure.set(MainSection::ActionsFeedback, false);
        assert!(!disclosure.actions_save_visible(true));
    }

    #[::core::prelude::v1::test]
    fn utility_size_controls_respect_pending_failure_and_unsupported_data() {
        use multi_launcher::settings::{UtilitySizePreference, UtilitySizeRevision};
        use multi_launcher::utility_size::UtilitySizeStatus;
        use super::utility_size_actions;

        let mut status = UtilitySizeStatus {
            preference: UtilitySizePreference::Missing,
            acknowledged_revision: None,
            pending_revision: None,
            failure: None,
        };
        assert_eq!(utility_size_actions(&status), (true, false));
        status.failure = Some((UtilitySizeRevision(1), "write failed".into()));
        assert_eq!(utility_size_actions(&status), (true, true));
        status.pending_revision = Some(UtilitySizeRevision(2));
        assert_eq!(utility_size_actions(&status), (false, false));
        status.pending_revision = None;
        status.preference = UtilitySizePreference::Unsupported;
        assert_eq!(utility_size_actions(&status), (false, false));
    }

    #[test]
    fn gesture_section_projects_installed_membership_independently_of_runtime_recognition() {
        use super::{InstalledLauncherProviders, gesture_section_present};
        use std::collections::HashSet;
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["mouse_gestures".to_owned()]);
        assert!(gesture_section_present(providers.plugins(), None));
        assert!(gesture_section_present(providers.plugins(), Some(&enabled)));
        assert!(!gesture_section_present(providers.plugins(), Some(&HashSet::new())));
        assert!(!gesture_section_present(providers.plugins().filter(|p| p.name() != "mouse_gestures"), Some(&enabled)));
        assert!(!MainSection::MouseGestures.default_open());
        let without = |section| section != MainSection::MouseGestures;
        assert_eq!(MainSection::MouseGestures.scroll_item(without), None);
        assert_eq!(MainSection::MouseGestures.scroll_item(|_| true), MainSection::Notes.scroll_item(without));
        assert_eq!(MainSection::Notes.scroll_item(|_| true), Some(9));
    }

    #[test]
    fn clipboard_modify_section_follows_provider_order_and_reveals_independently_of_actions() {
        let section = MainSection::ClipboardModify;
        assert_eq!(section.plugin_name(), Some("clipboard_modify"));
        assert!(!section.default_open());
        assert_eq!(section.scroll_item(|s| s != section), None);
        let plugins: Vec<_> = MainSection::plugin_order().collect();
        assert_eq!(plugins.iter().filter(|s| **s == section).count(), 1);
        assert!(plugins.windows(3).any(|group| group == [MainSection::Calculator, section, MainSection::FileSearch]));
        let mut state = SettingsEditorState::default();
        state.reveal_section(section);
        assert!(state.section_expanded(section));
        assert!(!state.section_expanded(MainSection::ActionsFeedback));
        state.disclosure.set_plugins_open(false);
        assert!(!state.section_expanded(section));
        state.disclosure.set(MainSection::ActionsFeedback, true);
        assert!(!state.section_expanded(section));
    }

    #[test]
    fn diff_section_uses_registry_membership_and_preserves_adjacent_section_identity() {
        assert_eq!(&MainSection::ORDER[9..12], &[MainSection::Stopwatch, MainSection::Diff, MainSection::Shell]);
        assert_eq!(MainSection::Diff.plugin_name(), Some("diff"));
        assert_eq!(MainSection::plugin_order().filter(|s| *s == MainSection::Diff).count(), 1);
        assert_eq!(MainSection::Diff.scroll_item(|s| s != MainSection::Diff), None);
        let mut disclosure = super::SettingsDisclosure::default();
        assert!(disclosure.set(MainSection::Diff, true));
        assert!(disclosure.plugins_open);
        assert!(disclosure.expanded[MainSection::Diff.index()]);
        assert!(!disclosure.expanded[MainSection::Stopwatch.index()]);
        assert!(!disclosure.expanded[MainSection::Shell.index()]);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_section_tracks_registry_order_and_membership() {
        let section = MainSection::MkMacro;
        assert_eq!(section.plugin_name(), Some("mkmacro"));
        assert!(!section.default_open());
        assert_eq!(section.scroll_item(|s| s != section), None);
        let plugins: Vec<_> = MainSection::plugin_order().collect();
        assert_eq!(plugins.iter().filter(|s| **s == section).count(), 1);
        let position = |target| plugins.iter().position(|s| *s == target).unwrap();
        assert!(position(MainSection::History) < position(section));
        assert!(position(section) < position(MainSection::Screenshot));
    }

    #[::core::prelude::v1::test]
    fn history_section_uses_stock_membership_and_disclosure_order() {
        let history = MainSection::History;
        assert_eq!(history.plugin_name(), Some("history"));
        assert!(!history.default_open());
        assert_eq!(history.scroll_item(|section| section != history), None);
        let plugins: Vec<_> = MainSection::plugin_order().collect();
        assert_eq!(plugins.iter().filter(|section| **section == history).count(), 1);
        assert!(plugins.windows(2).any(|pair| pair == [MainSection::Shell, history]));
        let mut disclosure = super::SettingsDisclosure::default();
        assert!(disclosure.set(history, true));
        assert!(disclosure.plugins_open);
        assert!(disclosure.expanded[history.index()]);
        assert!(!disclosure.expanded[MainSection::Shell.index()]);
    }

    #[test]
    fn stopwatch_plugin_section_follows_stock_disclosure_and_registry_order() {
        let stopwatch = MainSection::Stopwatch;
        assert_eq!(stopwatch.plugin_name(), Some("stopwatch"));
        assert!(!stopwatch.default_open());
        assert_eq!(stopwatch.scroll_item(|section| section != stopwatch), None);
        assert_eq!(stopwatch.scroll_item(|_| true), MainSection::Calculator.scroll_item(|_| true));
        let plugins: Vec<_> = MainSection::plugin_order().collect();
        assert_eq!(plugins.iter().filter(|section| **section == stopwatch).count(), 1);
        assert!(plugins.iter().position(|section| *section == MainSection::MouseGestures).unwrap()
            < plugins.iter().position(|section| *section == stopwatch).unwrap());
        for (index, section) in MainSection::ORDER.into_iter().enumerate() {
            assert_eq!(section.index(), index);
        }
    }

    #[test]
    fn gesture_section_rejects_collapsed_reopened_and_rehosted_settings_sources() {
        let mut state = SettingsEditorState::default();
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } };
        let mount = state.attach(WindowId::from(1), native);
        let shell = state.shell_receipt().unwrap();
        state.reveal_section(MainSection::MouseGestures);
        let issued = state.disclosure_revision();
        assert!(state.gesture_disclosure_current(mount, &shell, issued));
        state.set_attached_collapsed(true);
        assert!(!state.gesture_disclosure_current(mount, &shell, issued));
        state.set_attached_collapsed(false);
        state.disclosure.set(MainSection::MouseGestures, false);
        state.reveal_section(MainSection::MouseGestures);
        assert!(!state.gesture_disclosure_current(mount, &shell, issued));
        let reopened = state.disclosure_revision();
        assert!(state.gesture_disclosure_current(mount, &shell, reopened));
        let popup = state.replace_host(WindowId::from(2), native, SettingsPresentation::Popout).unwrap();
        assert!(!state.gesture_disclosure_current(mount, &shell, reopened));
        assert!(state.gesture_disclosure_current(mount, &popup, reopened));
        state.retire();
        assert!(!state.gesture_disclosure_current(mount, &popup, reopened));
    }

    #[test]
    fn playback_scroll_uses_the_current_host_viewport_origin() {
        use super::{Bounds, playback_scroll_offset, point, px, size};
        let bounds = |top| Bounds::new(point(px(0.0), px(top)), size(px(620.0), px(380.0)));
        assert_eq!(playback_scroll_offset(bounds(140.0), bounds(230.0), px(220.0)), px(-90.0));
        assert_eq!(playback_scroll_offset(bounds(320.0), bounds(410.0), px(220.0)), px(-90.0));
        assert_eq!(playback_scroll_offset(bounds(140.0), bounds(230.0), px(30.0)), px(-30.0));
    }

    #[test]
    fn settings_wheel_handoff_distinguishes_movement_from_edges() {
        use super::{ScrollDelta, point, px, settings_wheel_consumed};
        let line_height = px(18.0);
        let maximum = px(101.375);
        let down = ScrollDelta::Lines(point(0.0, -1.0));
        assert!(settings_wheel_consumed(down, line_height, px(-118.0), maximum));
        assert!(!settings_wheel_consumed(down, line_height, -maximum - line_height, maximum));
        let up = ScrollDelta::Lines(point(-1.0, 1.0));
        assert!(settings_wheel_consumed(up, line_height, px(17.0), maximum));
        assert!(!settings_wheel_consumed(up, line_height, line_height, maximum));

        // Precise input uses pixels unchanged, including the X fallback.
        let precise = ScrollDelta::Pixels(point(px(-2.125), px(0.0)));
        assert!(settings_wheel_consumed(precise, line_height, -maximum - px(2.0), maximum));
        assert!(!settings_wheel_consumed(precise, line_height, -maximum - px(2.125), maximum));
        assert!(!settings_wheel_consumed(precise, line_height, px(-2.125), px(0.0)));
    }

    #[test]
    fn close_and_reopen_issue_a_new_exact_workspace_mount() {
        let mut state = SettingsEditorState::default();
        let window = WindowId::from(1);
        let native = NativeWindow {
            identity: ForegroundIdentity {
                hwnd: 1,
                process_id: 2,
                thread_id: 3,
            },
        };
        let first = state.attach(window, native);
        assert!(state.is_current(first));
        state.retire();
        assert!(!state.is_current(first));

        let second = state.attach(window, native);
        assert!(state.is_current(second));
        assert_ne!(first.generation, second.generation);
        assert_eq!(first.session_epoch, second.session_epoch);
        assert!(!state.is_current(first));
    }

    #[test]
    fn theme_page_replaces_general_controls_and_preserves_their_state_across_hosts() {
        let mut state = SettingsEditorState::default();
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } };
        let mount = state.attach(WindowId::from(31), native);
        state.reveal_section(MainSection::Dashboard);
        let expanded = state.disclosure.expanded;
        let revision = state.disclosure_revision();
        assert!(!state.showing_theme());
        assert!(state.show_theme(true));
        assert_ne!(state.disclosure_revision(), revision);
        assert!(MainSection::ORDER.into_iter().all(|section| !state.section_expanded(section)));
        state.replace_host(WindowId::from(32), native, SettingsPresentation::Popout).unwrap();
        assert!(state.showing_theme());
        assert!(state.is_current(mount));
        assert!(state.show_theme(false));
        assert_eq!(state.disclosure.expanded, expanded);
        assert!(state.section_expanded(MainSection::Dashboard));
        state.show_theme(true);
        state.retire();
        state.attach(WindowId::from(31), native);
        assert!(!state.showing_theme());
    }

    #[test]
    fn settings_disclosure_reveals_only_one_owner_and_survives_host_replacement() {
        let default_disclosure = MainSection::ORDER.map(|section| {
            matches!(section, MainSection::Hotkeys | MainSection::LauncherWindow | MainSection::SearchResults)
        });
        let search_only = MainSection::ORDER.map(|section| section == MainSection::SearchResults);
        let mut state = SettingsEditorState::default();
        let attached = WindowId::from(31);
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } };
        let mount = state.attach(attached, native);
        assert_eq!(state.disclosure.expanded, default_disclosure);
        assert!(state.disclosure.change([false; MainSection::ORDER.len()]));
        assert!(state.reveal_section(MainSection::SearchResults));
        assert!(!state.reveal_section(MainSection::SearchResults));
        assert_eq!(state.disclosure.expanded, search_only);
        let revision = state.disclosure_revision();
        state.disclosure.rendered.set(Some(super::RenderedSettingsBody {
            window: attached, revision, dashboard_item: 9,
        }));
        assert_eq!(state.dashboard_scroll_item(attached, revision), Some(9));
        assert_eq!(state.dashboard_scroll_item(attached, revision - 1), None);
        let popup = WindowId::from(32);
        state.replace_host(popup, native, SettingsPresentation::Popout).unwrap();
        assert!(state.is_current(mount));
        assert_eq!(state.disclosure.expanded, search_only);
        assert!(!state.disclosure_rendered(popup, revision));
        assert_eq!(state.dashboard_scroll_item(popup, revision), None);
        state.retire();
        state.attach(attached, native);
        assert_eq!(state.disclosure.expanded, default_disclosure);
        assert!(!state.disclosure_rendered(attached, revision));
    }

    #[test]
    fn plugin_disclosure_preserves_children_and_reveals_the_parent_for_navigation() {
        let mut disclosure = super::SettingsDisclosure::default();
        assert!(!disclosure.plugins_open);
        assert!(disclosure.set(MainSection::Shell, true));
        assert!(disclosure.plugins_open);
        let revision = disclosure.revision;
        assert!(disclosure.set_plugins_open(false));
        assert!(disclosure.revision > revision);
        assert!(disclosure.expanded[MainSection::Shell.index()]);
        assert!(disclosure.set(MainSection::Shell, true));
        assert!(disclosure.plugins_open);
        assert!(!disclosure.set(MainSection::Shell, true));

        let mut present = [false; MainSection::ORDER.len()];
        present[MainSection::Shell.index()] = true;
        present[MainSection::Notes.index()] = true;
        disclosure.toggle_plugins(present);
        assert!(disclosure.expanded[MainSection::Shell.index()]);
        assert!(disclosure.expanded[MainSection::Notes.index()]);
        assert!(!disclosure.expanded[MainSection::ColorPicker.index()]);
        disclosure.set_top_level(false);
        assert!(!disclosure.plugins_open);
        assert!(disclosure.expanded[MainSection::Notes.index()]);
        disclosure.set_top_level(true);
        assert!(disclosure.plugins_open);
        assert!(!disclosure.expanded[MainSection::ColorPicker.index()]);
        disclosure.toggle_plugins(present);
        assert!(!disclosure.expanded[MainSection::Shell.index()]);
        assert!(!disclosure.expanded[MainSection::Notes.index()]);
    }

    #[test]
    fn section_bounds_are_bound_to_host_disclosure_and_current_membership() {
        let state = SettingsEditorState::default();
        let presence = [true; MainSection::ORDER.len()];
        let window = WindowId::from(91);
        let bounds = Bounds::new(point(px(1.), px(2.)), size(px(30.), px(10.)));
        state.disclosure.section_bounds.borrow_mut()[MainSection::Shell.index()] =
            Some(super::SectionBounds { window, revision: 1, presence, bounds });
        assert_eq!(state.section_scroll_bounds(window, 1, MainSection::Shell, presence), Some(bounds));
        assert_eq!(state.section_scroll_bounds(WindowId::from(92), 1, MainSection::Shell, presence), None);
        assert_eq!(state.section_scroll_bounds(window, 2, MainSection::Shell, presence), None);
        let mut changed = presence;
        changed[MainSection::ColorPicker.index()] = false;
        assert_eq!(state.section_scroll_bounds(window, 1, MainSection::Shell, changed), None);
    }

    #[test]
    fn attached_default_keeps_stock_width_and_half_height_with_stock_limits() {
        assert_eq!(
            default_size(AppliedWindowSize {
                width: 1200.0,
                height: 500.0,
            }),
            super::PreferredWindowSize {
                width: 640.0,
                height: 360.0,
            }
        );
        assert_eq!(
            default_size(AppliedWindowSize {
                width: 1200.0,
                height: 1000.0,
            }),
            super::PreferredWindowSize {
                width: 640.0,
                height: 500.0,
            }
        );
        assert_eq!(
            default_size(AppliedWindowSize {
                width: 1200.0,
                height: 2000.0,
            }),
            super::PreferredWindowSize {
                width: 640.0,
                height: 720.0,
            }
        );
    }

    #[test]
    fn settings_operation_receipts_bind_shell_section_and_attempt_but_not_visibility() {
        let mut state = SettingsEditorState::default();
        let shell = state.attach(
            WindowId::from(7),
            NativeWindow {
                identity: ForegroundIdentity {
                    hwnd: 11,
                    process_id: 12,
                    thread_id: 13,
                },
            },
        );
        let section_owner = utility_mount::MountOwner::default();
        let section_mount = section_owner.attach();
        let section = EntityId::from(99);
        let receipt = state
            .host_owner()
            .operation(
                section,
                section_mount.clone(),
                5,
                21,
                WindowId::from(7),
            )
            .expect("attached Settings shell should issue work receipts");

        assert!(receipt.session_current(section, &section_mount, 5));
        assert!(!receipt.session_current(section, &section_mount, 6));
        assert!(!receipt.session_current(EntityId::from(100), &section_mount, 5));
        assert!(!receipt.session_current(
            section,
            &utility_mount::MountOwner::default().attach(),
            5,
        ));
        assert!(receipt.host_current(
            &state.host_owner(),
            section,
            &section_mount,
            5,
            WindowId::from(7),
        ));

        state.retire();
        assert!(!receipt.session_current(section, &section_mount, 5));
        assert_eq!(shell.generation, 1);
    }

    #[test]
    fn rehosting_changes_exact_shell_receipt_without_replacing_the_settings_session() {
        let mut state = SettingsEditorState::default();
        let attached_window = WindowId::from(20);
        let attached_native = NativeWindow {
            identity: ForegroundIdentity {
                hwnd: 21,
                process_id: 22,
                thread_id: 23,
            },
        };
        let mount = state.attach(attached_window, attached_native);
        let attached = state.shell_receipt().expect("attached shell receipt");
        let section_owner = utility_mount::MountOwner::default();
        let section_mount = section_owner.attach();
        let section = EntityId::from(24);
        let attached_operation = state
            .host_owner()
            .operation(section, section_mount.clone(), 1, 3, attached_window)
            .expect("attached operation receipt");

        let popup_window = WindowId::from(25);
        let popup_native = NativeWindow {
            identity: ForegroundIdentity {
                hwnd: 26,
                process_id: 27,
                thread_id: 28,
            },
        };
        let popup = state
            .replace_host(
                popup_window,
                popup_native,
                SettingsPresentation::Popout,
            )
            .expect("same retained mount can move to a popup");
        let current_popup = state.shell_receipt().expect("popup shell receipt");

        assert!(state.is_current(mount));
        assert_eq!(attached.mount().generation(), popup.mount().generation());
        assert_eq!(attached.mount().owner_identity(), popup.mount().owner_identity());
        assert!(current_popup.matches_exact(&popup));
        assert!(!current_popup.matches_exact(&attached));
        assert!(attached_operation.session_current(section, &section_mount, 1));
        assert!(!attached_operation.host_current(
            &state.host_owner(),
            section,
            &section_mount,
            1,
            attached_window,
        ));

        let popup_operation = state
            .host_owner()
            .operation(section, section_mount.clone(), 2, 4, popup_window)
            .expect("popup shell can issue its own operation receipt");
        assert!(popup_operation.host_current(
            &state.host_owner(),
            section,
            &section_mount,
            2,
            popup_window,
        ));

        state
            .replace_host(attached_window, attached_native, SettingsPresentation::Attached)
            .expect("same mount can return to the attached shell");
        assert!(popup_operation.session_current(section, &section_mount, 2));
        assert!(!popup_operation.host_current(
            &state.host_owner(),
            section,
            &section_mount,
            2,
            popup_window,
        ));
        state.retire();
        assert!(!popup_operation.session_current(section, &section_mount, 2));
    }
}
