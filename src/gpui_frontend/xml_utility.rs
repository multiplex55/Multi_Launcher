//! Retained XML Source workspace and its single engine owner.
use super::*;

mod floating;
mod transfer;
pub(super) use floating::{DEFAULT_SIZE, KEY, MAX_SIZE, MIN_SIZE, render_frame};

const TITLE: &str = "XML Toolkit";
use multi_launcher::commands::{XmlToolkitCommand, XmlToolkitCommandHost};
use multi_launcher::xml_toolkit_engine::{XmlFormatMode, XmlNodeDetailKind, XmlNodeId};
use multi_launcher::xml_toolkit_session::{
    XmlDetailIntent, XmlDetailStatus, XmlEngineSession, XmlNodeDetailOutput, XmlNodeDetailRequest,
    XmlNodeSelection, XmlOutputStatus, XmlParseStatus, XmlSchemaRevision, XmlSessionSnapshot,
    XmlSourceRevision, XmlTreeStatus, XmlXPathQueryRequest,
};
use multi_launcher::xml_tree_model::{default_detail_kind, XmlToolkitTreeViewState};
use multi_launcher::xml_xpath_model::{VisibleXPathStatus, XmlToolkitXPathViewState};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let plugin = multi_launcher::plugins::xml_toolkit::XmlToolkitPlugin;
    search_providers::search_routed(
        [&plugin as &dyn multi_launcher::plugin::Plugin],
        query,
        enabled,
        caps,
    )
    .iter()
    .any(|(name, row)| name == "xml_toolkit" && row == action)
}

fn gesture_xml_row_current(results: &LauncherSearchResults, query: &str, expected: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    results.resolve_result(generation, 0, query).is_some_and(|row| row == *expected
        && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "xml_toolkit")
        && row.action.action == "xml:open" && row.action.args.is_none()
        && provider_is_current(&effective, &row.action, enabled, caps)
        && multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters))
}

struct GestureXmlOpen {
    receipt: gesture_query::GestureXmlOpenReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
}

struct ProvisionalXmlOpen {
    owner: EntityId,
    retained: bool,
    mount: utility_mount::MountReceipt,
}

fn xml_gesture_popup_allowed(mounted: bool, native: bool, idle: bool, modal: bool, prompt: bool, menu: bool) -> bool {
    mounted && native && idle && !modal && !prompt && !menu
}

fn xml_gesture_restore_current<T: PartialEq>(owner: T, current: Option<T>, retired: bool) -> bool {
    current == Some(owner) && retired
}

fn xml_gesture_popup_current(view: &XmlWorkspace, mount: &utility_mount::MountReceipt, native: NativeWindow,
    window: &mut Window, cx: &mut Context<XmlWorkspace>) -> bool {
    let contexts = window.context_stack();
    xml_gesture_popup_allowed(mount.is_current() && mount.matches(&view.mount) && !view.rehosting
        && view.is_mounted_in(window.window_handle().window_id(), true),
        checked_native_window(window).ok().flatten() == Some(native) && checked_hash_popup_visible(native),
        view.transfer_effects_idle(), window.has_active_dialog(cx) || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog"),
        window.has_active_prompt(), context_stack_has_primary(&contexts, "PopupMenu"))
}
fn clipboard_receipt_current(
    mount: &utility_mount::MountReceipt,
    current: u64,
    expected: u64,
    host_current: bool,
) -> bool {
    mount.is_current() && current == expected && host_current
}
#[derive(Debug, PartialEq, Eq)]
enum StartupDisposition {
    Accept,
    Reap,
    Retry,
    Failure,
    Retire,
}
fn startup_disposition(
    open: bool,
    cancelled: bool,
    fenced: bool,
    success: bool,
) -> StartupDisposition {
    if success {
        if open && !cancelled && !fenced {
            StartupDisposition::Accept
        } else {
            StartupDisposition::Reap
        }
    } else if open && cancelled && !fenced {
        StartupDisposition::Retry
    } else if open && !fenced {
        StartupDisposition::Failure
    } else {
        StartupDisposition::Retire
    }
}
fn current_source_revision(
    accepted: Option<XmlSourceRevision>,
    snapshot: Option<XmlSourceRevision>,
) -> bool {
    accepted.is_some() && accepted == snapshot
}
#[derive(Default)]
struct OpenHost(bool);
impl XmlToolkitCommandHost for OpenHost {
    fn open_xml_toolkit(&mut self) {
        self.0 = true;
    }
}

#[derive(Clone, Copy)]
enum ClipboardIntent {
    Paste,
    Source,
    Output,
    Tree,
    Scalar,
}
fn output_receipt_current(current: u64, expected: u64) -> bool {
    current == expected
}
fn format_feedback(mode: XmlFormatMode) -> &'static str {
    match mode {
        XmlFormatMode::Pretty => "Formatting current XML…",
        XmlFormatMode::Minify => "Minifying current XML…",
    }
}
fn format_complete_feedback(mode: XmlFormatMode) -> &'static str {
    match mode {
        XmlFormatMode::Pretty => "Formatted XML output is ready.",
        XmlFormatMode::Minify => "Minified XML output is ready.",
    }
}
fn workspace_feedback(feedback: Option<&str>, snapshot: Option<&XmlSessionSnapshot>) -> Option<String> {
    if let Some(feedback) = feedback {
        return Some(feedback.to_owned());
    }
    let snapshot = snapshot?;
    match &snapshot.output {
        XmlOutputStatus::Empty => None,
        XmlOutputStatus::Pending(mode) => Some(format_feedback(*mode).into()),
        XmlOutputStatus::Ready(_) => multi_launcher::xml_source::current_output(snapshot)
            .map(|output| format_complete_feedback(output.mode).into()),
        XmlOutputStatus::Failed(error) => Some(format!(
            "XML output failed: {}",
            multi_launcher::xml_source::xml_error_message(error)
        )),
    }
}
fn pump_needed(snapshot_pending: bool, tree_service_due: bool) -> bool {
    snapshot_pending || tree_service_due
}
fn snapshot_pending(snapshot: &XmlSessionSnapshot) -> bool {
    matches!(snapshot.parse, XmlParseStatus::Pending)
        || matches!(snapshot.output, XmlOutputStatus::Pending(_))
        || matches!(
            snapshot.schema.status,
            multi_launcher::xml_toolkit_session::XmlSchemaStatus::Pending(_)
        )
        || matches!(snapshot.tree, XmlTreeStatus::Pending)
        || matches!(snapshot.detail, XmlDetailStatus::Pending(_))
        || matches!(
            snapshot.xpath,
            multi_launcher::xml_toolkit_session::XmlXPathStatus::Pending(_)
        )
}
#[derive(Clone, Copy)]
enum XmlPickerKind {
    Schema,
    Open,
    SaveSource,
    SaveOutput,
}
#[derive(Clone)]
struct XmlReadReceipt {
    mount: utility_mount::MountReceipt,
    source_epoch: u64,
    source_revision: Option<XmlSourceRevision>,
    owner: NativeWindow,
    visibility_revision: u64,
    popout: bool,
    root_window: AnyWindowHandle,
    open_focus: Option<FocusHandle>,
}
struct XmlReviewJump {
    id: u64,
    presentation: u64,
    mount: utility_mount::MountReceipt,
    receipt: XmlReadReceipt,
    core: super::scoped_jump::ScopedJump,
    cancel: FocusHandle,
    replace: FocusHandle,
    transfer: FocusHandle,
}
struct XmlSaveReview {
    path: std::path::PathBuf,
    payload: Arc<str>,
    source_epoch: u64,
    source_revision: Option<XmlSourceRevision>,
}
enum Engine {
    Idle,
    Starting { cancel: bool },
    Active(XmlEngineSession),
    Closing(XmlEngineSession),
}
pub(super) struct XPathBinding {
    pub(super) id: u64,
    pub(super) prefix: Entity<InputState>,
    pub(super) uri: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}
pub(super) struct XmlMount {
    pub(super) input: Entity<TextareaState>,
    pub(super) jump: super::xml_jump::XmlJump,
    pub(super) focus: FocusHandle,
    resize: FocusHandle,
    return_focus: Option<FocusHandle>,
    output_focus: FocusHandle,
    tree_focus: FocusHandle,
    pub(super) xpath_focus: FocusHandle,
    schema_focus: FocusHandle,
    pub(super) xpath_expression: Entity<InputState>,
    pub(super) xpath_bindings: Vec<XPathBinding>,
    pub(super) xpath_scroll: gpui_kit::UniformListScrollHandle,
    pub(super) tree_scroll: gpui_kit::UniformListScrollHandle,
    pub(super) workspace_scroll: gpui_kit::ScrollHandle,
    pub(super) tree_available: f32,
    pub(super) xpath_available: f32,
    pub(super) root_window: AnyWindowHandle,
    native: Option<NativeWindow>,
    _subscriptions: Vec<Subscription>,
    xpath_subscription: Option<Subscription>,
}
impl std::ops::Deref for XmlWorkspace {
    type Target = XmlMount;
    fn deref(&self) -> &Self::Target {
        &self.host
    }
}
impl std::ops::DerefMut for XmlWorkspace {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.host
    }
}

