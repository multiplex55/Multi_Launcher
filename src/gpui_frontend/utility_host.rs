//! Checked native shell and Dock/Pop Out transitions for JSON.
use super::json_utility::JsonWorkspace;
use super::hotkey_directory::DirectoryView;
use super::markdown_studio::{FLOATING_KEY as STUDIO_FLOATING_KEY, Studio};
use super::diagram_studio::{FLOATING_KEY as DIAGRAM_FLOATING_KEY, DiagramStudio};
use super::utility_mount::UtilityPopup;
use super::*;
use multi_launcher::settings::{
    RememberedPresentation, SavedWindowPosition, UtilitySizeRevision, UtilityToolKey,
};

pub(super) enum InheritedOrigin {
    FileSearch(super::file_search_handoff::FileSearchOrigin),
    #[cfg(windows)]
    Downloads(super::downloads_triage::DirectoryOrigin),
}

impl InheritedOrigin {
    fn source_current(&self, root: &RootWindow, cx: &mut Context<RootWindow>) -> bool {
        let (_, native, _, _) = self.source();
        self.current(root, native.identity, cx)
    }

    fn source(&self) -> (&utility_mount::MountReceipt, NativeWindow, bool, u64) {
        match self {
            Self::FileSearch(origin) => (&origin.mount, origin.native, origin.popout, origin.root_revision),
            #[cfg(windows)]
            Self::Downloads(origin) => (&origin.source.mount, origin.source.native, origin.source.popout, origin.source.root_revision),
        }
    }

    fn current(&self, root: &RootWindow, foreground: ForegroundIdentity, cx: &mut Context<RootWindow>) -> bool {
        match self {
            Self::FileSearch(origin) => root.file_search_origin_current(origin, foreground, cx),
            #[cfg(windows)]
            Self::Downloads(origin) => root.downloads_origin_current(origin, foreground, cx),
        }
    }

    fn report(&self, root: &RootWindow, message: &str, cx: &mut Context<RootWindow>) {
        match self {
            Self::FileSearch(origin) => root.file_search_origin_error(origin, message, cx),
            #[cfg(windows)]
            Self::Downloads(origin) => {
                if root.downloads_origin_current(origin, origin.source.native.identity, cx)
                    && let Some(view) = root.downloads_triage.clone()
                {
                    view.update(cx, |view, cx| view.report_inspect_error(message.into(), cx));
                }
            }
        }
    }

    fn abort(&self, root: &mut RootWindow, owner: EntityId, expected: &utility_mount::MountReceipt,
        message: &str, cx: &mut Context<RootWindow>) {
        match self {
            Self::FileSearch(origin) => root.abort_file_search_handoff(origin, owner, expected, message, cx),
            #[cfg(windows)]
            Self::Downloads(origin) => {
                if let Some(view) = root.folder_size_view.clone().filter(|v| v.entity_id() == owner) {
                    view.update(cx, |view, cx| {
                        if expected.is_current() && expected.matches(&view.mount) {
                            if origin.fresh { view.staging = false; view.shutdown(); }
                            else { view.rehosting = false; }
                            cx.notify();
                        }
                    });
                }
                self.report(root, message, cx);
            }
        }
    }

    fn commit(&self, root: &mut RootWindow, owner: EntityId, host: WindowId, cx: &mut Context<RootWindow>) -> bool {
        match self {
            Self::FileSearch(origin) => root.commit_file_search_handoff(origin, owner, host, cx),
            #[cfg(windows)]
            Self::Downloads(origin) => root.folder_size_view.clone().filter(|v| v.entity_id() == owner)
                .is_some_and(|view| view.update(cx, |view, cx| {
                    if !view.is_mounted_in(host, true) || !view.rehosting || view.busy() { return false; }
                    view.prefill(origin.target.clone(), cx);
                    view.staging = false;
                    true
                })),
        }
    }
}

pub(super) fn default_popup_geometry(
    metrics: NativeWindowMetrics,
    client_size: (f32, f32),
) -> Option<NativeWindowGeometry> {
    let scale = metrics.scale_factor;
    let width = metrics.outer.width() as f32;
    let height = metrics.outer.height() as f32;
    let outer_width = client_size.0 + (width - metrics.client_width as f32).max(0.0) / scale;
    let outer_height = client_size.1 + (height - metrics.client_height as f32).max(0.0) / scale;
    NativeWindowGeometry::new(
        SavedWindowPosition {
            x: (metrics.outer.left as f32 + width / 2.0) / scale - outer_width / 2.0,
            y: (metrics.outer.top as f32 + height / 2.0) / scale - outer_height / 2.0,
        },
        PreferredWindowSize { width: outer_width, height: outer_height },
        scale,
    ).ok()
}

/// Outer-size metadata for a factory client size at the live window's DPI.
pub(super) fn reset_factory_outer_size(native: NativeWindow, client: (f32, f32)) -> Option<PreferredWindowSize> {
    let target = checked_geometry_target(native)?;
    let metrics = native_window_metrics(target, 1.0).ok().flatten()?;
    default_popup_geometry(metrics, client).map(|geometry| geometry.size)
}

pub(super) fn shell_geometry_mount_is_current(
    mounted_in_popup: bool,
    receipt: &utility_mount::MountReceipt,
) -> bool {
    mounted_in_popup && receipt.is_current()
}

fn inherited_popup_target_allowed(mount: bool, installed: bool, presented: bool, modal_clear: bool) -> bool {
    mount && installed && presented && modal_clear
}

fn strict_file_origin(kind: utility_mount::UtilityKind) -> bool {
    match kind {
        utility_mount::UtilityKind::SearchReplace => true,
        #[cfg(windows)]
        utility_mount::UtilityKind::FileOperationsCenter => true,
        _ => false,
    }
}

fn cold_destination_active(
    kind: utility_mount::UtilityKind,
    kit_active: bool,
    activated: bool,
    visible: impl FnOnce() -> bool,
) -> bool {
    // Windows queues GPUI's WM_ACTIVATE callback. During synchronous transfer the
    // new shell's cached active flag can still be false after SetForegroundWindow.
    if strict_file_origin(kind) { activated && visible() } else { kit_active }
}

fn reveal_source_window_current(strict_gesture: bool, prompt: bool, menu_or_dialog: bool, native: bool) -> bool {
    !strict_gesture || (!prompt && !menu_or_dialog && native)
}

/// A checked geometry observer owned by one utility shell mount.
pub(super) struct ShellGeometry {
    key: UtilityToolKey,
    pub(super) native: NativeWindow,
    pub(super) receipt: utility_mount::MountReceipt,
    stamp: NativeGeometryStamp,
    slot: NativeGeometrySlot,
    _binding: NativeGeometryBinding,
    factory_size: Option<PreferredWindowSize>,
    pending_reset: Option<UtilitySizeRevision>,
}
impl ShellGeometry {
    pub(super) fn pending_reset_revision(&self) -> Option<UtilitySizeRevision> {
        self.pending_reset
    }

    pub(super) fn take_ready_reset(&mut self) -> Option<UtilitySizeRevision> {
        take_ready_hosted_reset(&mut self.pending_reset, self._binding.gesture_active())
    }

    pub(super) fn reset_owner_current(&self, key: UtilityToolKey, native: NativeWindow, mount: &utility_mount::MountReceipt) -> bool {
        let Some(target) = checked_geometry_target(native) else { return false; };
        self.key == key && self.native == native && self.receipt.is_current() && self.receipt.matches(mount)
            && self._binding.is_live() && self._binding.window_handle() == Some(target.hwnd)
    }

    pub(super) fn clear_pending_reset(&mut self, revision: UtilitySizeRevision) {
        if self.pending_reset == Some(revision) { self.pending_reset = None; }
    }

    pub(super) fn prepare_reset(&mut self, revision: UtilitySizeRevision) -> Option<multi_launcher::utility_geometry_binding::NativeGeometrySuppression> {
        if self._binding.gesture_active() {
            self.pending_reset = Some(revision);
            return None;
        }
        if self.slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some() { return None; }
        self._binding.suppress_programmatic()
    }

    pub(super) fn attach(
        native: NativeWindow,
        key: UtilityToolKey,
        receipt: utility_mount::MountReceipt,
        sequence: Arc<AtomicU64>,
        wake: Arc<HashWakeSignal>,
    ) -> Result<Self, String> {
        if !receipt.is_current() {
            return Err("utility mount changed".into());
        }
        let target = checked_geometry_target(native)
            .ok_or_else(|| "utility HWND could not be checked".to_owned())?;
        let generation = sequence.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let stamp = NativeGeometryStamp {
            session_epoch: generation,
            mount_generation: generation,
        };
        let slot = new_native_geometry_slot();
        let factory_size = native_window_metrics(target, 1.0)
            .ok()
            .flatten()
            .and_then(outer_size_in_points);
        let binding = NativeGeometryBinding::attach_checked(
            target,
            key,
            stamp,
            slot.clone(),
            1.0,
            sequence,
            Arc::new(move |_| wake.notify()),
        )?;
        if key.as_str() == gesture_editor::host::KEY {
            let maximum = gesture_editor::FLOATING_MAX_SIZE;
            binding.set_maximum_client_size(maximum.width as u32, maximum.height as u32);
        }
        Ok(Self {
            key,
            native,
            receipt,
            stamp,
            slot,
            _binding: binding,
            factory_size,
            pending_reset: None,
        })
    }
    pub(super) fn take(
        &self,
    ) -> Option<(UtilityNativeGeometrySample, Option<PreferredWindowSize>)> {
        if !self.receipt.is_current() {
            return None;
        }
        let sample = take_native_geometry(&self.slot, self.key, self.stamp)?;
        let convert = |rect: NativeWindowRect| PhysicalWindowRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        Some((
            UtilityNativeGeometrySample {
                position: convert(sample.position),
                position_scale: sample.position_scale,
                position_sequence: sample.position_sequence,
                size: sample.size.map(convert),
                size_sequence: sample.size_sequence,
            },
            self.factory_size,
        ))
    }
}

#[derive(Clone)]
struct HostedResetOwner {
    mount: utility_mount::MountReceipt,
    window: AnyWindowHandle,
    native: NativeWindow,
}

#[derive(Clone, Copy)]
pub(super) enum DedicatedResetHost {
    Settings,
    Xml,
    CalculationPad,
    CalculationPadChild(PadChildKind),
    MacroChild(MacroChildKind),
    FilePreview,
    GestureBinding,
    GesturePicker,
}

impl DedicatedResetHost {
    fn key(self) -> &'static str {
        match self {
            Self::Settings => settings_host::UTILITY_KEY,
            Self::Xml => "xml-toolkit",
            Self::CalculationPad => "calculation-pad",
            Self::CalculationPadChild(child) => child.key(),
            Self::MacroChild(child) => child.key(),
            Self::FilePreview => "file-preview",
            Self::GestureBinding => "gesture-binding-editor",
            Self::GesturePicker => "gesture-settings-window-picker",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum PadChildKind { Charts, Dependencies, Reference, Sensitivity }

impl PadChildKind {
    const ALL: [Self; 4] = [Self::Charts, Self::Dependencies, Self::Reference, Self::Sensitivity];

    fn key(self) -> &'static str {
        match self {
            Self::Charts => "calculation-pad-charts",
            Self::Dependencies => "calculation-pad-dependencies",
            Self::Reference => "calculation-pad-reference",
            Self::Sensitivity => "calculation-pad-sensitivity",
        }
    }

    pub(super) fn native_sizes(self) -> (PreferredWindowSize, PreferredWindowSize) {
        match self {
            Self::Charts | Self::Dependencies | Self::Sensitivity => (
                PreferredWindowSize { width: 560.0, height: 500.0 },
                PreferredWindowSize { width: 320.0, height: 240.0 },
            ),
            Self::Reference => (super::calculation_pad::reference::DEFAULT_SIZE, super::calculation_pad::reference::MIN_SIZE),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MacroChildKind { StepSearch, WindowPicker, LauncherPicker, Annotation, Parameters, RuntimePrompt }

impl MacroChildKind {
    const ALL: [Self; 6] = [
        Self::StepSearch, Self::WindowPicker, Self::LauncherPicker,
        Self::Annotation, Self::Parameters, Self::RuntimePrompt,
    ];

    fn restore_only(self) -> bool {
        matches!(self, Self::Parameters | Self::RuntimePrompt)
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::StepSearch => "mkmacro-step-search",
            Self::WindowPicker => "mkmacro-window-picker",
            Self::LauncherPicker => "mkmacro-launcher-picker",
            Self::Annotation => "mkmacro-recording-annotation",
            Self::Parameters => "mkmacro-parameters",
            Self::RuntimePrompt => "mkmacro-runtime-prompt",
        }
    }

    pub(super) fn sizes(self) -> ((f32, f32), (f32, f32)) {
        match self {
            Self::StepSearch => ((820., 540.), (320., 220.)),
            Self::WindowPicker => ((720., 600.), (320., 240.)),
            Self::LauncherPicker => ((680., 600.), (320., 240.)),
            Self::Annotation => ((420., 180.), (280., 140.)),
            Self::Parameters => ((460., 440.), (360., 240.)),
            // The runtime prompt has no stock minimum. Native placement requires positive dimensions.
            Self::RuntimePrompt => ((420., 150.), (1., 1.)),
        }
    }
}

pub(super) struct MacroGeometry {
    shell: ShellGeometry,
    kind: MacroChildKind,
    last_resize: Option<u64>,
    parent: utility_mount::MountReceipt,
    store: Arc<Mutex<UtilitySizeStore>>,
}

fn prompt_reset_current(last_resize: Option<u64>, reset: Option<u64>) -> bool {
    reset.is_some_and(|reset| last_resize.is_none_or(|resize| resize <= reset))
}

fn rebind_step_search_mount(
    bound: &mut utility_mount::MountReceipt, previous: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt, pending: &mut Option<UtilitySizeRevision>,
) {
    if bound.matches(previous) && previous.owner_identity() == current.owner_identity()
        && current.is_current() && !previous.matches(current)
    {
        // Preserve the child's observer and any completed user resize. Only
        // the deferred reset belonged to the former Manager mount.
        *pending = None;
        *bound = current.clone();
    }
}

impl MacroGeometry {
    pub(super) fn rebind_manager_parent(
        &mut self, previous: &utility_mount::MountReceipt, current: &utility_mount::MountReceipt,
        child: &utility_mount::MountReceipt,
    ) {
        if matches!(self.kind, MacroChildKind::StepSearch | MacroChildKind::Annotation)
            && child.is_current() && self.shell.receipt.matches(child) {
            rebind_step_search_mount(&mut self.parent, previous, current, &mut self.shell.pending_reset);
        }
    }

    pub(super) fn attach(
        root: &RootWindow, kind: MacroChildKind, native: NativeWindow,
        mount: utility_mount::MountReceipt, parent: utility_mount::MountReceipt,
    ) -> Result<Self, String> {
        let key = UtilityToolKey::parse(kind.key()).map_err(|_| "Unregistered Macro window size.")?;
        let target = checked_geometry_target(native).ok_or("Invalid Macro window target.")?;
        let saved = {
            let mut store = root.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            store.effective_native_geometry(key)
        };
        let minimum = kind.sizes().1;
        if !kind.restore_only() && let Some(saved) = saved
            && let Err(error) = restore_native_window_geometry(target, Some(saved), (minimum.0 as i32, minimum.1 as i32), 1.)
        {
            tracing::warn!(%error, utility = kind.key(), "could not restore Macro child geometry");
        }
        let shell = ShellGeometry::attach(native, key, mount, root.hash_geometry_sequence.clone(), root.hash_wake_signal.clone())?;
        if kind == MacroChildKind::Parameters {
            shell._binding.set_maximum_client_size(720, 720);
        }
        Ok(Self { shell, kind, parent, last_resize: None, store: root.utility_size_store.clone() })
    }

    pub(super) fn current(&self, kind: MacroChildKind, parent: &utility_mount::MountReceipt, mount: &utility_mount::MountReceipt) -> bool {
        self.kind == kind && self.parent.is_current() && self.parent.matches(parent)
            && self.shell.receipt.is_current() && self.shell.receipt.matches(mount)
    }

    fn save(&mut self) -> bool {
        let Some(sample) = self.shell.take() else { return false; };
        if self.kind.restore_only() {
            // Stock prompts read outer size only. Observe local resize ordering
            // without saving their location or turning it into a preference.
            self.last_resize = self.last_resize.max(sample.0.size_sequence);
            return false;
        }
        save_child_geometry(&self.store, self.kind.key(), self.kind.sizes().0, self.shell.native, sample)
    }

    pub(super) fn retire<T: 'static>(slot: &mut Option<Self>, root: WeakEntity<RootWindow>, cx: &mut Context<T>) {
        if let Some(mut geometry) = slot.take() && geometry.save() {
            cx.defer(move |app| {
                let _ = root.update(app, |root, cx| root.start_utility_size_ack_poll(cx));
            });
        }
    }
}

pub(super) struct PadChildGeometrySetup {
    kind: PadChildKind,
    key: UtilityToolKey,
    saved: Option<NativeWindowGeometry>,
    sequence: Arc<AtomicU64>,
    wake: Arc<HashWakeSignal>,
    store: Arc<Mutex<UtilitySizeStore>>,
}

impl PadChildGeometrySetup {
    pub(super) fn new(root: &RootWindow, kind: PadChildKind) -> Self {
        let key = UtilityToolKey::parse(kind.key()).expect("registered Calculation Pad child geometry key");
        let saved = root.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .effective_native_geometry(key);
        Self {
            kind, key, saved,
            sequence: Arc::clone(&root.hash_geometry_sequence),
            wake: Arc::clone(&root.hash_wake_signal),
            store: Arc::clone(&root.utility_size_store),
        }
    }

    pub(super) fn restore(&self, native: NativeWindow) {
        let (_, minimum) = self.kind.native_sizes();
        if let Some(target) = checked_geometry_target(native)
            && let Some(saved) = self.saved
            && let Err(error) = restore_native_window_geometry(
                target, Some(saved), (minimum.width as i32, minimum.height as i32), 1.0,
            )
        {
            tracing::warn!(%error, utility = self.kind.key(), "could not restore Calculation Pad child geometry");
        }
    }

    pub(super) fn attach(&self, native: NativeWindow, receipt: utility_mount::MountReceipt) -> Option<PadChildGeometry> {
        match ShellGeometry::attach(native, self.key, receipt, Arc::clone(&self.sequence), Arc::clone(&self.wake)) {
            Ok(shell) => Some(PadChildGeometry { shell, store: Arc::clone(&self.store) }),
            Err(error) => {
                tracing::warn!(%error, utility = self.kind.key(), "could not observe Calculation Pad child geometry");
                None
            }
        }
    }
}

pub(super) struct PadChildGeometry {
    shell: ShellGeometry,
    store: Arc<Mutex<UtilitySizeStore>>,
}

impl PadChildGeometry {
    pub(super) fn shell(&self) -> &ShellGeometry {
        &self.shell
    }
}

fn save_pad_child_geometry(
    store: &Mutex<UtilitySizeStore>, kind: PadChildKind, native: NativeWindow,
    (sample, factory): (UtilityNativeGeometrySample, Option<PreferredWindowSize>),
) -> bool {
    let client = kind.native_sizes().0;
    save_child_geometry(store, kind.key(), (client.width, client.height), native, (sample, factory))
}

fn save_child_geometry(
    store: &Mutex<UtilitySizeStore>, tool: &'static str, client: (f32, f32), native: NativeWindow,
    (sample, factory): (UtilityNativeGeometrySample, Option<PreferredWindowSize>),
) -> bool {
    let Ok(key) = UtilityToolKey::parse(tool) else { return false; };
    let result = {
        let mut store = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let factory = if store.native_reset_size_is_current(key) {
            reset_factory_outer_size(native, client)
        } else {
            store.effective_native_geometry(key).is_none().then_some(factory).flatten()
        };
        store.observe_native_geometry(key, sample, factory)
    };
    match result {
        Ok(Some(_)) => true,
        Err(error) => {
            tracing::warn!(%error, utility = tool, "could not save child window geometry");
            false
        }
        Ok(None) => false,
    }
}

pub(super) fn retire_pad_child_geometry<T: 'static>(
    geometry: &mut Option<PadChildGeometry>, kind: PadChildKind, root: WeakEntity<RootWindow>, cx: &mut Context<T>,
) {
    let Some(geometry) = geometry.take() else { return; };
    let Some(sample) = geometry.shell.take() else { return; };
    // Submit the old mount's last observation before its successor reads the saved size.
    if save_pad_child_geometry(&geometry.store, kind, geometry.shell.native, sample) {
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| root.start_utility_size_ack_poll(cx));
        });
    }
}

#[derive(Clone)]
enum GestureChildIdentity {
    Binding(EntityId, Arc<AtomicBool>),
    Picker(u64, Arc<AtomicU64>),
}

