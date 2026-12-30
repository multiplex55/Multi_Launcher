//! Checked ownership for one replaceable retained utility mount.
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum UtilityKind {
    Json,
    Xml,
    Regex,
    ClipboardHistory,
    ClipboardModify,
    Snippets,
    QuickNotes,
    Timer,
    MouseGestures,
    MouseGestureSettings,
    MouseSettings,
    PluginEditor,
    DashboardEditor,
    Settings,
    PasteSequences,
    HotkeyDirectory,
    MkMacro,
    MkMacroCatalog,
    MkMacroActionEditor,
    MkMacroRecordingReview,
    PastePlaybackSettings,
    FileSearch,
    FolderSize,
    BatchRename,
    ImageCompare,
    ScreenRecorderSetup,
    Diff,
    ExplorerTabs,
    Calendar,
    CalendarChild,
    TableUtility,
    NotificationInbox,
    QrGenerator,
    PasswordGenerator,
    DateTimeStudio,
    SearchReplace,
    FileLock,
    #[cfg(windows)]
    FileOperationsCenter,
    TodoView,
    UnusedNoteAssets,
    NoteTemplates,
    NoteImageViewer,
    NotePrint,
    CalculationReference,
    CalculationDependencies,
    CalculationSensitivity,
    CalculationCharts,
    NoteForm,
    MarkdownStudio,
    DiagramStudio,
    DiagramViewer,
    DuplicateFinder,
    #[cfg(windows)]
    ZipExtractor,
    #[cfg(windows)]
    DownloadsTriage,
}

pub(super) struct UtilityPopup {
    pub window: super::AnyWindowHandle,
    pub native: Option<super::NativeWindow>,
    pub _subscription: super::Subscription,
    pub geometry: Option<super::utility_host::ShellGeometry>,
    pub pending_reveal: Option<super::utility_host::ForegroundDelivery>,
}

pub(super) fn transfer_source_is_owned<T: PartialEq>(
    transferring: bool,
    tracked: Option<T>,
    local: T,
) -> bool {
    transferring && tracked == Some(local)
}

static NEXT_MOUNT_OWNER_ID: AtomicU64 = AtomicU64::new(1);

struct MountOwnerState {
    generation: AtomicU64,
    identity: u64,
}

#[derive(Clone)]
pub(super) struct MountOwner(Arc<MountOwnerState>);
impl Default for MountOwner {
    fn default() -> Self {
        let identity = NEXT_MOUNT_OWNER_ID.fetch_add(1, Ordering::Relaxed).max(1);
        Self(Arc::new(MountOwnerState {
            generation: AtomicU64::new(0),
            identity,
        }))
    }
}
#[derive(Clone)]
pub(super) struct MountReceipt {
    owner: MountOwner,
    generation: u64,
}
impl MountOwner {
    pub fn attach(&self) -> MountReceipt {
        let generation = self.0.generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1).max(1);
        MountReceipt {
            owner: self.clone(),
            generation,
        }
    }
    pub fn retire(&self) {
        self.0.generation.fetch_add(1, Ordering::AcqRel);
    }
}
impl MountReceipt {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn owner_identity(&self) -> u64 {
        self.owner.0.identity
    }

    pub fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner.0, &other.owner.0) && self.generation == other.generation
    }
    pub fn is_current(&self) -> bool {
        self.owner.0.generation.load(Ordering::Acquire) == self.generation
    }
}
#[cfg(test)]
mod tests {
    use super::{MountOwner, transfer_source_is_owned};
    #[test]
    fn source_close_is_vetoed_only_for_exact_transfer_window() {
        assert!(transfer_source_is_owned(true, Some(1), 1));
        assert!(!transfer_source_is_owned(true, Some(1), 2));
        assert!(!transfer_source_is_owned(false, Some(1), 1));
        assert!(!transfer_source_is_owned(true, None, 1));
    }
    #[test]
    fn replacement_and_retirement_revoke_exact_mount() {
        let owner = MountOwner::default();
        let first = owner.attach();
        assert!(first.is_current());
        let second = owner.attach();
        assert!(!first.is_current());
        assert!(second.is_current());
        assert!(!first.matches(&second));
        assert!(second.matches(&second.clone()));
        let unrelated = MountOwner::default().attach();
        assert!(!second.matches(&unrelated));
        owner.retire();
        assert!(!second.is_current());
    }

    #[test]
    fn independent_owners_have_distinct_stable_identities_at_same_generation() {
        let first_owner = MountOwner::default();
        let second_owner = MountOwner::default();
        let first = first_owner.attach();
        let second = second_owner.attach();
        assert_eq!(first.generation(), second.generation());
        assert_ne!(first.owner_identity(), second.owner_identity());
        assert_eq!(first.owner_identity(), first.clone().owner_identity());
        assert!(!first.matches(&second));
    }
}