pub(super) struct XmlWorkspace {
    pub(super) open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    activation_revision: Arc<AtomicU64>,
    pub(super) host: XmlMount,
    source: String,
    owner: utility_mount::MountOwner,
    transfer: Option<transfer::XmlTransfer>,
    gesture_open: Option<GestureXmlOpen>,
    provisional_open: Option<ProvisionalXmlOpen>,
    pub(super) mount: utility_mount::MountReceipt,
    epoch: Arc<AtomicU64>,
    output_epoch: Arc<AtomicU64>,
    pub(super) output_tab: bool,
    pub(super) tree_tab: bool,
    pub(super) xpath_tab: bool,
    pub(super) schema_tab: bool,
    pub(super) schema_picker: bool,
    file_read_pending: bool,
    file_write_pending: bool,
    save_review: Option<(u64, XmlSaveReview)>,
    next_save_review: u64,
    review_presentation: super::xml_save::ReviewPresentation,
    review_jump: Option<XmlReviewJump>,
    review_shell: Option<FocusHandle>,
    review_shortcut: Option<Subscription>,
    review_transfer: bool,
    next_file_request: u64,
    schema_path_draft: Option<std::path::PathBuf>,
    pub(super) xpath: XmlToolkitXPathViewState,
    pub(super) xpath_namespaces_open: bool,
    xpath_epoch: Arc<AtomicU64>,
    pub(super) tree: XmlToolkitTreeViewState,
    tree_epoch: Arc<AtomicU64>,
    tree_service_due: bool,
    tree_copy_visibility: Option<u64>,
    tree_copy_request: Option<XmlNodeDetailRequest>,
    engine: Engine,
    accepted_revision: Option<XmlSourceRevision>,
    pumping: bool,
    shutdown_error: Option<String>,
    pub(super) clipboard_pending: bool,
    pub(super) feedback: Option<String>,
    pub(super) geometry_error: Option<String>,
    pub(super) root: WeakEntity<RootWindow>,
    visibility: RootVisibility,
    pub(super) admission: Arc<RestartAdmission>,
    activity: multi_launcher::activity::ActivityCenter,
}
impl XmlMount {
    fn new(
        window: &mut Window,
        cx: &mut Context<XmlWorkspace>,
        receipt: &utility_mount::MountReceipt,
        root_window: AnyWindowHandle,
        native: Option<NativeWindow>,
        jump_controller: JumpModeController,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 12)
                .placeholder("Paste or type XML here")
        });
        let source_receipt = receipt.clone();
        let subscription = cx.subscribe(
            &input,
            move |this: &mut XmlWorkspace,
                  input: Entity<TextareaState>,
                  event: &InputEvent,
                  cx: &mut Context<XmlWorkspace>| {
                if !source_receipt.is_current()
                    || !source_receipt.matches(&this.mount)
                    || !this.open
                    || this.schema_picker
                    || this.rehosting
                    || !this.mount.is_current()
                    || !matches!(event, InputEvent::Change)
                    || this.admission.is_fenced()
                {
                    return;
                }
                let value = input.read(cx).value().to_string();
                if this.source != value {
                    this.epoch.fetch_add(1, Ordering::AcqRel);
                    this.source = value;
                    this.feedback = None;
                    this.submit(cx);
                }
            },
        );
        let xpath_expression =
            cx.new(|cx| InputState::new(window, cx).placeholder("//item[@id='example']"));
        let focus = cx.focus_handle();
        let focus_receipt = receipt.clone();
        let focus_sub = cx.on_focus_out(&focus, window, move |view: &mut XmlWorkspace, _, _, cx| { if focus_receipt.is_current() && focus_receipt.matches(&view.mount) { view.retire_jump(cx); } });
        let jump = super::xml_jump::XmlJump::new(jump_controller, cx);
        Self {
            input,
            jump,
            focus,
            resize: cx.focus_handle(),
            return_focus: None,
            output_focus: cx.focus_handle(),
            tree_focus: cx.focus_handle(),
            xpath_focus: cx.focus_handle(),
            schema_focus: cx.focus_handle(),
            xpath_expression,
            xpath_bindings: Vec::new(),
            xpath_scroll: gpui_kit::UniformListScrollHandle::default(),
            tree_scroll: gpui_kit::UniformListScrollHandle::default(),
            workspace_scroll: gpui_kit::ScrollHandle::new(),
            tree_available: 400.,
            xpath_available: 400.,
            root_window,
            native,
            _subscriptions: vec![subscription, focus_sub],
            xpath_subscription: None,
        }
    }
}
impl XmlWorkspace {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        root_window: AnyWindowHandle,
        native: Option<NativeWindow>,
        visibility: RootVisibility,
        admission: Arc<RestartAdmission>,
        activity: multi_launcher::activity::ActivityCenter,
        jump_controller: JumpModeController,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let host = XmlMount::new(window, cx, &mount, root_window, native, jump_controller);
        Self {
            open: false,
            popout: false,
            rehosting: false,
            activation_revision: Arc::new(AtomicU64::new(0)),
            host,
            source: String::new(),
            owner,
            transfer: None,
            gesture_open: None,
            provisional_open: None,
            mount,
            epoch: Arc::new(AtomicU64::new(1)),
            output_epoch: Arc::new(AtomicU64::new(1)),
            output_tab: false,
            tree_tab: false,
            xpath_tab: false,
            schema_tab: false,
            schema_picker: false,
            file_read_pending: false,
            file_write_pending: false,
            save_review: None,
            next_save_review: 0,
            review_presentation: Default::default(),
            review_jump: None,
            review_shell: None,
            review_shortcut: None,
            review_transfer: false,
            next_file_request: 0,
            schema_path_draft: None,
            xpath: XmlToolkitXPathViewState::default(),
            xpath_namespaces_open: false,
            xpath_epoch: Arc::new(AtomicU64::new(1)),
            tree: XmlToolkitTreeViewState::default(),
            tree_epoch: Arc::new(AtomicU64::new(1)),
            tree_service_due: false,
            tree_copy_visibility: None,
            tree_copy_request: None,
            engine: Engine::Idle,
            accepted_revision: None,
            pumping: false,
            shutdown_error: None,
            clipboard_pending: false,
            feedback: None,
            geometry_error: None,
            root,
            visibility,
            admission,
            activity,
        }
    }
    pub(super) fn pin_activation_guard(&self) -> (Arc<AtomicU64>, u64) {
        (self.activation_revision.clone(), self.activation_revision.load(Ordering::Acquire))
    }
    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open
            && self.popout == popout
            && self.mount.is_current()
            && self.root_window.window_id() == id
    }
    pub(super) fn replace_mount(
        &mut self,
        root_window: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receipt = self.owner.attach();
        let jump_controller = self.host.jump.core.controller.fresh();
        let mut host = XmlMount::new(window, cx, &receipt, root_window, native, jump_controller);
        host.return_focus = self.host.return_focus.clone();
        host.input.update(cx, |input, cx| {
            input.set_value(self.source.clone(), window, cx)
        });
        self.host = host;
        self.mount = receipt;
        self.mount_xpath_editors(window, cx);
    }
    pub(super) fn contains_focus(&self, window: &Window, cx: &App) -> bool { self.focus.is_focused(window) || self.focus.contains_focused(window, cx) }
    pub(super) fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| open.receipt.current(root, cx))
            && self.provisional_open.as_ref().is_none_or(|open| open.mount.is_current() && open.mount.matches(&self.mount)
                && root.xml_view.as_ref().is_some_and(|view| view.entity_id() == open.owner))
    }
    pub(super) fn gesture_origin(&self) -> Option<(utility_host::ColdUtilityOrigin, gesture_query::GestureXmlOpenReceipt)> {
        self.gesture_open.as_ref().map(|open| (open.source.clone(), open.receipt.clone()))
    }
    pub(super) fn has_gesture_open(&self) -> bool { self.gesture_open.is_some() }
    pub(super) fn gesture_source_lease_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.rehosting && self.transfer_effects_idle() && self.gesture_open_current(root, cx)
            && self.gesture_open.as_ref().is_none_or(|open| open.focus_lease.load(Ordering::Acquire))
    }
    pub(super) fn gesture_target_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.gesture_open.as_ref() else { return true; };
        self.native.is_some_and(|native| self.gesture_destination_unblocked(window, cx, native, true))
            && self.root.upgrade().is_some_and(|root| root.update(cx, |root, cx|
                self.gesture_open_current(root, cx) && root.xml_gesture_source_current(&open.source, false, cx)))
    }
    pub(super) fn gesture_destination_unblocked(&self, window: &mut Window, cx: &mut Context<Self>,
        native: NativeWindow, require_active: bool) -> bool {
        let contexts = window.context_stack();
        self.rehosting && self.popout && self.is_mounted_in(window.window_handle().window_id(), true)
            && self.transfer_effects_idle() && (!require_active || window.is_window_active())
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && self.native == Some(native) && checked_native_window(window).ok().flatten() == Some(native)
            && (!require_active || current_foreground_identity() == Some(native.identity))
    }
    pub(super) fn accept_gesture_open(&mut self, cx: &mut Context<Self>) {
        if self.gesture_open.take().is_some() {
            self.provisional_open = None;
            self.start(cx);
        }
    }
    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.provisional_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.mount) { return; }
        self.shutdown(cx);
        let retired = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let owns = root.xml_view.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !view.open && !retired.is_current() && retired.matches(&view.mount)
                });
                if !xml_gesture_restore_current(open.owner, root.xml_view.as_ref().map(|view| view.entity_id()), owns) { return; }
                if !open.retained { root.xml_view = None; }
                root.floating_workspace.unmount(KEY);
                panel_stack::retire(&mut root.panel_stack, Panel::XmlToolkitDialog);
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting {
            self.focus.focus(window, cx);
            return;
        }
        if self.schema_tab {
            self.schema_focus.focus(window, cx);
        } else if self.xpath_tab {
            self.xpath_expression.focus_handle(cx).focus(window, cx);
        } else if self.tree_tab {
            self.tree_focus.focus(window, cx);
        } else if self.output_tab {
            self.output_focus.focus(window, cx);
        } else {
            self.input.focus_handle(cx).focus(window, cx);
        }
    }
    pub(super) fn transfer_anchor_is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }
    pub(super) fn transfer_effects_idle(&self) -> bool {
        !self.file_effect_pending() && !self.clipboard_pending && (self.save_review.is_none() || self.review_transfer)
            && !(self.tree_copy_visibility.is_some() && self.tree_service_due)
            && !self.admission.is_fenced()
    }
    pub(super) fn can_rehost(&self) -> bool {
        self.open && !self.rehosting && self.transfer_effects_idle()
    }
    pub(super) fn can_offer_rehost(&self) -> bool {
        self.open && !self.rehosting && !self.file_effect_pending() && !self.clipboard_pending
            && !(self.tree_copy_visibility.is_some() && self.tree_service_due)
            && !self.admission.is_fenced()
    }
    fn request_inline_rehost(&mut self, popout: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_offer_rehost() || window.has_active_dialog(cx) { return; }
        if self.save_review.is_some() {
            if self.review_receipt(window).is_none() { return; }
            self.review_presentation.revoke();
            self.review_jump = None;
            self.review_transfer = true;
        }
        self.request_rehost(popout, cx);
    }
    pub(super) fn native_close_blocked(&self) -> bool {
        self.rehosting || self.schema_picker || self.file_write_pending || self.save_review.is_some()
    }
    fn request_rehost(&mut self, popout: bool, cx: &mut Context<Self>) {
        self.request_rehost_with_intent(popout, false, cx);
    }
    fn request_rehost_with_intent(&mut self, popout: bool, passive: bool, cx: &mut Context<Self>) {
        if !self.can_rehost() || self.popout == popout { return; }
        let source = self.mount_receipt();
        let gesture = (!passive).then_some(self.native).flatten().map(|source| hash_dock::Gesture {
            source,
            foreground_authorized: native_window_is_valid(source) && current_foreground_identity() == Some(source.identity),
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
        });
        self.retire_jump(cx);
        self.rehosting = true;
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        let root = self.root.clone();
        cx.spawn(async move |_, cx| { let _ = root.update(cx, |root, cx| root.start_xml_rehost(popout, gesture, source, cx)); }).detach();
        cx.notify();
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        if !self.open || !matches!(self.engine, Engine::Idle) || self.admission.is_fenced() {
            return;
        }
        self.engine = Engine::Starting { cancel: false };
        let activity = self.activity.clone();
        let task = cx
            .background_executor()
            .spawn(async move { XmlEngineSession::start_with_activity(activity) });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                let cancelled = matches!(view.engine, Engine::Starting { cancel: true });
                let disposition = startup_disposition(
                    view.open,
                    cancelled,
                    view.admission.is_fenced(),
                    result.is_ok(),
                );
                match result {
                    Ok(session) if disposition == StartupDisposition::Accept => {
                        if view
                            .shutdown_error
                            .as_ref()
                            .is_some_and(|error| view.feedback.as_ref() == Some(error))
                        {
                            view.feedback = None;
                        }
                        view.shutdown_error = None;
                        view.engine = Engine::Active(session);
                        view.submit(cx);
                        if let (Some(path), Engine::Active(session)) =
                            (view.schema_path_draft.clone(), &view.engine)
                        {
                            if let Err(error) = session.select_schema_path(path) {
                                view.feedback =
                                    Some(format!("Could not restore selected XSD: {error:?}"));
                            }
                        }
                    }
                    Ok(session) => {
                        session.request_shutdown();
                        view.engine = Engine::Closing(session);
                    }
                    Err(error) => {
                        view.engine = Engine::Idle;
                        if disposition == StartupDisposition::Retry {
                            view.start(cx);
                        } else if disposition == StartupDisposition::Failure {
                            view.feedback =
                                Some(format!("Could not start secure XML session: {error:?}"));
                        }
                    }
                }
                view.pump(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.xpath_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree.revoke_copy_authority();
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        self.tree_service_due = false;
        self.tree_scroll = gpui_kit::UniformListScrollHandle::default();
        self.output_epoch.fetch_add(1, Ordering::AcqRel);
        self.accepted_revision = None;
        if let Engine::Active(session) = &self.engine {
            match session.replace_source(self.source.clone()) {
                Ok(revision) => self.accepted_revision = Some(revision),
                Err(error) => {
                    self.feedback = Some(format!("Could not update XML source: {error:?}"))
                }
            }
        }
        self.pump(cx);
        cx.notify();
    }
    fn service_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let snapshot = match &self.engine {
            Engine::Active(session) => Some(session.snapshot()),
            _ => None,
        };
        if let Some(snapshot) = &snapshot {
            if current_source_revision(self.accepted_revision, snapshot.revision) {
                self.service_tree(snapshot, cx);
            }
        }
        let pending = match &self.engine {
            Engine::Starting { .. } | Engine::Closing(_) => true,
            Engine::Active(_) => snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot_pending(snapshot)),
            Engine::Idle => false,
        };
        pump_needed(pending, self.tree_service_due)
    }
    fn pump(&mut self, cx: &mut Context<Self>) {
        if !self.service_tick(cx) || self.pumping {
            return;
        }
        self.pumping = true;
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            let keep = weak
                .update(cx, |view, cx| {
                    let done = if let Engine::Closing(session) = &view.engine {
                        match session.try_reap() {
                            Ok(done) => done,
                            Err(error) => {
                                let message = format!("XML worker shutdown failed: {error:?}");
                                view.shutdown_error = Some(message.clone());
                                view.feedback = Some(message);
                                true
                            }
                        }
                    } else {
                        false
                    };
                    if done {
                        view.engine = Engine::Idle;
                        if view.open && view.shutdown_error.is_none() {
                            view.start(cx);
                        }
                    }
                    let pending = view.service_tick(cx);
                    if !pending {
                        view.pumping = false;
                    }
                    cx.notify();
                    pending
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        })
        .detach();
    }
    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.retire_jump(cx);
        self.gesture_open = None;
        self.provisional_open = None;
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        self.open = false;
        self.save_review = None;
        self.review_presentation.revoke();
        self.review_jump = None;
        self.review_shell = None;
        self.review_shortcut = None;
        self.review_transfer = false;
        self.owner.retire();
        self.abandon_staged_source();
        self.rehosting = false;
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree.revoke_copy_authority();
        self.tree.sync(&XmlSessionSnapshot::default());
        self.xpath.sync(&XmlSessionSnapshot::default());
        self.xpath_subscription.take();
        self.xpath_bindings.clear();
        self.xpath_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        self.tree_service_due = false;
        self.epoch.fetch_add(1, Ordering::AcqRel);
        let state = std::mem::replace(&mut self.engine, Engine::Idle);
        self.engine = match state {
            Engine::Starting { .. } => Engine::Starting { cancel: true },
            Engine::Active(session) => {
                session.request_shutdown();
                Engine::Closing(session)
            }
            other => other,
        };
        self.pump(cx);
    }
    pub(super) fn reaped(&self) -> bool {
        matches!(self.engine, Engine::Idle)
    }
    pub(super) fn shutdown_failure(&self) -> Option<String> {
        self.shutdown_error.clone()
    }
    pub(super) fn save_review_pending(&self) -> bool {
        self.save_review.is_some()
    }
    pub(super) fn schema_picker_pending(&self) -> bool {
        self.schema_picker
    }
    pub(super) fn file_effect_pending(&self) -> bool {
        super::xml_schema::file_effect_pending(
            self.schema_picker,
            self.file_read_pending || self.file_write_pending,
        )
    }
    pub(super) fn schema_path_draft(&self) -> Option<&std::path::Path> {
        self.schema_path_draft.as_deref()
    }
    pub(super) fn draft(&self) -> Option<String> {
        (!self.source.is_empty()).then(|| self.source.clone())
    }
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            self.open = true;
            self.start(cx);
        }
        if self.open && matches!(self.engine, Engine::Idle) {
            self.start(cx);
        }
        if self.schema_tab {
            self.schema_focus.focus(window, cx);
        } else if self.xpath_tab {
            self.xpath_focus.focus(window, cx);
        } else if self.tree_tab {
            self.tree_focus.focus(window, cx);
        } else if self.output_tab {
            self.output_focus.focus(window, cx);
        } else {
            self.input.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.root.upgrade().is_some_and(|root| root.read(cx).structured_pins.saved(Panel::XmlToolkitDialog)) { return; }
        if self.native_close_blocked() || self.admission.is_fenced() || super::xml_schema::pane_close_blocked(self.schema_picker || self.file_write_pending) {
            return;
        }
        let restore = window.is_window_active() && (self.contains_focus(window, cx) || self.resize_focused(window));
        let popout = self.popout;
        if popout { let _ = self.root.update(cx, |root, cx| root.drain_xml_native_geometry(cx, true)); }
        self.shutdown(cx);
        let _ = self.root.update(cx, |root, cx| {
            panel_stack::retire(&mut root.panel_stack, Panel::XmlToolkitDialog);
            root.floating_workspace.unmount(KEY);
            if popout {
                if let Some(popup) = root.xml_popup.take() {
                    let retiring = RetiringHashWindow { window: popup.window, native_window: popup.native };
                    root.xml_retiring.push(retiring);
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        if remove_and_wait_for_hash_window(cx, retiring).await {
                            let _ = weak.update(cx, |root, _| root.xml_retiring.retain(|item| item.window.window_id() != retiring.window.window_id()));
                        }
                    }).detach();
                }
            }
            cx.notify();
        });
        if restore && !popout {
            if let Some(focus) = self.return_focus.take() {
                focus.focus(window, cx);
            }
        }
        cx.notify();
    }
    pub(super) fn current_snapshot(&self) -> Option<Arc<XmlSessionSnapshot>> {
        let Engine::Active(session) = &self.engine else {
            return None;
        };
        let snapshot = session.snapshot();
        current_source_revision(self.accepted_revision, snapshot.revision).then_some(snapshot)
    }
    pub(super) fn tree_mount(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }
    pub(super) fn tree_live(&self) -> bool {
        self.open
            && !self.rehosting
            && !self.schema_picker
            && self.tree_tab
            && self.mount.is_current()
            && !self.admission.is_fenced()
    }
    pub(super) fn tree_jump_epoch(&self) -> u64 {
        self.tree_epoch.load(Ordering::Acquire)
    }
    pub(super) fn tree_copy_pending(&self) -> bool {
        self.tree_copy_visibility.is_some() && self.tree_service_due
    }
    pub(super) fn tree_toggle(
        &mut self,
        node: XmlNodeId,
        revision: XmlSourceRevision,
        cx: &mut Context<Self>,
    ) {
        if !self.tree_live()
            || self.accepted_revision != Some(revision)
            || !self.tree.visible_contains(node)
        {
            return;
        }
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree.revoke_copy_authority();
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        self.tree.toggle_expansion(node);
        cx.notify();
    }
    pub(super) fn tree_select(
        &mut self,
        node: XmlNodeId,
        revision: XmlSourceRevision,
        cx: &mut Context<Self>,
    ) {
        if !self.tree_live()
            || self.accepted_revision != Some(revision)
            || !self.tree.visible_contains(node)
        {
            return;
        }
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree.revoke_copy_authority();
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        if let Some(selection) = self.tree.select_node(node) {
            let kind = self
                .tree
                .projection()
                .and_then(|p| p.node(node))
                .and_then(|node| default_detail_kind(Some(node.kind)));
            if let Some(kind) = kind {
                self.tree_detail(selection, kind, XmlDetailIntent::Inspect, cx);
            } else {
                cx.notify();
            }
        }
    }
    pub(super) fn tree_detail(
        &mut self,
        selection: XmlNodeSelection,
        kind: XmlNodeDetailKind,
        intent: XmlDetailIntent,
        cx: &mut Context<Self>,
    ) {
        if !self.tree_live() || self.tree.selected() != Some(selection) {
            return;
        }
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_copy_visibility = if intent == XmlDetailIntent::Copy {
            let revision = self.visibility.request_revision.load(Ordering::Acquire);
            if !json_utility::native_host_current(&self.visibility, revision, self.native, self.popout) {
                return;
            }
            Some(revision)
        } else {
            None
        };
        let Some(request) = self.tree.request_detail(kind, intent) else {
            return;
        };
        self.tree_copy_request = (intent == XmlDetailIntent::Copy).then_some(request);
        self.tree_service_due = true;
        if let Engine::Active(session) = &self.engine {
            if let Err(error) = session.request_detail(request) {
                self.tree_service_due = false;
                self.tree_copy_visibility = None;
                self.tree_copy_request = None;
                self.tree.revoke_copy_authority();
                self.feedback = Some(format!("Could not inspect XML node: {error:?}"));
            }
        }
        self.pump(cx);
        cx.notify();
    }
    fn service_tree(&mut self, snapshot: &XmlSessionSnapshot, cx: &mut Context<Self>) {
        self.tree.sync(snapshot);
        self.xpath.sync(snapshot);
        if !matches!(snapshot.detail, XmlDetailStatus::Pending(_)) {
            self.tree_service_due = false;
        }
        if (self.tree_live() || self.xpath_live()) && !self.clipboard_pending {
            if let Some(revision) = self.tree_copy_visibility {
                if !json_utility::native_host_current(
                    &self.visibility,
                    revision,
                    self.native,
                    self.popout,
                ) {
                    self.tree_copy_visibility = None;
                    self.tree_copy_request = None;
                    self.tree.revoke_copy_authority();
                } else if let Some(output) = self.tree.take_valid_copy_completion(snapshot) {
                    self.tree_copy_visibility = None;
                    self.tree_copy_request = None;
                    self.clipboard(ClipboardIntent::Tree, Some((output, revision)), None, cx);
                }
            }
        }
    }
    fn service_current_tree(&mut self, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.current_snapshot() {
            self.service_tree(&snapshot, cx);
        }
    }
    pub(super) fn clipboard_available(&self) -> bool {
        !self.clipboard_pending && !self.rehosting
    }
    pub(super) fn xpath_live(&self) -> bool {
        self.open
            && !self.rehosting
            && !self.schema_picker
            && self.xpath_tab
            && self.mount.is_current()
            && !self.admission.is_fenced()
    }
    fn invalidate_xpath(&mut self, cx: &mut Context<Self>) {
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        if let (Engine::Active(session), Some(revision)) = (&self.engine, self.accepted_revision) {
            if let Err(error) = session.invalidate_xpath(revision) {
                self.feedback = Some(format!("Could not invalidate XPath: {error:?}"));
            }
        }
        super::xml_xpath::invalidate_result_scroll(&self.xpath_scroll);
        cx.notify();
    }
    fn mount_xpath_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receipt = self.mount.clone();
        let expression =
            cx.new(|cx| InputState::new(window, cx).placeholder("//item[@id='example']"));
        expression.update(cx, |input, cx| {
            input.set_value(self.xpath.expression().to_owned(), window, cx)
        });
        let subscription = cx.subscribe(
            &expression,
            move |view: &mut Self,
                  input: Entity<InputState>,
                  event: &InputEvent,
                  cx: &mut Context<Self>| {
                if !receipt.is_current()
                    || !receipt.matches(&view.mount)
                    || !view.xpath_live()
                    || !matches!(event, InputEvent::Change)
                {
                    return;
                }
                let value = input.read(cx).value().to_string();
                view.xpath_epoch.fetch_add(1, Ordering::AcqRel);
                view.tree_epoch.fetch_add(1, Ordering::AcqRel);
                if view.xpath.edit_expression(value, &mut view.tree) {
                    view.invalidate_xpath(cx);
                    view.sync_xpath_editors(cx);
                }
            },
        );
        self.xpath_expression = expression;
        self.xpath_subscription = Some(subscription);
        self.xpath_bindings.clear();
        let rows: Vec<_> = self
            .xpath
            .namespace_rows()
            .map(|(id, prefix, uri)| (id, prefix.to_owned(), uri.to_owned()))
            .collect();
        for (id, prefix, uri) in rows {
            self.mount_xpath_binding(id, prefix, uri, window, cx);
        }
    }
    fn mount_xpath_binding(
        &mut self,
        id: u64,
        prefix_value: String,
        uri_value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefix = cx.new(|cx| InputState::new(window, cx).placeholder("Prefix"));
        let uri = cx.new(|cx| InputState::new(window, cx).placeholder("Namespace URI"));
        prefix.update(cx, |input, cx| input.set_value(prefix_value, window, cx));
        uri.update(cx, |input, cx| input.set_value(uri_value, window, cx));
        let a_receipt = self.mount.clone();
        let b_receipt = self.mount.clone();
        let a = cx.subscribe(
            &prefix,
            move |view: &mut Self, _, event: &InputEvent, cx| {
                if a_receipt.is_current() && a_receipt.matches(&view.mount) && matches!(event, InputEvent::Change) {
                    view.xpath_namespace_changed(id, cx);
                }
            },
        );
        let b = cx.subscribe(&uri, move |view: &mut Self, _, event: &InputEvent, cx| {
            if b_receipt.is_current() && b_receipt.matches(&view.mount) && matches!(event, InputEvent::Change) {
                view.xpath_namespace_changed(id, cx);
            }
        });
        self.xpath_bindings.push(XPathBinding {
            id,
            prefix,
            uri,
            _subscriptions: vec![a, b],
        });
    }
    fn sync_xpath_editors(&mut self, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let root = self.root_window;
        let receipt = self.mount.clone();
        cx.spawn(async move |_, cx| {
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(root, &entity, cx, |view, window, cx| {
                if !view.open || !receipt.is_current() {
                    return;
                }
                let expression = view.xpath.expression().to_owned();
                if view.xpath_expression.read(cx).value() != expression {
                    view.xpath_expression
                        .update(cx, |input, cx| input.set_value(expression, window, cx));
                }
                let rows: Vec<_> = view
                    .xpath
                    .namespace_rows()
                    .map(|(id, prefix, uri)| (id, prefix.to_owned(), uri.to_owned()))
                    .collect();
                for (id, prefix, uri) in rows {
                    if let Some(row) = view.xpath_bindings.iter().find(|row| row.id == id) {
                        if row.prefix.read(cx).value() != prefix {
                            row.prefix
                                .update(cx, |input, cx| input.set_value(prefix, window, cx));
                        }
                        if row.uri.read(cx).value() != uri {
                            row.uri
                                .update(cx, |input, cx| input.set_value(uri, window, cx));
                        }
                    }
                }
            });
        })
        .detach();
    }
    fn xpath_namespace_changed(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.xpath_live() {
            return;
        }
        let Some(row) = self.xpath_bindings.iter().find(|row| row.id == id) else {
            return;
        };
        let prefix = row.prefix.read(cx).value().to_string();
        let uri = row.uri.read(cx).value().to_string();
        self.xpath_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        if self.xpath.edit_namespace(id, prefix, uri, &mut self.tree) {
            self.invalidate_xpath(cx);
            self.sync_xpath_editors(cx);
        }
    }
    pub(super) fn xpath_add_namespace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.xpath_live() {
            return;
        }
        self.xpath_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        let Some(id) = self.xpath.add_namespace(&mut self.tree) else {
            return;
        };
        self.mount_xpath_binding(id, String::new(), String::new(), window, cx);
        self.invalidate_xpath(cx);
        self.sync_xpath_editors(cx);
    }
    pub(super) fn xpath_remove_namespace(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.xpath_live() {
            return;
        }
        self.xpath_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        if self.xpath.remove_namespace(id, &mut self.tree) {
            self.xpath_bindings.retain(|row| row.id != id);
            self.invalidate_xpath(cx);
        }
    }
    pub(super) fn xpath_run(&mut self, cx: &mut Context<Self>) {
        if !self.xpath_live() {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        self.xpath_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        self.xpath.invalidate_local_query(&mut self.tree);
        self.invalidate_xpath(cx);
        match self.xpath.run(&snapshot, &mut self.tree) {
            Ok(request) => {
                self.feedback = None;
                if let Engine::Active(session) = &self.engine {
                    if let Err(error) = session.request_xpath(request) {
                        self.feedback = Some(format!("Could not run XPath: {error:?}"));
                    }
                }
            }
            Err(error) => self.feedback = Some(error),
        }
        self.pump(cx);
        cx.notify();
    }
    pub(super) fn xpath_focus_result(
        &mut self,
        index: usize,
        node: XmlNodeId,
        generation: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.xpath_live() || self.xpath.generation() != generation {
            return false;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return false;
        };
        let VisibleXPathStatus::Nodes(nodes) = self.xpath.visible_status(&snapshot) else {
            return false;
        };
        // XPath may include a current row beyond the bounded tree projection.
        // Its button still owns focus, while tree selection requires a projection.
        match result_focus(nodes.get(index).map(|result| result.id), node, || {
            self.xpath
                .focus_result(index, &snapshot, &mut self.tree)
                .is_some()
        }) {
            ResultFocus::Stale => return false,
            ResultFocus::RowOnly => return true,
            ResultFocus::Selected => {}
        }
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        self.xpath_scroll
            .scroll_to_item(index, gpui_kit::ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    pub(super) fn xpath_navigate(&mut self, index: usize, generation: u64, cx: &mut Context<Self>) {
        if !self.xpath_live() || self.xpath.generation() != generation {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        if let Some(intents) = self.xpath.navigate(index, &snapshot, &mut self.tree) {
            if let (Some(detail), Engine::Active(session)) = (intents.detail, &self.engine) {
                self.tree_service_due = true;
                if let Err(error) = session.request_detail(detail) {
                    self.tree_service_due = false;
                    self.feedback = Some(format!("Could not inspect XPath result: {error:?}"));
                }
            }
        }
        if self.xpath.selected_result() == Some(index) {
            self.xpath_scroll
                .scroll_to_item(index, gpui_kit::ScrollStrategy::Nearest);
        }
        self.pump(cx);
        cx.notify();
    }
    pub(super) fn xpath_copy_node(
        &mut self,
        index: usize,
        kind: XmlNodeDetailKind,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        if !self.xpath_live() || self.xpath.generation() != generation {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        let visibility = self.visibility.request_revision.load(Ordering::Acquire);
        if !json_utility::native_host_current(&self.visibility, visibility, self.native, self.popout) {
            return;
        }
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        let Some(intents) = self
            .xpath
            .request_result_copy(index, kind, &snapshot, &mut self.tree)
        else {
            return;
        };
        self.tree_copy_visibility = Some(visibility);
        self.tree_service_due = true;
        if let (Some(detail), Engine::Active(session)) = (intents.detail, &self.engine) {
            self.tree_copy_request = Some(detail);
            if let Err(error) = session.request_detail(detail) {
                self.tree_service_due = false;
                self.tree_copy_visibility = None;
                self.tree_copy_request = None;
                self.tree.revoke_copy_authority();
                self.feedback = Some(format!("Could not copy XPath result: {error:?}"));
            }
        }
        self.pump(cx);
        cx.notify();
    }
    pub(super) fn xpath_copy_status(&self, snapshot: &XmlSessionSnapshot) -> Option<String> {
        let request = self.tree_copy_request?;
        let visibility = self.tree_copy_visibility?;
        if !self.xpath_live()
            || !json_utility::native_host_current(&self.visibility, visibility, self.native, self.popout)
        {
            return None;
        }
        let VisibleXPathStatus::Nodes(nodes) = self.xpath.visible_status(snapshot) else {
            return None;
        };
        let selected_node = self
            .xpath
            .selected_result()
            .and_then(|index| nodes.get(index))?;
        let selection = self.tree.selected()?;
        if selected_node.id != request.node
            || selection.node != request.node
            || selection.request != request.selection_request
        {
            return None;
        }
        match &snapshot.detail {
            XmlDetailStatus::Pending(current) if *current == request => {
                Some("Preparing complete value for explicit copy…".into())
            }
            XmlDetailStatus::Failed {
                request: current,
                error,
            } if *current == request => Some(format!(
                "Could not copy XPath result: {}",
                multi_launcher::xml_source::xml_error_message(error)
            )),
            _ => None,
        }
    }
    pub(super) fn xpath_copy_scalar(&mut self, generation: u64, cx: &mut Context<Self>) {
        if !self.xpath_live() || self.xpath.generation() != generation || self.clipboard_pending {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        if self.xpath.authorize_scalar_copy(&snapshot).is_none() {
            return;
        }
        if let Some(text) = self.xpath.take_valid_scalar_copy_completion(&snapshot) {
            self.clipboard(ClipboardIntent::Scalar, None, Some(text), cx);
        }
    }
    pub(super) fn xpath_reveal(
        &mut self,
        generation: u64,
        index: usize,
        node: XmlNodeId,
        request: &XmlXPathQueryRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.xpath_live() || self.xpath.generation() != generation {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        if !self
            .xpath
            .current_selected_node(&snapshot, index, node, request)
        {
            return;
        }
        self.xpath_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        let Some(intents) = self.xpath.navigate(index, &snapshot, &mut self.tree) else {
            cx.notify();
            return;
        };
        if let (Some(detail), Engine::Active(session)) = (intents.detail, &self.engine) {
            self.tree_service_due = true;
            if let Err(error) = session.request_detail(detail) {
                self.tree_service_due = false;
                self.feedback = Some(format!("Could not inspect XPath result: {error:?}"));
            }
        }
        self.xpath_tab = false;
        self.tree_tab = true;
        if let Some(index) = self.tree.take_pending_scroll_row() {
            self.tree_scroll
                .scroll_to_item(index, gpui_kit::ScrollStrategy::Nearest);
        }
        self.tree_focus.focus(window, cx);
        self.pump(cx);
        cx.notify();
    }
    pub(super) fn schema_live(&self) -> bool {
        self.open
            && !self.rehosting
            && self.schema_tab
            && !self.file_effect_pending()
            && self.mount.is_current()
            && !self.admission.is_fenced()
    }
    pub(super) fn schema_choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.schema_live() {
            return;
        }
        self.begin_xml_picker(XmlPickerKind::Schema, None, window, cx);
    }
    fn open_xml_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_xml_picker(XmlPickerKind::Open, None, window, cx);
    }
    fn save_source_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let payload: Arc<str> = Arc::from(self.source.as_str());
        self.begin_xml_picker(XmlPickerKind::SaveSource, Some(payload), window, cx);
    }
    fn save_output_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        let Some(output) = multi_launcher::xml_source::current_output(&snapshot) else {
            return;
        };
        let payload: Arc<str> = Arc::from(output.text.as_str());
        self.begin_xml_picker(XmlPickerKind::SaveOutput, Some(payload), window, cx);
    }
    fn begin_xml_picker(
        &mut self,
        kind: XmlPickerKind,
        payload: Option<Arc<str>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open
            || self.rehosting
            || !self.mount.is_current()
            || self.admission.is_fenced()
            || self.file_effect_pending()
            || self.save_review.is_some()
            || self.clipboard_pending
            || window.window_handle().window_id() != self.root_window.window_id()
        {
            return;
        }
        let contexts = window.context_stack();
        if window.has_active_dialog(cx)
            || context_stack_has_primary(&contexts, "PopupMenu")
            || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog")
        {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        let owner = match checked_active_dialog_owner(window) {
            Ok(Some(owner)) if Some(owner) == self.native => owner,
            _ => {
                self.feedback =
                    Some("Activate the XML Utility window before choosing a file.".into());
                cx.notify();
                return;
            }
        };
        let visibility_revision = self.visibility.request_revision.load(Ordering::Acquire);
        let popout = self.popout;
        if !json_utility::native_host_current(
            &self.visibility,
            visibility_revision,
            Some(owner),
            popout,
        ) {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let mount = self.mount.clone();
        let source_epoch = self.epoch.load(Ordering::Acquire);
        let source_revision = snapshot.revision;
        let schema_revision = snapshot.schema.revision;
        let root_window = self.root_window;
        if matches!(
            kind,
            XmlPickerKind::Open | XmlPickerKind::SaveSource | XmlPickerKind::SaveOutput
        ) && !self.focus.contains_focused(window, cx)
        {
            self.focus.focus(window, cx);
        }
        self.schema_picker = true;
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let picker = match kind {
            XmlPickerKind::Schema => picker.add_filter("XML Schema", &["xsd"]),
            XmlPickerKind::Open => picker.add_filter("XML document", &["xml", "xsl", "xslt"]),
            XmlPickerKind::SaveSource | XmlPickerKind::SaveOutput => {
                picker.add_filter("XML document", &["xml"])
            }
        };
        let worker_mount = mount.clone();
        let worker_epoch = self.epoch.clone();
        let worker_visibility = self.visibility.clone();
        let worker_admission = self.admission.clone();
        let task = cx.background_executor().spawn(async move {
            if !super::xml_schema::picker_launch_current(
                &worker_mount,
                worker_epoch.load(Ordering::Acquire),
                source_epoch,
                !worker_admission.is_fenced(),
                current_foreground_identity() == Some(owner.identity)
                    && native_window_is_valid(owner)
                    && json_utility::native_host_current(
                        &worker_visibility,
                        visibility_revision,
                        Some(owner),
                        popout,
                    ),
            ) {
                return None;
            }
            Some(match kind {
                XmlPickerKind::Schema | XmlPickerKind::Open => picker.pick_file(),
                XmlPickerKind::SaveSource | XmlPickerKind::SaveOutput => picker.save_file(),
            })
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let mut permit = Some(permit);
            let result = task.await.flatten();
            let Some(view) = weak.upgrade() else {
                return;
            };
            let update = update_kit_window_content(root_window, &view, cx, |view, window, cx| {
                view.schema_picker = false;
                let snapshot = view.current_snapshot();
                let current = super::xml_schema::picker_receipt_current(
                    &mount,
                    view.open
                        && (!matches!(kind, XmlPickerKind::Schema) || view.schema_tab)
                        && !view.admission.is_fenced(),
                    view.epoch.load(Ordering::Acquire),
                    source_epoch,
                    snapshot.as_ref().is_some_and(|snapshot| {
                        snapshot.revision == source_revision
                            && (!matches!(kind, XmlPickerKind::Schema)
                                || snapshot.schema.revision == schema_revision)
                    }),
                    view.native == Some(owner) && view.popout == popout
                        && window.window_handle().window_id() == root_window.window_id()
                        && json_utility::native_host_current(
                            &view.visibility,
                            visibility_revision,
                            Some(owner),
                            popout,
                        ),
                );
                if !current {
                    cx.notify();
                    return;
                }
                if let Some(path) = result {
                    if let Err(error) = multi_launcher::xml_source::validate_local_path(&path) {
                        view.feedback = Some(error);
                    } else {
                        match kind {
                            XmlPickerKind::Schema => {
                                if let Engine::Active(session) = &view.engine {
                                    match session.select_schema_path(path.clone()) {
                                        Ok(_) => {
                                            view.schema_path_draft = Some(path);
                                            view.feedback = None;
                                        }
                                        Err(error) => {
                                            view.feedback =
                                                Some(format!("Could not select XSD: {error:?}"))
                                        }
                                    }
                                }
                            }
                            XmlPickerKind::Open
                            | XmlPickerKind::SaveSource
                            | XmlPickerKind::SaveOutput => {
                                if let Some(permit) = permit.take() {
                                    let receipt = XmlReadReceipt {
                                        mount: mount.clone(),
                                        source_epoch,
                                        source_revision,
                                        owner,
                                        visibility_revision,
                                        popout,
                                        root_window,
                                        open_focus: window
                                            .focused(cx)
                                            .filter(|focus| view.focus.contains(focus, window)),
                                    };
                                    match kind {
                                        XmlPickerKind::Open => {
                                            view.start_xml_load(path, receipt, permit, cx)
                                        }
                                        XmlPickerKind::SaveSource | XmlPickerKind::SaveOutput => {
                                            if let Some(payload) = payload.clone() {
                                                view.start_xml_save(
                                                    path, payload, receipt, permit, false, cx,
                                                );
                                            }
                                        }
                                        XmlPickerKind::Schema => {}
                                    }
                                }
                            }
                        }
                    }
                }
                cx.notify();
            });
            if update.is_err() {
                let _ = view.update(cx, |view, cx| {
                    view.schema_picker = false;
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }
    fn start_xml_load(
        &mut self,
        path: std::path::PathBuf,
        receipt: XmlReadReceipt,
        permit: EffectPermit,
        cx: &mut Context<Self>,
    ) {
        if self.file_read_pending {
            return;
        }
        let Some(next) = self.next_file_request.checked_add(1) else {
            self.feedback = Some("XML file request identifiers are exhausted.".into());
            return;
        };
        self.next_file_request = next;
        let activity = self.activity.start(
            multi_launcher::activity::ActivityOwner::Xml,
            multi_launcher::activity::ActivitySlot::Primary,
            multi_launcher::activity::ActivityIncarnation::new(next),
            multi_launcher::activity::ActivityOperation::LoadXmlFile,
        );
        self.file_read_pending = true;
        self.feedback = Some("Loading selected XML file…".into());
        let task = cx.background_executor().spawn(async move {
            multi_launcher::xml_file_load::run_xml_load(&path, activity.as_ref())
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let update =
                update_kit_window_content(receipt.root_window, &view, cx, |view, window, cx| {
                    view.file_read_pending = false;
                    if view.feedback.as_deref() == Some("Loading selected XML file…") {
                        view.feedback = None;
                    }
                    let snapshot = view.current_snapshot();
                    let current = super::xml_schema::picker_receipt_current(
                        &receipt.mount,
                        view.open && !view.admission.is_fenced(),
                        view.epoch.load(Ordering::Acquire),
                        receipt.source_epoch,
                        snapshot
                            .as_ref()
                            .is_some_and(|snapshot| snapshot.revision == receipt.source_revision),
                        view.native == Some(receipt.owner) && view.popout == receipt.popout
                            && window.window_handle().window_id()
                                == receipt.root_window.window_id()
                            && json_utility::native_host_current(
                                &view.visibility,
                                receipt.visibility_revision,
                                Some(receipt.owner),
                                receipt.popout,
                            ),
                    );
                    if !current {
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(source) => {
                            let focus_current = receipt.open_focus.as_ref().is_some_and(|focus| {
                                focus.is_focused(window) && view.focus.contains(focus, window)
                            });
                            let root_foreground = window.is_window_active()
                                && current_foreground_identity() == Some(receipt.owner.identity);
                            let may_focus = super::xml_schema::loaded_source_may_focus(
                                focus_current,
                                root_foreground,
                            );
                            view.epoch.fetch_add(1, Ordering::AcqRel);
                            view.xpath_epoch.fetch_add(1, Ordering::AcqRel);
                            view.source = source.clone();
                            view.feedback = Some("Loaded XML file.".into());
                            view.schema_tab = false;
                            view.xpath_tab = false;
                            view.tree_tab = false;
                            view.output_tab = false;
                            view.input
                                .update(cx, |input, cx| input.set_value(&source, window, cx));
                            view.submit(cx);
                            if may_focus {
                                view.input.focus_handle(cx).focus(window, cx);
                            }
                        }
                        Err(error) => view.feedback = Some(error),
                    }
                    cx.notify();
                });
            if update.is_err() {
                let _ = view.update(cx, |view, cx| {
                    view.file_read_pending = false;
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }
    fn save_receipt_current(&self, receipt: &XmlReadReceipt, window: &Window) -> bool {
        self.open
            && receipt.mount.is_current()
            && !self.admission.is_fenced()
            && self.native == Some(receipt.owner) && self.popout == receipt.popout
            && window.window_handle().window_id() == receipt.root_window.window_id()
            && json_utility::native_host_current(
                &self.visibility,
                receipt.visibility_revision,
                Some(receipt.owner),
                receipt.popout,
            )
    }
    fn start_xml_save(
        &mut self,
        path: std::path::PathBuf,
        payload: Arc<str>,
        receipt: XmlReadReceipt,
        permit: EffectPermit,
        overwrite: bool,
        cx: &mut Context<Self>,
    ) {
        if self.file_write_pending {
            return;
        }
        let Some(next) = self.next_file_request.checked_add(1) else {
            self.feedback = Some("XML file request identifiers are exhausted.".into());
            return;
        };
        self.next_file_request = next;
        let operation = if overwrite {
            multi_launcher::activity::ActivityOperation::SaveXmlFile
        } else {
            multi_launcher::activity::ActivityOperation::PrepareXmlSave
        };
        let activity = self.activity.start(
            multi_launcher::activity::ActivityOwner::Xml,
            multi_launcher::activity::ActivitySlot::Primary,
            multi_launcher::activity::ActivityIncarnation::new(next),
            operation,
        );
        self.file_write_pending = true;
        self.feedback = Some("Saving XML file…".into());
        let worker_path = path.clone();
        let worker_payload = payload.clone();
        let mount = receipt.mount.clone();
        let owner = receipt.owner;
        let visibility_revision = receipt.visibility_revision;
        let popout = receipt.popout;
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let task = cx.background_executor().spawn(async move {
            multi_launcher::xml_file_load::run_xml_save_if(
                &worker_path,
                worker_payload.as_bytes(),
                overwrite,
                activity.as_ref(),
                || {
                    mount.is_current()
                        && !admission.is_fenced()
                        && native_window_is_valid(owner)
                        && json_utility::native_host_current(
                            &visibility,
                            visibility_revision,
                            Some(owner),
                            popout,
                        )
                },
            )
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let update =
                update_kit_window_content(receipt.root_window, &view, cx, |view, window, cx| {
                    view.file_write_pending = false;
                    if view.feedback.as_deref() == Some("Saving XML file…") {
                        view.feedback = None;
                    }
                    if !view.save_receipt_current(&receipt, window) {
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(multi_launcher::xml_file_load::SaveOutcome::Saved) => {
                            view.feedback = Some("Saved XML file.".into())
                        }
                        Ok(multi_launcher::xml_file_load::SaveOutcome::OverwriteRequired) => {
                            let Some(id) = view.next_save_review.checked_add(1) else {
                                view.feedback =
                                    Some("XML save review identifiers are exhausted.".into());
                                cx.notify();
                                return;
                            };
                            view.next_save_review = id;
                            let may_present = receipt.open_focus.as_ref().is_some_and(|focus| {
                                focus.is_focused(window) && view.focus.contains(focus, window)
                            });
                            view.save_review = Some((
                                id,
                                XmlSaveReview {
                                    path,
                                    payload,
                                    source_epoch: receipt.source_epoch,
                                    source_revision: receipt.source_revision,
                                },
                            ));
                            if may_present {
                                view.present_xml_save_review(id, window, cx);
                            } else {
                                view.feedback = Some(
                                    "Review the existing XML file before replacing it.".into(),
                                );
                            }
                        }
                        Err(error) => view.feedback = Some(error),
                    }
                    cx.notify();
                });
            if update.is_err() {
                let _ = view.update(cx, |view, cx| {
                    view.file_write_pending = false;
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }
    pub(super) fn review_owned_jump_latch(&mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((id, _)) = self.save_review.as_ref() else { return false; };
        if !self.review_presentation.owns_review(*id) || self.review_receipt(window).is_none()
            || !window.has_active_dialog(cx)
            || !self.review_shell.as_ref().is_some_and(|shell| shell.contains_focused(window, cx)) { return false; }
        super::scoped_jump::consume_owned_held(&mut self.host.jump.core.controller, receipt)
    }
    fn review_receipt(&self, window: &Window) -> Option<XmlReadReceipt> {
        let (_, review) = self.save_review.as_ref()?;
        let receipt = XmlReadReceipt {
            mount: self.mount.clone(),
            source_epoch: review.source_epoch,
            source_revision: review.source_revision,
            owner: self.native?,
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            popout: self.popout,
            root_window: self.root_window,
            open_focus: None,
        };
        self.save_receipt_current(&receipt, window).then_some(receipt)
    }
    fn review_callback_current(&self, id: u64, presentation: u64, mount: &utility_mount::MountReceipt) -> bool {
        !self.rehosting && mount.is_current() && self.review_presentation.is_current(id, presentation)
            && self.save_review.as_ref().is_some_and(|(current, _)| *current == id)
    }
    fn review_dialog_current(&self, id: u64, presentation: u64, mount: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.review_callback_current(id, presentation, mount) && window.is_window_active()
            && window.has_active_dialog(cx)
            && self.review_shell.as_ref().is_some_and(|shell| shell.contains_focused(window, cx))
    }
    pub(super) fn retire_review_jump(&mut self) -> bool {
        self.review_jump.as_mut().is_some_and(|review| review.core.controller.retire())
    }
    fn review_jump_controls(&mut self, id: u64, presentation: u64, mount: &utility_mount::MountReceipt, target_popout: bool, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        if !self.review_callback_current(id, presentation, mount) { return (div().into_any_element(), div().into_any_element()); }
        let Some(review) = self.review_jump.as_ref() else { return (div().into_any_element(), div().into_any_element()); };
        let draft = review.core.begin();
        let cancel_focus = review.cancel.clone(); let replace_focus = review.replace.clone(); let transfer_focus = review.transfer.clone();
        let review_receipt = review.receipt.clone();
        let transfer_mount = mount.clone(); let transfer_receipt = review_receipt.clone();
        let transfer = Button::new("xml-save-review-rehost").small().label(if target_popout { "Pop Out" } else { "Dock" }).track_focus(&transfer_focus)
            .on_click(cx.listener(move |view, _, window, cx| view.transfer_xml_save_review(id, presentation, &transfer_mount, &transfer_receipt, target_popout, window, cx)));
        let cancel_mount = mount.clone();
        let cancel = Button::new("xml-save-review-cancel").small().label("Cancel Save").track_focus(&cancel_focus).on_click(cx.listener(move |view, _, window, cx| {
            if view.review_dialog_current(id, presentation, &cancel_mount, window, cx) { view.cancel_xml_save(id, cx); window.close_dialog(cx); }
        }));
        let replace_mount = mount.clone();
        let replace = Button::new("xml-save-review-replace").small().label("Replace existing file").track_focus(&replace_focus).on_click(cx.listener(move |view, _, window, cx| {
            if view.confirm_xml_save(id, presentation, &replace_mount, &review_receipt, window, cx) { window.close_dialog(cx); }
        }));
        let Some(review) = self.review_jump.as_ref() else { return (div().into_any_element(), div().into_any_element()); };
        let transfer = review.core.wrap(transfer, "transfer".into(), "Dock or Pop Out", TargetKind::Button, 0, draft.clone(), cx);
        let replace = review.core.wrap(replace, "replace".into(), "Replace existing file", TargetKind::Button, 1, draft.clone(), cx);
        let cancel = review.core.wrap(cancel, "cancel".into(), "Cancel Save", TargetKind::Button, 2, draft.clone(), cx);
        let captured_mount = mount.clone(); let host = window.window_handle().window_id();
        let publisher = draft.map(|draft| review.core.publish(draft, cx, move |view, frame, window, cx, changed| {
            if host != window.window_handle().window_id() || !view.review_callback_current(id, presentation, &captured_mount) { return; }
            let Some(review) = view.review_jump.as_mut().filter(|review| review.id == id && review.presentation == presentation) else { return; };
            let retired = review.core.controller.reconcile_frame(Some(frame));
            if retired || (changed && review.core.controller.is_active() && frame.matches_active_session) { cx.notify(); }
        }));
        let footer = div().flex().flex_wrap().gap_2()
            .child(replace).child(cancel).children(publisher);
        (transfer, footer.into_any_element())
    }
    pub(super) fn handle_review_jump(&mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.review_owned_jump_latch(receipt, window, cx) { return true; }
        let Some(review) = self.review_jump.as_ref() else { return false; };
        let id = review.id; let presentation = review.presentation; let mount = review.mount.clone(); let saved = review.receipt.clone();
        if !self.review_callback_current(id, presentation, &mount) || self.review_receipt(window).is_none()
            || !window.has_active_dialog(cx) || !self.review_shell.as_ref().is_some_and(|shell| shell.contains_focused(window, cx)) { return false; }
        let slot = review.core.frame.clone(); let generation = review.core.generation;
        let frame = slot.borrow();
        let Some(review) = self.review_jump.as_mut() else { return false; };
        let retired = review.core.controller.reconcile_frame(frame.as_ref());
        let outcome = review.core.controller.process_key_down(receipt, frame.as_ref(), generation);
        if let Some(target) = outcome.selected_target.filter(|target| frame.as_ref().is_some_and(|frame| frame.has_target(target))) {
            if let SemanticTargetId::Named(name) = target.semantic() {
                match name.as_str() { "cancel" => review.cancel.focus(window, cx), "replace" => review.replace.focus(window, cx), "transfer" => review.transfer.focus(window, cx), _ => {} }
            }
        }
        if retired || outcome.repaint { cx.notify(); }
        if outcome.consumed { return true; }
        let decision = super::xml_save::review_key_decision(receipt.virtual_key, receipt.modifiers == Modifiers::default(), receipt.held, review.cancel.is_focused(window), review.replace.is_focused(window), review.transfer.is_focused(window));
        let super::xml_save::ReviewKeyDecision::Consume(action) = decision else { return false; };
        match action {
            Some(super::xml_save::ReviewAction::Cancel) => { self.cancel_xml_save(id, cx); window.close_dialog(cx); }
            Some(super::xml_save::ReviewAction::Replace) => { if self.confirm_xml_save(id, presentation, &mount, &saved, window, cx) { window.close_dialog(cx); } }
            Some(super::xml_save::ReviewAction::Transfer) => self.transfer_xml_save_review(id, presentation, &mount, &saved, !self.popout, window, cx),
            None => {}
        }
        true
    }
    fn present_xml_save_review(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, review)) = self.save_review.as_ref().filter(|(current, _)| *current == id) else { return; };
        let Some(description) = super::xml_save::review_description(&review.path) else {
            self.feedback = Some("This file path cannot be displayed exactly; cancel and choose another path.".into());
            cx.notify();
            return;
        };
        let Some(receipt) = self.review_receipt(window) else {
            self.feedback = Some("Review the existing XML file before replacing it.".into());
            cx.notify();
            return;
        };
        if self.rehosting || !window.is_window_active()
            || current_foreground_identity() != Some(receipt.owner.identity)
            || window.has_active_dialog(cx) {
            self.feedback = Some("Review the existing XML file before replacing it.".into());
            cx.notify();
            return;
        }
        let Some(presentation) = self.review_presentation.issue(id) else {
            self.feedback = Some("XML save review identifiers are exhausted.".into());
            cx.notify();
            return;
        };
        let owner = cx.entity().downgrade();
        let mount = self.mount.clone();
        let target_popout = !self.popout;
        self.review_jump = Some(XmlReviewJump { id, presentation, mount: mount.clone(), receipt: receipt.clone(), core: super::scoped_jump::ScopedJump::new("xml-save-review", self.host.jump.core.controller.fresh()), cancel: cx.focus_handle(), replace: cx.focus_handle(), transfer: cx.focus_handle() });
        if !self.popout {
            let _ = self.root.update(cx, |root, _| root.external_launch.retire_focus_bound_effects());
        }
        window.open_alert_dialog(cx, move |alert, window, app| {
            let close = owner.clone();
            let close_mount = mount.clone();
            let cancel = owner.clone();
            let cancel_mount = mount.clone();
            let controls = owner.update(app, |view, cx| view.review_jump_controls(id, presentation, &mount, target_popout, window, cx)).ok();
            let (transfer, footer) = controls.unwrap_or_else(|| (div().into_any_element(), div().into_any_element()));
            let palette = appearance::current(app).palette;
            alert.centered().width(px(340.)).p_2().gap_2()
                .title(div().w_full().flex().justify_center().child("Confirm XML file overwrite"))
                .description(
                    div().id("xml-save-review-description").w_full().flex().flex_col().gap_1()
                        .text_color(appearance::to_hsla(palette.primary_text))
                        .child(div().flex().child(transfer))
                        .child(div().id("xml-save-full-path").w_full().max_h(px(120.))
                            .overflow_y_scroll().overflow_x_scroll()
                            .child(Label::new(description.clone()).whitespace_normal()))
                        .child(Label::new("Replace it with the selected UTF-8 XML payload?").whitespace_normal()),
                )
                .footer(div().flex().flex_col().gap_2()
                    .child(div().h(px(1.)).bg(appearance::to_hsla(palette.control_border)))
                    .child(footer))
                .close_button(true).keyboard(true).confirm()
                .on_cancel(move |_, _, app| {
                    cancel.update(app, |view, cx| {
                        if !view.review_callback_current(id, presentation, &cancel_mount) { return false; }
                        view.cancel_xml_save(id, cx); true
                    }).unwrap_or(false)
                })
                .on_close(move |_, _, app| {
                    let _ = close.update(app, |view, cx| {
                        if view.review_callback_current(id, presentation, &close_mount) { view.cancel_xml_save(id, cx); }
                    });
                })
                .on_ok(|_, _, _| false)
        });
        self.review_shell = window.focused(cx);
        let shortcut_owner = cx.entity().downgrade();
        let shortcut_mount = self.mount.clone();
        let shortcut_window = window.window_handle().window_id();
        self.review_shortcut = Some(cx.intercept_keystrokes(move |event, window, app| {
            if window.default_prevented() { return; }
            if event.keystroke.key != "w" || event.keystroke.modifiers != (Modifiers { control: true, ..Modifiers::default() })
                || window.window_handle().window_id() != shortcut_window { return; }
            let handled = shortcut_owner.update(app, |view, cx| {
                if !view.review_callback_current(id, presentation, &shortcut_mount)
                    || !window.has_active_dialog(cx)
                    || !view.review_shell.as_ref().is_some_and(|shell| shell.contains_focused(window, cx)) { return false; }
                view.cancel_xml_save(id, cx);
                window.close_dialog(cx);
                true
            }).unwrap_or(false);
            if handled { app.stop_propagation(); }
        }));
    }
    fn transfer_xml_save_review(&mut self, id: u64, presentation: u64, mount: &utility_mount::MountReceipt, receipt: &XmlReadReceipt, popout: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.review_callback_current(id, presentation, mount) || self.popout == popout
            || self.file_effect_pending() || self.clipboard_pending
            || (self.tree_copy_visibility.is_some() && self.tree_service_due)
            || self.admission.is_fenced() || !self.save_receipt_current(receipt, window)
            || !window.is_window_active() || !window.has_active_dialog(cx)
            || !self.review_shell.as_ref().is_some_and(|shell| shell.contains_focused(window, cx)) {
            return;
        }
        self.review_presentation.revoke();
        self.review_jump = None;
        self.review_shell = None;
        self.review_shortcut = None;
        self.review_transfer = true;
        window.close_dialog(cx);
        self.request_rehost(popout, cx);
    }
    pub(super) fn finish_rehost(&mut self, cx: &mut Context<Self>) {
        self.rehosting = false;
        if !self.popout && self.provisional_open.is_some() { self.rollback_gesture_open(cx); }
        if !std::mem::take(&mut self.review_transfer) { return; }
        let Some((id, _)) = self.save_review.as_ref() else { return; };
        let id = *id;
        let mount = self.mount.clone();
        let window = self.root_window;
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Some(view) = owner.upgrade() else { return; };
            let _ = update_kit_window_content(window, &view, cx, |view, window, cx| {
                if mount.is_current() && view.open && !view.rehosting {
                    if view.focus.contains_focused(window, cx) {
                        view.present_xml_save_review(id, window, cx);
                    } else {
                        view.feedback = Some("Review the existing XML file before replacing it.".into());
                        cx.notify();
                    }
                }
            });
        }).detach();
    }
    fn cancel_xml_save(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.rehosting { return; }
        if super::xml_save::take_review(&mut self.save_review, id).is_some() {
            self.review_presentation.revoke();
            self.review_jump = None;
            self.review_shell = None;
            self.review_shortcut = None;
            self.feedback = None;
            cx.notify();
        }
    }
    fn confirm_xml_save(&mut self, id: u64, presentation: u64, mount: &utility_mount::MountReceipt, receipt: &XmlReadReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.review_dialog_current(id, presentation, mount, window, cx) || self.file_write_pending
            || !self.save_receipt_current(receipt, window)
            || current_foreground_identity() != Some(receipt.owner.identity) { return false; }
        let Some(permit) = self.admission.admit() else { return false; };
        let Some(review) = super::xml_save::take_review(&mut self.save_review, id) else { return false; };
        self.review_presentation.revoke();
        self.review_jump = None;
        self.review_shell = None;
        self.review_shortcut = None;
        self.start_xml_save(review.path, review.payload, receipt.clone(), permit, true, cx);
        true
    }
    pub(super) fn schema_clear(
        &mut self,
        source: XmlSourceRevision,
        schema: XmlSchemaRevision,
        cx: &mut Context<Self>,
    ) {
        if !self.schema_live() {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        if snapshot.revision != Some(source)
            || snapshot.schema.revision != schema
            || snapshot.schema.selected_path.is_none()
        {
            return;
        }
        if let Engine::Active(session) = &self.engine {
            match session.clear_schema_path() {
                Ok(_) => {
                    self.schema_path_draft = None;
                    self.feedback = None;
                }
                Err(error) => self.feedback = Some(format!("Could not clear XSD: {error:?}")),
            }
        }
        cx.notify();
    }
    pub(super) fn schema_validate(
        &mut self,
        source: XmlSourceRevision,
        schema: XmlSchemaRevision,
        cx: &mut Context<Self>,
    ) {
        if !self.schema_live() {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        if snapshot.revision != Some(source)
            || snapshot.schema.revision != schema
            || snapshot.schema.selected_path.is_none()
            || snapshot.parse != XmlParseStatus::Ready
            || !matches!(snapshot.tree, XmlTreeStatus::Ready(_))
        {
            return;
        }
        if let Engine::Active(session) = &self.engine {
            match session.validate_selected_schema() {
                Ok(_) => self.feedback = None,
                Err(error) => self.feedback = Some(format!("Could not validate XML: {error:?}")),
            }
        }
        self.pump(cx);
        cx.notify();
    }
    fn format(&mut self, mode: XmlFormatMode, cx: &mut Context<Self>) {
        if !self.open
            || self.rehosting
            || self.schema_picker
            || !self.mount.is_current()
            || self.admission.is_fenced()
        {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        if snapshot.parse != XmlParseStatus::Ready {
            return;
        }
        let Some(revision) = snapshot.revision else {
            return;
        };
        self.output_epoch.fetch_add(1, Ordering::AcqRel);
        if let Engine::Active(session) = &self.engine {
            if let Err(error) = session.format(revision, mode) {
                self.feedback = Some(format!("Could not format XML: {error:?}"));
            } else {
                // The current session snapshot owns progress and completion.
                self.feedback = None;
            }
        }
        self.pump(cx);
        cx.notify();
    }
    fn apply_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open
            || self.rehosting
            || self.schema_picker
            || !self.mount.is_current()
            || self.admission.is_fenced()
        {
            return;
        }
        let Some(snapshot) = self.current_snapshot() else {
            return;
        };
        match multi_launcher::xml_source::output_text_for_apply(&snapshot) {
            Ok(text) => {
                self.epoch.fetch_add(1, Ordering::AcqRel);
                self.source = text.clone();
                self.feedback = None;
                self.input
                    .update(cx, |input, cx| input.set_value(&text, window, cx));
                self.submit(cx);
            }
            Err(error) => {
                self.feedback = Some(error);
                cx.notify();
            }
        }
    }
    fn clipboard(
        &mut self,
        intent: ClipboardIntent,
        tree_output: Option<(Arc<XmlNodeDetailOutput>, u64)>,
        scalar: Option<Arc<str>>,
        cx: &mut Context<Self>,
    ) {
        if !self.open || self.rehosting || self.schema_picker || self.clipboard_pending {
            return;
        }
        let output = if matches!(intent, ClipboardIntent::Output) {
            let Some(snapshot) = self.current_snapshot() else {
                return;
            };
            let XmlOutputStatus::Ready(output) = &snapshot.output else {
                return;
            };
            if multi_launcher::xml_source::current_output(&snapshot).is_none() {
                return;
            }
            Some(output.clone())
        } else {
            None
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.clipboard_pending = true;
        if matches!(intent, ClipboardIntent::Paste) && self.file_read_pending {
            self.epoch.fetch_add(1, Ordering::AcqRel);
        }
        let expected = self.epoch.load(Ordering::Acquire);
        let epoch = self.epoch.clone();
        let mount = self.mount.clone();
        let work_mount = mount.clone();
        let visibility = self.visibility.clone();
        let revision = tree_output.as_ref().map_or_else(
            || visibility.request_revision.load(Ordering::Acquire),
            |(_, revision)| *revision,
        );
        let native = self.native;
        let popout = self.popout;
        let admission = self.admission.clone();
        let source = self.source.clone();
        let xpath_epoch = self.xpath_epoch.clone();
        let expected_xpath = xpath_epoch.load(Ordering::Acquire);
        let worker_xpath_epoch = xpath_epoch.clone();
        let tree_epoch = self.tree_epoch.clone();
        let expected_tree = tree_epoch.load(Ordering::Acquire);
        let worker_tree_epoch = tree_epoch.clone();
        let output_epoch = self.output_epoch.clone();
        let expected_output = output_epoch.load(Ordering::Acquire);
        let worker_output_epoch = output_epoch.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            if !matches!(intent, ClipboardIntent::Paste) {
                if !clipboard_receipt_current(
                    &work_mount,
                    epoch.load(Ordering::Acquire),
                    expected,
                    !admission.is_fenced()
                        && json_utility::native_host_current(&visibility, revision, native, popout)
                        && (!matches!(intent, ClipboardIntent::Scalar)
                            || output_receipt_current(
                                worker_xpath_epoch.load(Ordering::Acquire),
                                expected_xpath,
                            ))
                        && (!matches!(intent, ClipboardIntent::Tree)
                            || output_receipt_current(
                                worker_tree_epoch.load(Ordering::Acquire),
                                expected_tree,
                            ))
                        && (!matches!(intent, ClipboardIntent::Output)
                            || output_receipt_current(
                                worker_output_epoch.load(Ordering::Acquire),
                                expected_output,
                            )),
                ) {
                    return Err("Clipboard request was superseded.".to_owned());
                }
                ArboardClipboardBackend
                    .write_text(scalar.as_deref().unwrap_or_else(|| {
                        tree_output.as_ref().map_or_else(
                            || {
                                output
                                    .as_ref()
                                    .map_or(source.as_str(), |output| output.text.as_str())
                            },
                            |(output, _)| output.value.as_str(),
                        )
                    }))
                    .map(|_| None)
                    .map_err(|error| format!("Could not copy XML: {error}"))
            } else {
                ArboardClipboardBackend
                    .read_text()
                    .map_err(|error| format!("Could not read clipboard: {error}"))
                    .and_then(|text| {
                        multi_launcher::xml_source::validate_clipboard_source(&text)?;
                        Ok(Some(text))
                    })
            }
        });
        let weak = cx.entity().downgrade();
        let root = self.root_window;
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(root, &view, cx, |view, window, cx| {
                view.clipboard_pending = false;
                if !view.open
                    || !clipboard_receipt_current(
                        &mount,
                        view.epoch.load(Ordering::Acquire),
                        expected,
                        !view.admission.is_fenced()
                            && (!matches!(intent, ClipboardIntent::Scalar)
                                || output_receipt_current(
                                    xpath_epoch.load(Ordering::Acquire),
                                    expected_xpath,
                                ))
                            && (!matches!(intent, ClipboardIntent::Tree)
                                || output_receipt_current(
                                    tree_epoch.load(Ordering::Acquire),
                                    expected_tree,
                                ))
                            && (!matches!(intent, ClipboardIntent::Output)
                                || output_receipt_current(
                                    output_epoch.load(Ordering::Acquire),
                                    expected_output,
                                ))
                            && json_utility::native_host_current(
                                &view.visibility,
                                revision,
                                view.native,
                                popout,
                            ),
                    )
                {
                    view.service_current_tree(cx);
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Some(text)) => {
                        view.epoch.fetch_add(1, Ordering::AcqRel);
                        view.source = text.clone();
                        view.feedback = None;
                        view.input
                            .update(cx, |input, cx| input.set_value(&text, window, cx));
                        view.submit(cx);
                    }
                    Ok(None) => {
                        view.feedback = Some(
                            if matches!(intent, ClipboardIntent::Output) {
                                "Copied current XML output."
                            } else if matches!(intent, ClipboardIntent::Scalar) {
                                "Copied current XPath scalar text."
                            } else if matches!(intent, ClipboardIntent::Tree) {
                                "Copied the selected XML value."
                            } else {
                                "XML source copied"
                            }
                            .into(),
                        )
                    }
                    Err(error) => view.feedback = Some(error),
                }
                view.service_current_tree(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
use super::xml_jump::{Role as JumpRole, Scope as JumpScope};

#[derive(Debug, PartialEq, Eq)]
enum ResultFocus {
    Stale,
    RowOnly,
    Selected,
}

fn result_focus<T: Eq>(
    current: Option<T>,
    expected: T,
    select: impl FnOnce() -> bool,
) -> ResultFocus {
    if current != Some(expected) {
        ResultFocus::Stale
    } else if select() {
        ResultFocus::Selected
    } else {
        ResultFocus::RowOnly
    }
}

#[derive(Clone, Copy)]
enum XmlToolbarAction {
    SaveSource,
    SaveOutput,
    Open,
    Paste,
    CopySource,
    Format(XmlFormatMode, u64),
    CopyOutput(u64),
    ApplyOutput(u64),
    Clear,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum XmlTab {
    Source,
    Output,
    Tree,
    XPath,
    Validation,
}

impl XmlToolbarAction {
    fn toolbar(source_epoch: u64, output_epoch: u64) -> [(Self, &'static str, &'static str); 10] {
        use XmlToolbarAction::*;
        [
            (Open, "xml-open-file", "Open XML…"),
            (Paste, "xml-paste", "Paste Clipboard"),
            (CopySource, "xml-copy", "Copy Source"),
            (Clear, "xml-clear", "Clear Source"),
            (CopyOutput(output_epoch), "xml-copy-output", "Copy Output"),
            (Format(XmlFormatMode::Pretty, source_epoch), "xml-format", "Format"),
            (Format(XmlFormatMode::Minify, source_epoch), "xml-minify", "Minify"),
            (ApplyOutput(output_epoch), "xml-apply-output", "Apply Output to Source"),
            (SaveSource, "xml-save-source", "Save Source As…"),
            (SaveOutput, "xml-save-output", "Save Output As…"),
        ]
    }

    fn role(self) -> JumpRole {
        match self {
            Self::Open => JumpRole::Open,
            Self::Paste => JumpRole::Paste,
            Self::CopySource => JumpRole::CopySource,
            Self::Clear => JumpRole::Clear,
            Self::CopyOutput(_) => JumpRole::CopyOutput,
            Self::Format(XmlFormatMode::Pretty, _) => JumpRole::Format,
            Self::Format(XmlFormatMode::Minify, _) => JumpRole::Minify,
            Self::ApplyOutput(_) => JumpRole::Apply,
            Self::SaveSource => JumpRole::Save,
            Self::SaveOutput => JumpRole::SaveOutput,
        }
    }
}

impl XmlWorkspace {
    pub(super) fn jump_revisions(&self) -> (u64, u64) {
        (self.epoch.load(Ordering::Acquire), self.output_epoch.load(Ordering::Acquire))
    }

    pub(super) fn jump_button_focus(&self, role: JumpRole) -> &FocusHandle {
        match role {
            JumpRole::TreeTab => &self.tree_focus,
            JumpRole::XPathTab => &self.xpath_focus,
            JumpRole::ValidationTab => &self.schema_focus,
            JumpRole::OutputTab => &self.output_focus,
            _ => self.host.jump.button_focus(role),
        }
    }

    #[inline(never)]
    fn render_rehost_button(&self, draft: Option<Rc<RefCell<JumpGeometryDraft>>>, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount.clone();
        self.host.jump.wrap_button(Button::new("xml-rehost")
            .track_focus(self.jump_button_focus(JumpRole::Host))
            .label(if self.popout { "Dock" } else { "Pop Out" })
            .disabled(!self.can_offer_rehost())
            .tab_stop(self.can_offer_rehost())
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() {
                    view.request_inline_rehost(!view.popout, window, cx);
                }
            })), JumpRole::Host, draft, cx)
    }

    #[inline(never)]
    fn render_close_button(&self, draft: Option<Rc<RefCell<JumpGeometryDraft>>>, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount.clone();
        self.host.jump.wrap_button(Button::new("xml-close")
            .track_focus(self.jump_button_focus(JumpRole::Close))
            .label("Close")
            .disabled(self.native_close_blocked())
            .tab_stop(!self.native_close_blocked())
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() && view.open && !view.admission.is_fenced() {
                    view.close(window, cx);
                }
            })), JumpRole::Close, draft, cx)
    }

    #[inline(never)]
    fn render_actions(
        &self,
        scope: JumpScope,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let source_epoch = self.epoch.load(Ordering::Acquire);
        let output_epoch = self.output_epoch.load(Ordering::Acquire);
        let actions = XmlToolbarAction::toolbar(source_epoch, output_epoch);
        div()
            .flex()
            .flex_wrap()
            .when(self.schema_tab, |row| row.flex_shrink_0())
            .gap_2()
            .child(self.render_rehost_button(jump_draft.clone(), cx))
            .children(actions.into_iter().map(|(action, id, label)| {
                self.render_action_button(action, id, label, action.role().allowed(scope), jump_draft.clone(), cx)
            }))
            .child(self.render_close_button(jump_draft, cx))
            .into_any_element()
    }

    // Build and erase one Kit button at a time. In debug builds the toolbar's
    // typed builder temporaries otherwise exhaust the nested native layout stack.
    #[inline(never)]
    fn render_action_button(
        &self,
        action: XmlToolbarAction,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount.clone();
        let button = Button::new(id)
            .label(label)
            .small()
            .disabled(!enabled)
            .tab_stop(enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() {
                    view.run_toolbar_action(action, window, cx);
                }
            }));
        let role = action.role();
        self.host.jump.wrap_button(button.track_focus(self.jump_button_focus(role)), role, jump_draft, cx)
    }

    fn run_toolbar_action(
        &mut self,
        action: XmlToolbarAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !action.role().allowed(JumpScope::new(self)) { return; }
        match action {
            XmlToolbarAction::SaveSource => self.save_source_as(window, cx),
            XmlToolbarAction::SaveOutput => self.save_output_as(window, cx),
            XmlToolbarAction::Open => self.open_xml_file(window, cx),
            XmlToolbarAction::Paste => self.clipboard(ClipboardIntent::Paste, None, None, cx),
            XmlToolbarAction::CopySource => self.clipboard(ClipboardIntent::Source, None, None, cx),
            XmlToolbarAction::Format(mode, epoch)
                if self.epoch.load(Ordering::Acquire) == epoch =>
            {
                self.format(mode, cx);
            }
            XmlToolbarAction::CopyOutput(epoch)
                if self.output_epoch.load(Ordering::Acquire) == epoch =>
            {
                self.clipboard(ClipboardIntent::Output, None, None, cx);
            }
            XmlToolbarAction::ApplyOutput(epoch)
                if self.output_epoch.load(Ordering::Acquire) == epoch =>
            {
                self.apply_output(window, cx);
            }
            XmlToolbarAction::Clear
                if self.open
                    && !self.rehosting
                    && !self.schema_picker
                    && !self.admission.is_fenced() =>
            {
                self.epoch.fetch_add(1, Ordering::AcqRel);
                self.source.clear();
                self.feedback = None;
                self.input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.submit(cx);
                self.focus_editor(window, cx);
            }
            _ => {}
        }
    }

    #[inline(never)]
    fn render_tabs(
        &self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use XmlTab::*;

        let tab = |tab, id, label, role, cx: &mut Context<Self>| {
            self.render_tab_button(tab, id, label, role, jump_draft.clone(), cx)
        };
        let source = tab(Source, "xml-tab-source", "Source", JumpRole::SourceTab, cx);
        let tree = tab(Tree, "xml-tab-tree", "Tree", JumpRole::TreeTab, cx);
        let xpath = tab(XPath, "xml-tab-xpath", "XPath", JumpRole::XPathTab, cx);
        let validation = tab(Validation, "xml-tab-validation", "Validation", JumpRole::ValidationTab, cx);
        let output = tab(Output, "xml-tab-output", "Output", JumpRole::OutputTab, cx);
        div()
            .flex()
            .flex_wrap()
            .when(self.schema_tab, |row| row.flex_shrink_0())
            .gap_1()
            .children([source, tree, xpath, validation, output])
            .into_any_element()
    }

    #[inline(never)]
    fn render_tab_button(
        &self,
        tab: XmlTab,
        id: &'static str,
        label: &'static str,
        role: JumpRole,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount.clone();
        let button = Button::new(id)
            .label(label)
            .small()
            .disabled(self.rehosting)
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() {
                    view.select_tab(tab, window, cx);
                }
            }));
        self.host.jump.wrap_button(button.track_focus(self.jump_button_focus(role)), role, jump_draft, cx)
    }

    fn select_tab(&mut self, tab: XmlTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.admission.is_fenced() || self.schema_picker {
            return;
        }
        if tab != XmlTab::XPath {
            self.xpath_epoch.fetch_add(1, Ordering::AcqRel);
        }
        self.tree_epoch.fetch_add(1, Ordering::AcqRel);
        self.tree.revoke_copy_authority();
        self.tree_copy_visibility = None;
        self.tree_copy_request = None;
        self.schema_tab = tab == XmlTab::Validation;
        self.xpath_tab = tab == XmlTab::XPath;
        self.tree_tab = tab == XmlTab::Tree;
        self.output_tab = tab == XmlTab::Output;
        self.focus_editor(window, cx);
        if matches!(tab, XmlTab::Tree | XmlTab::XPath) {
            self.service_current_tree(cx);
        }
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn measured_list(&self, rows: impl IntoElement, cx: &Context<Self>) -> AnyElement {
        let owner = cx.entity().downgrade();
        let mount = self.tree_mount();
        let scroll = self.workspace_scroll.clone();
        let tree = self.tree_tab;
        let previous = if tree { self.tree_available } else { self.xpath_available };
        let padding = if self.popout { 0. } else { 8. };
        let measure = gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
            let viewport = scroll.bounds();
            if viewport.size.height <= px(0.) { return; }
            let remaining = list_remaining_height(
                f32::from(viewport.origin.y + viewport.size.height),
                f32::from(bounds.origin.y),
                f32::from(scroll.offset().y),
                padding,
            );
            if previous == remaining { return; }
            let owner = owner.clone();
            let mount = mount.clone();
            window.defer(app, move |window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !mount.is_current() || !mount.matches(&view.mount)
                        || !view.is_mounted_in(window.window_handle().window_id(), view.popout)
                        || !(if tree { view.tree_tab } else { view.xpath_tab })
                    { return; }
                    let height = if tree { &mut view.tree_available } else { &mut view.xpath_available };
                    if *height != remaining {
                        *height = remaining;
                        cx.notify();
                    }
                });
            });
        }).absolute().inset_0();
        div().relative().w_full().flex_shrink_0().child(rows).child(measure).into_any_element()
    }

    fn render_content(
        &mut self,
        snapshot: Option<&XmlSessionSnapshot>,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.schema_tab {
            return super::xml_schema::render(self, jump_draft, cx);
        }
        if self.xpath_tab {
            return super::xml_xpath::render(self, jump_draft, cx);
        }
        if self.tree_tab {
            return super::xml_tree::render(self, jump_draft, cx);
        }
        if !self.output_tab {
            let editor = Textarea::new(&self.input)
                .disabled(self.rehosting)
                .aria_label("XML Source")
                .tab_index(0);
            let editor = self.host.jump.wrap_source_editor(editor.h_full(), jump_draft, cx);
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(if self.popout { 0. } else { 100. }))
                .child(editor)
                .into_any_element();
        }
        if let Some(output) = snapshot.and_then(multi_launcher::xml_source::current_output) {
            let preview = multi_launcher::xml_source::output_preview(&output.text);
            let guidance = output_guidance(output.text.len(), preview.len());
            return div()
                .flex().flex_col().flex_1().min_w_0().min_h(px(120.)).gap_1()
                .child(Label::new(format!("{} UTF-8 bytes", output.text.len())))
                .child(div().id("xml-output-preview").flex_1().min_h(px(64.)).min_w_0()
                    .flex().items_start().overflow_scroll()
                    .child(div().flex_shrink_0().font_family("Consolas").whitespace_nowrap().child(preview.to_owned())))
                .child(div().text_sm().whitespace_normal().flex_shrink_0().child(guidance))
                .into_any_element();
        }
        let output_text = match snapshot.map(|snapshot| &snapshot.output) {
            Some(XmlOutputStatus::Pending(XmlFormatMode::Pretty)) => {
                "Formatting the current XML…".to_owned()
            }
            Some(XmlOutputStatus::Pending(XmlFormatMode::Minify)) => {
                "Minifying the current XML…".to_owned()
            }
            Some(XmlOutputStatus::Failed(error)) => format!(
                "XML output failed: {}",
                multi_launcher::xml_source::xml_error_message(error)
            ),
            _ => "Format or minify the current parsed source to create output.".to_owned(),
        };
        div()
            .id("xml-output-preview")
            .whitespace_normal()
            .when(matches!(snapshot.map(|s| &s.output), Some(XmlOutputStatus::Failed(_))), |row| {
                row.role(Role::Alert).text_color(appearance::to_hsla(appearance::current(cx).palette.error))
            })
            .child(output_text)
            .into_any_element()
    }

    #[inline(never)]
    fn render_save_review(&self, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let present_mount = self.mount.clone();
        let cancel_mount = self.mount.clone();
        div()
            .flex()
            .gap_2()
            .child(
                Button::new("xml-review-save")
                    .label("Review replacement")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if present_mount.is_current() {
                            view.present_xml_save_review(id, window, cx);
                        }
                    })),
            )
            .child(
                Button::new("xml-cancel-save")
                    .label("Cancel Save")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if cancel_mount.is_current() {
                            view.cancel_xml_save(id, cx);
                        }
                    })),
            )
            .into_any_element()
    }
}