impl GestureChildIdentity {
    fn matches_current(&self, current: &Self) -> bool {
        match (self, current) {
            (Self::Binding(a, lease), Self::Binding(b, other)) => {
                a == b && Arc::ptr_eq(lease, other) && lease.load(Ordering::Acquire)
            }
            // Activation changes with focus. The epoch and activation owner identify the live picker.
            (Self::Picker(a, lease), Self::Picker(b, other)) => a == b && Arc::ptr_eq(lease, other),
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(super) struct GestureChildResetReceipt {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) window: AnyWindowHandle,
    pub(super) native: NativeWindow,
    identity: GestureChildIdentity,
    client: (f32, f32),
    minimum: (f32, f32),
}

impl GestureChildResetReceipt {
    pub(super) fn binding(
        mount: utility_mount::MountReceipt, window: AnyWindowHandle, native: NativeWindow,
        child: EntityId, lease: Arc<AtomicBool>, client: (f32, f32), minimum: (f32, f32),
    ) -> Self {
        Self { mount, window, native, identity: GestureChildIdentity::Binding(child, lease), client, minimum }
    }

    pub(super) fn picker(
        mount: utility_mount::MountReceipt, window: AnyWindowHandle, native: NativeWindow,
        epoch: u64, activation: Arc<AtomicU64>, client: (f32, f32), minimum: (f32, f32),
    ) -> Self {
        Self { mount, window, native, identity: GestureChildIdentity::Picker(epoch, activation), client, minimum }
    }

    fn matches_current(&self, current: &Self) -> bool {
        if !self.mount.is_current() || !self.mount.matches(&current.mount)
            || self.window.window_id() != current.window.window_id() || self.native != current.native
        { return false; }
        self.identity.matches_current(&current.identity)
    }
}

pub(super) struct GestureChildGeometryDrain {
    pub(super) sample: Option<(UtilityNativeGeometrySample, Option<PreferredWindowSize>)>,
    pub(super) native: NativeWindow,
    pub(super) client: (f32, f32),
    pub(super) pending_reset: Option<UtilitySizeRevision>,
}

pub(super) fn drain_gesture_child_geometry(
    geometry: &mut Option<ShellGeometry>, client: (f32, f32), detach: bool,
) -> Option<GestureChildGeometryDrain> {
    drain_native_child_geometry(geometry, client, detach)
}

fn drain_native_child_geometry(
    geometry: &mut Option<ShellGeometry>, client: (f32, f32), detach: bool,
) -> Option<GestureChildGeometryDrain> {
    let live = geometry.as_mut()?;
    let drain = GestureChildGeometryDrain {
        sample: live.take(), native: live.native, client,
        pending_reset: if detach { None } else { live.take_ready_reset() },
    };
    if detach { geometry.take(); }
    Some(drain)
}

struct DedicatedResetOwner {
    geometry: HostedResetOwner,
    calculation_pad: Option<calculation_pad_host::HostReceipt>,
    preview: Option<super::file_search::PreviewResetReceipt>,
    gesture_child: Option<GestureChildResetReceipt>,
    macro_parent: Option<utility_mount::MountReceipt>,
}

fn reset_shell_is_current(
    issued: &utility_mount::MountReceipt, current: &utility_mount::MountReceipt,
    issued_window: WindowId, current_window: WindowId, issued_native: NativeWindow, current_native: NativeWindow,
) -> bool {
    issued.is_current() && issued.matches(current) && issued_window == current_window && issued_native == current_native
}

impl DedicatedResetOwner {
    fn matches_current(&self, current: &Self) -> bool {
        if !reset_shell_is_current(
            &self.geometry.mount, &current.geometry.mount,
            self.geometry.window.window_id(), current.geometry.window.window_id(),
            self.geometry.native, current.geometry.native,
        ) { return false; }
        match (&self.macro_parent, &current.macro_parent) {
            (Some(issued), Some(current)) if issued.is_current() && issued.matches(current) => {}
            (None, None) => {}
            _ => return false,
        }
        match (&self.preview, &current.preview) {
            (Some(issued), Some(current)) if issued.matches_current(current) => {}
            (None, None) => {}
            _ => return false,
        }
        match (&self.gesture_child, &current.gesture_child) {
            (Some(issued), Some(current)) if issued.matches_current(current) => {}
            (None, None) => {}
            _ => return false,
        }
        match (&self.calculation_pad, &current.calculation_pad) {
            (Some(issued), Some(current_host)) => calculation_pad_host::reset_receipts_current(
                &self.geometry.mount, &current.geometry.mount, issued, current_host,
                current.geometry.window.window_id(),
            ),
            (None, None) => true,
            _ => false,
        }
    }
}

pub(super) fn take_ready_hosted_reset(
    pending: &mut Option<UtilitySizeRevision>,
    gesture_active: bool,
) -> Option<UtilitySizeRevision> {
    if gesture_active { None } else { pending.take() }
}

#[derive(Clone)]
pub(super) struct ColdUtilityOrigin {
    pub(super) host: AnyWindowHandle,
    pub(super) native: NativeWindow,
    pub(super) focus: FocusHandle,
    pub(super) revision: u64,
}


pub(super) trait HostedUtility: Render + Sized + 'static {
    const KIND: utility_mount::UtilityKind;
    const PANEL: Option<Panel>;
    const KEY: &'static str;
    const TITLE: &'static str;
    const INITIAL: (f32, f32);
    const MINIMUM: (f32, f32);
    const RESIZABLE: bool = true;
    fn tool_key(&self) -> &'static str { Self::KEY }
    fn popup_title(&self) -> SharedString { Self::TITLE.into() }
    fn workspace(root: &RootWindow) -> Option<Entity<Self>>;
    fn popup(root: &RootWindow) -> Option<&UtilityPopup>;
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup>;
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow>;
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool);
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>);
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>);
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>);
    fn stage_dock(_: &mut RootWindow, _: &utility_mount::MountReceipt, _: &mut Context<RootWindow>) -> bool { true }
    fn rollback_staged_dock(_: &mut RootWindow, _: &mut Context<RootWindow>) {}
    fn recover_to_dock(_: &mut RootWindow, _: &mut Context<RootWindow>) {}
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>);
    fn observe(root: &mut RootWindow, id: WindowId, cx: &mut Context<RootWindow>);
    fn retirement_confirmed(_: &mut RootWindow, _: WindowId, _: Option<NativeWindow>, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow>;
    fn open(&self) -> bool;
    fn rehosting(&self) -> bool;
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        Some((root.root_window?, false))
    }
    fn transfer_source_current(&self, _: &RootWindow, _: &Window, _: &App, _: bool) -> bool { true }
    fn transfer_commit_current(&self, _: &RootWindow, _: &App) -> bool { true }
    fn editor_rehost_ready(&self, _: &App) -> bool { true }
    fn transfer_requires_activation(&self) -> bool { false }
    fn popout_error(&self) -> Option<String> { None }
    fn accept_dock_visibility_revision(&mut self, _: u64) {}
    fn begin_editor_transfer(&mut self, _: &utility_mount::MountReceipt, _: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> { Ok(None) }
    fn prepare_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: &mut Window, _: &mut Context<Self>) -> Result<(), String> { Ok(()) }
    fn commit_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: &mut Window, _: &mut Context<Self>) -> Result<(), String> { Ok(()) }
    fn restore_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: &mut Window, _: &mut Context<Self>) -> Result<(), String> { Ok(()) }
    fn recover_lost_source_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: Option<NativeWindow>, _: &mut Window, _: &mut Context<Self>) -> Result<bool, String> { Ok(false) }
    fn cancel_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt) {}
    fn close_blocked(&self, _: &App) -> bool { false }
    fn close_observer_current(
        _: &RootWindow,
        _: WindowId,
        _: Option<NativeWindow>,
        _: &App,
    ) -> bool { false }
    fn allow_native_close(&mut self, _: WindowId, cx: &mut Context<Self>) -> bool {
        !self.close_blocked(cx)
    }
    fn allow_native_close_in_window(
        &mut self,
        id: WindowId,
        _: Option<NativeWindow>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.allow_native_close(id, cx)
    }
    fn activation_lost(&mut self, _: &mut Context<Self>) {}
    fn activated(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn outer_scroll(&self) -> Option<ScrollHandle> { None }
    fn outer_scroll_in(&self, _: WindowId) -> Option<ScrollHandle> { self.outer_scroll() }
    fn popout(&self) -> bool;
    fn fenced(&self) -> bool;
    fn receipt(&self) -> utility_mount::MountReceipt;
    fn mounted(&self, id: WindowId, popout: bool) -> bool;
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    fn set_popout(&mut self, value: bool);
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>);
    fn set_error(&mut self, value: Option<String>);
    fn set_geometry_error(&mut self, value: Option<String>);
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn shutdown(&mut self, cx: &mut Context<Self>);
    fn pinned(root: &RootWindow) -> bool;
}
impl HostedUtility for JsonWorkspace {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::Json;
    const PANEL: Option<Panel> = Some(Panel::JsonUtilityDialog);
    const KEY: &'static str = "json-utility";
    const TITLE: &'static str = "JSON Utility";
    const INITIAL: (f32, f32) = (700.0, 480.0);
    const MINIMUM: (f32, f32) = (340.0, 220.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.json_view.clone()
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> {
        root.json_popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> {
        &mut root.json_popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.json_retiring
    }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_json_native_geometry(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_json_geometry(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        root.set_json_size_error(message, cx);
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(super::json_utility::KEY),
            RememberedPresentation::Docked => {
                if root.sync_json_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(super::json_utility::KEY);
                }
            }
        }
        root.remember_json_presentation(mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.json_view.as_ref().is_some_and(|workspace| workspace.read(cx).mount_receipt().matches(destination))
            && root.sync_json_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(super::json_utility::KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.sync_json_workspace_mount(cx);
        cx.notify();
    }
    fn transfer_requires_activation(&self) -> bool { self.popout_requires_activation() }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_source_current(root, window, cx, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.popout_activation_current()
            && self.gesture_open_current(root, cx)
            && root.json_popup.as_ref().is_some_and(|popup| {
                popup.native == self.native && self.mounted(popup.window.window_id(), true)
            })
    }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.begin_transfer(source)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_transfer(ticket, source, destination, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if popout && (self.native != native || !self.popout_activation_current()) {
            return Err("JSON Utility Pop Out no longer owns the native destination.".into());
        }
        self.commit_transfer(ticket, source, destination, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.restore_transfer(ticket, source, restored, window, cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.restore_transfer(ticket, source, destination, window, cx)?;
        Ok(true)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        self.cancel_transfer(ticket, source);
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.retire_json_workspace(cx);
    }
    fn observe(root: &mut RootWindow, id: WindowId, cx: &mut Context<RootWindow>) {
        root.observe_structured_pin_activation(Panel::JsonUtilityDialog, id, cx);
    }
    fn close_blocked(&self, _: &App) -> bool { self.rehosting }
    fn activation_lost(&mut self, cx: &mut Context<Self>) { self.retire_jump(cx); }
    fn root(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }
    fn open(&self) -> bool {
        self.open
    }
    fn rehosting(&self) -> bool {
        self.rehosting
    }
    fn popout(&self) -> bool {
        self.popout
    }
    fn fenced(&self) -> bool {
        self.admission.is_fenced()
    }
    fn receipt(&self) -> utility_mount::MountReceipt {
        self.mount_receipt()
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.is_mounted_in(id, popout)
    }
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_mount(host, native, None, point(px(0.0), px(0.0)), window, cx);
    }
    fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.set_hosted_rehosting(value, cx);
    }
    fn set_error(&mut self, value: Option<String>) {
        self.presentation_error = value;
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        self.geometry_error = value;
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_dock_focus(window, cx);
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_popout_focus(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.passive_popout_pending() {
            self.focus_editor(window, cx);
        }
    }
    fn shutdown(&mut self, _: &mut Context<Self>) {
        JsonWorkspace::shutdown(self);
    }
    fn pinned(root: &RootWindow) -> bool {
        root.structured_pins.saved(Panel::JsonUtilityDialog)
    }
}
impl HostedUtility for super::regex_tester::RegexWorkspace {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::Regex;
    const PANEL: Option<Panel> = Some(Panel::RegexTesterDialog);
    const KEY: &'static str = "regex-tester";
    const TITLE: &'static str = "Regex Tester";
    const INITIAL: (f32, f32) = (960.0, 680.0);
    const MINIMUM: (f32, f32) = (360.0, 240.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.regex_view.clone()
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> {
        root.regex_popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> {
        &mut root.regex_popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.regex_retiring
    }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_regex_native_geometry(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_regex_geometry(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        root.set_regex_size_error(message, cx);
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(super::regex_tester::floating::KEY);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.regex_view.as_ref().is_some_and(|view| view.read(cx).mount_receipt().matches(destination))
            && root.sync_regex_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.sync_regex_workspace_mount(cx);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.sync_regex_workspace_mount(cx);
        cx.notify();
    }
    fn transfer_requires_activation(&self) -> bool {
        self.rehost_requires_activation
    }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_source_current(root, window, cx, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open_current(root, cx) && root.regex_popup.as_ref().is_some_and(|popup| {
            popup.native == self.mount.native && self.is_mounted_in(popup.window.window_id(), true)
        })
    }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, cx: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.begin_transfer(source, cx)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_transfer(ticket, source, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let activation_required = !popout || self.rehost_requires_activation;
        if self.mount.native != native
            || (activation_required && ((!self.has_gesture_open() && !self.mount.focus.is_focused(window))
                || native.is_none_or(|native| current_foreground_identity() != Some(native.identity))))
        {
            return Err("Regex Tester no longer owns the destination focus.".into());
        }
        self.commit_transfer(ticket, source, destination, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, _: &mut Window, _: &mut Context<Self>) -> Result<(), String> {
        self.restore_transfer(ticket, source, restored)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.commit_transfer(ticket, source, destination, window, cx)?;
        Ok(true)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        self.cancel_transfer(ticket, source);
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.regex_view.clone() {
            view.update(cx, |view, _| view.shutdown());
        }
        root.floating_workspace.unmount(super::regex_tester::floating::KEY);
    }
    fn observe(root: &mut RootWindow, id: WindowId, cx: &mut Context<RootWindow>) {
        root.observe_structured_pin_activation(Panel::RegexTesterDialog, id, cx);
    }
    fn activation_lost(&mut self, cx: &mut Context<Self>) { self.retire_jump(cx); }
    fn root(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }
    fn open(&self) -> bool {
        self.open
    }
    fn rehosting(&self) -> bool {
        self.rehosting
    }
    fn outer_scroll(&self) -> Option<ScrollHandle> { Some(self.mount.outer_scroll.clone()) }
    fn close_blocked(&self, _: &App) -> bool {
        self.clipboard_pending || self.presets.blocks_host()
    }
    fn popout(&self) -> bool {
        self.popout
    }
    fn fenced(&self) -> bool {
        self.admission.is_fenced()
    }
    fn receipt(&self) -> utility_mount::MountReceipt {
        self.mount_receipt()
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.is_mounted_in(id, popout)
    }
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_mount(host, native, window, cx);
    }
    fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.set_hosted_rehosting(value, cx);
    }
    fn set_error(&mut self, value: Option<String>) {
        self.presentation_error = value;
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        self.geometry_error = value;
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_dock_focus(window, cx);
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_popout_focus(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }
    fn shutdown(&mut self, _: &mut Context<Self>) {
        super::regex_tester::RegexWorkspace::shutdown(self);
    }
    fn pinned(root: &RootWindow) -> bool {
        root.structured_pins.saved(Panel::RegexTesterDialog)
    }
}
impl HostedUtility for super::clipboard_history::ClipboardHistory {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::ClipboardHistory;
    const PANEL: Option<Panel> = Some(Panel::ClipboardDialog);
    const KEY: &'static str = "clipboard-history";
    const TITLE: &'static str = "Clipboard History";
    const INITIAL: (f32, f32) = (360.0, 240.0);
    const MINIMUM: (f32, f32) = (100.0, 100.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.clipboard_history.clone()
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> {
        root.clipboard_popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> {
        &mut root.clipboard_popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.clipboard_retiring
    }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_clipboard_native_geometry(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_clipboard_geometry(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        root.set_clipboard_size_error(message, cx);
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.clipboard_history.clone() {
            view.update(cx, |view, cx| view.shutdown(cx));
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_source_current(root, window, cx, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open_current(root, cx) && (!self.has_gesture_open() || root.clipboard_popup.as_ref().is_some_and(|popup| {
            self.is_mounted_in(popup.window.window_id(), true)
                && popup.native.is_some_and(|native| current_foreground_identity() == Some(native.identity))
        }))
    }
    fn transfer_requires_activation(&self) -> bool { self.has_gesture_open() }
    fn open(&self) -> bool {
        self.open
    }
    fn rehosting(&self) -> bool {
        self.rehosting
    }
    fn close_blocked(&self, _: &App) -> bool {
        self.busy()
    }
    fn popout(&self) -> bool {
        self.popout
    }
    fn fenced(&self) -> bool {
        self.admission.is_fenced()
    }
    fn receipt(&self) -> utility_mount::MountReceipt {
        self.mount_receipt()
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.is_mounted_in(id, popout)
    }
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_mount(host, native, window, cx);
    }
    fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.set_hosted_rehosting(value, cx);
    }
    fn set_error(&mut self, value: Option<String>) {
        self.presentation_error = value;
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        self.geometry_error = value;
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_dock_focus(window, cx);
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_popout_focus(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        super::clipboard_history::ClipboardHistory::shutdown(self, cx);
    }
    fn pinned(_: &RootWindow) -> bool {
        false
    }
}
impl HostedUtility for super::clipboard_modify_view::ClipboardModifyView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::ClipboardModify;
    const PANEL: Option<Panel> = Some(Panel::ClipboardModifyDialog);
    const KEY: &'static str = "clipboard-modify";
    const TITLE: &'static str = "Clipboard Modify";
    const INITIAL: (f32, f32) = (900.0, 640.0);
    const MINIMUM: (f32, f32) = (520.0, 360.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.clipboard_modify_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.clipboard_modify_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.clipboard_modify_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.clipboard_modify_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.clipboard_modify_view.clone() { view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) { root.remember_host_presentation(Self::KEY, mode, cx); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.clipboard_modify_view.clone() {
            let key = view.read(cx).floating_workspace_key();
            root.retire_clipboard_modify_workspace_key(key, cx);
            view.update(cx, |view, _| view.shutdown_host());
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn activated(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.wake_pending_read(window, cx); }
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        if let Some(origin) = self.settings_origin()
            && origin.shell().presentation == settings_editor::SettingsPresentation::Popout
        {
            return Some((root.native_settings_source_window(origin.shell())?, true));
        }
        Some((root.root_window?, false))
    }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_source_current(root, window, cx, modal || (self.has_gesture_open() && window.has_active_prompt())) && self.settings_origin().is_none_or(|origin| {
            !modal && self.rehosting && origin.shell().window == window.window_handle().window_id()
                && origin.current(root, cx)
        })
    }
    fn transfer_requires_activation(&self) -> bool { self.settings_origin().is_some() || self.has_gesture_open() }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open_current(root, cx) && self.settings_origin().is_none_or(|origin| {
            origin.retained(root, cx)
                && Self::popup(root).is_some_and(|popup| self.is_mounted_in(popup.window.window_id(), true)
                    && popup.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)))
        }) && (!self.has_gesture_open() || Self::popup(root).is_some_and(|popup| self.is_mounted_in(popup.window.window_id(), true)
            && popup.native.is_some_and(|native| current_foreground_identity() == Some(native.identity))))
    }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, target_popout: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> { super::clipboard_modify_view::ClipboardModifyView::begin_editor_transfer(self, source, target_popout) }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let result = super::clipboard_modify_view::ClipboardModifyView::prepare_editor_transfer(self, ticket, source, destination, target_popout, native, window, cx);
        if let Err(error) = &result { self.set_transfer_feedback(error.clone(), cx); }
        result
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let result = super::clipboard_modify_view::ClipboardModifyView::commit_editor_transfer(self, ticket, source, destination, target_popout, native, window, cx);
        if let Err(error) = &result { self.set_transfer_feedback(error.clone(), cx); }
        result
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> { super::clipboard_modify_view::ClipboardModifyView::restore_editor_transfer(self, ticket, source, restored, window, cx) }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, source_host_lost: bool, source_native: Option<NativeWindow>, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        super::clipboard_modify_view::ClipboardModifyView::recover_lost_source_editor_transfer(
            self, ticket, source, restored, source_host_lost, source_native, native, window, cx,
        )
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) { let _ = super::clipboard_modify_view::ClipboardModifyView::cancel_editor_transfer(self, ticket, source); }
    fn close_blocked(&self, _: &App) -> bool { self.blocks_close() }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount_receipt() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.set_hosted_popout(value); }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.set_hosted_rehosting(value);
        if !value { self.settle_provisional_gesture_open(cx); }
    }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.after_host(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.after_host(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.shutdown_host(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::snippets::SnippetsView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::Snippets;
    const PANEL: Option<Panel> = Some(Panel::SnippetDialog);
    const KEY: &'static str = "snippets";
    const TITLE: &'static str = "Snippets";
    const INITIAL: (f32, f32) = (600.0, 500.0);
    const MINIMUM: (f32, f32) = (160.0, 160.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.snippets_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.snippets_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.snippets_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.snippets_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.snippets_view.clone() { view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) { root.remember_host_presentation(Self::KEY, mode, cx); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.snippets_view.clone() {
            let key = view.read(cx).floating_workspace_key();
            root.retire_snippets_workspace_key(key, cx);
            view.update(cx, |view, cx| view.shutdown_host(cx));
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn activated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_pending_named()
            || self.has_cold_origin()
            || self.has_pending_host_focus()
        {
            self.after_host(window, cx);
        }
    }
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool { self.named_source_current(root, window, cx, modal) }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool { self.named_intent_current(root, cx) }
    fn transfer_requires_activation(&self) -> bool { self.has_pending_named() || self.has_cold_origin() || self.has_gesture_open() }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, target_popout: bool, cx: &mut Context<Self>) -> Result<Option<u64>, String> {
        super::snippets::SnippetsView::begin_editor_transfer(self, source, target_popout, cx)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        super::snippets::SnippetsView::prepare_editor_transfer(self, ticket, source, destination, target_popout, native, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        super::snippets::SnippetsView::commit_editor_transfer(self, ticket, source, destination, target_popout, native, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        super::snippets::SnippetsView::restore_editor_transfer(self, ticket, source, restored, window, cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, source_host_lost: bool, source_native: Option<NativeWindow>, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        super::snippets::SnippetsView::recover_lost_source_editor_transfer(self, ticket, source, restored, source_host_lost, source_native, native, window, cx)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        super::snippets::SnippetsView::cancel_editor_transfer(self, ticket, source)
    }
    fn close_blocked(&self, _: &App) -> bool { self.busy() }
    fn outer_scroll(&self) -> Option<ScrollHandle> { Some(self.popout_outer_scroll_handle()) }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount_receipt() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.set_hosted_popout(value); }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) { self.set_rehosting(value, cx); }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.after_host(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.after_host(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.shutdown_host(cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::hotkey_directory::DirectoryView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::HotkeyDirectory;
    const PANEL: Option<Panel> = Some(Panel::HotkeyDirectoryDialog);
    const KEY: &'static str = "hotkey-directory";
    const TITLE: &'static str = "Hotkey Directory";
    const INITIAL: (f32, f32) = (760., 600.);
    const MINIMUM: (f32, f32) = (480., 320.);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.hotkey_directory.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.hotkey_directory_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.hotkey_directory_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.hotkey_directory_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.hotkey_directory.clone() { view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(super::hotkey_directory::FLOATING_KEY),
            RememberedPresentation::Docked => if root.sync_hotkey_directory_workspace_mount(cx).is_some() {
                root.floating_workspace.raise(super::hotkey_directory::FLOATING_KEY);
            },
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(super::hotkey_directory::FLOATING_KEY); cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.sync_hotkey_directory_workspace_mount(cx); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.hotkey_directory.clone() { view.update(cx, |view, cx| view.shutdown(cx)); }
        root.floating_workspace.unmount(super::hotkey_directory::FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.hotkey_directory_popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
            && root.hotkey_directory.as_ref().is_some_and(|view| view.read(cx).mounted(id, true))
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { false }
    fn receipt(&self) -> utility_mount::MountReceipt { self.receipt() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.mounted(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.replace(host, native, window, cx);
    }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value { self.schedule_refresh(cx); }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { DirectoryView::focus(self, window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { DirectoryView::focus(self, window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { DirectoryView::focus(self, window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { DirectoryView::shutdown(self, cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::paste_sequences::PasteSequencesView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::PasteSequences;
    const PANEL: Option<Panel> = Some(Panel::PasteSequenceDialog);
    const KEY: &'static str = "paste-sequences";
    const TITLE: &'static str = "Paste Sequences";
    const INITIAL: (f32, f32) = (760.0, 640.0);
    const MINIMUM: (f32, f32) = (520.0, 420.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.paste_sequences.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.paste_sequences_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.paste_sequences_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.paste_sequences_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.paste_sequences.clone() { view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => {
                root.floating_workspace.unmount(paste_sequences::FLOATING_KEY);
            }
            RememberedPresentation::Docked => {
                if root.sync_paste_sequences_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(paste_sequences::FLOATING_KEY);
                }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(paste_sequences::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_paste_sequences_workspace_mount(cx).is_some() {
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.paste_sequences.clone() { view.update(cx, |view, cx| view.shutdown(cx)); }
        root.floating_workspace.unmount(paste_sequences::FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_source_current(root, window, cx, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_transfer_commit_current(root, cx)
    }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.begin_transfer(source)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_transfer(ticket, source, destination, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_transfer(ticket, source, destination, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.restore_transfer(ticket, source, restored, window, cx)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        self.cancel_transfer(ticket, source);
    }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.paste_sequences_popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
            && root.paste_sequences.as_ref().is_some_and(|view| view.read(cx).mounted(id, true))
    }
    fn close_blocked(&self, _: &App) -> bool { self.busy() }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { super::paste_sequences::PasteSequencesView::fenced(self) }
    fn receipt(&self) -> utility_mount::MountReceipt { super::paste_sequences::PasteSequencesView::receipt(self) }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { super::paste_sequences::PasteSequencesView::mounted(self, id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { super::paste_sequences::PasteSequencesView::replace(self, host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) { self.set_rehosting_with_gesture(value, cx); }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.shutdown(cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

macro_rules! impl_mkmacro_child_host {
    ($editor:literal, $lane:ident) => {
impl HostedUtility for super::mkmacro::children::NativeChild<$editor> {
    const KIND: utility_mount::UtilityKind = if $editor { utility_mount::UtilityKind::MkMacroActionEditor } else { utility_mount::UtilityKind::MkMacroCatalog };
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = Self::TOOL;
    const TITLE: &'static str = Self::DISPLAY_TITLE;
    const INITIAL: (f32, f32) = if $editor { (640., 720.) } else { (520., 580.) };
    const MINIMUM: (f32, f32) = if $editor { (320., 260.) } else { (320., 220.) };
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.mkmacro_children.$lane.view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.mkmacro_children.$lane.popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.mkmacro_children.$lane.popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.mkmacro_children.$lane.retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(pane) = root.mkmacro_child(Self::KEY, cx) { pane.update(cx, |pane, cx| pane.set_host_error(message, cx)); }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout { root.floating_workspace.unmount(Self::KEY); }
        else { root.sync_mkmacro_child_mount(Self::KEY, cx); }
        root.remember_host_presentation(Self::TOOL, mode, cx);
    }
    fn rollback_staged_dock(root: &mut RootWindow, _: &mut Context<RootWindow>) { root.floating_workspace.unmount(Self::KEY); }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.sync_mkmacro_child_mount(Self::KEY, cx); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.mkmacro_children.$lane.view.take() {
            let pane = view.read(cx).pane.clone();
            root.retire_mkmacro_child(Self::KEY, &pane, cx);
        }
        root.floating_workspace.unmount(Self::KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.receipt.is_current() }
    fn rehosting(&self) -> bool { self.rehosting }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.receipt.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.open() && self.popout == popout && self.host.window_id() == id && self.receipt.is_current() }
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        let host = self.host; Some((host, root.root_window.is_none_or(|root| root.window_id() != host.window_id())))
    }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_source_current(&self, _: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        let pane = self.pane.read(cx);
        !modal && pane.scope_current(cx) && pane.source_host().0.window_id() == window.window_handle().window_id()
    }
    fn transfer_commit_current(&self, _: &RootWindow, cx: &App) -> bool { self.pane.read(cx).scope_current(cx) }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, cx: &mut Context<Self>) -> Result<Option<u64>, String> { self.pane.update(cx, |pane, _| pane.begin_transfer(source)) }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> { self.pane.update(cx, |pane, cx| { pane.set_popout(self.popout); pane.prepare_transfer(ticket, source, destination, window, cx) }) }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> { self.pane.update(cx, |pane, cx| pane.commit_transfer(ticket, source, destination, window, cx)) }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> { self.pane.update(cx, |pane, cx| { pane.set_popout(self.popout); pane.restore_transfer(ticket, source, destination, window, cx) }) }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> { self.pane.update(cx, |pane, cx| pane.restore_transfer(ticket, source, destination, window, cx).map(|()| true)) }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) { self.pending_cancel = Some((ticket, source.clone())); }
    fn close_blocked(&self, cx: &App) -> bool { !self.pane.read(cx).scope_current(cx) }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        // A failed Dock restores this same HWND with a fresh mount receipt.
        Self::popup(root).is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
            && Self::workspace(root).is_some_and(|view| view.read(cx).mounted(id, true))
    }
    fn allow_native_close(&mut self, id: WindowId, cx: &mut Context<Self>) -> bool {
        self.pane.update(cx, |pane, cx| pane.defer_native_close(id, cx));
        false
    }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) {
        self.host = host;
        self.receipt = self.pane.update(cx, |pane, _| { pane.replace_mount(host, native); pane.receipt() });
    }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        let cancel = self.pending_cancel.take();
        let popout = self.popout;
        self.pane.update(cx, |pane, cx| {
            if let Some((ticket, source)) = cancel { pane.cancel_transfer(ticket, &source); }
            pane.set_popout(popout);
            pane.set_rehosting(value, cx);
        });
    }
    fn set_error(&mut self, value: Option<String>) { *self.error.borrow_mut() = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { *self.error.borrow_mut() = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let popout = self.popout;
        self.pane.update(cx, |pane, cx| {
            pane.set_popout(popout);
            pane.finish_focus(window, cx);
        });
    }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.pane.update(cx, |pane, cx| pane.retire(cx)); }
    fn pinned(_: &RootWindow) -> bool { false }
}
    };
}
impl_mkmacro_child_host!(false, catalog);
impl_mkmacro_child_host!(true, editor);

impl HostedUtility for super::mkmacro::Manager {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::MkMacro;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = super::mkmacro::KEY;
    const TITLE: &'static str = super::mkmacro::TITLE;
    const INITIAL: (f32, f32) = (920.0, 620.0);
    const MINIMUM: (f32, f32) = (660.0, 420.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.mkmacro.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.mkmacro_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.mkmacro_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.mkmacro_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.mkmacro.as_ref() { view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(super::mkmacro::FLOATING_KEY),
            RememberedPresentation::Docked => {
                if root.sync_mkmacro_workspace_mount(cx).is_some() { root.floating_workspace.raise(super::mkmacro::FLOATING_KEY); }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn rollback_staged_dock(root: &mut RootWindow, _: &mut Context<RootWindow>) { root.floating_workspace.unmount(super::mkmacro::FLOATING_KEY); }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.sync_mkmacro_workspace_mount(cx); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = &root.mkmacro { view.update(cx, |view, cx| { view.retire(); cx.notify(); }); }
        root.floating_workspace.unmount(super::mkmacro::FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, cx: &mut Context<Self>) -> Result<Option<u64>, String> { self.begin_transfer(source, cx) }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> { self.prepare_transfer(ticket, source, destination, window, cx) }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> { self.commit_transfer(ticket, source, destination, window, cx) }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: &mut Window, _: &mut Context<Self>) -> Result<(), String> { self.cancel_transfer(ticket, source); Ok(()) }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.prepare_transfer(ticket, source, destination, window, cx)?;
        self.commit_transfer(ticket, source, destination, window, cx)?;
        Ok(true)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) { self.cancel_transfer(ticket, source); }
    fn close_blocked(&self, cx: &App) -> bool { self.busy() || self.dirty(cx) }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.mkmacro_popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
            && root.mkmacro.as_ref().is_some_and(|view| view.read(cx).mounted(id, true))
    }
    fn allow_native_close(&mut self, id: WindowId, cx: &mut Context<Self>) -> bool {
        self.mounted(id, true) && self.allow_close(cx)
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { super::mkmacro::Manager::fenced(self) }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { super::mkmacro::Manager::mounted(self, id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) { self.rehosting = value; cx.notify(); }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.close_children(cx); self.retire(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::mkmacro::recording_review::Pane {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::MkMacroRecordingReview;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = super::mkmacro::recording_review::KEY;
    const TITLE: &'static str = "Recording Review";
    const INITIAL: (f32, f32) = (780.0, 620.0);
    const MINIMUM: (f32, f32) = (320.0, 240.0);
    fn popup_title(&self) -> SharedString { self.window_title() }

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.mkmacro_recording_review.view.clone()
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> {
        root.mkmacro_recording_review.popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> {
        &mut root.mkmacro_recording_review.popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.mkmacro_recording_review.retiring
    }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_host_geometry::<Self>(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_host_geometry::<Self>(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.mkmacro_recording_review.view.clone() {
            view.update(cx, |view, cx| { view.set_geometry_error(message); cx.notify(); });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(super::mkmacro::recording_review::FLOATING_KEY),
            RememberedPresentation::Docked => {
                if root.sync_mkmacro_recording_review_mount(cx).is_some() {
                    root.floating_workspace.raise(super::mkmacro::recording_review::FLOATING_KEY);
                }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        let current = root.mkmacro_recording_review.view.as_ref().is_some_and(|view| {
            let state = view.read(cx);
            state.open() && state.receipt().matches(destination) && !state.popout
        });
        current && root.sync_mkmacro_recording_review_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, _: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(super::mkmacro::recording_review::FLOATING_KEY);
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.sync_mkmacro_recording_review_mount(cx);
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.mkmacro_recording_review.view.clone() {
            let id = view.entity_id();
            view.update(cx, |view, cx| view.retire(cx));
            root.retire_mkmacro_recording_review(id, cx);
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open() }
    fn rehosting(&self) -> bool { self.rehosting() }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        if modal || self.fenced() || !self.open() || !self.rehosting() {
            return false;
        }
        let Some(epoch) = self.session_epoch() else { return false; };
        let pane_mount = self.receipt();
        let host = window.window_handle().window_id();
        let Some(native) = checked_native_window(window).ok().flatten()
            .filter(|native| native_window_is_valid(*native))
        else {
            return false;
        };
        let Some(manager) = self.manager.upgrade() else { return false; };
        let manager_current = manager.read(cx).recording_review_transfer_owner_current(&pane_mount, epoch, cx);
        let source_current = if root.root_window.is_some_and(|root| root.window_id() == host) {
            manager_current && root.native_window == Some(native)
        } else {
            manager.read(cx).recording_review_manager_host_current(
                &pane_mount,
                epoch,
                host,
                native,
                !self.popout,
                cx,
            )
        };
        if !source_current { return false; }

        let foreground = current_foreground_identity();
        let root_foreground = root.native_window
            .filter(|native| native_window_is_valid(*native))
            .is_some_and(|native| foreground == Some(native.identity));
        foreground == Some(native.identity) || root_foreground
    }
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        let host = self.host;
        Some((host, root.root_window.is_none_or(|root| root.window_id() != host.window_id())))
    }
    fn close_blocked(&self, cx: &App) -> bool {
        self.session.is_some() || self.manager.upgrade().is_some_and(|manager| manager.read(cx).has_recording_review())
    }
    fn allow_native_close_in_window(
        &mut self,
        id: WindowId,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.native_close_current(id, native, window) || window.has_active_dialog(cx) {
            return false;
        }
        if let Some(epoch) = self.session_epoch() {
            let receipt = self.receipt();
            self.cancel_current(&receipt, epoch, window, cx);
            // Keep the checked shell open when Cancel advances the FIFO. The
            // final Cancel leaves an empty pane and follows the normal observer.
            return self.session.is_none();
        }
        !self.close_blocked(cx)
    }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.mkmacro_recording_review.popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
            && root.mkmacro_recording_review.view.as_ref().is_some_and(|view| view.read(cx).mounted(id, true))
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.receipt() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.mounted(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, _: &mut Context<Self>) {
        self.replace(host, native);
    }
    fn set_popout(&mut self, value: bool) { self.set_popout(value); }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) { self.set_rehosting(value, cx); }
    fn set_error(&mut self, value: Option<String>) { self.set_error(value); }
    fn set_geometry_error(&mut self, value: Option<String>) { self.set_geometry_error(value); }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.retire(cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::file_search::FileSearchView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::FileSearch;
    const PANEL: Option<Panel> = Some(Panel::FileSearchDialog);
    const KEY: &'static str = "file-search";
    const TITLE: &'static str = "File Search";
    const INITIAL: (f32, f32) = (760.0, 560.0);
    const MINIMUM: (f32, f32) = (520.0, 360.0);
    fn popup_title(&self) -> SharedString { self.native_title() }
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.file_search.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.file_search_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.file_search_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.file_search_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.file_search.clone() { view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => {
                root.floating_workspace.unmount(file_search::FLOATING_KEY);
            }
            RememberedPresentation::Docked => {
                if root.sync_file_search_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(file_search::FLOATING_KEY);
                }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(file_search::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_file_search_workspace_mount(cx).is_some() {
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.file_search.clone() { view.update(cx, |view, cx| view.shutdown(cx)); }
        root.floating_workspace.unmount(file_search::FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_transfer_source_current(root, window, cx, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_transfer_commit_current(root, cx)
    }
    fn transfer_requires_activation(&self) -> bool { self.has_gesture_cold() }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.begin_gesture_transfer(source)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt, _: bool, native: Option<NativeWindow>,
        window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_gesture_transfer(ticket, source, destination, native, window, cx)
    }
    fn close_blocked(&self, cx: &App) -> bool { self.host_effect_pending(cx) }
    fn activation_lost(&mut self, _: &mut Context<Self>) { self.retire_explorer(); }
    fn activated(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.wake_pending_popup(window, cx); }
    fn outer_scroll(&self) -> Option<ScrollHandle> { Some(self.outer_scroll.clone()) }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount_receipt() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) { self.set_host_rehosting(value, cx); }
    fn set_error(&mut self, value: Option<String>) { self.host_rehost_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.complete_host_rehost(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.complete_host_rehost(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.settle_host_focus(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.shutdown(cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::batch_rename::BatchRenameView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::BatchRename;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "batch-rename";
    const TITLE: &'static str = "Batch Renamer";
    const INITIAL: (f32, f32) = (900.0, 620.0);
    const MINIMUM: (f32, f32) = (560.0, 360.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.batch_rename_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.batch_rename_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.batch_rename_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.batch_rename_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.batch_rename_view.clone() { view.update(cx, |view, cx| { view.geometry_error = value; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout { root.floating_workspace.unmount(batch_rename::KEY); }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.batch_rename_view.as_ref().is_some_and(|view| destination.matches(&view.read(cx).host_mount))
            && root.sync_batch_rename_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(batch_rename::KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.sync_batch_rename_workspace_mount(cx);
        cx.notify();
    }
    fn retire(root: &mut RootWindow, _: &mut Context<RootWindow>) { root.floating_workspace.unmount(batch_rename::KEY); }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn close_blocked(&self, _: &App) -> bool { self.host_close_blocked() }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.batch_rename_view.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.is_mounted_in(id, true) && view.native == native
                && root.batch_rename_popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
        })
    }
    fn allow_native_close(&mut self, id: WindowId, cx: &mut Context<Self>) -> bool {
        if self.is_mounted_in(id, true) {
            self.request_rehost(false, cx);
            return false;
        }
        true
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.host_mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, _: &mut Context<Self>) { self.rehosting = value; }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { super::batch_rename::BatchRenameView::focus(self, window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.retire(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::search_replace::SearchReplaceView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::SearchReplace;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "search-replace";
    const TITLE: &'static str = "Search and Replace";
    const INITIAL: (f32, f32) = (search_replace::DEFAULT_SIZE.width, search_replace::DEFAULT_SIZE.height);
    const MINIMUM: (f32, f32) = (560.0, 360.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.search_replace_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.search_replace_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.search_replace_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.search_replace_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.search_replace_view.clone() { view.update(cx, |view, cx| { view.geometry_error = value; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout { root.floating_workspace.unmount(search_replace::KEY); }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.search_replace_view.as_ref().is_some_and(|view| destination.matches(&view.read(cx).host_mount))
            && root.sync_search_replace_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(search_replace::KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.sync_search_replace_workspace_mount(cx);
        cx.notify();
    }
    fn retire(root: &mut RootWindow, _: &mut Context<RootWindow>) { root.floating_workspace.unmount(search_replace::KEY); }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn close_blocked(&self, _: &App) -> bool { self.host_close_blocked() }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.search_replace_view.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.is_mounted_in(id, true) && view.native == native
                && root.search_replace_popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
        })
    }
    fn allow_native_close(&mut self, id: WindowId, cx: &mut Context<Self>) -> bool {
        if self.is_mounted_in(id, true) {
            self.request_rehost(false, cx);
            return false;
        }
        true
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.host_mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn editor_rehost_ready(&self, cx: &App) -> bool { self.editors_ready(cx) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, _: &mut Context<Self>) { self.rehosting = value; }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_arrival(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_arrival(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_arrival(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.retire(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::folder_size::FolderSizeView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::FolderSize;
    const PANEL: Option<Panel> = Some(Panel::FolderSizeDialog);
    const KEY: &'static str = "folder-size";
    const TITLE: &'static str = "Folder Size";
    const INITIAL: (f32, f32) = (900.0, 620.0);
    const MINIMUM: (f32, f32) = (560.0, 360.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.folder_size_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.folder_size_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.folder_size_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.folder_size_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) { if let Some(view) = root.folder_size_view.clone() { view.update(cx, |view, cx| { view.geometry_error = value; cx.notify(); }); } }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(folder_size::FLOATING_KEY),
            RememberedPresentation::Docked => {
                if root.sync_folder_size_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(folder_size::FLOATING_KEY);
                }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.folder_size_view.as_ref().is_some_and(|view| view.read(cx).mount.matches(destination))
            && root.sync_folder_size_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(folder_size::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_folder_size_workspace_mount(cx).is_some() {
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.folder_size_view.clone() { view.update(cx, |view, _| view.shutdown()); }
        root.floating_workspace.unmount(folder_size::FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn close_blocked(&self, _: &App) -> bool { self.host_close_blocked() }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, _: &mut Context<Self>) { self.rehosting = value; }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) {
            self.focus_host(window, cx);
        }
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.shutdown(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for Studio {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::MarkdownStudio;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "markdown-studio";
    const TITLE: &'static str = "Markdown Studio";
    const INITIAL: (f32, f32) = (1180.0, 760.0);
    const MINIMUM: (f32, f32) = (460.0, 320.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.markdown_studio.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.markdown_studio_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.markdown_studio_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.markdown_studio_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_markdown_studio_geometry(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) { if let Some(view) = root.markdown_studio.clone() { view.update(cx, |view, cx| { view.geometry_error = value; cx.notify(); }); } }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(STUDIO_FLOATING_KEY),
            RememberedPresentation::Docked => {
                if root.sync_markdown_studio_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(STUDIO_FLOATING_KEY);
                }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.markdown_studio.as_ref().is_some_and(|view| view.read(cx).mount.matches(destination))
            && root.sync_markdown_studio_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(STUDIO_FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_markdown_studio_workspace_mount(cx).is_some() {
            cx.notify();
        }
    }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_source_current(root, window, cx, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open_current(root, cx) && (self.popout == false || root.markdown_studio_popup.as_ref().is_some_and(|popup|
            popup.native == self.native && self.mounted(popup.window.window_id(), true)))
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.markdown_studio.clone() { view.update(cx, |view, cx| view.shutdown(cx)); }
        root.floating_workspace.unmount(STUDIO_FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { Studio::mounted(self, id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) { self.set_hosted_rehosting(value, cx); }
    fn set_error(&mut self, value: Option<String>) { self.message = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) { self.focus_host(window, cx); }
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { Studio::shutdown(self, cx); }
    fn close_blocked(&self, _: &App) -> bool { self.busy() || self.pending() }
    fn allow_native_close(&mut self, _: WindowId, cx: &mut Context<Self>) -> bool { self.request_close(cx) }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for DiagramStudio {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::DiagramStudio;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "diagram-studio";
    const TITLE: &'static str = "Diagram Studio";
    const INITIAL: (f32, f32) = (1180.0, 760.0);
    const MINIMUM: (f32, f32) = (480.0, 360.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.diagram_studio.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.diagram_studio_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.diagram_studio_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.diagram_studio_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_diagram_studio_geometry(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) { if let Some(view) = root.diagram_studio.clone() { view.update(cx, |view, cx| { view.geometry_error = value; cx.notify(); }); } }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(DIAGRAM_FLOATING_KEY),
            RememberedPresentation::Docked => {
                if root.sync_diagram_studio_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(DIAGRAM_FLOATING_KEY);
                }
            }
        }
        if root.diagram_studio.as_ref().is_none_or(|view| view.read(cx).opening_origin.is_none()) {
            root.remember_host_presentation(Self::KEY, mode, cx);
        }
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.diagram_studio.as_ref().is_some_and(|view| view.read(cx).mount.matches(destination))
            && root.sync_diagram_studio_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(DIAGRAM_FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_diagram_studio_workspace_mount(cx).is_some() {
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.diagram_studio.clone() { view.update(cx, |view, cx| view.shutdown(cx)); }
        root.floating_workspace.unmount(DIAGRAM_FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn popout(&self) -> bool { self.popout }
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        if self.has_gesture_open() {
            Some((root.root_window?, false))
        } else if let Some(origin) = &self.opening_origin {
            Some((origin.host, true))
        } else {
            Some((root.root_window?, false))
        }
    }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        if self.has_gesture_open() { return self.gesture_source_current(root, window, cx, modal); }
        self.opening_origin.as_ref().is_none_or(|origin| {
            !modal && origin.authorizes_open(window) && origin.current(cx)
        })
    }
    fn transfer_requires_activation(&self) -> bool { self.opening_origin.is_some() || self.has_gesture_open() }
    fn editor_rehost_ready(&self, cx: &App) -> bool { self.diagram_editor_rehost_ready(cx) }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        if self.has_gesture_open() { return self.gesture_commit_current(root, cx); }
        self.opening_origin.as_ref().is_none_or(|origin| {
            origin.current(cx) && self.popout && self.native.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && Self::popup(root).is_some_and(|popup| popup.native == Some(native))
            })
        })
    }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { DiagramStudio::mounted(self, id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value { self.settle_gesture_open(cx); }
        if !value && let Some(origin) = self.opening_origin.take() && !self.popout {
            self.shutdown(cx);
            origin.report("Could not open Diagram Studio beside the original Mermaid block.".into(), cx);
        }
    }
    fn set_error(&mut self, value: Option<String>) { self.message = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) { self.focus_host(window, cx); }
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { DiagramStudio::shutdown(self, cx); }
    fn close_blocked(&self, _: &App) -> bool { self.busy() || self.pending() }
    fn allow_native_close(&mut self, _: WindowId, cx: &mut Context<Self>) -> bool { self.request_close(cx) }
    fn pinned(_: &RootWindow) -> bool { false }
}

#[cfg(windows)]
impl HostedUtility for file_operations_center::FileOperationsCenterView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::FileOperationsCenter;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "file-operations-center";
    const TITLE: &'static str = "File Operations Center";
    const INITIAL: (f32, f32) = (800., 650.);
    const MINIMUM: (f32, f32) = (420., 320.);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.file_operations_center_view.clone() }
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        if self.direct_popout() {
            Some((root.root_window?, false))
        } else {
            Some((root.file_search_popup.as_ref()?.window, true))
        }
    }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, _: &App, modal: bool) -> bool {
        if !self.transfer_unblocked(window.has_active_prompt(), modal)
            || root.action_sheet.is_some() || root.context_favorite_popup.is_some()
        { return false; }
        let id = window.window_handle().window_id();
        let Some(native) = checked_native_window(window).ok().flatten().filter(|n| native_window_is_valid(*n))
        else { return false; };
        if self.direct_candidate() {
            root.root_window.is_some_and(|host| host.window_id() == id) && root.native_window == Some(native)
        } else {
            root.file_search_popup.as_ref().is_some_and(|source| source.window.window_id() == id && source.native == Some(native))
        }
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        // Inherited activation commits the exact File Search receipt before this hook.
        !self.direct_candidate() || self.candidate_current(root)
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.file_operations_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.file_operations_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.file_operations_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_operations_geometry(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(entity) = &root.file_operations_center_view {
            entity.update(cx, |view, cx| { view.host_error = message; cx.notify(); });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(file_operations_center::KEY);
        } else if root.sync_operations_mount(cx) {
            root.floating_workspace.raise(file_operations_center::KEY);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.root_window.is_some_and(|host| root.file_operations_center_view.as_ref()
            .is_some_and(|view| view.read(cx).dock_destination(destination, host.window_id())))
            && root.sync_operations_mount(cx)
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(file_operations_center::KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_operations_mount(cx) { cx.notify(); }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(entity) = &root.file_operations_center_view { entity.update(cx, |view, _| view.shutdown()); }
        root.floating_workspace.unmount(file_operations_center::KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open() }
    fn rehosting(&self) -> bool { self.rehosting() }
    fn close_blocked(&self, _: &App) -> bool { self.close_blocked() }
    fn popout(&self) -> bool { self.popout() }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.receipt.clone() }
    fn mounted(&self, id: WindowId, popup: bool) -> bool { self.mounted(id, popup) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) {
        self.replace_host(host, native, cx);
    }
    fn set_popout(&mut self, value: bool) { self.set_popout(value); }
    fn set_rehosting(&mut self, value: bool, _: &mut Context<Self>) { self.set_rehosting(value); }
    fn set_error(&mut self, value: Option<String>) { self.host_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        file_operations_center::FileOperationsCenterView::focus(self, window, cx);
    }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.shutdown(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::file_lock::FileLockView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::FileLock;
    const PANEL: Option<Panel> = Some(Panel::FileLockDialog);
    const KEY: &'static str = "file-lock";
    const TITLE: &'static str = "File Lock Inspector";
    const INITIAL: (f32, f32) = (760.0, 520.0);
    const MINIMUM: (f32, f32) = (520.0, 340.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.file_lock_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.file_lock_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.file_lock_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.file_lock_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) { if let Some(view) = root.file_lock_view.clone() { view.update(cx, |view, cx| { view.geometry_error = value; cx.notify(); }); } }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(file_lock::FLOATING_KEY),
            RememberedPresentation::Docked => {
                if root.sync_file_lock_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(file_lock::FLOATING_KEY);
                }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.file_lock_view.as_ref().is_some_and(|view| view.read(cx).mount.matches(destination))
            && root.sync_file_lock_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(file_lock::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_file_lock_workspace_mount(cx).is_some() {
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.file_lock_view.clone() { view.update(cx, |view, _| view.shutdown()); }
        root.floating_workspace.unmount(file_lock::FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn close_blocked(&self, _: &App) -> bool { self.host_close_blocked() }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, _: &mut Context<Self>) { self.rehosting = value; }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) { self.focus_host(window, cx); }
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.shutdown(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::todo_view::TodoView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::TodoView;
    const PANEL: Option<Panel> = Some(Panel::TodoViewDialog);
    const KEY: &'static str = "todo-view";
    const TITLE: &'static str = "View Todos";
    const INITIAL: (f32, f32) = (360.0, 260.0);
    const MINIMUM: (f32, f32) = (360.0, 260.0);
    const RESIZABLE: bool = false;

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.todo_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.todo_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.todo_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.todo_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) { if let Some(view) = root.todo_view.clone() { view.update(cx, |view, cx| { view.geometry_error = value; cx.notify(); }); } }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(todo_view::FLOATING_KEY),
            RememberedPresentation::Docked => {
                if root.sync_todo_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(todo_view::FLOATING_KEY);
                }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.todo_view.as_ref().is_some_and(|view| view.read(cx).mount.matches(destination))
            && root.sync_todo_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(todo_view::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_todo_workspace_mount(cx).is_some() {
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.todo_view.clone() { view.update(cx, |view, _| view.shutdown()); }
        root.floating_workspace.unmount(todo_view::FLOATING_KEY);
        panel_stack::retire(&mut root.panel_stack, Panel::TodoViewDialog);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> { self.note_popup_source(root) }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.transfer_source_current(root, window, cx, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.native.is_some_and(|native| {
            self.mounted(self.host.window_id(), self.popout) && self.rehosting && !self.busy
                && !self.admission.is_fenced()
                && current_foreground_identity() == Some(native.identity)
                && self.note_opening_current(cx)
                && self.gesture_open_current(root, cx)
                && Self::workspace(root).is_some_and(|view| view.read(cx).mount.matches(&self.mount))
                && Self::popup(root).is_some_and(|popup| popup.window.window_id() == self.host.window_id() && popup.native == Some(native))
        })
    }
    fn transfer_requires_activation(&self) -> bool { true }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.begin_transfer(source)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_transfer(ticket, source, destination, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_transfer(ticket, source, destination, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, _: &mut Context<Self>) -> Result<(), String> {
        self.restore_transfer(ticket, source, restored, window)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, source_host_lost: bool, _: Option<NativeWindow>, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        if !source_host_lost { return Ok(false); }
        self.prepare_transfer(ticket, source, restored, window, cx)?;
        self.commit_transfer(ticket, source, restored, window, cx)?;
        Ok(true)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) { self.cancel_transfer(ticket, source); }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        Self::workspace(root).is_some_and(|view| {
            view.read(cx).mounted(id, true) && Self::popup(root).is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
        })
    }
    fn close_blocked(&self, _: &App) -> bool { self.host_close_blocked() }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.mounted(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_host(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.finish_host_rehosting(value, cx);
        if !value { self.settle_gesture_open(cx); }
    }
    fn set_error(&mut self, value: Option<String>) { self.feedback = value; }
    fn popout_error(&self) -> Option<String> { self.feedback.clone() }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_filter_after_dock(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) { self.focus_host(window, cx); }
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.shutdown(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::duplicate_finder::DuplicateFinderView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::DuplicateFinder;
    const PANEL: Option<Panel> = Some(Panel::DuplicateFinderDialog);
    const KEY: &'static str = "duplicate-finder";
    const TITLE: &'static str = "Duplicate Finder";
    const INITIAL: (f32, f32) = (1040.0, 700.0);
    const MINIMUM: (f32, f32) = (520.0, 340.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.duplicate_finder_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.duplicate_finder_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.duplicate_finder_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.duplicate_finder_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) { if let Some(view) = root.duplicate_finder_view.clone() { view.update(cx, |view, cx| { view.geometry_error = value; cx.notify(); }); } }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(duplicate_finder::FLOATING_KEY),
            RememberedPresentation::Docked => {
                if root.sync_duplicate_finder_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(duplicate_finder::FLOATING_KEY);
                }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.duplicate_finder_view.as_ref().is_some_and(|view| view.read(cx).mount.matches(destination))
            && root.sync_duplicate_finder_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(duplicate_finder::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_duplicate_finder_workspace_mount(cx).is_some() {
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.duplicate_finder_view.clone() { view.update(cx, |view, _| view.shutdown()); }
        root.floating_workspace.unmount(duplicate_finder::FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn close_blocked(&self, _: &App) -> bool { self.host_close_blocked() }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, _: &mut Context<Self>) { self.finish_rehost(value); }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        if !source.is_current() || !self.mount.matches(source) || self.host_close_blocked_for_transfer() {
            return Err("Duplicate Finder cannot change windows right now.".to_owned());
        }
        Ok(Some(source.generation()))
    }
    fn prepare_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_editor_transfer(window, cx)
    }
    fn commit_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_editor_transfer(cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.prepare_editor_transfer(window, cx)?;
        self.commit_editor_transfer(cx)?;
        Ok(true)
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.owns_focus(window, cx) { self.focus_host(window, cx); }
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) { self.focus_host(window, cx); }
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.shutdown(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

#[cfg(windows)]
impl HostedUtility for super::zip_extractor::ZipExtractorView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::ZipExtractor;
    const PANEL: Option<Panel> = Some(Panel::ZipExtractorDialog);
    const KEY: &'static str = "zip-extractor";
    const TITLE: &'static str = "ZIP Extractor";
    const INITIAL: (f32, f32) = (900.0, 620.0);
    const MINIMUM: (f32, f32) = (520.0, 340.0);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.zip_extractor_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.zip_extractor_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.zip_extractor_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.zip_extractor_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, value: Option<String>, cx: &mut Context<RootWindow>) { if let Some(view) = root.zip_extractor_view.clone() { view.update(cx, |view, cx| { view.geometry_error = value; cx.notify(); }); } }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        match mode {
            RememberedPresentation::Popout => root.floating_workspace.unmount(zip_extractor::FLOATING_KEY),
            RememberedPresentation::Docked => {
                if root.sync_zip_extractor_workspace_mount(cx).is_some() {
                    root.floating_workspace.raise(zip_extractor::FLOATING_KEY);
                }
            }
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.zip_extractor_view.as_ref().is_some_and(|view| view.read(cx).mount.matches(destination))
            && root.sync_zip_extractor_workspace_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(zip_extractor::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.sync_zip_extractor_workspace_mount(cx).is_some() {
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.zip_extractor_view.clone() { view.update(cx, |view, _| view.shutdown()); }
        root.floating_workspace.unmount(zip_extractor::FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn close_blocked(&self, _: &App) -> bool { self.host_close_blocked() }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, _: &mut Context<Self>) { self.finish_rehost(value); }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        if !source.is_current() || !self.mount.matches(source) || self.host_close_blocked_for_transfer() {
            return Err("ZIP Extractor cannot change windows right now.".to_owned());
        }
        Ok(Some(source.generation()))
    }
    fn prepare_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_editor_transfer(window, cx)
    }
    fn commit_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_editor_transfer(cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, _: Option<u64>, _: &utility_mount::MountReceipt, _: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.prepare_editor_transfer(window, cx)?;
        self.commit_editor_transfer(cx)?;
        Ok(true)
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.owns_focus(window, cx) { self.focus_host(window, cx); }
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) { self.focus_host(window, cx); }
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.shutdown(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::quick_notes::QuickNotesView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::QuickNotes;
    const PANEL: Option<Panel> = Some(Panel::NotesDialog);
    const KEY: &'static str = "quick-notes";
    const TITLE: &'static str = "Quick Notes";
    const INITIAL: (f32, f32) = (360.0, 240.0);
    const MINIMUM: (f32, f32) = (200.0, 150.0);

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.quick_notes_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.quick_notes_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.quick_notes_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.quick_notes_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.quick_notes_view.clone() {
            let view = view.read(cx);
            if let Some((receipt, live)) = view.host_receipt().zip(view.host_liveness()) {
                root.quick_notes_host_authority.install(receipt, live);
            }
        }
        root.reattach_host_geometry::<Self>(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.quick_notes_view.clone() {
            view.update(cx, |view, cx| {
                if let Some(message) = message { view.report_host_message(message, cx); }
            });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        root.remember_host_presentation(Self::KEY, mode, cx);
        if mode == RememberedPresentation::Popout {
            if let Some(view) = root.quick_notes_view.clone() {
                if let (Some(receipt), Some(live)) = (view.read(cx).host_receipt(), view.read(cx).host_liveness()) {
                    root.quick_notes_host_authority.install(receipt, live);
                }
            }
        } else {
            root.quick_notes_host_authority.clear();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        let Some(view) = root.quick_notes_view.clone() else { return; };
        let (open, popout, rehosting, receipt, key, native) = {
            let view = view.read(cx);
            (view.open, view.popout(), view.rehosting(), view.host_receipt(), view.floating_workspace_key(), view.native_window())
        };
        if !open {
            root.quick_notes_host_authority.clear();
            root.retire_quick_notes_workspace_key(key, cx);
            return;
        }
        if popout && !rehosting {
            if let Some(receipt) = receipt {
                if root.quick_notes_host_authority.retire(&receipt) {
                    root.schedule_quick_notes_lost_recovery(view, receipt, native, cx);
                }
            }
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root_handle() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting() }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        super::quick_notes::QuickNotesView::transfer_source_current(self, root, window, cx, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        super::quick_notes::QuickNotesView::transfer_commit_current(self, root, cx)
    }
    fn transfer_requires_activation(&self) -> bool {
        super::quick_notes::QuickNotesView::transfer_requires_activation(self)
    }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        super::quick_notes::QuickNotesView::begin_editor_transfer(self, source)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        super::quick_notes::QuickNotesView::prepare_editor_transfer(self, ticket, source, destination, target_popout, true, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        super::quick_notes::QuickNotesView::commit_editor_transfer(self, ticket, source, destination, target_popout, native, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        super::quick_notes::QuickNotesView::restore_editor_transfer(self, ticket, source, restored, window, cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, source_host_lost: bool, source_native: Option<NativeWindow>, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        super::quick_notes::QuickNotesView::recover_lost_source_editor_transfer(self, ticket, source, restored, source_host_lost, source_native, native, window, cx)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        self.cancel_editor_transfer(ticket, source);
    }
    fn close_blocked(&self, cx: &App) -> bool { self.blocks_close(cx) }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.quick_notes_view.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.is_mounted_in(id, true)
                && view.host_receipt().is_some_and(|receipt| {
                    receipt.window == id
                        && root.quick_notes_host_authority.current(&receipt, id)
                        && root.quick_notes_popup.as_ref().is_some_and(|popup| {
                            popup.window.window_id() == id && popup.native == native
                        })
                })
        })
    }
    fn allow_native_close(&mut self, id: WindowId, cx: &mut Context<Self>) -> bool {
        if self.is_mounted_in(id, true) && self.blocks_close(cx) {
            self.report_host_message(super::quick_notes::WAIT, cx);
            return false;
        }
        true
    }
    fn popout(&self) -> bool { self.popout() }
    fn fenced(&self) -> bool { self.host_is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount_receipt() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_mount(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.set_hosted_popout(value); }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) { self.set_hosted_rehosting_with_gesture(value, cx); }
    fn set_error(&mut self, value: Option<String>) { self.set_host_error(value); }
    fn set_geometry_error(&mut self, value: Option<String>) { self.set_host_geometry_error(value); }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.shutdown_host(cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::timer_view::TimerView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::Timer;
    const PANEL: Option<Panel> = Some(Panel::TimerDialog);
    const KEY: &'static str = "timer";
    const TITLE: &'static str = "Timer";
    const INITIAL: (f32, f32) = (480.0, 320.0);
    const MINIMUM: (f32, f32) = (300.0, 220.0);

    fn popup_title(&self) -> SharedString { self.form_title().into() }
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.timer_view.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.timer_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.timer_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.timer_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_timer_geometry(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_host_geometry::<Self>(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.timer_view.clone() {
            view.update(cx, |view, cx| {
                if let Some(message) = message { view.feedback = Some(message); }
                cx.notify();
            });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn rollback_staged_dock(root: &mut RootWindow, _: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(timer_view::FLOATING_KEY);
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.timer_view.as_ref() {
            let view = view.read(cx);
            if view.open { root.floating_workspace.mount_preserving_focus(timer_view::FLOATING_KEY, view.floating_mount_identity()); }
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        let Some(view) = root.timer_view.clone() else { return; };
        let lost = view.update(cx, |view, cx| view.host_retired(cx));
        if let Some(receipt) = lost {
            root.schedule_timer_lost_recovery(view, receipt, cx);
        } else {
            let key = timer_view::FLOATING_KEY;
            root.floating_workspace.unmount(key);
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, _: &App, modal: bool) -> bool {
        self.transfer_source_current(root, window, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.transfer_commit_current(root, cx)
    }
    fn transfer_requires_activation(&self) -> bool { true }
    fn accept_dock_visibility_revision(&mut self, revision: u64) {
        self.record_dock_visibility_revision(revision);
    }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, target_popout: bool, cx: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.begin_editor_transfer(source, target_popout, cx)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_editor_transfer(ticket, source, destination, target_popout, native, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_editor_transfer(ticket, source, destination, target_popout, native, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.restore_editor_transfer(ticket, source, restored, window, cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, source_lost: bool, source_native: Option<NativeWindow>, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.recover_lost_source_editor_transfer(ticket, source, restored, source_lost, source_native, native, window, cx)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        self.cancel_editor_transfer(ticket, source);
    }
    fn close_blocked(&self, _: &App) -> bool { self.is_busy() || self.rehosting || self.recovery_pending() }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.timer_view.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.is_mounted_in(id, true)
                && view.host_native == native
                && root.timer_popup.as_ref().is_some_and(|popup| {
                    popup.window.window_id() == id && popup.native == native
                })
        })
    }
    fn allow_native_close(&mut self, id: WindowId, cx: &mut Context<Self>) -> bool {
        if self.is_mounted_in(id, true) {
            if self.is_busy() || self.rehosting {
                self.feedback = Some(super::timer_view::WAIT.to_owned());
                cx.notify();
                return false;
            }
            self.close_from_native(id);
        }
        true
    }
    fn popout(&self) -> bool { self.host_popout }
    fn fenced(&self) -> bool { self.is_busy() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_mount(host, native, window, cx);
    }
    fn set_popout(&mut self, value: bool) { self.host_popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) { self.feedback = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.feedback = value; }
    fn after_dock(&mut self, _window: &mut Window, _cx: &mut Context<Self>) { }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn activated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.deliver_pending_popout_focus(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn outer_scroll(&self) -> Option<ScrollHandle> { Some(self.body_scroll_handle()) }
    fn outer_scroll_in(&self, window: WindowId) -> Option<ScrollHandle> { self.outer_scroll_for_window(window) }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.shutdown_host(cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::gesture_editor::GestureEditor {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::MouseGestures;
    const PANEL: Option<Panel> = Some(Panel::MouseGesturesDialog);
    const KEY: &'static str = gesture_editor::host::KEY;
    const TITLE: &'static str = "Mouse Gestures";
    const INITIAL: (f32, f32) = (gesture_editor::FLOATING_DEFAULT_SIZE.width, gesture_editor::FLOATING_DEFAULT_SIZE.height);
    const MINIMUM: (f32, f32) = (gesture_editor::FLOATING_MIN_SIZE.width, gesture_editor::FLOATING_MIN_SIZE.height);

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.gesture_editor.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.gesture_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.gesture_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.gesture_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_gesture_geometry(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_host_geometry::<Self>(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = &root.gesture_editor {
            view.update(cx, |view, cx| {
                if message.is_some() { view.set_host_status(message); }
                cx.notify();
            });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(gesture_editor::FLOATING_KEY);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(gesture_editor::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let (Some(view), Some(window)) = (&root.gesture_editor, root.root_window) {
            let view = view.read(cx);
            if view.is_mounted_in(window.window_id(), false) {
                let mount = view.floating_mount_identity();
                root.attach_recovered_gesture_editor(mount, cx);
            }
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        let Some(view) = root.gesture_editor.clone() else { return; };
        if !view.read(cx).open {
            root.gesture_editor = None;
            root.floating_workspace.unmount(gesture_editor::FLOATING_KEY);
        } else {
            view.update(cx, |view, cx| {
                if view.host_retired(cx) {
                    view.wake_lost_recovery(cx);
                }
            });
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn retirement_confirmed(root: &mut RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &mut Context<RootWindow>) {
        if let Some(view) = &root.gesture_editor {
            view.update(cx, |view, cx| view.native_retirement_confirmed(id, native, cx));
        }
    }

    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.transition_source_current(root, window, cx, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.popout_commit_current(root, cx)
    }
    fn transfer_requires_activation(&self) -> bool { true }
    fn popout_error(&self) -> Option<String> { self.popout_error() }
    fn accept_dock_visibility_revision(&mut self, revision: u64) { self.record_dock_ack(revision); }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, target_popout: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.begin_transition(source, target_popout)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_transition(ticket, source, destination, target_popout, native, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, target_popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_transition(ticket, source, destination, target_popout, native, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.restore_transition(ticket, source, restored, window, cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, lost: bool, source_native: Option<NativeWindow>, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.recover_failed_dock(ticket, source, restored, lost, source_native, native, window, cx)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        self.cancel_transition(ticket, source);
    }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.gesture_editor.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.is_mounted_in(id, true) && view.host_native == native
                && root.gesture_popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
        })
    }
    fn allow_native_close(&mut self, id: WindowId, cx: &mut Context<Self>) -> bool { self.close_native(id, cx) }
    fn activation_lost(&mut self, _: &mut Context<Self>) { self.revoke_enabled_operation(); }
    fn outer_scroll_in(&self, window: WindowId) -> Option<ScrollHandle> { self.outer_scroll_for_window(window) }
    fn popout(&self) -> bool { self.host_popout }
    fn fenced(&self) -> bool { self.operation_active() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount_receipt() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) {
        self.replace_mount(host, native, cx);
    }
    fn set_popout(&mut self, value: bool) { self.host_popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.host_rehosting(value, cx);
    }
    fn set_error(&mut self, value: Option<String>) { self.set_host_status(value); }
    fn set_geometry_error(&mut self, value: Option<String>) {
        if value.is_some() { self.set_host_status(value); }
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.shutdown_host(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for dashboard_editor::Editor {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::DashboardEditor;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = dashboard_editor::HOST_KEY;
    const TITLE: &'static str = "Dashboard Editor";
    const INITIAL: (f32, f32) = dashboard_editor::NATIVE_INITIAL_SIZE;
    const MINIMUM: (f32, f32) = dashboard_editor::NATIVE_MIN_SIZE;

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.dashboard_editor.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.dashboard_editor_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.dashboard_editor_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.dashboard_editor_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let (Some(view), Some(message)) = (&root.dashboard_editor, message) {
            view.update(cx, |view, cx| { view.status = Some(message); cx.notify(); });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout { root.floating_workspace.unmount(dashboard_editor::FLOATING_KEY); }
        if mode != RememberedPresentation::Popout
            || !root.dashboard_editor.as_ref().is_some_and(|view| view.read(cx).settings_origin.is_some())
        {
            root.remember_host_presentation(Self::KEY, mode, cx);
        }
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(dashboard_editor::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let (Some(view), Some(window)) = (&root.dashboard_editor, root.root_window) {
            let editor = view.read(cx);
            if editor.mounted(window.window_id(), false) {
                root.floating_workspace.mount_preserving_focus(dashboard_editor::FLOATING_KEY, editor.floating_mount_identity());
                cx.notify();
            }
        }
    }
    fn retire(root: &mut RootWindow, _: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(dashboard_editor::FLOATING_KEY);
    }
    fn retirement_confirmed(root: &mut RootWindow, _: WindowId, _: Option<NativeWindow>, cx: &mut Context<RootWindow>) {
        root.recover_dashboard_editor(cx);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn popout(&self) -> bool { self.popout }
    fn rehosting(&self) -> bool { self.rehosting }
    fn fenced(&self) -> bool { self.busy }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount_receipt() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.mounted(id, popout) }
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        if let Some(receipt) = &self.settings_origin {
            Some((root.native_settings_source_window(receipt)?, true))
        } else {
            Some((root.root_window?, false))
        }
    }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        if modal || root.restart_admission.is_fenced() || !self.rehosting {
            return false;
        }
        if let Some(receipt) = &self.settings_origin {
            root.dashboard_settings_origin_current(receipt, window, cx)
        } else {
            self.transfer_source.as_ref().is_some_and(|source| source.authorizes_popout(root, window))
        }
    }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        self.host_native.is_some_and(|native| {
            self.popout && current_foreground_identity() == Some(native.identity)
                && Self::popup(root).is_some_and(|popup| popup.window.window_id() == self.host.window_id() && popup.native == Some(native))
        })
    }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, _: bool, cx: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.recent_notes_begin_transfer(source, cx)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.recent_notes_prepare_transfer(ticket, source, destination, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.recent_notes_commit_transfer(ticket, source, destination, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.recent_notes_restore_transfer(ticket, source, restored, window, cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, lost: bool, _: Option<NativeWindow>, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        if !lost { return Ok(false); }
        self.recent_notes_recover_transfer(ticket, source, destination, window, cx)
    }
    fn allow_native_close_in_window(
        &mut self,
        id: WindowId,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.defer_native_close(id, native, window, cx);
        false
    }
    fn close_blocked(&self, cx: &App) -> bool { self.blocks_close(cx) }
    fn activation_lost(&mut self, _: &mut Context<Self>) { self.revoke(); }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.host = host;
        self.host_native = native;
        self.mount = self.owner.attach();
        if !self.rehosting { self.schedule_recent_notes_fields(window, cx); }
        cx.notify();
    }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.set_host_rehosting(value, cx);
    }
    fn set_error(&mut self, value: Option<String>) { self.status = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { if value.is_some() { self.status = value; } }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_recent_notes_after_transfer(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_recent_notes_after_transfer(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.retire_host(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::gesture_settings::GestureSettingsEditor {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::MouseGestureSettings;
    const PANEL: Option<Panel> = Some(Panel::MouseGestureSettingsDialog);
    const KEY: &'static str = gesture_settings::host::KEY;
    const TITLE: &'static str = "Mouse Gesture Settings";
    const INITIAL: (f32, f32) = (gesture_settings::FLOATING_DEFAULT_SIZE.width, gesture_settings::FLOATING_DEFAULT_SIZE.height);
    const MINIMUM: (f32, f32) = (gesture_settings::FLOATING_MIN_SIZE.width, gesture_settings::FLOATING_MIN_SIZE.height);

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.gesture_settings.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.gesture_settings_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.gesture_settings_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.gesture_settings_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_gesture_settings_geometry(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let (Some(view), Some(message)) = (&root.gesture_settings, message) {
            view.update(cx, |view, cx| view.set_host_error(Some(message), cx));
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(gesture_settings::FLOATING_KEY);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(gesture_settings::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let (Some(view), Some(window)) = (&root.gesture_settings, root.root_window) {
            let view = view.read(cx);
            if view.mounted(window.window_id(), false) {
                root.floating_workspace.mount_preserving_focus(gesture_settings::FLOATING_KEY, view.floating_mount());
                root.remember_host_presentation(Self::KEY, RememberedPresentation::Docked, cx);
                cx.notify();
            }
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.gesture_settings.as_ref().is_some_and(|view| !view.read(cx).open()) {
            root.gesture_settings = None;
            root.floating_workspace.unmount(gesture_settings::FLOATING_KEY);
        } else {
            root.recover_gesture_settings_popup(cx);
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn retirement_confirmed(root: &mut RootWindow, _: WindowId, _: Option<NativeWindow>, cx: &mut Context<RootWindow>) {
        root.recover_gesture_settings_popup(cx);
    }
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open() }
    fn rehosting(&self) -> bool { self.rehosting() }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, _: &App, modal: bool) -> bool {
        self.transfer_source_current(root, window, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool { self.transfer_commit_current(root) }
    fn transfer_requires_activation(&self) -> bool { true }
    fn accept_dock_visibility_revision(&mut self, revision: u64) { self.record_dock_revision(revision); }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, popout: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.begin_native_transfer(source, popout)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_native_transfer(ticket, source, destination, popout, native, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_native_transfer(ticket, source, destination, popout, native, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.restore_native_transfer(ticket, source, restored, window, cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, lost: bool, source_native: Option<NativeWindow>, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.recover_lost_native_transfer(ticket, source, restored, lost, source_native, native, window, cx)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        self.cancel_native_transfer(ticket, source);
    }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        Self::popup(root).is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
            && root.gesture_settings.as_ref().is_some_and(|view| view.read(cx).mounted(id, true))
    }
    fn allow_native_close(&mut self, id: WindowId, cx: &mut Context<Self>) -> bool { self.native_close_current(id, cx) }
    fn activated(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.finish_host_change(window, cx); }
    fn popout(&self) -> bool { self.popout() }
    fn fenced(&self) -> bool { self.busy() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.mounted(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) {
        self.replace_native_mount(host, native, cx);
    }
    fn set_popout(&mut self, value: bool) { self.set_popout(value); }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) { self.set_rehosting(value, cx); }
    fn set_error(&mut self, value: Option<String>) { self.set_error_from_host(value); }
    fn set_geometry_error(&mut self, value: Option<String>) { if value.is_some() { self.set_error_from_host(value); } }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.finish_host_change(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.finish_host_change(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.close(cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl HostedUtility for super::plugin_editor::PluginEditorView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::PluginEditor;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = plugin_editor::host::KEY;
    const TITLE: &'static str = "Plugin Settings";
    const INITIAL: (f32, f32) = (plugin_editor::FLOATING_DEFAULT_SIZE.width, plugin_editor::FLOATING_DEFAULT_SIZE.height);
    const MINIMUM: (f32, f32) = (plugin_editor::FLOATING_MIN_SIZE.width, plugin_editor::FLOATING_MIN_SIZE.height);

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.plugin_editor.clone() }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> { root.plugin_editor_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> { &mut root.plugin_editor_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.plugin_editor_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_plugin_editor_geometry(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let (Some(view), Some(message)) = (&root.plugin_editor, message) {
            view.update(cx, |view, cx| view.set_host_error(Some(message), cx));
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(plugin_editor::FLOATING_KEY);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(plugin_editor::FLOATING_KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let (Some(view), Some(window)) = (&root.plugin_editor, root.root_window) {
            let view = view.read(cx);
            if view.mounted(window.window_id(), false) {
                root.floating_workspace.mount_preserving_focus(plugin_editor::FLOATING_KEY, view.floating_mount());
                root.remember_host_presentation(Self::KEY, RememberedPresentation::Docked, cx);
                cx.notify();
            }
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if root.plugin_editor.as_ref().is_some_and(|view| !view.read(cx).open()) {
            root.floating_workspace.unmount(plugin_editor::FLOATING_KEY);
        } else {
            root.recover_plugin_editor_popup(cx);
        }
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn retirement_confirmed(root: &mut RootWindow, _: WindowId, _: Option<NativeWindow>, cx: &mut Context<RootWindow>) {
        root.recover_plugin_editor_popup(cx);
    }
    fn root(&self) -> WeakEntity<RootWindow> { self.root_handle() }
    fn open(&self) -> bool { self.open() }
    fn rehosting(&self) -> bool { self.rehosting() }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, _: &App, modal: bool) -> bool {
        self.transfer_source_current(root, window, modal)
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool { self.transfer_commit_current(root) }
    fn transfer_requires_activation(&self) -> bool { true }
    fn accept_dock_visibility_revision(&mut self, revision: u64) { self.record_dock_revision(revision); }
    fn begin_editor_transfer(&mut self, source: &utility_mount::MountReceipt, popout: bool, _: &mut Context<Self>) -> Result<Option<u64>, String> {
        self.begin_native_transfer(source, popout)
    }
    fn prepare_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.prepare_native_transfer(ticket, source, destination, popout, native, window, cx)
    }
    fn commit_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, destination: &utility_mount::MountReceipt, popout: bool, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_native_transfer(ticket, source, destination, popout, native, window, cx)
    }
    fn restore_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.restore_native_transfer(ticket, source, restored, window, cx)
    }
    fn recover_lost_source_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt, restored: &utility_mount::MountReceipt, lost: bool, source_native: Option<NativeWindow>, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.recover_lost_native_transfer(ticket, source, restored, lost, source_native, native, window, cx)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        self.cancel_native_transfer(ticket, source);
    }
    fn close_blocked(&self, cx: &App) -> bool { self.native_pending(cx) }
    fn activation_lost(&mut self, _: &mut Context<Self>) { self.revoke_membership(); }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        Self::popup(root).is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
            && root.plugin_editor.as_ref().is_some_and(|view| view.read(cx).mounted(id, true))
    }
    fn allow_native_close(&mut self, id: WindowId, cx: &mut Context<Self>) -> bool { self.native_close_current(id, cx) }
    fn activated(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.finish_host_change(window, cx); }
    fn popout(&self) -> bool { self.popout() }
    fn fenced(&self) -> bool { self.host_operation_pending() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.mounted(id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, _: &mut Window, cx: &mut Context<Self>) {
        self.replace_native_mount(host, native, cx);
    }
    fn set_popout(&mut self, value: bool) { self.set_popout(value); }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) { self.set_rehosting(value, cx); }
    fn set_error(&mut self, value: Option<String>) { self.set_error_from_host(value); }
    fn set_geometry_error(&mut self, value: Option<String>) { if value.is_some() { self.set_error_from_host(value); } }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.finish_host_change(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.finish_host_change(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_host(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.shutdown_host(cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

fn clipboard_modify_initial_size(
    preference: multi_launcher::settings::UtilitySizePreference,
    settings: &multi_launcher::settings::ClipboardModifyPluginSettings,
) -> (f32, f32) {
    use multi_launcher::settings::UtilitySizePreference;
    let default = (900.0, 640.0);
    match preference {
        UtilitySizePreference::Missing
            if settings.dialog_width.is_finite() && settings.dialog_height.is_finite()
                && settings.dialog_width > 0.0 && settings.dialog_height > 0.0 =>
        {
            (settings.dialog_width.max(520.0), settings.dialog_height.max(360.0))
        }
        UtilitySizePreference::Preferred(size) => (size.width.max(520.0), size.height.max(360.0)),
        _ => default,
    }
}

fn clipboard_modify_initial_geometry(
    saved: Option<NativeWindowGeometry>,
    size: (f32, f32),
    metrics: impl FnOnce() -> Option<NativeWindowMetrics>,
) -> Option<NativeWindowGeometry> {
    saved.or_else(|| default_popup_geometry(metrics()?, size))
}

fn requires_checked_native_host(kind: utility_mount::UtilityKind) -> bool {
    if super::is_downloads_kind(kind)
        || matches!(kind, utility_mount::UtilityKind::NotificationInbox | utility_mount::UtilityKind::NoteTemplates)
    { return true; }
    if matches!(kind, utility_mount::UtilityKind::BatchRename | utility_mount::UtilityKind::SearchReplace | utility_mount::UtilityKind::ImageCompare | utility_mount::UtilityKind::ScreenRecorderSetup | utility_mount::UtilityKind::Diff | utility_mount::UtilityKind::ExplorerTabs | utility_mount::UtilityKind::Calendar | utility_mount::UtilityKind::CalendarChild | utility_mount::UtilityKind::TableUtility | utility_mount::UtilityKind::QrGenerator | utility_mount::UtilityKind::PasswordGenerator | utility_mount::UtilityKind::DateTimeStudio | utility_mount::UtilityKind::DiagramViewer) { return true; }
    #[cfg(windows)]
    if kind == utility_mount::UtilityKind::FileOperationsCenter { return true; }
    super::is_zip_extractor_kind(kind) || matches!(kind, utility_mount::UtilityKind::UnusedNoteAssets | utility_mount::UtilityKind::TodoView | utility_mount::UtilityKind::DuplicateFinder | utility_mount::UtilityKind::Regex | utility_mount::UtilityKind::MarkdownStudio | utility_mount::UtilityKind::DiagramStudio | utility_mount::UtilityKind::MkMacro | utility_mount::UtilityKind::MkMacroCatalog | utility_mount::UtilityKind::MkMacroActionEditor | utility_mount::UtilityKind::MkMacroRecordingReview | utility_mount::UtilityKind::PasteSequences | utility_mount::UtilityKind::HotkeyDirectory | utility_mount::UtilityKind::MouseGestures | utility_mount::UtilityKind::MouseGestureSettings | utility_mount::UtilityKind::MouseSettings | utility_mount::UtilityKind::PluginEditor | utility_mount::UtilityKind::DashboardEditor)
}

// Native reveal bypasses GPUI's deferred placement of a hidden window.
pub(super) fn initial_native_popup_geometry<T: HostedUtility>(
    saved: Option<NativeWindowGeometry>,
    metrics: impl FnOnce() -> Option<NativeWindowMetrics>,
) -> Option<NativeWindowGeometry> {
    use utility_mount::UtilityKind;

    saved.or_else(|| {
        if requires_checked_native_host(T::KIND)
            || matches!(
                T::KIND,
                UtilityKind::FileSearch
                    | UtilityKind::FolderSize
                    | UtilityKind::FileLock
                    | UtilityKind::Json
                    | UtilityKind::QuickNotes
                    | UtilityKind::Snippets
                    | UtilityKind::Timer
            )
        {
            default_popup_geometry(metrics()?, T::INITIAL)
        } else {
            None
        }
    })
}

struct UtilityShell<T: HostedUtility> {
    workspace: Entity<T>,
    _activation: Subscription,
}

fn native_popup_is_lost(native: Option<NativeWindow>) -> bool {
    native.is_some_and(|native| !native_window_is_valid(native))
}

fn timer_native_fresh_open_current_in_root(
    root: &RootWindow,
    workspace: &Entity<super::timer_view::TimerView>,
    popup: AnyWindowHandle,
    native: NativeWindow,
    source: &super::timer_host::HostReceipt,
    attempt: u64,
    cx: &App,
) -> bool {
    !root.restart_admission.is_fenced()
        && root.timer_view.as_ref().is_some_and(|view| view.entity_id() == workspace.entity_id())
        && root.timer_popup.as_ref().is_some_and(|tracked| {
            tracked.window.window_id() == popup.window_id() && tracked.native == Some(native)
        })
        && workspace.read(cx).native_fresh_open_current(source, attempt, popup.window_id(), native)
}

fn timer_native_fresh_open_current(
    root: &WeakEntity<RootWindow>,
    workspace: &Entity<super::timer_view::TimerView>,
    popup: AnyWindowHandle,
    native: NativeWindow,
    source: &super::timer_host::HostReceipt,
    attempt: u64,
    cx: &mut AsyncApp,
) -> bool {
    root.update(cx, |root, cx| {
        timer_native_fresh_open_current_in_root(root, workspace, popup, native, source, attempt, cx)
    }).unwrap_or(false)
}

fn timer_native_fresh_open_source_current(
    root: &WeakEntity<RootWindow>,
    workspace: &Entity<super::timer_view::TimerView>,
    popup: AnyWindowHandle,
    native: NativeWindow,
    source: &super::timer_host::HostReceipt,
    attempt: u64,
    source_root_window: WindowId,
    source_native: NativeWindow,
    source_visibility_revision: u64,
    cx: &mut AsyncApp,
) -> bool {
    root.update(cx, |root, cx| {
        timer_native_fresh_open_current_in_root(root, workspace, popup, native, source, attempt, cx)
            && root.root_window.is_some_and(|window| window.window_id() == source_root_window)
            && root.native_window == Some(source_native)
            && root.root_visibility.request_revision.load(Ordering::Acquire) == source_visibility_revision
            && super::json_utility::native_host_current(
                &root.root_visibility,
                source_visibility_revision,
                Some(source_native),
                false,
            )
            && current_foreground_identity() == Some(source_native.identity)
    }).unwrap_or(false)
}

fn timer_gesture_fresh_open_source_current(
    root: &WeakEntity<RootWindow>,
    gesture: &(super::gesture_query::GestureTimerGuidedReceipt, ColdUtilityOrigin),
    cx: &mut AsyncApp,
) -> bool {
    let (receipt, source) = gesture;
    let Some(root) = root.upgrade() else { return false; };
    source.host.update(cx, |_, window, app| {
        let modal = window.has_active_dialog(app);
        receipt.source_current(root.read(app), source, window, app, modal)
    }).unwrap_or(false)
}

fn timer_fresh_target_current(
    view: &super::timer_view::TimerView,
    window: &mut Window,
    cx: &mut Context<super::timer_view::TimerView>,
    source: &super::timer_host::HostReceipt,
    attempt: u64,
    popup: AnyWindowHandle,
    native: NativeWindow,
    activated: bool,
) -> bool {
    let contexts = window.context_stack();
    window.window_handle().window_id() == popup.window_id()
        && checked_native_window(window).ok().flatten() == Some(native)
        && (!activated || (window.is_window_active() && current_foreground_identity() == Some(native.identity)))
        && !window.has_active_dialog(cx) && !window.has_active_prompt()
        && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
        && !context_stack_has_primary(&contexts, "AlertDialog")
        && view.native_fresh_open_current(source, attempt, popup.window_id(), native)
}

fn recover_lost_dock_source<T: HostedUtility>(
    root: &WeakEntity<RootWindow>,
    workspace: &Entity<T>,
    popup: AnyWindowHandle,
    popup_native: Option<NativeWindow>,
    root_window: AnyWindowHandle,
    root_native: Option<NativeWindow>,
    source: &utility_mount::MountReceipt,
    ticket: u64,
    cx: &mut AsyncApp,
) -> bool {
    let root_ready = root
        .update(cx, |root, _| {
            root.root_window.is_some_and(|window| {
                window.window_id() == root_window.window_id()
            }) && root.native_window == root_native
                && T::workspace(root)
                    .as_ref()
                    .is_some_and(|current| current.entity_id() == workspace.entity_id())
                && T::popup(root).is_none_or(|current| {
                    current.window.window_id() == popup.window_id()
                        && current.native == popup_native
                })
                && !root.restart_admission.is_fenced()
                && root_native
                    .map(native_window_is_valid)
                    .unwrap_or(!cfg!(windows))
        })
        .unwrap_or(false);
    if !root_ready {
        return false;
    }

    // The destroyed popup's close observer cannot retire this mount: the view
    // already moved to the attached candidate. Remove only that exact stale
    // registry entry before rebinding its retained editors in the root window.
    let source_registry_retired = root
        .update(cx, |root, cx| {
            if root.root_window.is_none_or(|window| {
                window.window_id() != root_window.window_id()
            }) || root.native_window != root_native
                || T::workspace(root)
                    .as_ref()
                    .is_none_or(|current| current.entity_id() != workspace.entity_id())
            {
                return false;
            }
            let source_popup_is_tracked = T::popup(root).is_some_and(|current| {
                current.window.window_id() == popup.window_id()
                    && current.native == popup_native
            });
            if source_popup_is_tracked {
                T::drain(root, cx, true);
                *T::popup_mut(root) = None;
                #[cfg(windows)]
                root.queue_window_level(cx);
            }
            if T::popup(root).is_some() {
                return false;
            }
            T::remember(root, RememberedPresentation::Docked, cx);
            cx.notify();
            true
        })
        .unwrap_or(false);
    if !source_registry_retired {
        return false;
    }

    let recovered = update_kit_window_content(root_window, workspace, cx, |view, window, cx| {
        if window.window_handle().window_id() != root_window.window_id()
            || !view.open()
            || !view.rehosting()
            || view.fenced()
        {
            return false;
        }
        let destination = view.receipt();
        if !view.mounted(root_window.window_id(), false) || !destination.is_current() {
            view.replace(root_window, root_native, window, cx);
            view.set_popout(false);
        }
        let destination = view.receipt();
        match T::recover_lost_source_editor_transfer(
            view,
            Some(ticket),
            source,
            &destination,
            true,
            popup_native,
            root_native,
            window,
            cx,
        ) {
            Ok(true) => {
                T::set_rehosting(view, false, cx);
                T::set_error(
                    view,
                    Some(format!(
                        "The original {} window closed during Dock. Its retained editor state was restored to the launcher.",
                        T::TITLE,
                    )),
                );
                cx.notify();
                true
            }
            Ok(false) => false,
            Err(error) => {
                T::set_error(view, Some(error));
                cx.notify();
                false
            }
        }
    })
    .ok()
    .unwrap_or(false);
    if recovered {
        let _ = root.update(cx, |root, cx| T::recover_to_dock(root, cx));
    }
    recovered
}

fn restore_or_recover_dock_source<T: HostedUtility>(
    root: &WeakEntity<RootWindow>,
    workspace: &Entity<T>,
    popup: AnyWindowHandle,
    popup_native: Option<NativeWindow>,
    root_window: AnyWindowHandle,
    root_native: Option<NativeWindow>,
    source: &utility_mount::MountReceipt,
    destination: &utility_mount::MountReceipt,
    transfer_ticket: Option<u64>,
    failure_message: Option<String>,
    cx: &mut AsyncApp,
) -> bool {
    if let Some(ticket) = transfer_ticket
        && native_popup_is_lost(popup_native)
    {
        return recover_lost_dock_source(
            root,
            workspace,
            popup,
            popup_native,
            root_window,
            root_native,
            source,
            ticket,
            cx,
        );
    }

    let restored = update_kit_window_content(popup, workspace, cx, |view, window, cx| {
        if !destination.is_current()
            || transfer_ticket.is_some() && native_popup_is_lost(popup_native)
        {
            return false;
        }
        view.replace(popup, popup_native, window, cx);
        view.set_popout(true);
        if transfer_ticket.is_some() && native_popup_is_lost(popup_native) {
            return false;
        }
        let restored = view.receipt();
        let editor_restore = if transfer_ticket.is_some() {
            T::restore_editor_transfer(view, transfer_ticket, source, &restored, window, cx)
        } else {
            Ok(())
        };
        if let Err(error) = &editor_restore {
            T::set_error(view, Some(error.clone()));
            cx.notify();
            return false;
        } else {
            if let Some(message) = failure_message.clone() {
                T::set_error(view, Some(message));
            }
            T::set_rehosting(view, false, cx);
        }
        if popup_native.is_some_and(|native| {
            current_foreground_identity() == Some(native.identity)
        }) {
            T::focus(view, window, cx);
        }
        cx.notify();
        editor_restore.is_ok()
    })
    .unwrap_or(false);
    if restored {
        let _ = root.update(cx, |root, cx| {
            if T::popup(root).is_some_and(|old| old.window.window_id() == popup.window_id()) {
                T::reattach(root, cx);
            }
            T::rollback_staged_dock(root, cx);
        });
        return true;
    }
    let Some(ticket) = transfer_ticket else {
        return false;
    };
    let source_lost_after_failed_update = popup_native
        .map(|native| !native_window_is_valid(native))
        .unwrap_or(!cfg!(windows));
    source_lost_after_failed_update
        && recover_lost_dock_source(
            root,
            workspace,
            popup,
            popup_native,
            root_window,
            root_native,
            source,
            ticket,
            cx,
        )
}

fn can_park_hosted_query<F: PartialEq>(
    outgoing: &F, current: Option<&F>, committed: bool, blocked: bool,
) -> bool {
    committed && !blocked && current.is_none_or(|focus| focus == outgoing)
}

fn hosted_source_current<T: HostedUtility>(root: &WeakEntity<RootWindow>, workspace: &Entity<T>, host: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    cx.update(|app| host.update(app, |_, window, app| {
        let modal = window.has_active_dialog(app);
        root.upgrade().is_some_and(|root| workspace.read(app).transfer_source_current(root.read(app), window, app, modal))
    })).ok().unwrap_or(false)
}
impl<T: HostedUtility> Render for UtilityShell<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("{}-popout-scroll", T::KEY)))
            .size_full()
            .overflow_y_scroll()
            .when_some(self.workspace.read(cx).outer_scroll_in(window.window_handle().window_id()), |div, scroll| div.track_scroll(&scroll))
            .when(
                self.workspace
                    .read(cx)
                    .mounted(window.window_handle().window_id(), true),
                |div| div.child(self.workspace.clone()),
            )
    }
}

fn retiring_utilities(
    root: &mut RootWindow,
    kind: utility_mount::UtilityKind,
) -> &mut Vec<RetiringHashWindow> {
    match kind {
        utility_mount::UtilityKind::HotkeyDirectory => &mut root.hotkey_directory_retiring,
        utility_mount::UtilityKind::PasteSequences | utility_mount::UtilityKind::PastePlaybackSettings => &mut root.paste_sequences_retiring,
        utility_mount::UtilityKind::FileSearch => &mut root.file_search_retiring,
        utility_mount::UtilityKind::MkMacro => &mut root.mkmacro_retiring,
        utility_mount::UtilityKind::MkMacroCatalog => &mut root.mkmacro_children.catalog.retiring,
        utility_mount::UtilityKind::MkMacroActionEditor => &mut root.mkmacro_children.editor.retiring,
        utility_mount::UtilityKind::MkMacroRecordingReview => &mut root.mkmacro_recording_review.retiring,
        utility_mount::UtilityKind::BatchRename => &mut root.batch_rename_retiring,
        utility_mount::UtilityKind::ScreenRecorderSetup => &mut root.screen_recorder.retiring,
        utility_mount::UtilityKind::ImageCompare => &mut root.image_compare.retiring,
        utility_mount::UtilityKind::Diff => &mut root.diff_host.retiring,
        utility_mount::UtilityKind::ExplorerTabs => &mut root.explorer_tabs_host.retiring,
        utility_mount::UtilityKind::Calendar => &mut root.calendar_host.retiring,
        utility_mount::UtilityKind::CalendarChild => &mut root.calendar_child_host.retiring,
        utility_mount::UtilityKind::TableUtility => &mut root.table_utility_retiring,
        utility_mount::UtilityKind::NotificationInbox => &mut root.notification_inbox_retiring,
        utility_mount::UtilityKind::QrGenerator => &mut root.qr_generator_retiring,
        #[cfg(windows)]
        utility_mount::UtilityKind::DownloadsTriage => &mut root.downloads_triage_retiring,
        utility_mount::UtilityKind::PasswordGenerator => &mut root.password_generator.retiring,
        utility_mount::UtilityKind::DateTimeStudio => &mut root.date_time_studio.retiring,
        utility_mount::UtilityKind::SearchReplace => &mut root.search_replace_retiring,
        utility_mount::UtilityKind::FolderSize => &mut root.folder_size_retiring,
        utility_mount::UtilityKind::UnusedNoteAssets => &mut root.unused_assets_retiring,
        utility_mount::UtilityKind::NoteTemplates => &mut root.note_templates_retiring,
        utility_mount::UtilityKind::NoteImageViewer => &mut root.note_image_viewer_retiring,
        utility_mount::UtilityKind::CalculationSensitivity |
        utility_mount::UtilityKind::CalculationCharts |
        utility_mount::UtilityKind::CalculationDependencies |
        utility_mount::UtilityKind::CalculationReference => &mut root.calculation_pad_retiring_windows,
        utility_mount::UtilityKind::NotePrint | utility_mount::UtilityKind::NoteForm => &mut root.note_print_retiring,
        utility_mount::UtilityKind::MarkdownStudio => &mut root.markdown_studio_retiring,
        utility_mount::UtilityKind::DiagramStudio => &mut root.diagram_studio_retiring,
        utility_mount::UtilityKind::DiagramViewer => &mut root.diagram_viewer_retiring,
        utility_mount::UtilityKind::FileLock => &mut root.file_lock_retiring,
        #[cfg(windows)]
        utility_mount::UtilityKind::FileOperationsCenter => &mut root.file_operations_retiring,
        utility_mount::UtilityKind::TodoView => &mut root.todo_retiring,
        utility_mount::UtilityKind::DuplicateFinder => &mut root.duplicate_finder_retiring,
        #[cfg(windows)]
        utility_mount::UtilityKind::ZipExtractor => &mut root.zip_extractor_retiring,
        utility_mount::UtilityKind::Xml => &mut root.xml_retiring,
        utility_mount::UtilityKind::Json => &mut root.json_retiring,
        utility_mount::UtilityKind::Regex => &mut root.regex_retiring,
        utility_mount::UtilityKind::ClipboardHistory => &mut root.clipboard_retiring,
        utility_mount::UtilityKind::ClipboardModify => &mut root.clipboard_modify_retiring,
        utility_mount::UtilityKind::Snippets => &mut root.snippets_retiring,
        utility_mount::UtilityKind::QuickNotes => &mut root.quick_notes_retiring,
        utility_mount::UtilityKind::Timer => &mut root.timer_retiring,
        utility_mount::UtilityKind::MouseGestures => &mut root.gesture_retiring,
        utility_mount::UtilityKind::MouseGestureSettings => &mut root.gesture_settings_retiring,
        utility_mount::UtilityKind::MouseSettings => &mut root.mouse_settings.retiring,
        utility_mount::UtilityKind::PluginEditor => &mut root.plugin_editor_retiring,
        utility_mount::UtilityKind::DashboardEditor => &mut root.dashboard_editor_retiring,
        utility_mount::UtilityKind::Settings => &mut root.settings_host.retiring,
    }
}

pub(super) async fn retire_failed_utility_candidate(
    root: &WeakEntity<RootWindow>,
    window: AnyWindowHandle,
    native: Option<NativeWindow>,
    kind: utility_mount::UtilityKind,
    cx: &mut AsyncApp,
) {
    let retiring = RetiringHashWindow {
        window,
        native_window: native,
    };
    let signal = Arc::new(HashWakeSignal::default());
    let wait_signal = signal.clone();
    let _ = root.update(cx, |root, cx| {
        retiring_utilities(root, kind).push(retiring);
        if native.is_none() {
            let id = window.window_id();
            let owner = cx.entity().downgrade();
            let closed_signal = wait_signal.clone();
            let subscription = cx.on_window_closed(move |app, closed| {
                if closed == id {
                    let _ = owner.update(app, |root, _| {
                        retiring_utilities(root, kind).retain(|item| item.window.window_id() != id)
                    });
                    closed_signal.notify();
                }
            });
            cx.spawn(async move |_, _| {
                let _subscription = subscription;
                wait_signal.wait().await;
            })
            .detach();
        }
    });
    if native.is_some() && remove_and_wait_for_hash_window(cx, retiring).await {
        let _ = root.update(cx, |root, _| {
            retiring_utilities(root, kind)
                .retain(|item| item.window.window_id() != window.window_id())
        });
    } else if native.is_none() {
        if cx
            .update(|app| window.update(app, |_, window, _| window.remove_window()))
            .is_err()
        {
            let _ = root.update(cx, |root, _| {
                retiring_utilities(root, kind)
                    .retain(|item| item.window.window_id() != window.window_id())
            });
            signal.notify();
        }
    }
}

impl RootWindow {
    /// Apply an acknowledged reset to the exact currently mounted generic
    /// popout. Call this after releasing the utility-size store lock.
    pub(super) fn apply_hosted_utility_reset(
        &mut self,
        key: UtilityToolKey,
        revision: UtilitySizeRevision,
        cx: &mut Context<Self>,
    ) {
        if key == self.hash_tool_key {
            self.schedule_hash_native_reset(revision, cx);
            return;
        }
        if key.as_str() == "note-editor" {
            self.schedule_note_editor_native_reset(key, revision, cx);
            return;
        }
        if key.as_str() == "markdown-print" {
            self.schedule_note_print_native_reset(key, revision, cx);
            return;
        }
        if key.as_str() == "image-viewer" {
            self.schedule_note_image_native_reset(key, revision, cx);
            return;
        }
        if super::note_editor::child_form::ChildKind::ALL.into_iter().any(|kind| kind.geometry_key() == Some(key)) {
            self.schedule_note_form_native_reset(key, revision, cx);
            return;
        }
        if let Some(kind) = MacroChildKind::ALL.into_iter().find(|kind| kind.key() == key.as_str()) {
            self.schedule_dedicated_native_reset(DedicatedResetHost::MacroChild(kind), revision, cx);
            return;
        }
        if let Some(kind) = PadChildKind::ALL.into_iter().find(|kind| kind.key() == key.as_str()) {
            self.schedule_dedicated_native_reset(DedicatedResetHost::CalculationPadChild(kind), revision, cx);
            return;
        }
        match key.as_str() {
            settings_host::UTILITY_KEY => {
                self.schedule_dedicated_native_reset(DedicatedResetHost::Settings, revision, cx);
                return;
            }
            "xml-toolkit" => {
                self.schedule_dedicated_native_reset(DedicatedResetHost::Xml, revision, cx);
                return;
            }
            "calculation-pad" => {
                self.schedule_dedicated_native_reset(DedicatedResetHost::CalculationPad, revision, cx);
                return;
            }
            "file-preview" => {
                self.schedule_dedicated_native_reset(DedicatedResetHost::FilePreview, revision, cx);
                return;
            }
            "gesture-binding-editor" => {
                self.schedule_dedicated_native_reset(DedicatedResetHost::GestureBinding, revision, cx);
                return;
            }
            "gesture-settings-window-picker" => {
                self.schedule_dedicated_native_reset(DedicatedResetHost::GesturePicker, revision, cx);
                return;
            }
            _ => {}
        }
        // Each route uses the same type that opened the shell. Hosts with
        // dynamic keys or special initial geometry retain their own policy.
        macro_rules! route {
            ($($ty:ty),+ $(,)?) => {$({
                if key.as_str() == <$ty as HostedUtility>::KEY {
                    self.schedule_hosted_utility_reset::<$ty>(key, revision, cx);
                    return;
                }
            })+};
        }
        route!(
            DiagramStudio, super::diagram_studio::Viewer, Studio,
            JsonWorkspace, super::regex_tester::RegexWorkspace,
            super::clipboard_history::ClipboardHistory,
            super::clipboard_modify_view::ClipboardModifyView, super::snippets::SnippetsView,
            DirectoryView, super::paste_sequences::PasteSequencesView,
            super::mkmacro::Manager, super::mkmacro::recording_review::Pane,
            super::mkmacro::children::NativeChild<false>, super::mkmacro::children::NativeChild<true>,
            super::file_search::FileSearchView, super::batch_rename::BatchRenameView,
            super::search_replace::SearchReplaceView, super::folder_size::FolderSizeView,
            super::file_lock::FileLockView, super::todo_view::TodoView,
            super::duplicate_finder::DuplicateFinderView, super::quick_notes::QuickNotesView,
            super::timer_view::TimerView, super::calendar_view::CalendarView,
            super::diff_view::DiffView, super::date_time_studio::BetweenPresenter,
            super::explorer_tabs::ExplorerTabsView,
            super::screen_recorder_setup::ScreenRecorderSetup,
            super::image_compare::CompareView, super::mouse_settings::Panel,
            super::table_utility::TableUtilityView, super::unused_note_assets::UnusedAssets,
            super::note_templates::Templates,
            super::notification_inbox::InboxView,
            super::qr_generator::QrGeneratorView, super::password_generator::PasswordGeneratorPresenter,
            super::gesture_editor::GestureEditor, dashboard_editor::Editor,
            super::gesture_settings::GestureSettingsEditor, super::plugin_editor::PluginEditorView,
        );
        #[cfg(windows)]
        route!(super::zip_extractor::ZipExtractorView, file_operations_center::FileOperationsCenterView,
            super::downloads_triage::DownloadsTriageView);
        if matches!(key.as_str(), "calendar-event-editor" | "calendar-event-details") {
            self.schedule_hosted_utility_reset::<super::calendar_view::child::CalendarChild>(key, revision, cx);
        }
    }

    fn pad_child_reset_owner(&self, kind: PadChildKind, cx: &App) -> Option<HostedResetOwner> {
        let owner = |(geometry, window): (&ShellGeometry, AnyWindowHandle)| HostedResetOwner {
            mount: geometry.receipt.clone(), window, native: geometry.native,
        };
        match kind {
            PadChildKind::Charts => self.charts.clone()?.read(cx).native_geometry().map(owner),
            PadChildKind::Dependencies => self.dependency_explorer.clone()?.read(cx).native_geometry().map(owner),
            PadChildKind::Reference => self.reference_geometry_view(cx)?.read(cx).native_geometry().map(owner),
            PadChildKind::Sensitivity => self.sensitivity_explorer.clone()?.read(cx).native_geometry().map(owner),
        }
    }

    fn with_pad_child_geometry<R>(
        &mut self, kind: PadChildKind, cx: &mut Context<Self>, f: impl FnOnce(&mut Option<PadChildGeometry>) -> R,
    ) -> Option<R> {
        Some(match kind {
            PadChildKind::Charts => self.charts.clone()?.update(cx, |view, _| f(view.native_geometry_slot())),
            PadChildKind::Dependencies => self.dependency_explorer.clone()?.update(cx, |view, _| f(view.native_geometry_slot())),
            PadChildKind::Reference => self.reference_view(cx)?.update(cx, |view, _| f(view.native_geometry_slot())),
            PadChildKind::Sensitivity => self.sensitivity_explorer.clone()?.update(cx, |view, _| f(view.native_geometry_slot())),
        })
    }

    fn drain_pad_child_geometry(&mut self, kind: PadChildKind, cx: &mut Context<Self>, detach: bool) {
        let factory = kind.native_sizes().0;
        let drain = self.with_pad_child_geometry(kind, cx, |geometry| {
            let child = geometry.as_mut()?;
            let drain = GestureChildGeometryDrain {
                sample: child.shell.take(), native: child.shell.native,
                client: (factory.width, factory.height),
                pending_reset: if detach { None } else { child.shell.take_ready_reset() },
            };
            if detach { geometry.take(); }
            Some(drain)
        }).flatten();
        let Some(drain) = drain else { return; };
        if let Some(sample) = drain.sample {
            if save_pad_child_geometry(&self.utility_size_store, kind, drain.native, sample) {
                self.start_utility_size_ack_poll(cx);
            }
        }
        if let Some(revision) = drain.pending_reset {
            self.schedule_dedicated_native_reset(DedicatedResetHost::CalculationPadChild(kind), revision, cx);
        }
    }

    pub(super) fn drain_calculation_pad_children_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        for kind in PadChildKind::ALL {
            self.drain_pad_child_geometry(kind, cx, detach);
        }
    }

    fn with_macro_geometry<R>(
        &mut self, kind: MacroChildKind, cx: &mut Context<Self>,
        f: impl FnOnce(&mut Option<MacroGeometry>) -> R,
    ) -> Option<R> {
        match kind {
            MacroChildKind::StepSearch => self.with_mkmacro_find_geometry(cx, f),
            MacroChildKind::Annotation => self.with_mkmacro_annotation_geometry(cx, f),
            MacroChildKind::WindowPicker | MacroChildKind::LauncherPicker => self.with_mkmacro_picker_geometry(kind, cx, f),
            #[cfg(windows)]
            MacroChildKind::Parameters => self.with_mkmacro_parameters_geometry(f),
            #[cfg(windows)]
            MacroChildKind::RuntimePrompt => self.with_mkmacro_runtime_geometry(f),
            #[cfg(not(windows))]
            _ => None,
        }
    }

    fn drain_macro_geometry(&mut self, kind: MacroChildKind, cx: &mut Context<Self>, detach: bool) {
        let Some((saved, reset)) = self.with_macro_geometry(kind, cx, |slot| {
            let geometry = slot.as_mut()?;
            let saved = geometry.save();
            let reset = if detach { slot.take(); None } else { geometry.shell.take_ready_reset() };
            Some((saved, reset))
        }).flatten() else { return; };
        if saved { self.start_utility_size_ack_poll(cx); }
        if let Some(revision) = reset {
            self.schedule_dedicated_native_reset(DedicatedResetHost::MacroChild(kind), revision, cx);
        }
    }

    fn dedicated_reset_owner(&self, kind: DedicatedResetHost, cx: &App) -> Option<DedicatedResetOwner> {
        if self.restart_admission.is_fenced() { return None; }
        match kind {
            DedicatedResetHost::Settings => {
                let host = self.settings_host.native_reset_host()?;
                let receipt = self.settings_editor.shell_receipt()?;
                if !self.settings_editor.open
                    || receipt.presentation != settings_editor::SettingsPresentation::Popout
                    || !receipt.is_current(&self.settings_editor)
                    || !self.settings_host.native_host_current(&receipt, host.window.window_id())
                { return None; }
                Some(DedicatedResetOwner {
                    geometry: HostedResetOwner { mount: receipt.mount().clone(), window: host.window, native: host.native },
                    calculation_pad: None,
                    preview: None,
                    gesture_child: None,
                    macro_parent: None,
                })
            }
            DedicatedResetHost::Xml => {
                let view = self.xml_view.as_ref()?.read(cx);
                let popup = self.xml_popup.as_ref()?;
                let mount = view.mount_receipt();
                if !view.open || !view.popout || view.rehosting || view.admission.is_fenced()
                    || !mount.is_current() || !view.is_mounted_in(popup.window.window_id(), true)
                { return None; }
                Some(DedicatedResetOwner {
                    geometry: HostedResetOwner { mount, window: popup.window, native: popup.native? },
                    calculation_pad: None,
                    preview: None,
                    gesture_child: None,
                    macro_parent: None,
                })
            }
            DedicatedResetHost::CalculationPad => {
                let host = self.calculation_pad_native_host.get()?;
                let view = self.calculation_pad_view.as_ref()?.read(cx);
                let receipt = view.native_host_receipt()?;
                let geometry = host.geometry.as_ref()?;
                if !view.open || view.presentation() != calculation_pad_host::Presentation::Popout
                    || view.transition_pending() || !host.current(&receipt, host.window.window_id())
                    || view.host_window().window_id() != host.window.window_id()
                    || view.native_window() != Some(host.native) || !geometry.receipt.is_current()
                { return None; }
                Some(DedicatedResetOwner {
                    geometry: HostedResetOwner { mount: geometry.receipt.clone(), window: host.window, native: host.native },
                    calculation_pad: Some(receipt),
                    preview: None,
                    gesture_child: None,
                    macro_parent: None,
                })
            }
            DedicatedResetHost::MacroChild(kind) => {
                let (geometry, window) = match kind {
                    MacroChildKind::StepSearch => self.mkmacro_find_geometry(cx)?,
                    MacroChildKind::Annotation => self.mkmacro_annotation_geometry(cx)?,
                    MacroChildKind::WindowPicker | MacroChildKind::LauncherPicker => self.mkmacro_picker_geometry(kind, cx)?,
                    #[cfg(windows)]
                    MacroChildKind::Parameters => self.mkmacro_parameters_geometry()?,
                    #[cfg(windows)]
                    MacroChildKind::RuntimePrompt => self.mkmacro_runtime_geometry(cx)?,
                    #[cfg(not(windows))]
                    _ => return None,
                };
                Some(DedicatedResetOwner {
                    geometry: HostedResetOwner {
                        mount: geometry.shell.receipt.clone(), native: geometry.shell.native, window,
                    },
                    macro_parent: Some(geometry.parent.clone()),
                    calculation_pad: None, preview: None, gesture_child: None,
                })
            }
            DedicatedResetHost::CalculationPadChild(kind) => Some(DedicatedResetOwner {
                geometry: self.pad_child_reset_owner(kind, cx)?,
                macro_parent: None,
                calculation_pad: None, preview: None, gesture_child: None,
            }),
            DedicatedResetHost::FilePreview => {
                let receipt = self.file_search.as_ref()?.read(cx).native_preview_reset_receipt(cx)?;
                Some(DedicatedResetOwner {
                    geometry: HostedResetOwner { mount: receipt.load().clone(), window: receipt.window, native: receipt.native },
                    calculation_pad: None,
                    preview: Some(receipt),
                    gesture_child: None,
                    macro_parent: None,
                })
            }
            DedicatedResetHost::GestureBinding | DedicatedResetHost::GesturePicker => {
                let receipt = if matches!(kind, DedicatedResetHost::GestureBinding) {
                    self.gesture_editor.as_ref()?.read(cx).binding_reset_receipt(self, cx)?
                } else {
                    self.gesture_settings.as_ref()?.read(cx).picker_reset_receipt(self)?
                };
                Some(DedicatedResetOwner {
                    geometry: HostedResetOwner { mount: receipt.mount.clone(), window: receipt.window, native: receipt.native },
                    macro_parent: None,
                    calculation_pad: None, preview: None, gesture_child: Some(receipt),
                })
            }
        }
    }

    fn dedicated_reset_geometry_mut(&mut self, kind: DedicatedResetHost) -> Option<&mut ShellGeometry> {
        match kind {
            DedicatedResetHost::Settings => self.settings_host.native_host_mut()?.geometry.as_mut(),
            DedicatedResetHost::Xml => self.xml_popup.as_mut()?.geometry.as_mut(),
            DedicatedResetHost::CalculationPad => self.calculation_pad_native_host.get_mut()?.geometry.as_mut(),
            DedicatedResetHost::MacroChild(_) | DedicatedResetHost::CalculationPadChild(_) | DedicatedResetHost::FilePreview | DedicatedResetHost::GestureBinding | DedicatedResetHost::GesturePicker => None,
        }
    }

    fn with_dedicated_reset_geometry<R>(
        &mut self, kind: DedicatedResetHost, cx: &mut Context<Self>, f: impl FnOnce(&mut ShellGeometry) -> R,
    ) -> Option<R> {
        match kind {
            DedicatedResetHost::MacroChild(kind) => self.with_macro_geometry(kind, cx, |slot| slot.as_mut().map(|child| f(&mut child.shell))).flatten(),
            DedicatedResetHost::CalculationPadChild(kind) => self.with_pad_child_geometry(kind, cx, |geometry| geometry.as_mut().map(|child| f(&mut child.shell))).flatten(),
            DedicatedResetHost::FilePreview => {
                self.file_search.clone()?.update(cx, |view, _| view.with_preview_geometry(f))
            }
            DedicatedResetHost::GestureBinding => {
                self.gesture_editor.clone()?.update(cx, |view, cx| view.with_binding_reset_geometry(cx, f))
            }
            DedicatedResetHost::GesturePicker => {
                self.gesture_settings.clone()?.update(cx, |view, _| view.with_picker_reset_geometry(f))
            }
            _ => self.dedicated_reset_geometry_mut(kind).map(f),
        }
    }

    fn prepare_dedicated_native_reset(
        &mut self, kind: DedicatedResetHost, key: UtilityToolKey, revision: UtilitySizeRevision,
        owner: &DedicatedResetOwner, cx: &mut Context<Self>,
    ) -> Option<(CheckedNativeWindow, multi_launcher::utility_geometry_binding::NativeGeometrySuppression, (f32, f32), (f32, f32))> {
        let current = self.dedicated_reset_owner(kind, cx)?;
        if !owner.matches_current(&current) { return None; }
        let (client, minimum) = match kind {
            DedicatedResetHost::Settings => (
                self.settings_host.native_reset_host()?.factory_size(),
                (settings_host::MIN_WIDTH, settings_host::MIN_HEIGHT),
            ),
            DedicatedResetHost::Xml => (
                (xml_utility::DEFAULT_SIZE.width, xml_utility::DEFAULT_SIZE.height),
                (xml_utility::MIN_SIZE.width, xml_utility::MIN_SIZE.height),
            ),
            DedicatedResetHost::CalculationPad => (
                calculation_pad_host::NATIVE_DEFAULT_SIZE, calculation_pad_host::NATIVE_MINIMUM_SIZE,
            ),
            DedicatedResetHost::MacroChild(kind) => kind.sizes(),
            DedicatedResetHost::CalculationPadChild(kind) => {
                let (client, minimum) = kind.native_sizes();
                ((client.width, client.height), (minimum.width, minimum.height))
            }
            DedicatedResetHost::FilePreview => (
                super::file_search::PREVIEW_CLIENT_SIZE,
                (super::file_search::PREVIEW_MINIMUM.0 as f32, super::file_search::PREVIEW_MINIMUM.1 as f32),
            ),
            DedicatedResetHost::GestureBinding | DedicatedResetHost::GesturePicker => {
                let child = owner.gesture_child.as_ref()?;
                (child.client, child.minimum)
            }
        };
        let target = checked_geometry_target(owner.geometry.native)?;
        let geometry_current = self.with_dedicated_reset_geometry(kind, cx, |geometry| {
            geometry.key == key && geometry.native == owner.geometry.native
                && geometry.receipt.matches(&owner.geometry.mount) && geometry._binding.is_live()
                && geometry._binding.window_handle() == Some(target.hwnd)
        })?;
        if !geometry_current { return None; }
        if !owner.geometry.window.update(cx, |_, window, _| {
            checked_native_window(window).ok().flatten() == Some(owner.geometry.native)
        }).unwrap_or(false) { return None; }
        self.with_dedicated_reset_geometry(kind, cx, |geometry| {
            if geometry.pending_reset == Some(revision) { geometry.pending_reset = None; }
        })?;
        match kind {
            DedicatedResetHost::Settings => self.drain_settings_native_geometry(cx, false),
            DedicatedResetHost::Xml => self.drain_xml_native_geometry(cx, false),
            DedicatedResetHost::CalculationPad => self.drain_calculation_pad_native_geometry(cx, false),
            DedicatedResetHost::MacroChild(kind) => self.drain_macro_geometry(kind, cx, false),
            DedicatedResetHost::CalculationPadChild(kind) => self.drain_pad_child_geometry(kind, cx, false),
            DedicatedResetHost::FilePreview => self.drain_file_preview_geometry(cx, false),
            DedicatedResetHost::GestureBinding | DedicatedResetHost::GesturePicker => {
                self.drain_gesture_child_reset_geometry(kind, cx, false);
            }
        }
        let store = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let current = store.is_current_accepted_native_reset(key, revision);
        let sequence = store.native_reset_sequence(key, revision);
        drop(store);
        if !current { return None; }
        if let DedicatedResetHost::MacroChild(child) = kind && child.restore_only() {
            let last_resize = self.with_macro_geometry(child, cx, |slot| slot.as_ref().map(|g| g.last_resize))??;
            if !prompt_reset_current(last_resize, sequence) { return None; }
        }
        let suppression = self.with_dedicated_reset_geometry(kind, cx, |geometry| geometry.prepare_reset(revision))??;
        Some((target, suppression, client, minimum))
    }

    pub(super) fn schedule_dedicated_native_reset(
        &mut self, kind: DedicatedResetHost, revision: UtilitySizeRevision, cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse(kind.key()) else { return; };
        let Some(owner) = self.dedicated_reset_owner(kind, cx) else { return; };
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let prepared = root.update(cx, |root, cx| {
                root.prepare_dedicated_native_reset(kind, key, revision, &owner, cx)
            }).ok().flatten();
            let Some((target, suppression, client, minimum)) = prepared else { return; };
            // Native placement may synchronously dispatch into GPUI.
            let result = multi_launcher::utility_geometry_binding::reset_native_window_client_size(
                target, client, minimum, 1.0,
            );
            drop(suppression);
            let _ = root.update(cx, |root, cx| {
                if root.dedicated_reset_owner(kind, cx).is_none_or(|current| !owner.matches_current(&current)) { return; }
                if let Err(error) = result {
                    match kind {
                        DedicatedResetHost::Settings => {
                            root.settings_editor.status = Some(format!("Could not reset Settings window size: {error}"));
                            cx.notify();
                        }
                        DedicatedResetHost::Xml => root.set_xml_size_error(
                            Some(format!("Could not reset XML Toolkit window size: {error}")), cx,
                        ),
                        DedicatedResetHost::CalculationPad => {
                            if let Some(view) = root.calculation_pad_view.clone() {
                                view.update(cx, |view, cx| view.report_host_message(
                                    format!("Could not reset Calculation Pad window size: {error}"), cx,
                                ));
                            }
                        }
                        DedicatedResetHost::MacroChild(kind) => {
                            tracing::warn!(%error, utility = kind.key(), "could not reset Macro child window size");
                        }
                        DedicatedResetHost::CalculationPadChild(kind) => {
                            tracing::warn!(%error, utility = kind.key(), "could not reset Calculation Pad child window size");
                        }
                        DedicatedResetHost::FilePreview => {
                            if let Some(view) = root.file_search.clone() {
                                view.update(cx, |view, cx| view.set_preview_geometry_error(
                                    Some(format!("Could not reset File Preview window size: {error}")), cx,
                                ));
                            }
                        }
                        DedicatedResetHost::GestureBinding | DedicatedResetHost::GesturePicker => {
                            tracing::warn!(%error, "could not reset Gesture child window size");
                        }
                    }
                }
            });
        }).detach();
    }

    fn hosted_reset_owner<T: HostedUtility>(&self, key: UtilityToolKey, cx: &App) -> Option<HostedResetOwner> {
        if self.restart_admission.is_fenced() { return None; }
        let view = T::workspace(self)?;
        let view = view.read(cx);
        let popup = T::popup(self)?;
        let mount = view.receipt();
        if !view.open() || !view.popout() || view.rehosting() || view.fenced()
            || view.tool_key() != key.as_str() || !mount.is_current()
            || !view.mounted(popup.window.window_id(), true)
        { return None; }
        Some(HostedResetOwner { mount, window: popup.window, native: popup.native? })
    }

    fn hosted_reset_owner_current<T: HostedUtility>(
        &self, key: UtilityToolKey, owner: &HostedResetOwner, cx: &App,
    ) -> bool {
        owner.mount.is_current() && self.hosted_reset_owner::<T>(key, cx).is_some_and(|current| {
            owner.mount.matches(&current.mount)
                && owner.window.window_id() == current.window.window_id()
                && owner.native == current.native
        })
    }

    fn prepare_hosted_utility_reset<T: HostedUtility>(
        &mut self, key: UtilityToolKey, revision: UtilitySizeRevision,
        owner: &HostedResetOwner, cx: &mut Context<Self>,
    ) -> Option<(CheckedNativeWindow, multi_launcher::utility_geometry_binding::NativeGeometrySuppression)> {
        if !self.hosted_reset_owner_current::<T>(key, owner, cx) { return None; }
        let popup = T::popup(self)?;
        let geometry = popup.geometry.as_ref()?;
        let target = checked_geometry_target(owner.native)?;
        if geometry.key != key || !geometry.receipt.matches(&owner.mount)
            || !geometry._binding.is_live()
            || geometry._binding.window_handle() != Some(target.hwnd)
        { return None; }
        if !owner.window.update(cx, |_, window, _| {
            checked_native_window(window).ok().flatten() == Some(owner.native)
        }).unwrap_or(false) { return None; }

        let geometry = T::popup_mut(self).as_mut()?.geometry.as_mut()?;
        if geometry.pending_reset == Some(revision) { geometry.pending_reset = None; }
        // Consume completed gestures before testing size provenance. A move
        // preserves the reset size, while a later resize supersedes it.
        self.drain_host_geometry::<T>(cx, false);
        let store = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let current = store.is_current_accepted_native_reset(key, revision);
        drop(store);
        if !current { return None; }
        let geometry = T::popup_mut(self).as_mut()?.geometry.as_mut()?;
        // Keep the exact observer installed, with publication suppressed only
        // while the native placement is in progress.
        Some((target, geometry.prepare_reset(revision)?))
    }

    fn schedule_hosted_utility_reset<T: HostedUtility>(
        &mut self, key: UtilityToolKey, revision: UtilitySizeRevision, cx: &mut Context<Self>,
    ) {
        let Some(owner) = self.hosted_reset_owner::<T>(key, cx) else { return; };
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let target = root.update(cx, |root, cx| {
                root.prepare_hosted_utility_reset::<T>(key, revision, &owner, cx)
            }).ok().flatten();
            let Some((target, suppression)) = target else { return; };
            // SetWindowPos can synchronously dispatch back into GPUI. Keep it
            // outside every App, Window, and entity borrow on this UI thread.
            let result = multi_launcher::utility_geometry_binding::reset_native_window_client_size(
                target, T::INITIAL, T::MINIMUM, 1.0,
            );
            drop(suppression);
            let _ = root.update(cx, |root, cx| {
                if !root.hosted_reset_owner_current::<T>(key, &owner, cx) { return; }
                if let Err(error) = result {
                    T::size_error(root, Some(format!("Could not reset {} window size: {error}", T::TITLE)), cx);
                }
            });
        }).detach();
    }

    fn reattach_clipboard_geometry(&mut self, cx: &mut Context<Self>) { self.reattach_host_geometry::<super::clipboard_history::ClipboardHistory>(cx); }
    fn reattach_json_geometry(&mut self, cx: &mut Context<Self>) {
        self.reattach_host_geometry::<JsonWorkspace>(cx);
    }
    pub(super) fn reattach_markdown_studio_geometry(&mut self, cx: &mut Context<Self>) {
        self.reattach_host_geometry::<Studio>(cx);
    }
    pub(super) fn reattach_diagram_studio_geometry(&mut self, cx: &mut Context<Self>) {
        self.reattach_host_geometry::<DiagramStudio>(cx);
        self.reattach_host_geometry::<super::diagram_studio::Viewer>(cx);
    }
    fn reattach_regex_geometry(&mut self, cx: &mut Context<Self>) {
        self.reattach_host_geometry::<super::regex_tester::RegexWorkspace>(cx);
    }
    pub(super) fn reattach_host_geometry<T: HostedUtility>(&mut self, cx: &mut Context<Self>) {
        let Some(view) = T::workspace(self) else {
            return;
        };
        let Some(popup) = T::popup(self) else {
            return;
        };
        let Some(native) = popup.native else {
            return;
        };
        let workspace = view.read(cx);
        let receipt = workspace.receipt();
        if !shell_geometry_mount_is_current(
            workspace.mounted(popup.window.window_id(), true),
            &receipt,
        ) {
            return;
        }
        let Ok(key) = UtilityToolKey::parse(workspace.tool_key()) else {
            return;
        };
        match ShellGeometry::attach(
            native,
            key,
            receipt,
            self.hash_geometry_sequence.clone(),
            self.hash_wake_signal.clone(),
        ) {
            Ok(binding) => {
                if let Some(popup) = T::popup_mut(self).as_mut() {
                    popup.geometry = Some(binding);
                }
            }
            Err(error) => T::size_error(
                self,
                Some(format!(
                    "Could not observe {} window geometry: {error}",
                    T::TITLE
                )),
                cx,
            ),
        }
    }
    pub(super) fn drain_clipboard_native_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<super::clipboard_history::ClipboardHistory>(cx, detach); }
    pub(super) fn drain_json_native_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<JsonWorkspace>(cx, detach);
    }
    pub(super) fn drain_regex_native_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<super::regex_tester::RegexWorkspace>(cx, detach);
    }
    pub(super) fn drain_host_geometry<T: HostedUtility>(&mut self, cx: &mut Context<Self>, detach: bool) {
        let Some(popup) = T::popup_mut(self).as_mut() else {
            return;
        };
        // Native close holds the presenter's update lease. The binding owns
        // the exact key for this mount, including dynamic child dialogs.
        let Some(geometry) = popup.geometry.as_mut() else { return; };
        let key = geometry.key;
        let receipt = geometry.receipt.clone();
        let sample = geometry.take();
        let pending_reset = if detach { None } else { geometry.take_ready_reset() };
        if detach {
            drop(popup.geometry.take());
        }
        if let Some((sample, factory)) = sample {
            let mut store = self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let factory = if store.native_reset_size_is_current(key) {
                // A move can finish before the accepted reset reaches the HWND.
                // Record the reset's logical client size with the new position.
                T::popup(self).and_then(|popup| popup.native)
                    .and_then(|native| reset_factory_outer_size(native, T::INITIAL))
            } else {
                store.effective_native_geometry(key).is_none().then_some(factory).flatten()
            };
            let result = store.observe_native_geometry(key, sample, factory);
            drop(store);
            match result {
                Ok(Some(_)) => self.start_utility_size_ack_poll(cx),
                Err(error) => {
                    let message = format!("Could not save {} window geometry: {error}", T::TITLE);
                    tracing::warn!(%message);
                    if let Some(view) = T::workspace(self) {
                        let view = view.downgrade();
                        cx.spawn(async move |_, cx| {
                            let _ = view.update(cx, |view, cx| {
                                if receipt.is_current() && view.open() {
                                    view.set_geometry_error(Some(message));
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                }
                _ => {}
            }
        }
        // A native end notification also arrives for an unchanged gesture.
        // Taking the request here prevents repeated wakes from scheduling it twice.
        if let Some(revision) = pending_reset {
            self.schedule_hosted_utility_reset::<T>(key, revision, cx);
        }
    }
    pub(super) fn set_clipboard_size_error(&mut self, message: Option<String>, cx: &mut Context<Self>) { if let Some(view) = self.clipboard_history.clone() { view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); }); } }
    pub(super) fn set_clipboard_modify_size_error(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        if let Some(view) = self.clipboard_modify_view.clone() {
            view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); });
        }
    }
    pub(super) fn set_file_search_size_error(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        if let Some(view) = self.file_search.clone() { view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); }); }
    }
    pub(super) fn set_regex_size_error(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        if let Some(view) = self.regex_view.clone() {
            view.update(cx, |view, cx| {
                view.geometry_error = message;
                cx.notify();
            });
        }
    }
    pub(super) fn set_json_size_error(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        if let Some(view) = self.json_view.clone() {
            view.update(cx, |view, cx| {
                view.geometry_error = message;
                cx.notify();
            });
        }
    }
    pub(super) fn report_presentation_failures(
        &mut self,
        failures: Vec<(UtilityToolKey, String)>,
        cx: &mut Context<Self>,
    ) {
        for (key, error) in failures {
            if key == self.hash_tool_key {
                self.hash_presentation_error = Some(error.clone());
                *self
                    .hash_presentation_feedback
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(error);
                self.notify_hash_mount(cx);
            } else if UtilityToolKey::parse("json-utility").ok() == Some(key) {
                if let Some(view) = self.json_view.clone() {
                    view.update(cx, |view, cx| {
                        view.presentation_error = Some(error);
                        cx.notify();
                    });
                }
            } else if UtilityToolKey::parse("clipboard-history").ok() == Some(key) {
                if let Some(view) = self.clipboard_history.clone() { view.update(cx, |view, cx| { view.presentation_error = Some(error); cx.notify(); }); }
            } else if UtilityToolKey::parse("clipboard-modify").ok() == Some(key) {
                if let Some(view) = self.clipboard_modify_view.clone() {
                    view.update(cx, |view, cx| { view.presentation_error = Some(error); cx.notify(); });
                }
            } else if UtilityToolKey::parse("snippets").ok() == Some(key) {
                if let Some(view) = self.snippets_view.clone() {
                    view.update(cx, |view, cx| { view.presentation_error = Some(error); cx.notify(); });
                }
            } else if UtilityToolKey::parse("file-preview").ok() == Some(key) {
                if let Some(view) = self.file_search.clone() { view.update(cx, |view, cx| view.report_preview_presentation_error(error, cx)); }
            } else if UtilityToolKey::parse("file-operations-center").ok() == Some(key) {
                #[cfg(windows)]
                file_operations_center::FileOperationsCenterView::size_error(self, Some(error), cx);
            } else if UtilityToolKey::parse("file-lock").ok() == Some(key) {
                if let Some(view) = self.file_lock_view.clone() { view.update(cx, |view, cx| { view.presentation_error = Some(error); cx.notify(); }); }
            } else if UtilityToolKey::parse("duplicate-finder").ok() == Some(key) {
                if let Some(view) = self.duplicate_finder_view.clone() { view.update(cx, |view, cx| { view.presentation_error = Some(error); cx.notify(); }); }
            } else if UtilityToolKey::parse("zip-extractor").ok() == Some(key) {
                #[cfg(windows)]
                if let Some(view) = self.zip_extractor_view.clone() { view.update(cx, |view, cx| { view.presentation_error = Some(error); cx.notify(); }); }
            } else if UtilityToolKey::parse("explorer-tabs").ok() == Some(key) {
                if let Some(view) = self.explorer_tabs_view.clone() { view.update(cx, |view, cx| { HostedUtility::set_error(view, Some(error)); cx.notify(); }); }
            } else if UtilityToolKey::parse("folder-size").ok() == Some(key) {
                if let Some(view) = self.folder_size_view.clone() { view.update(cx, |view, cx| { view.presentation_error = Some(error); cx.notify(); }); }
            } else if UtilityToolKey::parse("file-search").ok() == Some(key) {
                if let Some(view) = self.file_search.clone() { view.update(cx, |view, cx| { view.presentation_error = Some(error); cx.notify(); }); }
            } else if UtilityToolKey::parse("regex-tester").ok() == Some(key) {
                if let Some(view) = self.regex_view.clone() {
                    view.update(cx, |view, cx| {
                        view.presentation_error = Some(error);
                        cx.notify();
                    });
                }
            } else if UtilityToolKey::parse("xml-toolkit").ok() == Some(key) {
                if let Some(view) = self.xml_view.clone() {
                    view.update(cx, |view, cx| {
                        view.feedback = Some(error);
                        cx.notify();
                    });
                }
            }
        }
    }
    fn remember_json_presentation(
        &mut self,
        presentation: RememberedPresentation,
        cx: &mut Context<Self>,
    ) {
        self.remember_host_presentation("json-utility", presentation, cx);
    }
    pub(super) fn remember_host_presentation(
        &mut self,
        tool_key: &str,
        presentation: RememberedPresentation,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse(tool_key) else {
            return;
        };
        let store = self.utility_presentations.clone();
        let update = store.remember(key, presentation);
        if update == UtilityPresentationUpdate::Unchanged {
            return;
        }
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                let failures = store.poll();
                if !failures.is_empty() {
                    let _ = root.update(cx, |root, cx| {
                        root.report_presentation_failures(failures, cx)
                    });
                }
                if !store.has_pending() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
        .detach();
    }
    pub(super) fn start_note_templates_rehost(&mut self, popout: bool, gesture: hash_dock::Gesture, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<note_templates::Templates>(popout, Some(gesture), source, None, None, cx);
    }
    pub(super) fn start_note_templates_cold_rehost(&mut self, source: utility_mount::MountReceipt, origin: ColdUtilityOrigin, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<note_templates::Templates>(true, None, source, None, Some(origin), cx);
    }
    pub(super) fn reveal_note_templates_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_hosted_popup::<note_templates::Templates>(window, cx);
    }
    pub(super) fn drain_note_templates_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<note_templates::Templates>(cx, detach);
    }
    pub(super) fn reattach_note_templates_geometry(&mut self, cx: &mut Context<Self>) {
        self.reattach_host_geometry::<note_templates::Templates>(cx);
    }

    pub(super) fn start_unused_assets_rehost(&mut self, popout: bool, gesture: hash_dock::Gesture, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<unused_note_assets::UnusedAssets>(popout, Some(gesture), source, None, None, cx);
    }
    pub(super) fn start_unused_assets_cold_rehost(&mut self, source: utility_mount::MountReceipt, origin: ColdUtilityOrigin, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<unused_note_assets::UnusedAssets>(true, None, source, None, Some(origin), cx);
    }
    pub(super) fn reveal_unused_assets_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_hosted_popup::<unused_note_assets::UnusedAssets>(window, cx);
    }
    pub(super) fn drain_unused_assets_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<unused_note_assets::UnusedAssets>(cx, detach);
    }
    pub(super) fn reattach_unused_assets_geometry(&mut self, cx: &mut Context<Self>) {
        self.reattach_host_geometry::<unused_note_assets::UnusedAssets>(cx);
    }

    pub(super) fn drain_todo_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<todo_view::TodoView>(cx, detach); }
    pub(super) fn start_todo_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cold_origin: Option<ColdUtilityOrigin>, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<todo_view::TodoView>(popout, gesture, source, None, cold_origin, cx);
    }

    pub(super) fn reveal_todo_popup_checked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        origin_current: impl Fn(&RootWindow, &App) -> bool + 'static,
        apply: impl FnOnce(&mut todo_view::TodoView, &mut Window, &mut Context<todo_view::TodoView>)
            + 'static,
    ) -> bool {
        self.reveal_hosted_popup_if::<todo_view::TodoView>(window, cx, origin_current, apply)
    }
    #[cfg(windows)]
    pub(super) fn drain_operations_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<file_operations_center::FileOperationsCenterView>(cx, detach);
    }
    #[cfg(windows)]
    pub(super) fn reveal_operations_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_hosted_popup::<file_operations_center::FileOperationsCenterView>(window, cx);
    }
    #[cfg(windows)]
    pub(super) fn start_operations_rehost(&mut self, popout: bool, gesture: hash_dock::Gesture, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        let Some(view) = self.file_operations_center_view.clone() else { return; };
        if !source.is_current() || !source.matches(&view.read(cx).receipt) { return; }
        let host = if popout { self.root_window } else { self.file_operations_popup.as_ref().map(|p| p.window) };
        let authorized = self.action_sheet.is_none() && self.context_favorite_popup.is_none()
            && host.is_some_and(|host| host.update(cx, |_, window, app| {
                let dialog = window.has_active_dialog(app);
                let state = view.read(app);
                state.mounted(host.window_id(), !popout)
                    && state.transfer_unblocked(window.has_active_prompt(), dialog)
                    && checked_active_dialog_owner(window).ok().flatten() == Some(gesture.source)
                    && current_foreground_identity() == Some(gesture.source.identity)
            }).unwrap_or(false));
        if !authorized {
            view.update(cx, |view, cx| { view.set_rehosting(false); cx.notify(); });
            cx.notify();
            return;
        }
        self.start_hosted_rehost::<file_operations_center::FileOperationsCenterView>(popout, Some(gesture), source, None, None, cx);
    }
    #[cfg(windows)]
    pub(super) fn start_operations_popup(&mut self, source: utility_mount::MountReceipt, origin: file_search_handoff::FileSearchOrigin, permit: EffectPermit, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<file_operations_center::FileOperationsCenterView>(true, None, source, Some((InheritedOrigin::FileSearch(origin), permit)), None, cx);
    }
    #[cfg(windows)]
    pub(super) fn activate_operations_popup(&mut self, origin: file_search_handoff::FileSearchOrigin, permit: EffectPermit, cx: &mut Context<Self>) {
        self.activate_inherited_popup::<file_operations_center::FileOperationsCenterView>(InheritedOrigin::FileSearch(origin), permit, cx);
    }
    pub(super) fn drain_file_lock_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<super::file_lock::FileLockView>(cx, detach); }
    pub(super) fn start_file_lock_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) { self.start_hosted_rehost::<super::file_lock::FileLockView>(popout, gesture, source, None, None, cx); }
    pub(super) fn start_file_lock_cold_rehost(&mut self, source: utility_mount::MountReceipt, origin: ColdUtilityOrigin, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::file_lock::FileLockView>(true, None, source, None, Some(origin), cx);
    }

    pub(super) fn reveal_file_lock_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_hosted_popup::<file_lock::FileLockView>(window, cx);
    }

    pub(super) fn reveal_duplicate_finder_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_hosted_popup::<duplicate_finder::DuplicateFinderView>(window, cx);
    }
    #[cfg(windows)]
    pub(super) fn reveal_zip_extractor_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_hosted_popup::<zip_extractor::ZipExtractorView>(window, cx);
    }

    #[cfg(windows)]
    pub(super) fn handoff_to_zip_extractor_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        origin_current: impl Fn(&RootWindow, &App) -> bool + 'static,
        apply: impl FnOnce(&mut zip_extractor::ZipExtractorView, &mut Window, &mut Context<zip_extractor::ZipExtractorView>) + 'static,
    ) -> bool {
        self.reveal_hosted_popup_if::<zip_extractor::ZipExtractorView>(window, cx, origin_current, apply)
    }

    fn utility_reveal_origin_current(&self, focus: &FocusHandle, host: AnyWindowHandle, require_active: bool,
        strict_gesture: bool, cx: &mut Context<Self>) -> bool {
        if self.root_window.is_none_or(|window| window.window_id() != host.window_id()) || self.restart_admission.is_fenced() { return false; }
        host.update(cx, |_, window, app| (!require_active || window.is_window_active()) && !window.has_active_dialog(app)
            && reveal_source_window_current(strict_gesture, window.has_active_prompt(),
                self.root_menu_or_dialog_open(&window.context_stack()),
                !strict_gesture || self.native_window.is_some_and(|native| checked_native_window(window).ok().flatten() == Some(native)))
            && window.focused(app).as_ref() == Some(focus)
            && self.external_owner_is_current(Some(focus), window, app)).unwrap_or(false)
    }
    pub(super) fn raised_file_origin(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<ColdUtilityOrigin> {
        let native = self.native_window?;
        let focus = window.focused(cx)?;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        (window.is_window_active() && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && json_utility::native_host_current(&self.root_visibility, revision, Some(native), false)
            && self.external_owner_is_current(Some(&focus), window, cx)
            && checked_native_window(window).ok().flatten() == Some(native)
            && current_foreground_identity() == Some(native.identity))
            .then(|| ColdUtilityOrigin { host: window.window_handle(), native, focus, revision })
    }

    pub(super) fn cold_utility_origin_current<T: HostedUtility>(&self, origin: &ColdUtilityOrigin, cx: &mut Context<Self>) -> bool {
        self.native_window == Some(origin.native)
            && current_foreground_identity() == Some(origin.native.identity)
            && json_utility::native_host_current(&self.root_visibility, origin.revision, Some(origin.native), false)
            && self.utility_reveal_origin_current(&origin.focus, origin.host, true, strict_file_origin(T::KIND), cx)
    }
    fn cold_utility_origin_retained(&self, origin: &ColdUtilityOrigin, strict_gesture: bool, cx: &mut Context<Self>) -> bool {
        self.native_window == Some(origin.native)
            && json_utility::native_host_current(&self.root_visibility, origin.revision, Some(origin.native), false)
            && self.utility_reveal_origin_current(&origin.focus, origin.host, false, strict_gesture, cx)
    }
    pub(super) fn clipboard_history_source_retained(&self, origin: &ColdUtilityOrigin, cx: &mut Context<Self>) -> bool {
        self.cold_utility_origin_retained(origin, true, cx)
    }
    pub(super) fn json_source_retained(&self, origin: &ColdUtilityOrigin, cx: &mut Context<Self>) -> bool {
        self.cold_utility_origin_retained(origin, true, cx)
    }
    pub(super) fn diff_source_retained(&self, origin: &ColdUtilityOrigin, cx: &mut Context<Self>) -> bool {
        self.cold_utility_origin_retained(origin, true, cx)
    }
    pub(super) fn regex_source_retained(&self, origin: &ColdUtilityOrigin, cx: &mut Context<Self>) -> bool {
        self.cold_utility_origin_retained(origin, true, cx)
    }
    pub(super) fn markdown_source_retained(&self, origin: &ColdUtilityOrigin, cx: &mut Context<Self>) -> bool {
        self.cold_utility_origin_retained(origin, true, cx)
    }
    pub(super) fn date_studio_source_retained(&self, origin: &ColdUtilityOrigin, cx: &mut Context<Self>) -> bool {
        self.cold_utility_origin_retained(origin, true, cx)
    }
    pub(super) fn diagram_studio_source_retained(&self, origin: &ColdUtilityOrigin, cx: &mut Context<Self>) -> bool {
        self.cold_utility_origin_retained(origin, true, cx)
    }
    pub(super) fn mouse_settings_source_retained(&self, origin: &ColdUtilityOrigin, cx: &mut Context<Self>) -> bool {
        self.cold_utility_origin_retained(origin, true, cx)
    }
    pub(super) fn reveal_hosted_popup<T: HostedUtility>(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_hosted_popup_if::<T>(window, cx, |_, _| true, |view, window, cx| view.focus(window, cx));
    }

    pub(super) fn reveal_hosted_popup_if<T: HostedUtility>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        origin_current: impl Fn(&RootWindow, &App) -> bool + 'static,
        apply: impl FnOnce(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> bool {
        self.reveal_hosted_popup_if_with_source::<T>(window, cx, false, origin_current, apply)
    }

    pub(super) fn reveal_hosted_popup_if_with_source<T: HostedUtility>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        strict_gesture: bool,
        origin_current: impl Fn(&RootWindow, &App) -> bool + 'static,
        apply: impl FnOnce(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> bool {
        self.reveal_hosted_popup_if_with_guard::<T>(window, cx, strict_gesture, None, origin_current, apply)
    }

    pub(super) fn reveal_hosted_popup_if_with_guard<T: HostedUtility>(
        &mut self, window: &mut Window, cx: &mut Context<Self>, strict_gesture: bool,
        effect_guard: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
        origin_current: impl Fn(&RootWindow, &App) -> bool + 'static,
        apply: impl FnOnce(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> bool {
        let (Some(popup), Some(view), Some(source)) = (T::popup(self), T::workspace(self), self.native_window) else { return false; };
        let Some(native) = popup.native else { return false; };
        let generator = matches!(T::KIND, utility_mount::UtilityKind::QrGenerator | utility_mount::UtilityKind::PasswordGenerator);
        if view.read(cx).rehosting() || !view.read(cx).mounted(popup.window.window_id(), true)
            || !(checked_hash_popup_visible(native)
                || (generator && checked_hash_popup_state(native) == Some((true, true))))
            || current_foreground_identity() != Some(source.identity) { return false; }
        let Some(permit) = self.restart_admission.admit() else { return false; };
        let Some(focus) = window.focused(cx) else { return false; }; let origin_host = window.window_handle();
        let host = popup.window; let mount = view.read(cx).receipt();
        let worker_mount = mount.clone(); let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire); let admission = self.restart_admission.clone();
        let root = cx.entity().downgrade(); let guard = Arc::new(AtomicU64::new(1));
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let current = root.update(cx, |root, cx| {
                origin_current(root, cx) && root.utility_reveal_origin_current(&focus, origin_host, true, strict_gesture, cx)
            }).unwrap_or(false);
            if !current || current_foreground_identity() != Some(source.identity) { return; }
            if generator && (!worker_mount.is_current() || admission.is_fenced()
                || !json_utility::native_host_current(&visibility, revision, Some(source), false)
                || !effect_guard.as_ref().is_none_or(|current| current())
                || !restore_direct_hash_popup(false, checked_hash_popup_state(native), ||
                    set_native_window_visible(native, true).is_ok())
                || !checked_hash_popup_visible(native))
            {
                return;
            }
            let accepted = activate_for_secondary_window_if(&guard, 1, native, Some(source.identity), &||
                worker_mount.is_current() && !admission.is_fenced() && json_utility::native_host_current(&visibility, revision, Some(source), false)
                    && effect_guard.as_ref().is_none_or(|current| current()));
            if !accepted || !checked_hash_popup_visible(native) || current_foreground_identity() != Some(native.identity)
                || !mount.is_current() || !json_utility::native_host_current(&visibility, revision, Some(source), false) { return; }
            let current = root.update(cx, |root, cx| T::popup(root).is_some_and(|popup| popup.window.window_id() == host.window_id() && popup.native == Some(native))
                && T::workspace(root).as_ref().is_some_and(|v| v.entity_id() == view.entity_id()) && !root.restart_admission.is_fenced()
                && view.read(cx).mounted(host.window_id(), true) && origin_current(root, cx)
                && root.utility_reveal_origin_current(&focus, origin_host, false, strict_gesture, cx)).unwrap_or(false);
            if current { let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if mount.is_current() && view.mounted(window.window_handle().window_id(), true)
                    && current_foreground_identity() == Some(native.identity) && !window.has_active_dialog(cx) { apply(view, window, cx); cx.notify(); }
            }); }
        }).detach();
        true
    }

    pub(super) fn drain_duplicate_finder_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<super::duplicate_finder::DuplicateFinderView>(cx, detach); }
    #[cfg(windows)]
    pub(super) fn drain_zip_extractor_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<super::zip_extractor::ZipExtractorView>(cx, detach); }
    pub(super) fn start_duplicate_finder_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) { self.start_hosted_rehost::<super::duplicate_finder::DuplicateFinderView>(popout, gesture, source, None, None, cx); }
    #[cfg(windows)]
    pub(super) fn start_zip_extractor_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) { self.start_hosted_rehost::<super::zip_extractor::ZipExtractorView>(popout, gesture, source, None, None, cx); }
    pub(super) fn start_duplicate_finder_cold_rehost(&mut self, source: utility_mount::MountReceipt, origin: ColdUtilityOrigin, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::duplicate_finder::DuplicateFinderView>(true, None, source, None, Some(origin), cx);
    }
    #[cfg(windows)]
    pub(super) fn start_zip_extractor_cold_rehost(&mut self, source: utility_mount::MountReceipt, origin: ColdUtilityOrigin, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::zip_extractor::ZipExtractorView>(true, None, source, None, Some(origin), cx);
    }
    pub(super) fn drain_folder_size_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<super::folder_size::FolderSizeView>(cx, detach); }
    pub(super) fn start_folder_size_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) { self.start_hosted_rehost::<super::folder_size::FolderSizeView>(popout, gesture, source, None, None, cx); }
    pub(super) fn start_inherited_folder_size_rehost(&mut self, source: utility_mount::MountReceipt, origin: InheritedOrigin, permit: EffectPermit, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::folder_size::FolderSizeView>(true, None, source, Some((origin, permit)), None, cx);
    }
    pub(super) fn start_inherited_file_lock_rehost(&mut self, source: utility_mount::MountReceipt, origin: super::file_search_handoff::FileSearchOrigin, permit: EffectPermit, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::file_lock::FileLockView>(true, None, source, Some((InheritedOrigin::FileSearch(origin), permit)), None, cx);
    }
    pub(super) fn activate_inherited_folder_size_popup(&mut self, origin: InheritedOrigin, permit: EffectPermit, cx: &mut Context<Self>) {
        self.activate_inherited_popup::<super::folder_size::FolderSizeView>(origin, permit, cx);
    }
    pub(super) fn activate_inherited_file_lock_popup(&mut self, origin: super::file_search_handoff::FileSearchOrigin, permit: EffectPermit, cx: &mut Context<Self>) {
        self.activate_inherited_popup::<super::file_lock::FileLockView>(InheritedOrigin::FileSearch(origin), permit, cx);
    }
    fn inherited_popup_target_current<T: HostedUtility>(&self, workspace: &Entity<T>, mount: &utility_mount::MountReceipt,
        host: AnyWindowHandle, native: NativeWindow, cx: &mut Context<Self>) -> bool {
        let installed = !self.restart_admission.is_fenced()
            && T::workspace(self).as_ref().is_some_and(|view| view.entity_id() == workspace.entity_id())
            && T::popup(self).is_some_and(|popup| popup.window.window_id() == host.window_id() && popup.native == Some(native))
            && workspace.read(cx).rehosting() && workspace.read(cx).mounted(host.window_id(), true)
            && workspace.read(cx).receipt().matches(mount);
        if !inherited_popup_target_allowed(mount.is_current(), installed, checked_hash_popup_visible(native), true) { return false; }
        let modal_clear = host.update(cx, |_, window, app| {
            let contexts = window.context_stack();
            !window.has_active_dialog(app)
                && !window.has_active_prompt()
                && !context_stack_has_primary(&contexts, "PopupMenu")
                && !context_stack_has_primary(&contexts, "Dialog")
                && !context_stack_has_primary(&contexts, "AlertDialog")
                && checked_native_window(window).ok().flatten() == Some(native)
        }).unwrap_or(false);
        inherited_popup_target_allowed(mount.is_current(), installed, checked_hash_popup_visible(native), modal_clear)
    }
    fn activate_inherited_popup<T: HostedUtility>(&mut self, origin: InheritedOrigin,
        permit: EffectPermit, cx: &mut Context<Self>) {
        let (Some(workspace), Some(popup)) = (T::workspace(self), T::popup(self)) else { return; };
        let Some(native) = popup.native else { return; };
        let host = popup.window; let mount = workspace.read(cx).receipt();
        workspace.update(cx, |view, cx| { view.set_rehosting(true, cx); cx.notify(); });
        let root = cx.entity().downgrade(); let worker_mount = mount.clone();
        let (source_mount, source_native, source_popup, source_revision) = origin.source();
        let source_mount = source_mount.clone();
        let visibility = self.root_visibility.clone(); let admission = self.restart_admission.clone();
        let guard = Arc::new(AtomicU64::new(1));
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let current = root.update(cx, |root, cx| origin.current(root, source_native.identity, cx)
                && root.inherited_popup_target_current::<T>(&workspace, &mount, host, native, cx)).unwrap_or(false);
            let accepted = current && activate_for_secondary_window_if(&guard, 1, native, Some(source_native.identity), &||
                worker_mount.is_current() && source_mount.is_current() && !admission.is_fenced()
                    && checked_hash_popup_visible(native) && native_window_is_valid(source_native)
                    && (source_popup || json_utility::native_host_current(&visibility, source_revision, Some(source_native), false)));
            let committed = root.update(cx, |root, cx| {
                if !accepted || current_foreground_identity() != Some(native.identity)
                    || !origin.current(root, native.identity, cx)
                    || !root.inherited_popup_target_current::<T>(&workspace, &mount, host, native, cx) { return false; }
                if !origin.commit(root, workspace.entity_id(), host.window_id(), cx) { return false; }
                workspace.update(cx, |view, cx| { view.set_rehosting(false, cx); cx.notify(); });
                if source_popup { T::remember(root, RememberedPresentation::Popout, cx); }
                true
            }).unwrap_or(false);
            if committed {
                let _ = update_kit_window_content(host, &workspace, cx, |view, window, cx| {
                    if mount.is_current() && view.mounted(window.window_handle().window_id(), true)
                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                        && current_foreground_identity() == Some(native.identity) { view.focus(window, cx); }
                });
            } else { let _ = root.update(cx, |root, cx| {
                workspace.update(cx, |view, cx| { if mount.is_current() && view.receipt().matches(&mount) { view.set_rehosting(false, cx); cx.notify(); } });
                origin.report(root, "The window could not be activated.", cx);
            }); }
        }).detach();
    }
    pub(super) fn drain_mkmacro_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<super::mkmacro::Manager>(cx, detach); }
    pub(super) fn drain_mkmacro_child_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        for kind in MacroChildKind::ALL {
            self.drain_macro_geometry(kind, cx, detach);
        }
        self.drain_host_geometry::<super::mkmacro::children::NativeChild<false>>(cx, detach);
        self.drain_host_geometry::<super::mkmacro::children::NativeChild<true>>(cx, detach);
    }
    pub(super) fn drain_mkmacro_action_geometry<const EDITOR: bool>(
        &mut self, mount: &utility_mount::MountReceipt, id: WindowId, native: NativeWindow, cx: &mut Context<Self>,
    ) where super::mkmacro::children::NativeChild<EDITOR>: HostedUtility {
        use super::mkmacro::children::NativeChild;
        let Ok(key) = UtilityToolKey::parse(NativeChild::<EDITOR>::TOOL) else { return; };
        let Some(owner) = self.hosted_reset_owner::<NativeChild<EDITOR>>(key, cx) else { return; };
        if reset_shell_is_current(mount, &owner.mount, id, owner.window.window_id(), native, owner.native) {
            self.drain_host_geometry::<NativeChild<EDITOR>>(cx, false);
        }
    }
    pub(super) fn drain_mkmacro_recording_review_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<super::mkmacro::recording_review::Pane>(cx, detach);
    }
    pub(super) fn start_mkmacro_recording_review_host_rehost(
        &mut self,
        popout: bool,
        source: utility_mount::MountReceipt,
        gesture: hash_dock::Gesture,
        cx: &mut Context<Self>,
    ) {
        self.start_hosted_rehost::<super::mkmacro::recording_review::Pane>(popout, Some(gesture), source, None, None, cx);
    }
    pub(super) fn reveal_mkmacro_recording_review_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_hosted_popup::<super::mkmacro::recording_review::Pane>(window, cx);
    }
    pub(super) fn start_mkmacro_child_rehost(&mut self, key: floating_workspace::FloatingWindowKey, pane: Entity<super::mkmacro::children::Pane>, popout: bool, source: utility_mount::MountReceipt, gesture: hash_dock::Gesture, cx: &mut Context<Self>) {
        use super::mkmacro::{CATALOG_KEY, EDITOR_KEY, children::NativeChild};
        if !source.is_current() || !pane.read(cx).scope_current(cx)
            || !self.mkmacro_child(key, cx).is_some_and(|current| current.entity_id() == pane.entity_id()) {
            pane.update(cx, |pane, cx| pane.set_rehosting(false, cx));
            return;
        }
        macro_rules! start {
            ($lane:ident, $editor:literal) => {{
                let current = self.mkmacro_children.$lane.view.as_ref().is_some_and(|view| view.read(cx).pane.entity_id() == pane.entity_id());
                if !current {
                    if self.mkmacro_children.$lane.popup.is_some() || !self.mkmacro_children.$lane.retiring.is_empty() {
                        pane.update(cx, |pane, cx| {
                            pane.set_rehosting(false, cx);
                            pane.set_host_error(Some("The previous companion window is still closing.".into()), cx);
                        });
                        return;
                    }
                    let admission = self.restart_admission.clone();
                    self.mkmacro_children.$lane.view = Some(cx.new(|cx| NativeChild::<$editor>::new(pane.clone(), admission, cx)));
                } else if let Some(view) = &self.mkmacro_children.$lane.view {
                    view.update(cx, |view, _| view.rehosting = true);
                }
                self.start_hosted_rehost::<NativeChild<$editor>>(popout, Some(gesture), source, None, None, cx);
            }};
        }
        match key { CATALOG_KEY => start!(catalog, false), EDITOR_KEY => start!(editor, true), _ => {} }
    }
    pub(super) fn start_mkmacro_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::mkmacro::Manager>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn drain_hotkey_directory_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<super::hotkey_directory::DirectoryView>(cx, detach); }
    pub(super) fn start_hotkey_directory_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::hotkey_directory::DirectoryView>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn drain_paste_sequences_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<super::paste_sequences::PasteSequencesView>(cx, detach); }
    pub(super) fn start_paste_sequences_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::paste_sequences::PasteSequencesView>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn drain_file_search_geometry(&mut self, cx: &mut Context<Self>, detach: bool) { self.drain_host_geometry::<super::file_search::FileSearchView>(cx, detach); }
    pub(super) fn start_file_search_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::file_search::FileSearchView>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn drain_quick_notes_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<super::quick_notes::QuickNotesView>(cx, detach);
    }
    fn drain_gesture_child_reset_geometry(&mut self, kind: DedicatedResetHost, cx: &mut Context<Self>, detach: bool) {
        let drain = match kind {
            DedicatedResetHost::GestureBinding => self.gesture_editor.clone().and_then(|view| {
                view.update(cx, |view, cx| view.drain_binding_geometry(detach, cx))
            }),
            DedicatedResetHost::GesturePicker => self.gesture_settings.clone().and_then(|view| {
                view.update(cx, |view, _| view.drain_picker_geometry(detach))
            }),
            _ => None,
        };
        let Some(drain) = drain else { return; };
        if let Some((sample, factory)) = drain.sample && let Ok(key) = UtilityToolKey::parse(kind.key()) {
            let result = {
                let mut store = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let factory = if store.native_reset_size_is_current(key) {
                    reset_factory_outer_size(drain.native, drain.client)
                } else {
                    store.effective_native_geometry(key).is_none().then_some(factory).flatten()
                };
                store.observe_native_geometry(key, sample, factory)
            };
            match result {
                Ok(Some(_)) => self.start_utility_size_ack_poll(cx),
                Err(error) => tracing::warn!(%error, "could not save Gesture child window geometry"),
                Ok(None) => {}
            }
        }
        if let Some(revision) = drain.pending_reset {
            self.schedule_dedicated_native_reset(kind, revision, cx);
        }
    }

    pub(super) fn drain_gesture_children_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_gesture_child_reset_geometry(DedicatedResetHost::GestureBinding, cx, detach);
        self.drain_gesture_child_reset_geometry(DedicatedResetHost::GesturePicker, cx, detach);
    }

    pub(super) fn drain_gesture_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<super::gesture_editor::GestureEditor>(cx, detach);
    }

    pub(super) fn drain_gesture_settings_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<super::gesture_settings::GestureSettingsEditor>(cx, detach);
    }

    pub(super) fn drain_dashboard_editor_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<dashboard_editor::Editor>(cx, detach);
    }

    pub(super) fn start_dashboard_editor_rehost(
        &mut self,
        popout: bool,
        gesture: hash_dock::Gesture,
        source: utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) {
        self.start_hosted_rehost::<dashboard_editor::Editor>(popout, Some(gesture), source, None, None, cx);
    }

    pub(super) fn drain_plugin_editor_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<super::plugin_editor::PluginEditorView>(cx, detach);
    }

    pub(super) fn start_plugin_editor_rehost(
        &mut self,
        popout: bool,
        gesture: hash_dock::Gesture,
        source: utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) {
        self.start_hosted_rehost::<super::plugin_editor::PluginEditorView>(popout, Some(gesture), source, None, None, cx);
    }

    pub(super) fn start_gesture_settings_rehost(
        &mut self,
        popout: bool,
        gesture: hash_dock::Gesture,
        source: utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) {
        self.start_hosted_rehost::<super::gesture_settings::GestureSettingsEditor>(popout, Some(gesture), source, None, None, cx);
    }

    pub(super) fn start_gesture_rehost(
        &mut self,
        popout: bool,
        gesture: hash_dock::Gesture,
        source: utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) {
        self.start_hosted_rehost::<super::gesture_editor::GestureEditor>(popout, Some(gesture), source, None, None, cx);
    }

    pub(super) fn attach_recovered_gesture_editor(
        &mut self,
        mount: floating_workspace::MountIdentity,
        cx: &mut Context<Self>,
    ) {
        self.floating_workspace.mount_preserving_focus(gesture_editor::FLOATING_KEY, mount);
        self.remember_host_presentation(gesture_editor::host::KEY, RememberedPresentation::Docked, cx);
        cx.notify();
    }

    pub(super) fn raise_gesture_popup(&mut self, bind: bool, window: &Window, cx: &mut Context<Self>) {
        self.raise_gesture_popup_with_add(bind, None, window, cx);
    }

    pub(super) fn raise_gesture_popup_with_add(&mut self, bind: bool,
        add: Option<gesture_editor::DashboardAddOrigin>, window: &Window, cx: &mut Context<Self>) {
        self.raise_gesture_popup_checked(bind, add, None, window, cx);
    }

    pub(super) fn raise_gesture_popup_with_focus(&mut self, origin: gesture_editor::DashboardAddOrigin,
        target: dashboard::DashboardGestureFocusTarget, window: &Window, cx: &mut Context<Self>) {
        self.raise_gesture_popup_checked(false, None, Some((origin, target)), window, cx);
    }

    fn raise_gesture_popup_checked(&mut self, bind: bool, add: Option<gesture_editor::DashboardAddOrigin>,
        focus: Option<(gesture_editor::DashboardAddOrigin, dashboard::DashboardGestureFocusTarget)>,
        window: &Window, cx: &mut Context<Self>) {
        let (Some(view), Some(popup), Some(root_native)) =
            (self.gesture_editor.clone(), &self.gesture_popup, self.native_window)
        else { return; };
        let Some(native) = popup.native else { return; };
        let host = popup.window;
        let root_window = window.window_handle().window_id();
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let source_current = move |root: &RootWindow| {
            root.root_window.is_some_and(|window| window.window_id() == root_window)
                && root.native_window == Some(root_native)
                && json_utility::native_host_current(&root.root_visibility, revision, Some(root_native), false)
                && current_foreground_identity() == Some(root_native.identity)
        };
        if !source_current(self) || checked_native_window(window).ok().flatten() != Some(root_native) {
            return;
        }
        if add.as_ref().is_some_and(|origin| !origin.current(self, cx, false)) { return; }
        if focus.as_ref().is_some_and(|(origin, _)| !origin.current(self, cx, false)) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let receipt = view.read(cx).mount_receipt();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let target_current = |root: &RootWindow, cx: &App| {
                let editor = view.read(cx);
                !root.restart_admission.is_fenced()
                    && root.gesture_editor.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                    && root.gesture_popup.as_ref().is_some_and(|popup| popup.window.window_id() == host.window_id()
                        && popup.native == Some(native))
                    && receipt.is_current() && receipt.matches(&editor.mount_receipt())
                    && editor.is_mounted_in(host.window_id(), true) && !editor.rehosting
                    && add.as_ref().is_none_or(|_| editor.dashboard_add_target_available(cx))
                    && focus.as_ref().is_none_or(|_| editor.dashboard_focus_target_available(cx))
            };
            let current = root.update(cx, |root, cx| source_current(root) && target_current(root, cx)
                && add.as_ref().is_none_or(|origin| origin.current(root, cx, false))
                && focus.as_ref().is_none_or(|(origin, _)| origin.current(root, cx, false))).unwrap_or(false);
            if !current || !native_window_is_valid(native)
                || set_native_window_visible(native, true).is_err()
                || !root.update(cx, |root, cx| source_current(root) && target_current(root, cx)
                    && add.as_ref().is_none_or(|origin| origin.current(root, cx, false))
                    && focus.as_ref().is_none_or(|(origin, _)| origin.current(root, cx, false))).unwrap_or(false)
                || activate_native_window(native).is_err()
                || current_foreground_identity() != Some(native.identity)
                || !root.update(cx, |root, cx| target_current(root, cx)
                    && add.as_ref().is_none_or(|origin| origin.current(root, cx, true))
                    && focus.as_ref().is_none_or(|(origin, _)| origin.current(root, cx, true))).unwrap_or(false)
            {
                return;
            }
            let _ = update_kit_window_content(host, &view, cx, |editor, window, cx| {
                if receipt.is_current() && receipt.matches(&editor.mount_receipt())
                    && checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity)
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                {
                    editor.focus_host(window, cx);
                    if let Some((origin, target)) = focus {
                        editor.request_native_dashboard_focus(origin, target, window, cx);
                    } else if let Some(origin) = add {
                        editor.request_native_dashboard_add(origin, window, cx);
                    } else {
                        editor.request_bind_open(bind, cx);
                    }
                }
            });
        }).detach();
    }

    pub(super) fn drain_timer_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<super::timer_view::TimerView>(cx, detach);
    }
    pub(super) fn reattach_timer_geometry(&mut self, cx: &mut Context<Self>) {
        self.reattach_host_geometry::<super::timer_view::TimerView>(cx);
    }
    pub(super) fn request_native_timer_fresh_open(
        &mut self,
        workspace: Entity<super::timer_view::TimerView>,
        popup: AnyWindowHandle,
        native: NativeWindow,
        source_root_window: WindowId,
        source_native: NativeWindow,
        source_visibility_revision: u64,
        alarm: bool,
        owner: Option<super::timer_view::TimerOpenOrigin>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((source, attempt)) = workspace.update(cx, |view, _| {
            view.claim_native_fresh_open(popup.window_id(), native)
        }) else {
            return false;
        };
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            if let Some(owner) = owner.as_ref() {
                use super::timer_view::TimerOpenOrigin;
                let source_current = |cx: &mut AsyncApp| match owner {
                    TimerOpenOrigin::Gesture(gesture) => timer_gesture_fresh_open_source_current(&root, gesture, cx),
                    TimerOpenOrigin::Inbox(origin) => root.update(cx, |root, cx| origin.current(root, cx)).unwrap_or(false),
                };
                if !timer_native_fresh_open_source_current(
                    &root, &workspace, popup, native, &source, attempt, source_root_window, source_native, source_visibility_revision, cx,
                ) || !source_current(cx)
                    || !update_kit_window_content(popup, &workspace, cx, |view, window, cx| {
                        timer_fresh_target_current(view, window, cx, &source, attempt, popup, native, false)
                    }).unwrap_or(false) { return; }
                let Ok(visible) = native_window_is_visible(native) else { return; };
                if set_native_window_visible(native, true).is_err() { return; }
                let mut drained = false;
                let completed = (|| {
                    if !timer_native_fresh_open_source_current(
                        &root, &workspace, popup, native, &source, attempt, source_root_window, source_native, source_visibility_revision, cx,
                    ) || !source_current(cx)
                        || !update_kit_window_content(popup, &workspace, cx, |view, window, cx| {
                            timer_fresh_target_current(view, window, cx, &source, attempt, popup, native, false)
                        }).unwrap_or(false)
                        || activate_native_window(native).is_err()
                        || !update_kit_window_content(popup, &workspace, cx, |view, window, cx| {
                            timer_fresh_target_current(view, window, cx, &source, attempt, popup, native, true)
                        }).unwrap_or(false) { return false; }
                    let ready = root.update(cx, |root, cx| {
                        if !timer_native_fresh_open_current_in_root(root, &workspace, popup, native, &source, attempt, cx)
                            || !match owner {
                                TimerOpenOrigin::Gesture(gesture) => gesture.0.current(root, cx),
                                TimerOpenOrigin::Inbox(origin) => origin.current(root, cx),
                            } { return false; }
                        root.drain_timer_geometry(cx, false);
                        true
                    }).unwrap_or(false);
                    if !ready { return false; }
                    drained = true;
                    update_kit_window_content(popup, &workspace, cx, |view, window, cx| {
                        if !timer_fresh_target_current(view, window, cx, &source, attempt, popup, native, true) { return false; }
                        view.reset_fresh_form(alarm, window, cx);
                        true
                    }).unwrap_or(false)
                })();
                if !completed {
                    // The show belongs to this attempt even if its launcher receipt has expired.
                    let owned = timer_native_fresh_open_current(&root, &workspace, popup, native, &source, attempt, cx);
                    if owned && drained {
                        let _ = root.update(cx, |root, cx| {
                            // A non-detaching drain leaves the existing observer installed.
                            // Never replace an observer installed by a newer host operation.
                            if timer_native_fresh_open_current_in_root(root, &workspace, popup, native, &source, attempt, cx)
                                && root.timer_popup.as_ref().is_some_and(|popup| popup.geometry.is_none()) {
                                root.reattach_timer_geometry(cx);
                            }
                        });
                    }
                    if !visible && timer_native_fresh_open_current(&root, &workspace, popup, native, &source, attempt, cx) {
                        let _ = set_native_window_visible(native, false);
                    }
                    return;
                }
                let _ = root.update(cx, |root, cx| {
                    if root.timer_popup.as_ref().is_some_and(|tracked| {
                        tracked.window.window_id() == popup.window_id() && tracked.native == Some(native)
                    }) && root.timer_view.as_ref().is_some_and(|current| current.entity_id() == workspace.entity_id())
                        && workspace.read(cx).is_mounted_in(popup.window_id(), true)
                    {
                        root.reattach_timer_geometry(cx);
                        root.remember_host_presentation("timer", RememberedPresentation::Popout, cx);
                        cx.notify();
                    }
                });
                return;
            }
            if !timer_native_fresh_open_source_current(
                &root, &workspace, popup, native, &source, attempt, source_root_window, source_native, source_visibility_revision, cx,
            ) {
                return;
            }
            if !native_window_is_valid(native)
                || set_native_window_visible(native, true).is_err()
                || !timer_native_fresh_open_source_current(
                    &root, &workspace, popup, native, &source, attempt, source_root_window, source_native, source_visibility_revision, cx,
                )
                || activate_native_window(native).is_err()
                || current_foreground_identity() != Some(native.identity)
                || !timer_native_fresh_open_current(&root, &workspace, popup, native, &source, attempt, cx)
            {
                return;
            }
            let geometry_drained = root.update(cx, |root, cx| {
                if !timer_native_fresh_open_current_in_root(root, &workspace, popup, native, &source, attempt, cx) {
                    return false;
                }
                root.drain_timer_geometry(cx, false);
                true
            }).unwrap_or(false);
            if !geometry_drained { return; }
            let reset = update_kit_window_content(popup, &workspace, cx, |view, window, cx| {
                if window.window_handle().window_id() != popup.window_id()
                    || !window.is_window_active()
                    || window.has_active_dialog(cx)
                    || current_foreground_identity() != Some(native.identity)
                    || !view.native_fresh_open_current(&source, attempt, popup.window_id(), native)
                {
                    return false;
                }
                view.reset_fresh_form(alarm, window, cx);
                true
            }).is_ok_and(|reset| reset);
            if !reset { return; }
            let _ = root.update(cx, |root, cx| {
                if root.timer_popup.as_ref().is_some_and(|tracked| {
                    tracked.window.window_id() == popup.window_id() && tracked.native == Some(native)
                }) && root.timer_view.as_ref().is_some_and(|current| current.entity_id() == workspace.entity_id())
                    && workspace.read(cx).is_mounted_in(popup.window_id(), true)
                {
                    root.reattach_timer_geometry(cx);
                    root.remember_host_presentation("timer", RememberedPresentation::Popout, cx);
                    cx.notify();
                }
            });
        }).detach();
        true
    }
    pub(super) fn start_timer_rehost(
        &mut self,
        popout: bool,
        gesture: Option<hash_dock::Gesture>,
        source: utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) {
        self.start_hosted_rehost::<super::timer_view::TimerView>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn start_quick_notes_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::quick_notes::QuickNotesView>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn schedule_quick_notes_lost_recovery(
        &mut self,
        workspace: Entity<super::quick_notes::QuickNotesView>,
        receipt: super::quick_notes_host::HostReceipt,
        source_native: Option<NativeWindow>,
        cx: &mut Context<Self>,
    ) {
        let Some(root_window) = self.root_window else { return; };
        let Some(root_native) = self.native_window else { return; };
        let Some(source) = workspace.update(cx, |view, _| view.mark_lost_host_pending(&receipt)) else {
            return;
        };
        let root = cx.entity().downgrade();
        let entity = workspace.entity_id();
        let admission = self.restart_admission.clone();
        cx.spawn(async move |_, cx| {
            loop {
                let ready = root.update(cx, |root, cx| {
                    if root.root_window.is_none_or(|window| window.window_id() != root_window.window_id())
                        || root.native_window != Some(root_native)
                        || root.restart_admission.is_fenced()
                        || root.quick_notes_popup.is_some()
                        || root.quick_notes_view.as_ref().is_none_or(|view| view.entity_id() != entity)
                        || !native_window_is_valid(root_native)
                    {
                        return None;
                    }
                    let view = workspace.read(cx);
                    if !view.lost_host_still_current(&receipt) {
                        return None;
                    }
                    Some(view.lost_host_recovery_ready(&receipt, !root.restart_admission.is_fenced()))
                }).ok().flatten();
                let Some(ready) = ready else { break; };
                if !ready {
                    cx.background_executor().timer(Duration::from_millis(40)).await;
                    continue;
                }
                let permit = admission.admit();
                let Some(permit) = permit else {
                    cx.background_executor().timer(Duration::from_millis(40)).await;
                    continue;
                };
                let attempt = {
                    let _permit = permit;
                    update_kit_window_content(root_window, &workspace, cx, |view, window, cx| {
                        if !view.lost_host_still_current(&receipt)
                            || !view.lost_host_recovery_ready(&receipt, !admission.is_fenced())
                            || admission.is_fenced()
                            || window.window_handle().window_id() != root_window.window_id()
                        {
                            return Err("Quick Notes lost-host recovery was superseded.".to_owned());
                        }
                        let existing = view.lost_recovery_ticket_id(&receipt);
                        let ticket = if let Some(ticket) = existing {
                            ticket
                        } else {
                            if !source.is_current() {
                                return Err("Quick Notes source mount changed before lost-host recovery.".to_owned());
                            }
                            let ticket = view.begin_lost_host_recovery(&source, cx)?;
                            view.replace_mount(root_window, Some(root_native), window, cx);
                            view.set_hosted_popout(false);
                            ticket
                        };
                        let destination = view.receipt();
                        if !destination.is_current()
                            || !view.is_mounted_in(root_window.window_id(), false)
                        {
                            return Err("Quick Notes attached recovery mount is unavailable.".to_owned());
                        }
                        view.recover_lost_source_editor_transfer(
                            Some(ticket),
                            &source,
                            &destination,
                            true,
                            source_native,
                            Some(root_native),
                            window,
                            cx,
                        )?;
                        view.set_hosted_rehosting(false);
                        view.report_lost_recovery_message(cx);
                        Ok((view.floating_workspace_key(), view.floating_mount_identity()))
                    })
                };
                match attempt {
                    Ok(Ok((key, mount))) => {
                        let mounted = root.update(cx, |root, cx| {
                            if root.root_window.is_none_or(|window| window.window_id() != root_window.window_id())
                                || root.native_window != Some(root_native)
                                || root.quick_notes_view.as_ref().is_none_or(|view| {
                                    view.entity_id() != entity
                                        || !view.read(cx).open
                                        || view.read(cx).floating_mount_identity() != mount
                                })
                            {
                                return false;
                            }
                            root.quick_notes_host_authority.clear();
                            root.floating_workspace.mount_preserving_focus(key, mount);
                            root.remember_host_presentation("quick-notes", RememberedPresentation::Docked, cx);
                            cx.notify();
                            true
                        }).unwrap_or(false);
                        if mounted {
                            break;
                        }
                    }
                    Ok(Err(error)) => {
                        let _ = workspace.update(cx, |view, cx| {
                            if view.lost_host_still_current(&receipt) {
                                view.report_host_message(error, cx);
                            }
                        });
                    }
                    Err(error) => {
                        let message = format!("{error:#}");
                        let _ = workspace.update(cx, |view, cx| {
                            if view.lost_host_still_current(&receipt) {
                                view.report_host_message(message, cx);
                            }
                        });
                    }
                }
                cx.background_executor().timer(Duration::from_millis(80)).await;
            }
        }).detach();
    }
    pub(super) fn schedule_timer_lost_recovery(
        &mut self,
        workspace: Entity<super::timer_view::TimerView>,
        receipt: super::timer_host::HostReceipt,
        cx: &mut Context<Self>,
    ) {
        let (Some(root_window), Some(root_native)) = (self.root_window, self.native_window) else { return; };
        let Some(source) = workspace.update(cx, |view, _| view.lost_host_still_current(&receipt).then(|| view.mount_receipt())) else {
            return;
        };
        let root = cx.entity().downgrade();
        let entity = workspace.entity_id();
        let admission = self.restart_admission.clone();
        cx.spawn(async move |_, cx| {
            loop {
                let ready = root.update(cx, |root, cx| {
                    if root.root_window.is_none_or(|window| window.window_id() != root_window.window_id())
                        || root.native_window != Some(root_native)
                        || root.restart_admission.is_fenced()
                        || root.timer_popup.is_some()
                        || root.timer_view.as_ref().is_none_or(|view| view.entity_id() != entity)
                        || !native_window_is_valid(root_native)
                    { return None; }
                    let view = workspace.read(cx);
                    if !view.lost_host_still_current(&receipt) {
                        return None;
                    }
                    Some(view.lost_host_recovery_ready(&receipt))
                }).ok().flatten();
                let Some(ready) = ready else { break; };
                if !ready {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                    continue;
                }
                let Some(permit) = admission.admit() else {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                    continue;
                };
                let result = update_kit_window_content(root_window, &workspace, cx, |view, window, cx| {
                    if !view.lost_host_recovery_ready(&receipt)
                        || !receipt.mount.is_current()
                        || admission.is_fenced()
                        || window.window_handle().window_id() != root_window.window_id()
                    { return Err("Timer lost-host recovery was superseded.".to_owned()); }
                    let ticket = view.begin_lost_host_recovery(&receipt, cx)?;
                    view.replace_mount(root_window, Some(root_native), window, cx);
                    view.set_hosted_popout(false);
                    let destination = view.receipt();
                    view.recover_lost_source_editor_transfer(Some(ticket), &source, &destination, true, receipt.native, Some(root_native), window, cx)?;
                    view.set_hosted_rehosting(false, cx);
                    Ok(view.floating_mount_identity())
                });
                drop(permit);
                match result {
                    Ok(Ok(mount)) => {
                        let attached = root.update(cx, |root, cx| {
                            if root.root_window.is_none_or(|window| window.window_id() != root_window.window_id())
                                || root.native_window != Some(root_native)
                                || root.timer_view.as_ref().is_none_or(|view| view.entity_id() != entity
                                    || view.read(cx).floating_mount_identity() != mount)
                            { return false; }
                            root.floating_workspace.mount_preserving_focus(super::timer_view::FLOATING_KEY, mount);
                            root.remember_host_presentation("timer", RememberedPresentation::Docked, cx);
                            cx.notify();
                            true
                        }).unwrap_or(false);
                        if attached { break; }
                    }
                    Ok(Err(error)) => {
                        let _ = workspace.update(cx, |view, cx| {
                            if view.lost_host_still_current(&receipt) { view.feedback = Some(error); cx.notify(); }
                        });
                    }
                    Err(error) => {
                        let _ = workspace.update(cx, |view, cx| {
                            if view.lost_host_still_current(&receipt) { view.feedback = Some(format!("{error:#}")); cx.notify(); }
                        });
                    }
                }
                cx.background_executor().timer(Duration::from_millis(80)).await;
            }
        }).detach();
    }
    pub(super) fn start_json_rehost(
        &mut self,
        popout: bool,
        gesture: Option<hash_dock::Gesture>,
        source: utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) {
        self.start_hosted_rehost::<JsonWorkspace>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn start_clipboard_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::clipboard_history::ClipboardHistory>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn start_clipboard_modify_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::clipboard_modify_view::ClipboardModifyView>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn drain_clipboard_modify_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<super::clipboard_modify_view::ClipboardModifyView>(cx, detach);
    }
    pub(super) fn start_snippets_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<super::snippets::SnippetsView>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn drain_snippets_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<super::snippets::SnippetsView>(cx, detach);
    }
    pub(super) fn start_regex_rehost(
        &mut self,
        popout: bool,
        gesture: Option<hash_dock::Gesture>,
        source: utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) {
        self.start_hosted_rehost::<super::regex_tester::RegexWorkspace>(
            popout, gesture, source, None, None, cx,
        );
    }
    pub(super) fn start_markdown_studio_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<Studio>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn start_diagram_studio_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<DiagramStudio>(popout, gesture, source, None, None, cx);
    }
    pub(super) fn drain_markdown_studio_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<Studio>(cx, detach);
    }
    pub(super) fn drain_diagram_studio_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        self.drain_host_geometry::<DiagramStudio>(cx, detach);
        self.drain_host_geometry::<super::diagram_studio::Viewer>(cx, detach);
    }
    pub(super) fn start_batch_rename_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<batch_rename::BatchRenameView>(popout, gesture, source, None, None, cx);
    }

    pub(super) fn start_search_replace_rehost(&mut self, popout: bool, gesture: Option<hash_dock::Gesture>, source: utility_mount::MountReceipt, cx: &mut Context<Self>) {
        self.start_hosted_rehost::<search_replace::SearchReplaceView>(popout, gesture, source, None, None, cx);
    }

    pub(super) fn start_hosted_rehost<T: HostedUtility>(
        &mut self,
        popout: bool,
        gesture: Option<hash_dock::Gesture>,
        source: utility_mount::MountReceipt,
        inherited: Option<(InheritedOrigin, EffectPermit)>,
        cold_origin: Option<ColdUtilityOrigin>,
        cx: &mut Context<Self>,
    ) {
        self.start_hosted_rehost_with_focus::<T>(
            popout, gesture, source, inherited, cold_origin, None, cx,
        );
    }

    pub(super) fn start_hosted_rehost_with_focus<T: HostedUtility>(
        &mut self,
        popout: bool,
        gesture: Option<hash_dock::Gesture>,
        source: utility_mount::MountReceipt,
        inherited: Option<(InheritedOrigin, EffectPermit)>,
        cold_origin: Option<ColdUtilityOrigin>,
        outgoing_focus: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = T::workspace(self) else {
            return;
        };
        if !source.is_current()
            || !workspace.read(cx).rehosting()
            || workspace.read(cx).popout() == popout
        {
            return;
        }
        let transfer_ticket = match workspace.update(cx, |view, cx| {
            T::begin_editor_transfer(view, &source, popout, cx)
        }) {
            Ok(ticket) => ticket,
            Err(error) => {
                workspace.update(cx, |view, cx| {
                    T::set_rehosting(view, false, cx);
                    T::set_error(view, Some(error));
                    cx.notify();
                });
                return;
            }
        };
        if let Some(origin) = cold_origin.as_ref() && !self.cold_utility_origin_current::<T>(origin, cx) {
            workspace.update(cx, |view, cx| {
                T::cancel_editor_transfer(view, transfer_ticket, &source);
                T::set_rehosting(view, false, cx);
                cx.notify();
            });
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            workspace.update(cx, |view, cx| {
                T::cancel_editor_transfer(view, transfer_ticket, &source);
                T::set_rehosting(view, false, cx);
            });
            if let Some((origin, _)) = inherited.as_ref() {
                origin.abort(self, workspace.entity_id(), &source, &format!("{} is busy.", T::TITLE), cx);
            } else { workspace.update(cx, |view, cx| view.set_rehosting(false, cx)); }
            return;
        };
        let Some(root_window) = self.root_window else {
            workspace.update(cx, |view, cx| {
                T::cancel_editor_transfer(view, transfer_ticket, &source);
                T::set_rehosting(view, false, cx);
            });
            if let Some((origin, _)) = inherited.as_ref() {
                origin.abort(self, workspace.entity_id(), &source, "The launcher window is unavailable.", cx);
            } else { workspace.update(cx, |view, cx| view.set_rehosting(false, cx)); }
            return;
        };
        let (activation_source, activation_source_popout) = if popout {
            let Some(source_window) = workspace.read(cx).popout_activation_source(self) else {
                workspace.update(cx, |view, cx| {
                    T::cancel_editor_transfer(view, transfer_ticket, &source);
                    T::set_rehosting(view, false, cx);
                });
                return;
            };
            source_window
        } else {
            (root_window, false)
        };
        let root = cx.entity().downgrade();
        let visibility = self.root_visibility.clone();
        let key = UtilityToolKey::parse(workspace.read(cx).tool_key()).ok();
        let (geometry, preference) = key.map_or((None, None), |key| {
            let mut store = self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            (store.effective_native_geometry(key), Some(store.preference(key)))
        });
        let initial_size = if T::KIND == utility_mount::UtilityKind::ClipboardModify {
            clipboard_modify_initial_size(
                preference.unwrap_or(multi_launcher::settings::UtilitySizePreference::Unsupported),
                &self.clipboard_modify_preferences,
            )
        } else {
            T::INITIAL
        };
        let root_native = self.native_window;
        let (failed_popout_host, failed_popout_native) = if matches!(T::KIND,
            utility_mount::UtilityKind::MkMacroRecordingReview | utility_mount::UtilityKind::CalendarChild | utility_mount::UtilityKind::DiagramViewer) && popout
        {
            let source_native = gesture
                .map(|gesture| gesture.source)
                .filter(|native| native_window_is_valid(*native));
            source_native.map_or((root_window, root_native), |native| (activation_source, Some(native)))
        } else {
            (root_window, root_native)
        };
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let transfer_ticket = transfer_ticket;
            let inherited = inherited;
            let cold_origin = cold_origin;
            if let Some(origin) = cold_origin.as_ref()
                && !root.update(cx, |root, cx| root.cold_utility_origin_current::<T>(origin, cx)).unwrap_or(false) {
                let _ = workspace.update(cx, |view, cx| {
                    if source.is_current() {
                        T::cancel_editor_transfer(view, transfer_ticket, &source);
                        view.set_rehosting(false, cx);
                        cx.notify();
                    }
                });
                return;
            }
            if popout {
                let shell_workspace = workspace.clone();
                let opened = cx.update(|app| {
                    let options = WindowOptions {
                        window_bounds: Some(WindowBounds::centered(
                            size(px(initial_size.0), px(initial_size.1)),
                            app,
                        )),
                        window_min_size: Some(size(px(T::MINIMUM.0), px(T::MINIMUM.1))),
                        titlebar: Some(TitlebarOptions {
                            title: Some(workspace.read(app).popup_title()),
                            ..Default::default()
                        }),
                        is_resizable: T::RESIZABLE,
                        show: false,
                        focus: false,
                        ..Default::default()
                    };
                    gpui_kit::open_window(options, app, move |window, app| {
                        let weak = shell_workspace.downgrade();
                        let local_id = window.window_handle().window_id();
                        window.on_window_should_close(app, move |window, app| {
                            let actual_checked_host = if requires_checked_native_host(T::KIND) {
                                if window.has_active_dialog(app) { return false; }
                                checked_native_window(window).ok().flatten()
                            } else { None };
                            weak.update(app, |view, cx| {
                                let tracked_source = view.root().upgrade().and_then(|root| {
                                    T::popup(root.read(cx)).map(|popup| popup.window.window_id())
                                });
                                let source_in_transfer = utility_mount::transfer_source_is_owned(
                                    view.rehosting(),
                                    tracked_source,
                                    local_id,
                                );
                                if source_in_transfer {
                                    return false;
                                }
                                if view
                                    .root()
                                    .upgrade()
                                    .is_some_and(|root| T::pinned(root.read(cx)))
                                    && view.mounted(local_id, true)
                                {
                                    return false;
                                }
                                if !view.mounted(local_id, true) {
                                    return true;
                                }
                                if requires_checked_native_host(T::KIND)
                                    && (actual_checked_host.is_none() || !view.root().upgrade().is_some_and(|root| {
                                        T::popup(root.read(cx)).is_some_and(|popup| popup.window.window_id() == local_id
                                            && popup.native == actual_checked_host)
                                    }))
                                {
                                    return false;
                                }
                                if view.rehosting()
                                    || !view.allow_native_close_in_window(local_id, actual_checked_host, window, cx)
                                {
                                    return false;
                                }
                                let _ = view.root().update(cx, |root, cx| T::drain(root, cx, true));
                                view.shutdown(cx);
                                true
                            })
                            .unwrap_or(true)
                        });
                        app.new(|cx| {
                            let activation = cx.observe_window_activation(
                                window,
                                |shell: &mut UtilityShell<T>, window, cx| {
                                    if !window.is_window_active() {
                                        if shell.workspace.read(cx).mounted(window.window_handle().window_id(), true) {
                                            shell.workspace.update(cx, |view, cx| view.activation_lost(cx));
                                        }
                                    } else {
                                        if shell.workspace.read(cx).mounted(window.window_handle().window_id(), true) {
                                            let weak = shell.workspace.downgrade();
                                            let receipt = shell.workspace.read(cx).receipt();
                                            window.defer(cx, move |window, app| {
                                                let _ = weak.update(app, |view, cx| {
                                                    if receipt.is_current() && view.mounted(window.window_handle().window_id(), true) {
                                                        view.activated(window, cx);
                                                    }
                                                });
                                            });
                                        }
                                        let root = shell.workspace.read(cx).root();
                                        let id = window.window_handle().window_id();
                                        let _ =
                                            root.update(cx, |root, cx| T::observe(root, id, cx));
                                    }
                                },
                            );
                            UtilityShell {
                                workspace: shell_workspace,
                                _activation: activation,
                            }
                        })
                    })
                });
                let (window, _shell) = match opened {
                    Ok(opened) => opened,
                    Err(error) => {
                        let _ = workspace.update(cx, |view, cx| {
                            T::cancel_editor_transfer(view, transfer_ticket, &source);
                            T::set_rehosting(view, false, cx);
                        });
                        if let Some((origin, _)) = inherited.as_ref() {
                            let _ = root.update(cx, |root, cx| origin.abort(root, workspace.entity_id(), &source, "Could not open the destination window.", cx));
                        } else { let _ = workspace.update(cx, |view, cx| {
                            view.set_rehosting(false, cx);
                            view.set_error(Some(format!(
                                "Could not open {} window: {error}",
                                T::TITLE
                            )));
                            cx.notify();
                        }); }
                        return;
                    }
                };
                let mounted =
                    update_kit_window_content(window, &workspace, cx, |view, window_ref, cx| {
                        if !source.is_current()
                            || !view.open()
                            || !view.rehosting()
                            || view.fenced()
                        {
                            return Err("utility mount changed".to_owned());
                        }
                        if !view.editor_rehost_ready(cx) {
                            return Err("Finish editing before moving this utility.".into());
                        }
                        let native = checked_native_window(window_ref)?;
                        if cfg!(windows) && native.is_none() {
                            return Err("utility window has no checked native handle".to_owned());
                        }
                        view.replace(window, native, window_ref, cx);
                        view.set_popout(true);
                        let destination = view.receipt();
                        let prepared = if transfer_ticket.is_some() {
                            T::prepare_editor_transfer(
                                view,
                                transfer_ticket,
                                &source,
                                &destination,
                                true,
                                native,
                                window_ref,
                                cx,
                            )
                        } else {
                            Ok(())
                        };
                        if let Err(error) = &prepared {
                            T::set_error(view, Some(error.clone()));
                        }
                        Ok((native, prepared.is_ok()))
                    });
                let (native, transfer_ready) = match mounted {
                    Ok(Ok((native, transfer_ready))) => (native, transfer_ready),
                    _ => {
                        if let Some((origin, _)) = inherited.as_ref() {
                            let _ = root.update(cx, |root, cx| origin.abort(root, workspace.entity_id(), &source, "Could not attach the destination window.", cx));
                        }
                        let candidate_native = cx
                            .update(|app| {
                                window.update(app, |_, window, _| {
                                    checked_native_window(window).ok().flatten()
                                })
                            })
                            .ok()
                            .flatten();
                        retire_failed_utility_candidate(
                            &root,
                            window,
                            candidate_native,
                            T::KIND,
                            cx,
                        )
                        .await;
                        let _ = workspace.update(cx, |view, cx| {
                            T::cancel_editor_transfer(view, transfer_ticket, &source);
                            if inherited.is_none() {
                                view.set_rehosting(false, cx);
                            }
                            cx.notify();
                        });
                        if inherited.is_none() { let _ = workspace.update(cx, |view, cx| {
                            view.set_rehosting(false, cx);
                            view.set_error(Some(format!("Could not attach {} window.", T::TITLE)));
                            cx.notify();
                        }); }
                        return;
                    }
                };
                let mounted_receipt = cx.update(|app| workspace.read(app).receipt());
                let requires_activation = cx.update(|app| workspace.read(app).transfer_requires_activation());
                if let Some(native) = native {
                    if mounted_receipt.is_current() && native_window_is_valid(native) {
                        if let Some(target) = checked_geometry_target(native) {
                            let geometry = if T::KIND == utility_mount::UtilityKind::ClipboardModify {
                                clipboard_modify_initial_geometry(geometry, initial_size, || {
                                    native_window_metrics(target, 1.0).ok().flatten()
                                })
                            } else {
                                initial_native_popup_geometry::<T>(geometry, || {
                                    native_window_metrics(target, 1.0).ok().flatten()
                                })
                            };
                            if let Some(geometry) = geometry
                                && let Err(error) = restore_native_window_geometry(
                                target,
                                Some(geometry),
                                (T::MINIMUM.0 as i32, T::MINIMUM.1 as i32),
                                1.0,
                            ) {
                                tracing::warn!(%error, utility = T::TITLE, "could not restore utility window geometry");
                            }
                        }
                    }
                }
                let installed = root
                    .update(cx, |root, cx| {
                        if T::popup(root).is_some()
                            || !T::workspace(root)
                                .as_ref()
                                .is_some_and(|view| view.entity_id() == workspace.entity_id())
                            || !mounted_receipt.is_current()
                            || root.restart_admission.is_fenced()
                        {
                            return false;
                        }
                        let root_weak = cx.entity().downgrade();
                        let receipt = mounted_receipt.clone();
                        let id = window.window_id();
                        let subscription = cx.on_window_closed(move |app, closed| {
                            if closed != id {
                                return;
                            }
                            let _ = root_weak.update(app, |root, cx| {
                                if T::popup(root)
                                    .is_some_and(|popup| popup.window.window_id() == id)
                                    && (receipt.is_current()
                                        || T::workspace(root)
                                            .as_ref()
                                            .is_some_and(|view| !view.read(cx).open())
                                        || T::close_observer_current(root, id, native, cx))
                                {
                                    T::drain(root, cx, true);
                                    *T::popup_mut(root) = None;
                                    let retiring = RetiringHashWindow {
                                        window,
                                        native_window: native,
                                    };
                                    T::retiring(root).push(retiring);
                                    let retirement_owner = cx.entity().downgrade();
                                    cx.spawn(async move |_, cx| {
                                        if wait_for_hash_window_retirement(cx, native).await {
                                            let _ = retirement_owner.update(cx, |root, cx| {
                                                T::retiring(root)
                                                    .retain(|item| item.window.window_id() != id);
                                                T::retirement_confirmed(root, id, native, cx);
                                            });
                                        }
                                    })
                                    .detach();
                                    T::retire(root, cx);
                                    if let Some(panel) = T::PANEL {
                                        panel_stack::retire(&mut root.panel_stack, panel);
                                    }
                                    cx.notify();
                                }
                            });
                        });
                        *T::popup_mut(root) = Some(UtilityPopup {
                            window,
                            native,
                            _subscription: subscription,
                            geometry: None,
                        });
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                let mut displayed = false;
                let mut destination_activated = false;
                let mut native_popup_error = None;
                let inherited_ready = inherited.as_ref().is_none_or(|(origin, _)| root.update(cx, |root, cx|
                    origin.source_current(root, cx)).unwrap_or(false));
                let cold_ready = cold_origin.as_ref().is_none_or(|origin| root.update(cx, |root, cx|
                    root.cold_utility_origin_current::<T>(origin, cx)).unwrap_or(false));
                if !cold_ready && strict_file_origin(T::KIND) {
                    native_popup_error = Some(format!("The launcher no longer owns the {} Pop Out request.", T::TITLE));
                }
                let cold_target_clear = |cx: &mut AsyncApp| {
                    if cold_origin.is_none() || !(strict_file_origin(T::KIND) || matches!(T::KIND, utility_mount::UtilityKind::MarkdownStudio | utility_mount::UtilityKind::QrGenerator | utility_mount::UtilityKind::PasswordGenerator | utility_mount::UtilityKind::DateTimeStudio | utility_mount::UtilityKind::DiagramStudio | utility_mount::UtilityKind::MouseSettings | utility_mount::UtilityKind::QuickNotes | utility_mount::UtilityKind::PasteSequences)) { return true; }
                    native.is_some_and(|native| window.update(cx, |_, target, app| {
                        let contexts = target.context_stack();
                        !target.has_active_dialog(app) && !target.has_active_prompt()
                            && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
                            && !context_stack_has_primary(&contexts, "AlertDialog") && checked_native_window(target).ok().flatten() == Some(native)
                    }).unwrap_or(false))
                };
                if installed && transfer_ready && inherited_ready && cold_ready && cold_target_clear(cx) && hosted_source_current(&root, &workspace, activation_source, cx) {
                    if let Some(native) = native {
                        if mounted_receipt.is_current() && native_window_is_valid(native) {
                            displayed = match set_native_window_visible(native, true) {
                                Ok(()) => true,
                                Err(error) => {
                                    tracing::warn!(%error, utility = T::TITLE, "could not show utility window");
                                    if requires_checked_native_host(T::KIND) {
                                        native_popup_error = Some(format!("Could not show {}: {error}.", T::TITLE));
                                    }
                                    false
                                }
                            };
                            if displayed && !cold_target_clear(cx) {
                                let _ = set_native_window_visible(native, false);
                                displayed = false;
                            }
                            if displayed
                                && T::KIND == utility_mount::UtilityKind::MkMacroRecordingReview
                                && !hosted_source_current(&root, &workspace, activation_source, cx)
                            {
                                let _ = set_native_window_visible(native, false);
                                displayed = false;
                            }
                            let authorized = if let Some((origin, _)) = inherited.as_ref() {
                                root.update(cx, |root, cx| origin.source_current(root, cx)).unwrap_or(false)
                            } else if let Some(origin) = cold_origin.as_ref() {
                                root.update(cx, |root, cx| root.cold_utility_origin_current::<T>(origin, cx)).unwrap_or(false)
                            } else { gesture.is_some_and(|gesture| {
                                gesture.foreground_authorized
                                    && super::json_utility::native_host_current(
                                        &visibility,
                                        gesture.visibility_revision,
                                        Some(gesture.source),
                                        activation_source_popout,
                                    )
                                    && current_foreground_identity()
                                        == Some(gesture.source.identity)
                            }) };
                            if displayed && authorized && mounted_receipt.is_current() && hosted_source_current(&root, &workspace, activation_source, cx) {
                                if inherited.is_some() || cold_origin.is_some() || requires_activation {
                                    let activation = activate_native_window(native);
                                    displayed = activation.is_ok() && current_foreground_identity() == Some(native.identity);
                                    destination_activated = displayed;
                                    if !displayed && requires_checked_native_host(T::KIND) {
                                        let reason = activation.err().unwrap_or_else(|| "the destination did not become the foreground window".into());
                                        native_popup_error = Some(format!("Could not activate {}: {reason}.", T::TITLE));
                                    }
                                } else {
                                    let activation = activate_native_window(native);
                                    destination_activated = activation.is_ok()
                                        && current_foreground_identity() == Some(native.identity);
                                }
                            } else if inherited.is_some() || cold_origin.is_some() || requires_activation {
                                if displayed && requires_checked_native_host(T::KIND) {
                                    native_popup_error = Some(format!("The launcher no longer owns the {} Pop Out request.", T::TITLE));
                                }
                                displayed = false;
                            }
                            if displayed && mounted_receipt.is_current() && inherited.is_none() && cold_origin.is_none() {
                                let _ = update_kit_window_content(
                                    window,
                                    &workspace,
                                    cx,
                                    |view, window, cx| {
                                        if mounted_receipt.is_current()
                                            && view
                                                .mounted(window.window_handle().window_id(), true)
                                        {
                                            view.focus(window, cx);
                                        }
                                    },
                                );
                            }
                        }
                    }
                }
                if displayed && let Some((origin, _)) = inherited.as_ref() {
                    displayed = native.is_some_and(|native| root.update(cx, |root, cx| {
                        if !origin.current(root, native.identity, cx)
                            || !root.inherited_popup_target_current::<T>(&workspace, &mounted_receipt, window, native, cx)
                        { return false; }
                        origin.commit(root, workspace.entity_id(), window.window_id(), cx)
                    }).unwrap_or(false));
                }
                if displayed && let Some(origin) = cold_origin.as_ref() {
                    displayed = native.is_some_and(|native| current_foreground_identity() == Some(native.identity)
                        && root.update(cx, |root, cx| {
                            mounted_receipt.is_current()
                                && T::popup(root).is_some_and(|popup| popup.window.window_id() == window.window_id() && popup.native == Some(native))
                                && root.cold_utility_origin_retained(origin, strict_file_origin(T::KIND) || matches!(T::KIND, utility_mount::UtilityKind::ClipboardHistory | utility_mount::UtilityKind::Json | utility_mount::UtilityKind::Diff | utility_mount::UtilityKind::Regex | utility_mount::UtilityKind::MarkdownStudio | utility_mount::UtilityKind::QrGenerator | utility_mount::UtilityKind::PasswordGenerator | utility_mount::UtilityKind::DateTimeStudio | utility_mount::UtilityKind::DiagramStudio | utility_mount::UtilityKind::MouseSettings | utility_mount::UtilityKind::QuickNotes | utility_mount::UtilityKind::PasteSequences), cx)
                        }).unwrap_or(false));
                    if !displayed && strict_file_origin(T::KIND) {
                        native_popup_error = Some(format!("The launcher or {} window changed during Pop Out.", T::TITLE));
                    }
                }
                if displayed && cold_origin.is_some() && (strict_file_origin(T::KIND) || matches!(T::KIND, utility_mount::UtilityKind::ClipboardHistory | utility_mount::UtilityKind::Json | utility_mount::UtilityKind::Diff | utility_mount::UtilityKind::Regex | utility_mount::UtilityKind::MarkdownStudio | utility_mount::UtilityKind::QrGenerator | utility_mount::UtilityKind::PasswordGenerator | utility_mount::UtilityKind::DateTimeStudio | utility_mount::UtilityKind::DiagramStudio | utility_mount::UtilityKind::MouseSettings | utility_mount::UtilityKind::QuickNotes | utility_mount::UtilityKind::PasteSequences)) {
                    displayed = native.is_some_and(|native| window.update(cx, |_, target, app| {
                        let contexts = target.context_stack();
                        cold_destination_active(T::KIND, target.is_window_active(), destination_activated,
                            || checked_hash_popup_visible(native))
                            && !target.has_active_dialog(app) && !target.has_active_prompt()
                            && !context_stack_has_primary(&contexts, "PopupMenu")
                            && !context_stack_has_primary(&contexts, "Dialog") && !context_stack_has_primary(&contexts, "AlertDialog")
                            && checked_native_window(target).ok().flatten() == Some(native)
                            && current_foreground_identity() == Some(native.identity)
                    }).unwrap_or(false));
                    if !displayed && strict_file_origin(T::KIND) {
                        native_popup_error = Some(format!("Could not confirm the active {} window.", T::TITLE));
                    }
                }
                if displayed
                    && T::KIND == utility_mount::UtilityKind::MkMacroRecordingReview
                {
                    let destination_current = destination_activated && native.is_some_and(|native| {
                        mounted_receipt.is_current()
                            && native_window_is_valid(native)
                            && current_foreground_identity() == Some(native.identity)
                            && root.update(cx, |root, cx| {
                                T::popup(root).is_some_and(|popup| {
                                    popup.window.window_id() == window.window_id()
                                        && popup.native == Some(native)
                                })
                                    && T::workspace(root).as_ref().is_some_and(|current| {
                                        current.entity_id() == workspace.entity_id()
                                            && current.read(cx).mounted(window.window_id(), true)
                                    })
                            }).unwrap_or(false)
                    });
                    let source_current = if destination_activated {
                        false
                    } else {
                        hosted_source_current(&root, &workspace, activation_source, cx)
                    };
                    let current = if destination_activated {
                        destination_current
                    } else {
                        source_current
                    };
                    if !current {
                        tracing::debug!(
                            utility = T::TITLE,
                            destination_activated,
                            gesture_foreground_authorized = gesture.is_some_and(|gesture| gesture.foreground_authorized),
                            source_current,
                            foreground = ?current_foreground_identity(),
                            "rejected Recording Review Pop Out after foreground handoff"
                        );
                        if let Some(native) = native { let _ = set_native_window_visible(native, false); }
                        displayed = false;
                    }
                }
                #[cfg(windows)]
                if displayed && inherited.is_none() && T::KIND == utility_mount::UtilityKind::FileOperationsCenter {
                    displayed = hosted_source_current(&root, &workspace, activation_source, cx);
                }
                if displayed {
                    displayed = root.update(cx, |root, cx| {
                        let view = workspace.read(cx);
                        view.editor_rehost_ready(cx) && view.transfer_commit_current(root, cx)
                    }).unwrap_or(false);
                    if !displayed && requires_checked_native_host(T::KIND) {
                        native_popup_error = Some(format!("The launcher or destination changed before {} could complete Pop Out.", T::TITLE));
                    }
                }
                if displayed && transfer_ticket.is_some() {
                    let committed = update_kit_window_content(window, &workspace, cx, |view, window, cx| {
                        let result = T::commit_editor_transfer(
                            view,
                            transfer_ticket,
                            &source,
                            &mounted_receipt,
                            true,
                            native,
                            window,
                            cx,
                        );
                        if let Err(error) = &result {
                            T::set_error(view, Some(error.clone()));
                        }
                        result
                    });
                    displayed = matches!(committed, Ok(Ok(())));
                }
                if installed && displayed && mounted_receipt.is_current() {
                    let _ = root.update(cx, |root, cx| {
                        // Clear the previous transfer failure before attaching observers can report new errors.
                        if strict_file_origin(T::KIND) {
                            workspace.update(cx, |view, _| view.set_error(None));
                        }
                        #[cfg(windows)]
                        root.watch_utility_level(window, native, |root, id, native, app| {
                            T::popup(root).is_some_and(|popup| popup.window.window_id() == id && popup.native == Some(native))
                                && T::workspace(root).as_ref().is_some_and(|workspace| {
                                    let view = workspace.read(app);
                                    view.open() && view.mounted(id, true) && view.receipt().is_current()
                                })
                        }, cx);
                        if let (Some(native), Some(key)) = (native, key) {
                            match ShellGeometry::attach(
                                native,
                                key,
                                mounted_receipt.clone(),
                                root.hash_geometry_sequence.clone(),
                                root.hash_wake_signal.clone(),
                            ) {
                                Ok(binding) => {
                                    if let Some(popup) = T::popup_mut(root).as_mut() {
                                        popup.geometry = Some(binding);
                                    }
                                }
                                Err(error) => T::size_error(
                                    root,
                                    Some(format!(
                                        "Could not observe {} window geometry: {error}",
                                        T::TITLE
                                    )),
                                    cx,
                                ),
                            }
                        }
                        T::remember(root, RememberedPresentation::Popout, cx);
                        workspace.update(cx, |view, cx| {
                            view.set_rehosting(false, cx);
                            cx.notify();
                        });
                    });
                    // Preserve the launcher's local focus without activating it or
                    // replacing another control selected during the transfer.
                    if let (Some(outgoing), Some(gesture), Some(child)) = (outgoing_focus, gesture, native)
                        && inherited.is_none() && cold_origin.is_none() && !activation_source_popout
                        && activation_source.window_id() == root_window.window_id()
                        && let Some(launcher) = root.upgrade()
                    {
                        let _ = update_kit_window_content(root_window, &launcher, cx, |root, host, cx| {
                            let committed = mounted_receipt.is_current()
                                && T::workspace(root).is_some_and(|view| view.entity_id() == workspace.entity_id())
                                && workspace.read(cx).mounted(window.window_id(), true)
                                && T::popup(root).is_some_and(|popup| popup.window.window_id() == window.window_id()
                                    && popup.native == Some(child))
                                && current_foreground_identity() == Some(child.identity)
                                && checked_native_window(host).ok().flatten() == Some(gesture.source)
                                && json_utility::native_host_current(
                                    &root.root_visibility, gesture.visibility_revision, Some(gesture.source), false,
                                );
                            let blocked = root.restart_admission.is_fenced() || root.paste_settings_return.is_some()
                                || host.has_active_prompt() || !root.gesture_query_destination_available(host, cx);
                            #[cfg(windows)]
                            let blocked = blocked || root.root_visibility.has_current_visibility_request();
                            if can_park_hosted_query(&outgoing, host.focused(cx).as_ref(), committed, blocked) {
                                root.query.focus_handle(cx).focus(host, cx);
                            }
                        });
                    }
                    let _ =
                        update_kit_window_content(window, &workspace, cx, |view, window, cx| {
                            if mounted_receipt.is_current()
                                && view.mounted(window.window_handle().window_id(), true)
                            {
                                if (inherited.is_some() || cold_origin.is_some()) && native.is_some_and(|native| current_foreground_identity() == Some(native.identity))
                                    && !window.has_active_dialog(cx) {
                                    view.focus(window, cx);
                                } else if inherited.is_none() && cold_origin.is_none() {
                                    view.after_popout(window, cx);
                                }
                            }
                        });
                } else {
                    let cold_restore = cold_origin.as_ref().is_some_and(|origin| root.update(cx, |root, cx|
                        root.cold_utility_origin_current::<T>(origin, cx)).unwrap_or(false));
                    let _ = root.update(cx, |root, _| {
                        if T::popup(root)
                            .is_some_and(|popup| popup.window.window_id() == window.window_id())
                        {
                            *T::popup_mut(root) = None;
                        }
                    });
                    let _ = update_kit_window_content(
                        failed_popout_host,
                        &workspace,
                        cx,
                        |view, window, cx| {
                            if mounted_receipt.is_current() {
                                view.replace(failed_popout_host, failed_popout_native, window, cx);
                                view.set_popout(false);
                                let restored = view.receipt();
                                if transfer_ticket.is_some()
                                    && let Err(error) = T::restore_editor_transfer(
                                        view,
                                        transfer_ticket,
                                        &source,
                                        &restored,
                                        window,
                                        cx,
                                    )
                                {
                                    T::set_error(view, Some(error));
                                }
                                if T::KIND == utility_mount::UtilityKind::TodoView
                                    && T::popout_error(view).is_none()
                                    && let Some(error) = native_popup_error.clone()
                                {
                                    T::set_error(view, Some(error));
                                }
                                view.set_rehosting(false, cx);
                                if inherited.is_none() {
                                    let error = T::popout_error(view).or(native_popup_error)
                                        .unwrap_or_else(|| format!("Could not show {} window.", T::TITLE));
                                    view.set_error(Some(error));
                                }
                                if !requires_activation && gesture.is_some_and(|gesture| gesture.foreground_authorized)
                                    && root_native.is_some_and(|native| {
                                        current_foreground_identity() == Some(native.identity)
                                    })
                                {
                                    view.focus(window, cx);
                                } else if cold_restore && cold_origin.as_ref().is_some_and(|origin| origin.focus.is_focused(window))
                                    && window.is_window_active() && !window.has_active_dialog(cx)
                                    && root_native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) {
                                    view.focus(window, cx);
                                }
                                cx.notify();
                            }
                        },
                    );
                    if let Some((origin, _)) = inherited.as_ref() {
                        let restored = cx.update(|app| workspace.read(app).receipt());
                        let _ = root.update(cx, |root, cx| origin.abort(root, workspace.entity_id(), &restored, "The destination could not be activated.", cx));
                    }
                    #[cfg(windows)]
                    // Restoring the source issued a fresh mount. Rebind its floating owner too.
                    if inherited.is_none() && matches!(T::KIND,
                        utility_mount::UtilityKind::FileOperationsCenter
                            | utility_mount::UtilityKind::NotificationInbox
                            | utility_mount::UtilityKind::ExplorerTabs)
                    {
                        let _ = root.update(cx, |root, cx| T::recover_to_dock(root, cx));
                    }
                    retire_failed_utility_candidate(&root, window, native, T::KIND, cx).await;
                }
            } else {
                let source_popup = root
                    .update(cx, |root, _| {
                        T::popup(root).map(|popup| (popup.window, popup.native))
                    })
                    .ok()
                    .flatten();
                let Some((popup, popup_native)) = source_popup else {
                    let _ = workspace.update(cx, |view, cx| {
                        T::cancel_editor_transfer(view, transfer_ticket, &source);
                        T::set_rehosting(view, false, cx);
                    });
                    return;
                };
                let _ = root.update(cx, |root, cx| T::drain(root, cx, true));
                let mounted =
                    update_kit_window_content(root_window, &workspace, cx, |view, window, cx| {
                        if !source.is_current()
                            || !view.open()
                            || !view.rehosting()
                            || view.fenced()
                        {
                            return None;
                        }
                        if !view.editor_rehost_ready(cx) {
                            view.set_error(Some("Finish editing before moving this utility.".into()));
                            return None;
                        }
                        view.replace(root_window, root_native, window, cx);
                        view.set_popout(false);
                        let destination = view.receipt();
                        let prepared = if transfer_ticket.is_some() {
                            T::prepare_editor_transfer(
                                view,
                                transfer_ticket,
                                &source,
                                &destination,
                                false,
                                root_native,
                                window,
                                cx,
                            )
                        } else {
                            Ok(())
                        };
                        if let Err(error) = &prepared {
                            T::set_error(view, Some(error.clone()));
                        }
                        Some((destination, prepared.is_ok()))
                    })
                    .ok()
                    .flatten();
                let Some((mount, transfer_ready)) = mounted else {
                    let _ = workspace.update(cx, |view, cx| {
                        T::cancel_editor_transfer(view, transfer_ticket, &source);
                        T::set_rehosting(view, false, cx);
                    });
                    let _ = root.update(cx, |root, cx| {
                        if T::popup(root)
                            .is_some_and(|old| old.window.window_id() == popup.window_id())
                            && source.is_current()
                        {
                            T::reattach(root, cx);
                        }
                    });
                    return;
                };
                let committed = transfer_ready && root
                    .update(cx, |root, cx| {
                        if !T::popup(root)
                            .is_some_and(|old| old.window.window_id() == popup.window_id())
                            || !mount.is_current() || !T::stage_dock(root, &mount, cx)
                        {
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !committed {
                    let prepare_error = (T::KIND == utility_mount::UtilityKind::TodoView && !transfer_ready)
                        .then(|| cx.update(|app| T::popout_error(workspace.read(app))))
                        .flatten();
                    let _ = restore_or_recover_dock_source(
                        &root,
                        &workspace,
                        popup,
                        popup_native,
                        root_window,
                        root_native,
                        &source,
                        &mount,
                        transfer_ticket,
                        Some(prepare_error.unwrap_or_else(|| format!("Could not attach {} to the launcher.", T::TITLE))),
                        cx,
                    );
                    return;
                }
                {
                    let ack = gesture.and_then(|gesture| {
                        visibility.request_utility_visible(T::KIND, gesture, mount.clone())
                    });
                    let Some((ack, accepted)) = ack else {
                        let _ = restore_or_recover_dock_source(
                            &root,
                            &workspace,
                            popup,
                            popup_native,
                            root_window,
                            root_native,
                            &source,
                            &mount,
                            transfer_ticket,
                            Some(format!("Could not show the launcher to dock {}.", T::TITLE)),
                            cx,
                        );
                        return;
                    };
                    ack.wait().await;
                    let revision = accepted.load(Ordering::Acquire);
                    let accepted = revision != 0
                        && mount.is_current()
                        && cx.update(|app| workspace.read(app).editor_rehost_ready(app))
                        && root_native.is_some_and(|native| {
                            super::json_utility::native_host_current(
                                &visibility,
                                revision,
                                Some(native),
                                false,
                            ) && current_foreground_identity() == Some(native.identity)
                        });
                    let mut dock_transfer_error = None;
                    let accepted = if accepted && transfer_ticket.is_some() {
                        let committed = update_kit_window_content(root_window, &workspace, cx, |view, window, cx| {
                            T::accept_dock_visibility_revision(view, revision);
                            let result = T::commit_editor_transfer(
                                view,
                                transfer_ticket,
                                &source,
                                &mount,
                                false,
                                root_native,
                                window,
                                cx,
                            );
                            if let Err(error) = &result {
                                T::set_error(view, Some(error.clone()));
                            }
                            result
                        });
                        if matches!(T::KIND, utility_mount::UtilityKind::TodoView | utility_mount::UtilityKind::NoteTemplates) {
                            dock_transfer_error = committed.as_ref().ok().and_then(|result| result.as_ref().err()).cloned();
                        }
                        matches!(committed, Ok(Ok(())))
                    } else {
                        accepted
                    };
                    if !accepted {
                        let _ = restore_or_recover_dock_source(
                            &root,
                            &workspace,
                            popup,
                            popup_native,
                            root_window,
                            root_native,
                            &source,
                            &mount,
                            transfer_ticket,
                            Some(dock_transfer_error.unwrap_or_else(|| format!("Could not focus the launcher to dock {}.", T::TITLE))),
                            cx,
                        );
                        return;
                    }
                }
                let _ = root.update(cx, |root, cx| {
                    if T::popup(root).is_some_and(|old| old.window.window_id() == popup.window_id())
                    {
                        *T::popup_mut(root) = None;
                        #[cfg(windows)]
                        root.queue_window_level(cx);
                        T::retiring(root).push(RetiringHashWindow {
                            window: popup,
                            native_window: popup_native,
                        });
                        T::remember(root, RememberedPresentation::Docked, cx);
                        cx.notify();
                    }
                });
                let retired = remove_and_wait_for_hash_window(
                    cx,
                    RetiringHashWindow {
                        window: popup,
                        native_window: popup_native,
                    },
                )
                .await;
                if retired {
                    let _ = root.update(cx, |root, _| {
                        T::retiring(root)
                            .retain(|item| item.window.window_id() != popup.window_id())
                    });
                }
                let _ =
                    update_kit_window_content(root_window, &workspace, cx, |view, window, cx| {
                        view.set_rehosting(false, cx);
                        if mount.is_current() {
                            view.after_dock(window, cx);
                        }
                        cx.notify();
                    });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn hosted_query_parking_requires_committed_transfer_without_new_owner_or_blocker() {
        use super::can_park_hosted_query as park;
        for current in [Some(&1), None] {
            assert!(park(&1, current, true, false));
            assert!(!park(&1, current, false, false));
            assert!(!park(&1, current, true, true));
        }
        assert!(!park(&1, Some(&2), true, false));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_native_child_step_search_rebind_rejects_old_manager_and_deferred_reset() {
        use super::{rebind_step_search_mount, utility_mount::MountOwner, UtilitySizeRevision};
        let manager = MountOwner::default();
        let original = manager.attach();
        let mut bound = original.clone();
        let mut pending = Some(UtilitySizeRevision(12));
        let replacement = manager.attach();
        let unrelated = MountOwner::default().attach();
        rebind_step_search_mount(&mut bound, &original, &unrelated, &mut pending);
        assert!(bound.matches(&original) && pending.is_some());
        rebind_step_search_mount(&mut bound, &original, &replacement, &mut pending);
        assert!(bound.matches(&replacement) && bound.is_current());
        assert!(!original.is_current() && pending.is_none());
        pending = Some(UtilitySizeRevision(13));
        let docked = manager.attach();
        rebind_step_search_mount(&mut bound, &original, &docked, &mut pending);
        assert!(bound.matches(&replacement) && pending.is_some());
        rebind_step_search_mount(&mut bound, &replacement, &docked, &mut pending);
        assert!(bound.matches(&docked) && bound.is_current() && pending.is_none());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_native_child_retirement_respects_reset_and_isolates_picker_sizes() {
        use multi_launcher::settings::{Settings, UtilityDialogSizes};
        use super::*;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json").to_string_lossy().into_owned();
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        settings.save(&path).unwrap();
        let workers = SettingsSaveWorkerRegistry::default();
        let store = Mutex::new(UtilitySizeStore::new(path, workers.clone(), UtilityDialogSizes::default()));
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 0, process_id: 0, thread_id: 0 } };
        let save = |kind: MacroChildKind, sequence, width| {
            let bounds = PhysicalWindowRect { left: 50, top: 60, right: 50 + width, bottom: 560 };
            save_child_geometry(&store, kind.key(), kind.sizes().0, native, (UtilityNativeGeometrySample {
                position: bounds, position_scale: 1., position_sequence: sequence,
                size: Some(bounds), size_sequence: Some(sequence),
            }, None))
        };
        for (index, kind) in MacroChildKind::ALL.into_iter().filter(|kind| !kind.restore_only()).enumerate() {
            let key = UtilityToolKey::parse(kind.key()).unwrap();
            let width = 700 + index as i32 * 20;
            assert!(save(kind, 4, 650));
            store.lock().unwrap().reset(key, 6).unwrap();
            assert!(!save(kind, 5, 670));
            assert!(save(kind, 8, width));
            assert!(!save(kind, 7, 680));
        }
        for (index, kind) in MacroChildKind::ALL.into_iter().filter(|kind| !kind.restore_only()).enumerate() {
            let key = UtilityToolKey::parse(kind.key()).unwrap();
            let saved = store.lock().unwrap().effective_native_geometry(key).unwrap();
            assert_eq!(saved.size.width, 700. + index as f32 * 20.);
        }
        workers.join_all();
    }

    #[::core::prelude::v1::test]
    fn mkmacro_native_child_prompts_only_restore_and_preserve_later_resizes() {
        use super::{MacroChildKind, prompt_reset_current};
        let restore_only = MacroChildKind::ALL.into_iter().filter(|kind| kind.restore_only()).collect::<Vec<_>>();
        assert_eq!(restore_only, [MacroChildKind::Parameters, MacroChildKind::RuntimePrompt]);
        assert!(prompt_reset_current(None, Some(10)));
        assert!(prompt_reset_current(Some(9), Some(10)));
        assert!(!prompt_reset_current(Some(11), Some(10)));
        assert!(!prompt_reset_current(None, None));
        assert!(prompt_reset_current(Some(11), Some(12)));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_native_child_routes_keep_stock_sizes_and_distinct_registered_keys() {
        use super::{DedicatedResetHost, MacroChildKind, UtilityToolKey};
        let stock = [
            ("mkmacro-step-search", (820., 540.), (320., 220.)),
            ("mkmacro-window-picker", (720., 600.), (320., 240.)),
            ("mkmacro-launcher-picker", (680., 600.), (320., 240.)),
            ("mkmacro-recording-annotation", (420., 180.), (280., 140.)),
            ("mkmacro-parameters", (460., 440.), (360., 240.)),
            ("mkmacro-runtime-prompt", (420., 150.), (1., 1.)),
        ];
        for (kind, (name, factory, minimum)) in MacroChildKind::ALL.into_iter().zip(stock) {
            let key = UtilityToolKey::parse(name).unwrap();
            assert_eq!(DedicatedResetHost::MacroChild(kind).key(), key.as_str());
            assert_eq!(kind.sizes(), (factory, minimum));
        }
    }

    #[::core::prelude::v1::test]
    fn calculation_pad_native_geometry_routes_use_distinct_catalog_keys_and_factory_sizes() {
        use super::{DedicatedResetHost, PadChildKind, UtilityToolKey};
        let expected = [
            ("calculation-pad-charts", (560.0, 500.0), (320.0, 240.0)),
            ("calculation-pad-dependencies", (560.0, 500.0), (320.0, 240.0)),
            ("calculation-pad-reference", (620.0, 540.0), (360.0, 280.0)),
            ("calculation-pad-sensitivity", (560.0, 500.0), (320.0, 240.0)),
        ];
        for (kind, (key, client, minimum)) in PadChildKind::ALL.into_iter().zip(expected) {
            let registered = UtilityToolKey::parse(key).unwrap();
            assert_eq!(DedicatedResetHost::CalculationPadChild(kind).key(), registered.as_str());
            let (actual_client, actual_minimum) = kind.native_sizes();
            assert_eq!((actual_client.width, actual_client.height), client);
            assert_eq!((actual_minimum.width, actual_minimum.height), minimum);
        }
    }

    #[::core::prelude::v1::test]
    fn calculation_pad_native_geometry_rejects_retired_mount_and_other_window() {
        use super::*;
        let owner = utility_mount::MountOwner::default();
        let original = owner.attach();
        let window = WindowId::from(10);
        let native = NativeWindow {
            identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 },
        };
        assert!(reset_shell_is_current(&original, &original, window, window, native, native));

        let replacement = owner.attach();
        assert!(!reset_shell_is_current(&original, &replacement, window, window, native, native));
        assert!(!reset_shell_is_current(&original, &original, window, window, native, native));
        assert!(!reset_shell_is_current(&replacement, &replacement, window, WindowId::from(11), native, native));
        let other_native = NativeWindow { identity: ForegroundIdentity { hwnd: 2, ..native.identity } };
        assert!(!reset_shell_is_current(&replacement, &replacement, window, window, native, other_native));
        let sibling_owner = utility_mount::MountOwner::default();
        let sibling = sibling_owner.attach();
        assert!(!reset_shell_is_current(&replacement, &sibling, window, window, native, native));
        assert!(reset_shell_is_current(&replacement, &replacement, window, window, native, native));
        owner.retire();
        assert!(!reset_shell_is_current(&replacement, &replacement, window, window, native, native));
    }

    #[::core::prelude::v1::test]
    fn calculation_pad_native_geometry_retirement_respects_reset_and_newer_resize() {
        use multi_launcher::settings::{Settings, UtilityDialogSizes};
        use super::*;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let path = path.to_string_lossy().into_owned();
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        settings.save(&path).unwrap();

        let workers = SettingsSaveWorkerRegistry::default();
        let store = Mutex::new(UtilitySizeStore::new(path, workers.clone(), UtilityDialogSizes::default()));
        let kind = PadChildKind::Charts;
        let key = UtilityToolKey::parse(kind.key()).unwrap();
        let sibling = UtilityToolKey::parse(PadChildKind::Sensitivity.key()).unwrap();
        let native = NativeWindow {
            identity: ForegroundIdentity { hwnd: 0, process_id: 0, thread_id: 0 },
        };
        let sample = |sequence, width| {
            let bounds = PhysicalWindowRect { left: 50, top: 60, right: 50 + width, bottom: 560 };
            (UtilityNativeGeometrySample {
                position: bounds, position_scale: 1.0, position_sequence: sequence,
                size: Some(bounds), size_sequence: Some(sequence),
            }, None)
        };
        assert!(save_pad_child_geometry(&store, kind, native, sample(4, 600)));
        store.lock().unwrap().reset(key, 6).unwrap();
        assert!(!save_pad_child_geometry(&store, kind, native, sample(5, 640)));
        assert_eq!(store.lock().unwrap().effective_native_geometry(key), None);

        assert!(save_pad_child_geometry(&store, kind, native, sample(8, 720)));
        assert!(!save_pad_child_geometry(&store, kind, native, sample(7, 680)));
        assert_eq!(store.lock().unwrap().effective_native_geometry(key).unwrap().size.width, 720.0);
        assert_eq!(store.lock().unwrap().effective_native_geometry(sibling), None);
        workers.join_all();
    }

    #[::core::prelude::v1::test]
    fn gesture_child_reset_identity_requires_exact_live_owner() {
        use super::{Arc, AtomicBool, AtomicU64, EntityId, GestureChildIdentity as Identity, Ordering};
        let lease = Arc::new(AtomicBool::new(true));
        let binding = Identity::Binding(EntityId::from(3), lease.clone());
        assert!(binding.matches_current(&Identity::Binding(EntityId::from(3), lease.clone())));
        assert!(!binding.matches_current(&Identity::Binding(EntityId::from(4), lease.clone())));
        assert!(!binding.matches_current(&Identity::Binding(EntityId::from(3), Arc::new(AtomicBool::new(true)))));
        lease.store(false, Ordering::Release);
        assert!(!binding.matches_current(&binding));

        let activation = Arc::new(AtomicU64::new(1));
        let picker = Identity::Picker(7, activation.clone());
        activation.fetch_add(1, Ordering::AcqRel);
        assert!(picker.matches_current(&Identity::Picker(7, activation.clone())));
        assert!(!picker.matches_current(&Identity::Picker(8, activation.clone())));
        assert!(!picker.matches_current(&Identity::Picker(7, Arc::new(AtomicU64::new(2)))));
        assert!(!picker.matches_current(&binding));
    }

    #[::core::prelude::v1::test]
    fn deferred_native_reset_waits_for_gesture_end_and_is_taken_once() {
        use super::{take_ready_hosted_reset, UtilitySizeRevision};
        let revision = UtilitySizeRevision(7);
        let mut pending = Some(revision);
        assert_eq!(take_ready_hosted_reset(&mut pending, true), None);
        assert_eq!(pending, Some(revision));
        assert_eq!(take_ready_hosted_reset(&mut pending, false), Some(revision));
        assert_eq!(take_ready_hosted_reset(&mut pending, false), None);
    }

    #[test]
    fn file_popout_commit_requires_live_native_activation_before_kit_notification() {
        use super::{cold_destination_active as active, utility_mount::UtilityKind};
        for kind in [
            UtilityKind::SearchReplace,
            #[cfg(windows)]
            UtilityKind::FileOperationsCenter,
        ] {
            assert!(active(kind, false, true, || true));
            assert!(!active(kind, true, false, || true));
            assert!(!active(kind, true, true, || false));
        }
        assert!(!active(UtilityKind::Json, false, true, || true));
        assert!(active(UtilityKind::Json, true, false, || false));
    }

    #[test]
    fn gesture_reveal_rejects_prompt_menu_or_replaced_source_native() {
        use super::utility_mount::UtilityKind;
        assert!(super::strict_file_origin(UtilityKind::SearchReplace));
        #[cfg(windows)]
        assert!(super::strict_file_origin(UtilityKind::FileOperationsCenter));
        assert!(!super::strict_file_origin(UtilityKind::FileLock));
        use super::reveal_source_window_current as current;
        assert!(current(true, false, false, true));
        assert!(!current(true, true, false, true));
        assert!(!current(true, false, true, true));
        assert!(!current(true, false, false, false));
        // Ordinary reveal retains its existing source policy.
        assert!(current(false, true, true, false));
    }

    #[test]
    fn clipboard_modify_size_respects_utility_preference_and_retained_geometry() {
        use multi_launcher::settings::{ClipboardModifyPluginSettings, PreferredWindowSize, UtilitySizePreference};
        use super::{clipboard_modify_initial_geometry, clipboard_modify_initial_size, default_popup_geometry, NativeWindowMetrics, NativeWindowRect};

        let settings = ClipboardModifyPluginSettings {
            dialog_width: 777.0,
            dialog_height: 555.0,
            ..Default::default()
        };
        assert_eq!(clipboard_modify_initial_size(UtilitySizePreference::Missing, &settings), (777.0, 555.0));
        assert_eq!(clipboard_modify_initial_size(UtilitySizePreference::Reset, &settings), (900.0, 640.0));
        assert_eq!(clipboard_modify_initial_size(UtilitySizePreference::Unsupported, &settings), (900.0, 640.0));
        let preferred = PreferredWindowSize::new(1000.0, 700.0).unwrap();
        assert_eq!(clipboard_modify_initial_size(UtilitySizePreference::Preferred(preferred), &settings), (1000.0, 700.0));
        let metrics = NativeWindowMetrics {
            outer: NativeWindowRect { left: 0, top: 0, right: 1906, bottom: 1052 },
            client_width: 1904,
            client_height: 1020,
            scale_factor: 1.0,
        };
        let saved = default_popup_geometry(metrics, (1100.0, 720.0)).unwrap();
        assert_eq!(clipboard_modify_initial_geometry(Some(saved), (777.0, 555.0), || unreachable!()), Some(saved));
        assert!(clipboard_modify_initial_geometry(None, (777.0, 555.0), || Some(metrics)).is_some());
    }

    fn assert_file_popup_geometry<T: super::HostedUtility>(
        outer_size: (f32, f32),
        position: (f32, f32),
    ) {
        use super::{
            NativeWindowMetrics, NativeWindowRect, default_popup_geometry, initial_native_popup_geometry,
        };

        let metrics = NativeWindowMetrics {
            outer: NativeWindowRect { left: 0, top: 0, right: 1906, bottom: 1052 },
            client_width: 1904,
            client_height: 1020,
            scale_factor: 1.0,
        };
        let fresh = initial_native_popup_geometry::<T>(None, || Some(metrics)).unwrap();
        assert_eq!((fresh.size.width, fresh.size.height), outer_size);
        assert_eq!((fresh.position.x, fresh.position.y), position);

        let saved = default_popup_geometry(metrics, (1100.0, 720.0)).unwrap();
        assert_eq!(
            initial_native_popup_geometry::<T>(Some(saved), || unreachable!()),
            Some(saved)
        );
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn downloads_triage_uses_registered_checked_popup_and_saved_bounds() {
        use super::super::downloads_triage::DownloadsTriageView;
        use super::{HostedUtility, UtilityToolKey, requires_checked_native_host};

        assert_eq!(DownloadsTriageView::KEY, "downloads-triage");
        assert!(UtilityToolKey::parse(DownloadsTriageView::KEY).is_ok());
        assert!(requires_checked_native_host(DownloadsTriageView::KIND));
        assert_file_popup_geometry::<DownloadsTriageView>((862., 712.), (522., 170.));
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn inbox_uses_registered_checked_popup_and_saved_bounds() {
        use super::super::notification_inbox::InboxView;
        use super::{HostedUtility, UtilityToolKey, requires_checked_native_host};

        assert_eq!(InboxView::KEY, "notification-inbox");
        assert!(UtilityToolKey::parse(InboxView::KEY).is_ok());
        assert!(requires_checked_native_host(InboxView::KIND));
        assert_file_popup_geometry::<InboxView>((762., 672.), (572., 190.));
    }

    #[test]
    fn note_templates_use_checked_native_host_and_independent_saved_bounds() {
        use super::super::note_templates::Templates;
        use super::{HostedUtility, UtilityToolKey, requires_checked_native_host};
        assert_eq!(Templates::KEY, "note-templates");
        assert_eq!(Templates::MINIMUM, (320., 220.));
        assert!(UtilityToolKey::parse(Templates::KEY).is_ok());
        assert!(requires_checked_native_host(Templates::KIND));
        assert_file_popup_geometry::<Templates>((522., 392.), (692., 330.));
    }

    #[test]
    fn generator_popups_use_distinct_checked_hosts_and_restore_saved_bounds() {
        use super::super::{password_generator::PasswordGeneratorPresenter, qr_generator::QrGeneratorView};
        use super::{HostedUtility, UtilityToolKey, requires_checked_native_host};
        assert_eq!(QrGeneratorView::KEY, "qr-generator");
        assert_eq!(PasswordGeneratorPresenter::KEY, "password-generator");
        for (kind, key) in [
            (QrGeneratorView::KIND, QrGeneratorView::KEY),
            (PasswordGeneratorPresenter::KIND, PasswordGeneratorPresenter::KEY),
        ] {
            assert!(UtilityToolKey::parse(key).is_ok());
            assert!(requires_checked_native_host(kind));
        }
        assert_file_popup_geometry::<QrGeneratorView>((622., 732.), (642., 160.));
        assert_file_popup_geometry::<PasswordGeneratorPresenter>((622., 612.), (642., 220.));
    }

    #[test]
    fn screen_recorder_setup_uses_checked_host_and_its_own_reset_geometry() {
        use super::super::screen_recorder_setup::ScreenRecorderSetup;
        use super::{HostedUtility, UtilityToolKey, requires_checked_native_host};

        assert_eq!(ScreenRecorderSetup::KEY, "screen-recording");
        assert!(UtilityToolKey::parse(ScreenRecorderSetup::KEY).is_ok());
        assert!(requires_checked_native_host(ScreenRecorderSetup::KIND));
        assert_eq!(ScreenRecorderSetup::INITIAL, (480., 470.));
        assert_eq!(ScreenRecorderSetup::MINIMUM, (400., 340.));
        assert_file_popup_geometry::<ScreenRecorderSetup>((482., 502.), (712., 275.));
    }

    #[test]
    fn mkmacro_child_popups_use_distinct_registered_keys_and_restore_saved_bounds() {
        use super::super::mkmacro::children::NativeChild;
        use super::{HostedUtility, UtilityToolKey};
        type Catalog = NativeChild<false>;
        type Editor = NativeChild<true>;
        assert_eq!(<Catalog as HostedUtility>::KEY, "mkmacro-action-catalog");
        assert_eq!(<Editor as HostedUtility>::KEY, "mkmacro-action-editor");
        for key in [Catalog::TOOL, Editor::TOOL] {
            assert!(UtilityToolKey::parse(key).is_ok());
        }
        assert_eq!(Catalog::MINIMUM, (320., 220.));
        assert_eq!(Editor::MINIMUM, (320., 260.));
        assert_file_popup_geometry::<Catalog>((522., 612.), (692., 220.));
        assert_file_popup_geometry::<Editor>((642., 752.), (632., 150.));
    }

    #[test]
    fn folder_size_popup_uses_stock_client_size_unless_bounds_are_saved() {
        use super::super::folder_size::FolderSizeView;
        assert_file_popup_geometry::<FolderSizeView>((902.0, 652.0), (502.0, 200.0));
    }

    #[test]
    fn file_lock_popup_uses_stock_client_size_unless_bounds_are_saved() {
        use super::super::file_lock::FileLockView;
        assert_file_popup_geometry::<FileLockView>((762.0, 552.0), (572.0, 250.0));
    }

    #[cfg(windows)]
    #[test]
    fn file_operations_center_popup_requires_checked_native_host_and_stock_geometry() {
        use super::super::file_operations_center::FileOperationsCenterView;
        assert!(super::requires_checked_native_host(utility_mount::UtilityKind::FileOperationsCenter));
        assert_file_popup_geometry::<FileOperationsCenterView>((802., 682.), (552., 185.));
    }

    #[test]
    fn snippets_popup_uses_stock_client_size_unless_bounds_are_saved() {
        use super::super::snippets::SnippetsView;
        assert!(!super::requires_checked_native_host(utility_mount::UtilityKind::Snippets));
        assert_file_popup_geometry::<SnippetsView>((602., 532.), (652., 260.));
    }

    #[test]
    fn folder_size_placement_keeps_existing_native_host_policies() {
        use super::super::{clipboard_history::ClipboardHistory, file_search::FileSearchView};
        use super::{initial_native_popup_geometry, requires_checked_native_host};

        assert!(!requires_checked_native_host(utility_mount::UtilityKind::FolderSize));
        assert!(!requires_checked_native_host(utility_mount::UtilityKind::FileLock));
        assert!(initial_native_popup_geometry::<ClipboardHistory>(None, || unreachable!()).is_none());
        let mut queried = false;
        let missing = initial_native_popup_geometry::<FileSearchView>(None, || {
            queried = true;
            None
        });
        assert!(queried && missing.is_none());
    }

    #[test]
    fn default_popup_keeps_client_size_and_centers_in_logical_coordinates() {
        use super::{NativeWindowMetrics, NativeWindowRect, default_popup_geometry};

        let metrics = NativeWindowMetrics {
            outer: NativeWindowRect { left: -1600, top: 0, right: 0, bottom: 1000 },
            client_width: 1576,
            client_height: 940,
            scale_factor: 1.5,
        };
        let geometry = default_popup_geometry(metrics, (720.0, 420.0)).unwrap();
        assert_eq!(geometry.size.width, 736.0);
        assert_eq!(geometry.size.height, 460.0);
        assert!((geometry.position.x * 1.5 + 1352.0).abs() < 0.01);
        assert!((geometry.position.y * 1.5 - 155.0).abs() < 0.01);
    }
    use super::super::{
        ForegroundIdentity, HashWakeSignal, NativeWindow, RootVisibilityRequest, hash_dock,
        utility_mount,
    };
    use super::{inherited_popup_target_allowed, shell_geometry_mount_is_current};
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };
    #[test]
    fn inherited_popup_requires_live_presented_modal_free_target() {
        assert!(inherited_popup_target_allowed(true, true, true, true));
        assert!(!inherited_popup_target_allowed(false, true, true, true));
        assert!(!inherited_popup_target_allowed(true, false, true, true));
        assert!(!inherited_popup_target_allowed(true, true, false, true));
        assert!(!inherited_popup_target_allowed(true, true, true, false));
    }
    #[test]
    fn geometry_reattachment_requires_current_popup_mount() {
        let owner = utility_mount::MountOwner::default();
        let receipt = owner.attach();
        assert!(shell_geometry_mount_is_current(true, &receipt));
        assert!(!shell_geometry_mount_is_current(false, &receipt));
        owner.attach();
        assert!(!shell_geometry_mount_is_current(true, &receipt));
    }
    #[test]
    fn json_dock_receipt_requires_current_mount_and_visibility_revision() {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let gesture = hash_dock::Gesture {
            source: NativeWindow {
                identity: ForegroundIdentity {
                    hwnd: 1,
                    process_id: 2,
                    thread_id: 3,
                },
            },
            foreground_authorized: true,
            visibility_revision: 5,
        };
        let signal = Arc::new(HashWakeSignal::default());
        let request = RootVisibilityRequest::DockUtility(
            utility_mount::UtilityKind::Json,
            hash_dock::UtilityReveal {
                gesture,
                mount: mount.clone(),
                acknowledgement: hash_dock::UtilityAcknowledgement {
                    signal,
                    accepted_revision: Arc::new(AtomicU64::new(0)),
                },
            },
        );
        assert!(request.is_current(5, false, false));
        assert!(!request.is_current(6, false, false));
        assert!(!request.is_current(5, false, true));
        owner.retire();
        assert!(!request.is_current(5, false, false));
    }
    #[test]
    fn json_dock_acknowledgement_records_only_explicit_acceptance() {
        let signal = Arc::new(HashWakeSignal::default());
        let revision = Arc::new(AtomicU64::new(0));
        let denied = hash_dock::UtilityAcknowledgement {
            signal: signal.clone(),
            accepted_revision: revision.clone(),
        };
        drop(denied);
        assert_eq!(revision.load(Ordering::Acquire), 0);
        let accepted = hash_dock::UtilityAcknowledgement {
            signal: Arc::new(HashWakeSignal::default()),
            accepted_revision: revision.clone(),
        };
        accepted.accept(7);
        drop(accepted);
        assert_eq!(revision.load(Ordering::Acquire), 7);
    }
}