fn list_remaining_height(bottom: f32, list_top: f32, scroll_y: f32, padding: f32) -> f32 {
    // Wrapped controls change the list origin, but scrolling the workspace must not resize it.
    (bottom - (list_top - scroll_y) - padding).max(0.).round()
}

fn output_guidance(bytes: usize, preview_bytes: usize) -> &'static str {
    if preview_bytes < bytes {
        "Preview clipped. Copy or save the full output. Formatting leaves Source unchanged."
    } else {
        "Format and Minify keep output separate until you apply it to Source."
    }
}

fn output_limit_warning(bytes: usize) -> Option<String> {
    (bytes > multi_launcher::xml_toolkit_engine::MAX_XML_INPUT_BYTES).then(|| {
        format!("Output is {bytes} bytes and exceeds the 4 MiB source limit. Apply is disabled. You can still copy or save the full output.")
    })
}

fn parse_feedback(parse: &XmlParseStatus, primary: Hsla, error: Hsla) -> (SharedString, Role, Hsla) {
    match parse {
        XmlParseStatus::Empty => ("No XML source is loaded.".into(), Role::Status, primary.opacity(0.65)),
        XmlParseStatus::Pending => ("Parsing the current XML source…".into(), Role::Status, primary.opacity(0.65)),
        XmlParseStatus::Ready => ("XML is well formed.".into(), Role::Status, primary),
        XmlParseStatus::Failed(reason) => (
            format!("XML parse error: {}", multi_launcher::xml_source::xml_error_message(reason)).into(),
            Role::Alert,
            error,
        ),
    }
}

impl Render for XmlWorkspace {
    #[inline(never)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let source_tab = !self.schema_tab && !self.xpath_tab && !self.tree_tab && !self.output_tab;
        let scope = super::xml_jump::Scope::new(self);
        let tree_height = super::xml_tree::pane_heights(self.tree_available).0;
        let jump_draft = self.host.jump.begin(scope, tree_height);
        let jump_publisher = jump_draft.clone().map(|draft| {
            self.host.jump.publish(
                draft,
                self.mount.clone(),
                self.host.root_window.window_id(),
                scope,
                cx,
            )
        });
        let escape_mount = self.mount.clone();
        let snapshot = self.current_snapshot();
        let feedback = workspace_feedback(self.feedback.as_deref(), snapshot.as_deref());
        let actions = self.render_actions(scope, jump_draft.clone(), cx);
        let tabs = self.render_tabs(jump_draft.clone(), cx);
        let content = self.render_content(snapshot.as_deref(), jump_draft, cx);
        let save_review = self
            .save_review
            .as_ref()
            .filter(|(id, _)| {
                !self.rehosting
                    && !(self.review_presentation.owns_review(*id) && window.has_active_dialog(cx))
            })
            .map(|(id, _)| self.render_save_review(*id, cx));
        let palette = appearance::current(cx).palette;
        let primary = appearance::to_hsla(palette.primary_text);
        let (status, role, color) = match &self.engine {
            Engine::Starting { .. } => ("Starting XML session…".into(), Role::Status, primary),
            Engine::Closing(_) => ("Stopping XML session…".into(), Role::Status, primary),
            Engine::Idle => ("XML session unavailable".into(), Role::Status, primary),
            Engine::Active(session)
                if !current_source_revision(
                    self.accepted_revision,
                    session.snapshot().revision,
                ) =>
            {
                ("XML source could not be submitted".into(), Role::Status, primary)
            }
            Engine::Active(session) => parse_feedback(&session.snapshot().parse, primary, appearance::to_hsla(palette.error)),
        };
        div()
            .id("xml-workspace")
            .key_context("XmlUtilityWindow")
            .track_focus(&self.focus)
            .capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    let contexts = window.context_stack();
                    if escape_mount.is_current()
                        && view.open
                        && !view.admission.is_fenced()
                        && view.focus.contains_focused(window, cx)
                        && !window.has_active_dialog(cx)
                        && !context_stack_has_primary(&contexts, "PopupMenu")
                        && !context_stack_has_primary(&contexts, "Dialog")
                        && !context_stack_has_primary(&contexts, "AlertDialog")
                    {
                        if view.rehosting {
                            cx.stop_propagation();
                            return;
                        }
                        if let Some((id, _)) = view.save_review.as_ref() {
                            let id = *id;
                            view.cancel_xml_save(id, cx);
                        } else {
                            view.close(window, cx);
                        }
                        cx.stop_propagation();
                    }
                },
            ))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if window.default_prevented() {
                    return;
                }
                if event.keystroke.key == "w"
                    && event.keystroke.modifiers.control
                    && view.focus.contains_focused(window, cx)
                    && !window.has_active_dialog(cx)
                    && view.root.upgrade().is_some_and(|root| {
                        root.read(cx).structured_pins.saved(Panel::XmlToolkitDialog)
                    })
                {
                    cx.stop_propagation();
                }
            }))
            .w_full()
            .when(self.popout && (source_tab || self.output_tab || self.tree_tab || self.xpath_tab), |body| body.h_full())
            .flex()
            .flex_col()
            .gap_2()
            .when(!self.popout, |body| {
                body.flex_1().min_h(px(0.)).overflow_y_scroll().track_scroll(&self.workspace_scroll).p_2()
            })
            .when(self.popout && (self.tree_tab || self.xpath_tab), |body| {
                body.overflow_y_scroll().track_scroll(&self.workspace_scroll)
            })
            .when(!self.popout && (self.tree_tab || self.xpath_tab), |body| body.pb(px(8.)))
            .child(actions)
            .children(feedback.map(|text| {
                div().id("xml-feedback").role(Role::Status).aria_label(text.clone())
                    .min_w(px(0.)).whitespace_normal().text_sm().child(text)
            }))
            .children(snapshot.as_deref().and_then(multi_launcher::xml_source::current_output)
                .and_then(|output| output_limit_warning(output.text.len()))
                .map(|warning| div().id("xml-output-limit").role(Role::Status)
                    .flex_shrink_0().whitespace_normal().text_sm().child(warning)))
            .child(
                div().id("xml-status").role(role).aria_label(status.clone()).text_color(color)
                    .when(self.schema_tab, |row| row.flex_shrink_0().min_w(px(0.)).whitespace_normal())
                    .child(status),
            )
            .child(tabs)
            .child(content)
            .when(source_tab, |body| {
                let policy = format!(
                    "Source input is limited to {} UTF-8 bytes. XML is parsed offline with DTD and external entity resolution disabled.",
                    multi_launcher::xml_toolkit_engine::MAX_XML_INPUT_BYTES
                );
                body.child(div().id("xml-source-policy").role(Role::Label)
                    .aria_label(policy.clone()).aria_value(policy.clone())
                    .flex_shrink_0().min_w(px(0.)).whitespace_normal().text_sm().child(policy))
            })
            .children(save_review)
            .children(jump_publisher)
            .children(
                self.geometry_error
                    .as_ref()
                    .map(|text| Label::new(text.clone())),
            )
            .into_any_element()
    }
}
impl RootWindow {
    pub(super) fn gesture_xml_open_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "xml_toolkit")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_xml_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn xml_gesture_source_current(&self, source: &utility_host::ColdUtilityOrigin, require_active: bool,
        cx: &mut Context<Self>) -> bool {
        source.host.update(cx, |_, window, app| self.xml_gesture_source_in_window(source, require_active, window, app)).unwrap_or(false)
    }

    fn xml_gesture_source_in_window(&self, source: &utility_host::ColdUtilityOrigin, require_active: bool,
        window: &mut Window, app: &mut App) -> bool {
        self.native_window == Some(source.native)
            && self.root_window.is_some_and(|host| host.window_id() == source.host.window_id())
            && window.window_handle().window_id() == source.host.window_id()
            && json_utility::native_host_current(&self.root_visibility, source.revision, Some(source.native), false)
            && (!require_active || current_foreground_identity() == Some(source.native.identity))
            && (!require_active || window.is_window_active()) && !window.has_active_dialog(app) && !window.has_active_prompt()
            && !self.root_menu_or_dialog_open(&window.context_stack())
            && checked_native_window(window).ok().flatten() == Some(source.native)
            && window.focused(app).as_ref() == Some(&source.focus)
            && self.external_owner_is_current(Some(&source.focus), window, app)
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_xml(&mut self, receipt: gesture_query::GestureXmlOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        if !receipt.current(self, cx) || !self.query.focus_handle(cx).is_focused(window)
            || !self.xml_gesture_source_in_window(&source, true, window, cx) { return; }
        let existing = self.xml_view.clone();
        if let Some(popup) = &self.xml_popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let state = view.read(cx);
            if state.rehosting || !state.transfer_effects_idle() || !state.is_mounted_in(popup.window.window_id(), true) { return; }
            let mount = state.mount_receipt();
            let activation = state.activation_revision.clone();
            let popup_window = popup.window;
            let target_current = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                xml_gesture_popup_current(view, &mount, target, window, cx)
            }).unwrap_or(false);
            if !target_current || !receipt.current(self, cx) || !self.xml_gesture_source_in_window(&source, true, window, cx)
                || !self.xml_view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                || !self.xml_popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target))
                || checked_native_window(window).ok().flatten() != Some(native) || !focus.is_focused(window) { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                && receipt.claim_admitted()) != Some(true) { return; }
            let serial = activation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let source_dialog_clear = !window.has_active_dialog(cx);
            let source_window: &Window = &*window;
            let app: &App = &*cx;
            if !source_dialog_clear || !activate_for_secondary_window_if(&activation, serial, target, Some(native.identity), &||
                mount.is_current() && receipt.current(self, app) && !source_window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&source_window.context_stack()) && focus.is_focused(source_window)
                    && self.external_owner_is_current(Some(&focus), source_window, app)) { return; }
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let current = root.update(cx, |root, cx| receipt.current(root, cx) && root.xml_gesture_source_current(&source, false, cx)
                    && root.xml_view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                    && root.xml_popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target)))
                    .unwrap_or(false);
                if !current || !mount.is_current() || activation.load(Ordering::Acquire) != serial
                    || current_foreground_identity() != Some(target.identity) { return; }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if xml_gesture_popup_current(view, &mount, target, window, cx) && window.is_window_active()
                        && current_foreground_identity() == Some(target.identity) { view.reopen(window, cx); }
                });
            }).detach();
            return;
        }
        if existing.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.rehosting || view.has_gesture_open() || !view.transfer_effects_idle()
                || (view.open && !view.is_mounted_in(window.window_handle().window_id(), false))
        }) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
            && receipt.claim_admitted()) != Some(true) { return; }
        if let Some(view) = existing.as_ref().filter(|view| view.read(cx).open) {
            view.update(cx, |view, cx| view.reopen(window, cx));
            self.raise_attached_xml(view, window, cx);
            panel_stack::promote(&mut self.panel_stack, Panel::XmlToolkitDialog);
            cx.notify();
            return;
        }
        let popout = multi_launcher::settings::UtilityToolKey::parse("xml-toolkit").ok()
            .and_then(|key| self.utility_presentations.preference(key)).unwrap_or(RememberedPresentation::Popout)
            == RememberedPresentation::Popout;
        let Some(root_window) = self.root_window else { return; };
        let retained = existing.is_some();
        let view = if let Some(view) = existing { view } else {
            let root = cx.entity().downgrade();
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let activity = self.activity_center.clone();
            let jump = self.search_jump_mode.fresh();
            cx.new(|cx| XmlWorkspace::new(window, cx, root, root_window, Some(native), visibility, admission, activity, jump))
        };
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let mount = view.update(cx, |view, cx| {
            if retained { view.replace_mount(root_window, Some(native), window, cx); }
            view.popout = false;
            view.return_focus = Some(focus);
            if !popout { view.reopen(window, cx); return view.mount.clone(); }
            view.open = true;
            view.rehosting = true;
            view.activation_revision.fetch_add(1, Ordering::AcqRel);
            view.provisional_open = Some(ProvisionalXmlOpen { owner: cx.entity().entity_id(), retained, mount: view.mount.clone() });
            view.gesture_open = Some(GestureXmlOpen { receipt, source: source.clone(), focus_lease: lease, _focus_guard: focus_guard });
            view.mount.clone()
        });
        self.xml_view = Some(view.clone());
        panel_stack::promote(&mut self.panel_stack, Panel::XmlToolkitDialog);
        if popout { self.start_xml_rehost(true, None, mount, cx); drop(permit); }
        else { self.raise_attached_xml(&view, window, cx); }
        cx.notify();
    }

    pub(super) fn mount_pinned_xml(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.xml_view.is_some() { return; }
        let Some(root_window) = self.root_window else { return; };
        let root = cx.entity().downgrade();
        let view = cx.new(|cx| XmlWorkspace::new(window, cx, root, root_window, self.native_window, self.root_visibility.clone(), self.restart_admission.clone(), self.activity_center.clone(), self.search_jump_mode.fresh()));
        let native = self.native_window;
        view.update(cx, |view, cx| { view.replace_mount(root_window, native, window, cx); view.open = true; view.start(cx); });
        self.xml_view = Some(view.clone());
        self.sync_xml_workspace_mount(cx);
        panel_stack::ensure(&mut self.panel_stack, Panel::XmlToolkitDialog);
        let popout = multi_launcher::settings::UtilityToolKey::parse("xml-toolkit")
            .ok()
            .and_then(|key| self.utility_presentations.preference(key))
            .unwrap_or(RememberedPresentation::Popout) == RememberedPresentation::Popout;
        if popout { view.update(cx, |view, cx| view.request_rehost_with_intent(true, true, cx)); }
    }
    pub(super) fn retire_xml_workspace(&mut self, cx: &mut Context<Self>) {
        self.drain_xml_native_geometry(cx, true);
        self.floating_workspace.unmount(KEY);
        if let Some(view) = self.xml_view.clone() { view.update(cx, |view, cx| view.shutdown(cx)); }
    }
    pub(super) fn open_xml_toolkit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut host = OpenHost::default();
        multi_launcher::commands::handlers::handle_xml_toolkit(&mut host, XmlToolkitCommand::Open);
        if !host.0 || self.restart_admission.is_fenced() {
            return;
        }
        if self.xml_view.as_ref().is_some_and(|view| view.read(cx).rehosting) { return; }
        if let (Some(popup), Some(view), Some(root_native)) = (&self.xml_popup, &self.xml_view, self.native_window) {
            let Some(native) = popup.native else { return; };
            if current_foreground_identity() != Some(root_native.identity) { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            let popup_window = popup.window;
            let view = view.clone();
            let receipt = view.read(cx).mount_receipt();
            let guard = view.read(cx).activation_revision.clone();
            let revision = guard.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let worker_guard = guard.clone();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                cx.background_executor().spawn(async move {
                    activate_for_secondary_window(&worker_guard, revision, native, Some(root_native.identity));
                }).await;
                if !receipt.is_current() || guard.load(Ordering::Acquire) != revision
                    || current_foreground_identity() != Some(native.identity) { return; }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if receipt.is_current() && view.popout && !view.rehosting { view.reopen(window, cx); }
                });
            }).detach();
            return;
        }
        let Some(root_window) = self.root_window else {
            return;
        };
        let root = cx.entity().downgrade();
        let view = self.xml_view.clone().unwrap_or_else(|| {
            cx.new(|cx| {
                XmlWorkspace::new(
                    window,
                    cx,
                    root,
                    root_window,
                    self.native_window,
                    self.root_visibility.clone(),
                    self.restart_admission.clone(),
                    self.activity_center.clone(),
                    self.search_jump_mode.fresh(),
                )
            })
        });
        let origin = self.query.focus_handle(cx);
        let was_open = view.read(cx).open;
        let root_native = self.native_window;
        let should_popout = multi_launcher::settings::UtilityToolKey::parse("xml-toolkit").ok()
            .and_then(|key| self.utility_presentations.preference(key))
            .unwrap_or(RememberedPresentation::Popout) == RememberedPresentation::Popout;
        view.update(cx, |view, cx| {
            if !view.open {
                view.popout = false;
                view.replace_mount(root_window, root_native, window, cx);
                view.return_focus = Some(origin);
            }
            view.reopen(window, cx);
        });
        self.xml_view = Some(view.clone());
        panel_stack::promote(&mut self.panel_stack, Panel::XmlToolkitDialog);
        self.raise_attached_xml(&view, window, cx);
        if !was_open && should_popout { view.update(cx, |view, cx| view.request_rehost(true, cx)); }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn xml_toolbar_actions_follow_host_and_precede_close_in_jump_order() {
        use super::{JumpRole, XmlToolbarAction};
        let actions = XmlToolbarAction::toolbar(12, 34);
        let roles: Vec<_> = std::iter::once(JumpRole::Host)
            .chain(actions.into_iter().map(|(action, _, _)| action.role()))
            .chain(std::iter::once(JumpRole::Close))
            .map(|role| role as usize)
            .collect();
        assert_eq!(roles, (0..=JumpRole::Close as usize).collect::<Vec<_>>());
    }

    #[test]
    fn xml_format_feedback_follows_completion_and_preserves_newer_messages() {
        use super::{XmlFormatMode, XmlOutputStatus, XmlSessionSnapshot, format_complete_feedback,
            format_feedback, workspace_feedback};
        use multi_launcher::xml_toolkit_engine::XmlEngineError;
        assert_eq!(format_feedback(XmlFormatMode::Pretty), "Formatting current XML…");
        assert_eq!(format_feedback(XmlFormatMode::Minify), "Minifying current XML…");
        assert_eq!(format_complete_feedback(XmlFormatMode::Pretty), "Formatted XML output is ready.");
        assert_eq!(format_complete_feedback(XmlFormatMode::Minify), "Minified XML output is ready.");
        let mut snapshot = XmlSessionSnapshot::default();
        assert_eq!(workspace_feedback(None, Some(&snapshot)), None);
        snapshot.output = XmlOutputStatus::Pending(XmlFormatMode::Pretty);
        assert_eq!(workspace_feedback(None, Some(&snapshot)).as_deref(), Some("Formatting current XML…"));
        assert_eq!(workspace_feedback(Some("Copied current XML output."), Some(&snapshot)).as_deref(),
            Some("Copied current XML output."));
        snapshot.output = XmlOutputStatus::Failed(XmlEngineError::XPath("format failed".into()));
        assert!(workspace_feedback(None, Some(&snapshot)).unwrap().contains("format failed"));
        assert_eq!(workspace_feedback(Some("Saved XML file."), Some(&snapshot)).as_deref(),
            Some("Saved XML file."));
        snapshot.output = XmlOutputStatus::Empty;
        assert_eq!(workspace_feedback(None, Some(&snapshot)), None);
    }
    use super::super::utility_mount::MountOwner;
    use super::{
        clipboard_receipt_current, output_receipt_current, provider_is_current, pump_needed,
        snapshot_pending, startup_disposition, StartupDisposition,
    };
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::xml_toolkit::XmlToolkitPlugin;

    #[::core::prelude::v1::test]
    fn list_height_tracks_wrapping_but_ignores_workspace_scrolling() {
        use super::list_remaining_height;
        assert_eq!(list_remaining_height(700., 292., 0., 8.), 400.);
        assert_eq!(list_remaining_height(700., 202., -90., 8.), 400.);
        assert_eq!(list_remaining_height(700., 332., 0., 8.), 360.);
        assert_eq!(list_remaining_height(300., 332., 0., 0.), 0.);
    }

    #[test]
    fn xpath_focus_accepts_unprojected_current_rows_without_selecting_stale_results() {
        use super::{ResultFocus, result_focus};
        assert_eq!(result_focus(Some(7), 7, || false), ResultFocus::RowOnly);
        assert_eq!(result_focus(Some(7), 7, || true), ResultFocus::Selected);
        for stale in [None, Some(8)] {
            assert_eq!(
                result_focus(stale, 7, || panic!("stale selection")),
                ResultFocus::Stale
            );
        }
    }

    #[test]
    fn xml_parse_feedback_matches_stock_messages_and_accessible_tones() {
        use super::{Role, XmlParseStatus, parse_feedback};
        use gpui_kit::gpui;
        use multi_launcher::xml_toolkit_engine::{XmlDiagnostic, XmlEngineError};
        let primary = gpui::white();
        let error = gpui::red();
        let failed = XmlParseStatus::Failed(XmlEngineError::Parse(XmlDiagnostic {
            line: Some(4), column: Some(2), message: "Unclosed element".into(),
        }));
        for (state, message, role, color) in [
            (XmlParseStatus::Empty, "No XML source is loaded.", Role::Status, primary.opacity(0.65)),
            (XmlParseStatus::Pending, "Parsing the current XML source…", Role::Status, primary.opacity(0.65)),
            (XmlParseStatus::Ready, "XML is well formed.", Role::Status, primary),
            (failed, "XML parse error: line 4, column 2: Unclosed element", Role::Alert, error),
        ] {
            assert_eq!(parse_feedback(&state, primary, error), (message.into(), role, color));
        }
    }

    #[test]
    fn gesture_xml_requires_exact_first_stock_row_and_routed_membership() {
        use super::{gesture_xml_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use std::collections::{HashMap, HashSet};
        for query in ["xml", "XML", "  XmL\t", "kind:xml xml"] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let row = LauncherSearchResult { action: XmlToolkitPlugin.search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("xml_toolkit".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 3;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_xml_row_current(&results, query, &row, 3, None, None));
            assert!(!gesture_xml_row_current(&results, query, &row, 2, None, None));
            assert!(!gesture_xml_row_current(&results, "xml extra", &row, 3, None, None));
            assert!(!gesture_xml_row_current(&results, query, &row, 3, Some(&HashSet::new()), None));
            let caps = HashMap::from([("xml_toolkit".into(), Vec::new())]);
            assert!(!gesture_xml_row_current(&results, query, &row, 3, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_xml_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_xml_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.action.action = "xml:save".into();
            results.actions[0] = forged.clone();
            assert!(!gesture_xml_row_current(&results, query, &forged, 3, None, None));
        }
    }

    #[test]
    fn gesture_xml_popup_and_rollback_require_current_unblocked_mount() {
        use super::{xml_gesture_popup_allowed, xml_gesture_restore_current};
        assert!(xml_gesture_popup_allowed(true, true, true, false, false, false));
        for flags in [(false, true, true, false, false, false), (true, false, true, false, false, false),
            (true, true, false, false, false, false), (true, true, true, true, false, false),
            (true, true, true, false, true, false), (true, true, true, false, false, true)] {
            assert!(!xml_gesture_popup_allowed(flags.0, flags.1, flags.2, flags.3, flags.4, flags.5));
        }
        assert!(xml_gesture_restore_current(1, Some(1), true));
        assert!(!xml_gesture_restore_current(1, Some(2), true));
        assert!(!xml_gesture_restore_current(1, Some(1), false));
    }
    #[test]
    fn adding_namespace_reapplies_aggregate_byte_limit() {
        use multi_launcher::xml_toolkit_engine::MAX_XPATH_NAMESPACE_BYTES;
        use multi_launcher::xml_tree_model::XmlToolkitTreeViewState;
        use multi_launcher::xml_xpath_model::XmlToolkitXPathViewState;
        let mut tree = XmlToolkitTreeViewState::default();
        let mut xpath = XmlToolkitXPathViewState::default();
        let first = xpath.add_namespace(&mut tree).unwrap();
        assert!(xpath.edit_namespace(
            first,
            "p".into(),
            "x".repeat(MAX_XPATH_NAMESPACE_BYTES),
            &mut tree
        ));
        let before = xpath.namespace_rows().next().unwrap().2.len();
        xpath.add_namespace(&mut tree).unwrap();
        let rows: Vec<_> = xpath.namespace_rows().collect();
        assert_eq!(rows[0].2.len(), before - 10);
        assert!(
            rows.iter()
                .map(|(_, prefix, uri)| prefix.len() + uri.len() + 10)
                .sum::<usize>()
                <= MAX_XPATH_NAMESPACE_BYTES
        );
    }
    #[test]
    fn xpath_query_edits_revoke_the_production_generation() {
        use multi_launcher::xml_tree_model::XmlToolkitTreeViewState;
        use multi_launcher::xml_xpath_model::XmlToolkitXPathViewState;
        let mut tree = XmlToolkitTreeViewState::default();
        let mut xpath = XmlToolkitXPathViewState::default();
        let original = xpath.generation();
        assert!(xpath.edit_expression("//item".into(), &mut tree));
        assert_ne!(xpath.generation(), original);
        let expression_generation = xpath.generation();
        let row = xpath.add_namespace(&mut tree).unwrap();
        assert_ne!(xpath.generation(), expression_generation);
        let namespace_generation = xpath.generation();
        assert!(xpath.edit_namespace(row, "p".into(), "urn:items".into(), &mut tree));
        assert_ne!(xpath.generation(), namespace_generation);
    }
    #[test]
    fn pending_and_ready_parse_are_decided_from_the_same_snapshot() {
        use multi_launcher::xml_toolkit_session::{XmlParseStatus, XmlSessionSnapshot};
        let mut snapshot = XmlSessionSnapshot::default();
        snapshot.parse = XmlParseStatus::Pending;
        assert!(snapshot_pending(&snapshot));
        snapshot.parse = XmlParseStatus::Ready;
        assert!(!snapshot_pending(&snapshot));
    }
    #[test]
    fn terminal_detail_between_service_and_pending_check_still_wakes() {
        assert!(pump_needed(false, true));
        assert!(pump_needed(true, false));
        assert!(!pump_needed(false, false));
    }
    #[test]
    fn output_generation_supersession_revokes_old_copy() {
        assert!(output_receipt_current(12, 12));
        assert!(!output_receipt_current(13, 12));
    }
    #[test]
    fn xml_output_limit_warning_matches_apply_boundary_and_full_output_options() {
        use multi_launcher::xml_toolkit_engine::MAX_XML_INPUT_BYTES;
        assert!(super::output_limit_warning(MAX_XML_INPUT_BYTES).is_none());
        let bytes = MAX_XML_INPUT_BYTES + 1;
        let warning = super::output_limit_warning(bytes).unwrap();
        assert!(warning.contains(&bytes.to_string()));
        assert!(warning.contains("Apply is disabled"));
        assert!(warning.contains("copy or save"));
    }

    #[test]
    fn output_preview_is_unicode_bounded_without_mutating_full_payload() {
        let full = "é🦀".repeat(4_001);
        let preview = multi_launcher::xml_source::output_preview(&full);
        assert_eq!(preview.chars().count(), 8_000);
        assert_eq!(full.chars().count(), 8_002);
        assert_eq!(preview, &full[..preview.len()]);
        assert!(super::output_guidance(full.len(), preview.len()).contains("clipped"));
        assert!(!super::output_guidance(preview.len(), preview.len()).contains("clipped"));
    }
    #[test]
    fn cancelled_startup_reaps_success_retries_failure_and_terminal_never_reopens() {
        assert_eq!(
            startup_disposition(true, true, false, true),
            StartupDisposition::Reap
        );
        assert_eq!(
            startup_disposition(true, true, false, false),
            StartupDisposition::Retry
        );
        assert_eq!(
            startup_disposition(false, true, true, true),
            StartupDisposition::Reap
        );
        assert_eq!(
            startup_disposition(false, true, true, false),
            StartupDisposition::Retire
        );
        assert_eq!(
            startup_disposition(true, false, false, true),
            StartupDisposition::Accept
        );
    }
    #[test]
    fn clipboard_receipt_rejects_edits_hidden_host_and_replaced_mount() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        assert!(clipboard_receipt_current(&mount, 4, 4, true));
        assert!(!clipboard_receipt_current(&mount, 5, 4, true));
        assert!(!clipboard_receipt_current(&mount, 4, 4, false));
        owner.attach();
        assert!(!clipboard_receipt_current(&mount, 4, 4, true));
    }
    #[test]
    fn stock_xml_search_receipt_respects_membership() {
        let plugin = XmlToolkitPlugin;
        let action = plugin.search("xml").remove(0);
        assert!(provider_is_current("xml", &action, None, None));
        assert!(!provider_is_current("xml other", &action, None, None));
        let disabled = std::collections::HashSet::new();
        assert!(!provider_is_current("xml", &action, Some(&disabled), None));
    }
}
