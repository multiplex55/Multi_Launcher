//! Read-only companion for the current Pad evaluation. Its window belongs to
//! the launcher and stays open when the document closes or the Pad is rehomed.
use super::*;
#[path = "calculation_pad_dependencies_jump.rs"]
mod hints;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::calculation_pad::{
    CalculationValue, DependencyRow, DependencySnapshot, DocumentId, DocumentIncarnation,
    EvaluationStatus,
};

const KEY: FloatingWindowKey = FloatingWindowKey::CalculationDependencies;
const TITLE: &str = "Dependency Explorer";
const COMPACT_TITLE: PreferredWindowSize = PreferredWindowSize {
    width: 258.,
    height: ATTACHED_TITLE_HEIGHT,
};
const STALE: &str = "The Pad or its results changed. Choose a current source line.";
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 560.,
    height: 500.,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 240.,
};
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 4096.,
    height: 4096.,
};

type Identity = (DocumentId, DocumentIncarnation);

struct Runtime {
    graph: Option<Arc<DependencySnapshot>>,
    identity: Option<Identity>,
    status: EvaluationStatus,
}
impl Runtime {
    fn inactive() -> Self {
        Self {
            graph: None,
            identity: None,
            status: EvaluationStatus::Inactive,
        }
    }
    fn read(session: &mut CalculationPadSession) -> Self {
        if session.pending_transition().is_some() {
            return Self::inactive();
        }
        Self {
            graph: session.dependency_snapshot(),
            identity: session.current_id().zip(session.document_incarnation()),
            status: session.evaluation_status(),
        }
    }
    fn message(&self) -> &str {
        match &self.status {
            EvaluationStatus::Pending if self.identity.is_some() => {
                "Calculation is pending. Dependencies will appear when results are ready."
            }
            EvaluationStatus::NotCalculated
            | EvaluationStatus::Outdated
            | EvaluationStatus::Canceled
                if self.identity.is_some() =>
            {
                "Calculate the current document to browse dependencies."
            }
            EvaluationStatus::Failed(message) if self.identity.is_some() => message,
            _ => "Calculation Pad is unavailable. Open a Pad document to browse dependencies.",
        }
    }
    fn current(&self, basis: EvaluationBasis, line: LineId) -> bool {
        self.graph.as_ref().is_some_and(|graph| {
            graph.basis == basis && graph.rows.iter().any(|row| row.id == line)
        })
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Debug)]
struct Selection {
    identity: Identity,
    line: LineId,
}
impl Selection {
    fn retain(self, runtime: &Runtime) -> Option<Self> {
        (runtime.identity == Some(self.identity)
            && match &runtime.graph {
                Some(graph) => graph.rows.iter().any(|row| row.id == self.line),
                None => !matches!(
                    runtime.status,
                    EvaluationStatus::Inactive | EvaluationStatus::Ready
                ),
            })
        .then_some(self)
    }
    fn seed(graph: &DependencySnapshot, source: &str, caret: usize) -> Option<Self> {
        let index = source
            .get(..caret)?
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        let line = graph.rows.iter().find(|row| row.line_index == index)?.id;
        Some(Self {
            identity: (graph.document_id, graph.incarnation),
            line,
        })
    }
}

#[derive(Clone)]
struct Target {
    host: HostAuthorityReceipt,
    basis: EvaluationBasis,
    transition: u64,
    document_revision: u64,
}
// Dependency jumps select the entire physical line, unlike result-row jumps
// which only place a caret. Keep the session's UTF-8 bounds and exclude EOL.
fn dependency_selection(
    session: &CalculationPadSession,
    basis: EvaluationBasis,
    line: LineId,
) -> Option<std::ops::Range<usize>> {
    if session.evaluation_basis() != Some(basis) {
        return None;
    }
    Some(
        session
            .resolve_dependency_line(basis.document, basis.incarnation, line)?
            .source_range,
    )
}

impl Target {
    fn current(&self, pad: &CalculationPadView, line: LineId, cx: &App) -> bool {
        let editor = pad.editor.read(cx);
        pad.open
            && !pad.transition_pending
            && !pad.admission.is_fenced()
            && pad.transition == self.transition
            && pad.document_revision == self.document_revision
            && !pad.updating
            && !pad.recovery.busy()
            && !pad.rename.is_open()
            && pad.document_panel == DocumentPanel::Closed
            && pad.config_menu.is_none()
            && pad.result_menu.is_none()
            && pad.document_lease.is_none()
            && self.host.matches_view(pad)
            && native_window_is_valid(self.host.native)
            && self
                .host
                .liveness
                .as_ref()
                .is_none_or(|live| live.load(Ordering::Acquire))
            && navigation_source_is_current(
                pad.session.as_ref(),
                self.basis,
                editor.value().as_str(),
                editor.has_active_composition(),
            )
            && pad
                .session
                .as_ref()
                .is_some_and(|session| dependency_selection(session, self.basis, line).is_some())
    }
}

#[derive(Clone)]
struct Jump {
    target: Target,
    line: LineId,
}

impl CalculationPadView {
    fn dependency_runtime(&mut self) -> Runtime {
        if !self.open || self.document_panel != DocumentPanel::Closed {
            return Runtime::inactive();
        }
        self.session
            .as_mut()
            .map_or_else(Runtime::inactive, Runtime::read)
    }
    fn dependency_target(&self) -> Option<Target> {
        Some(Target {
            host: self.host_authority_receipt()?,
            basis: self.session.as_ref()?.evaluation_basis()?,
            transition: self.transition,
            document_revision: self.document_revision,
        })
    }
    pub(super) fn open_dependencies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(origin) = self.host_authority_receipt() else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(root_host) = root.read(cx).root_window else {
            return;
        };
        let pad = cx.entity();
        let existing = root.read(cx).dependency_explorer.clone();
        if let Some(view) = existing.filter(|view| view.read(cx).open) {
            view.update(cx, |view, cx| {
                if view.pending.is_some() {
                    return;
                }
                if view.native {
                    if let Some(native) = view
                        .identity
                        .filter(|native| native_window_is_valid(*native))
                        && current_foreground_identity() == Some(origin.native.identity)
                    {
                        let _ = activate_native_window(native);
                    }
                } else if view.host == window.window_handle() {
                    view.mount_workspace(cx);
                    view.focus.focus(window, cx);
                } else {
                    view.request_root(origin.native, root_host, Intent::Raise(origin), cx);
                }
            });
            return;
        }
        let runtime = self.dependency_runtime();
        let selected = runtime.graph.as_ref().and_then(|graph| {
            let source = self.session.as_ref()?.source()?;
            let caret = self.confirmed_source_caret(cx)?;
            Selection::seed(graph, source, caret.selection.start)
        });
        let host = window.window_handle();
        let inherited = self.presentation == calculation_pad_host::Presentation::Popout;
        let child = cx.new(|cx| {
            Explorer::new(
                root.downgrade(),
                pad,
                runtime,
                selected,
                host,
                origin.native,
                cx,
            )
        });
        root.update(cx, |root, cx| {
            root.dependency_explorer = Some(child.clone());
            cx.notify();
        });
        child.update(cx, |view, cx| {
            if inherited {
                view.pop_out(Some(origin), cx);
            } else {
                view.observe_dependency_jump(window, cx);
                view.mount_workspace(cx);
                view.focus.focus(window, cx);
            }
        });
    }

    fn deliver_dependency(
        &mut self,
        jump: &Jump,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !jump.target.current(self, jump.line, cx)
            || !self.current(window, cx)
            || self.text_composition_active(window, cx)
            || window.has_active_dialog(cx)
            || (self.attached_collapsed && self.attached_collapse_disabled())
        {
            return false;
        }
        let basis = jump.target.basis;
        let Some(selection) = self
            .session
            .as_ref()
            .and_then(|session| dependency_selection(session, basis, jump.line))
        else {
            return false;
        };
        self.attached_collapsed = false;
        self.select_navigation_source(basis, selection, window, cx);
        self.reveal_source_in_host_body();
        cx.notify();
        true
    }
}

enum Intent {
    Dock,
    Raise(HostAuthorityReceipt),
    Jump(Jump),
}
struct Pending {
    target: AnyWindowHandle,
    owner: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    intent: Intent,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.owner.retire();
    }
}

#[derive(Clone)]
struct Ticket {
    mount: utility_mount::MountReceipt,
    revision: u64,
    target: Option<Target>,
}

pub(in crate::gpui_frontend) struct Explorer {
    root: WeakEntity<RootWindow>,
    pad: WeakEntity<CalculationPadView>,
    _observe: Subscription,
    hints: Option<Rc<RefCell<hints::Panel>>>,
    hint_observers: Vec<Subscription>,
    host: AnyWindowHandle,
    identity: Option<NativeWindow>,
    open: bool,
    native: bool,
    geometry: Option<utility_host::PadChildGeometry>,
    attached_collapsed: bool,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    pending: Option<Pending>,
    revision: u64,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    scroll: ScrollHandle,
    runtime: Runtime,
    selected: Option<Selection>,
    chooser: bool,
    expanded: [bool; 4],
    error: Option<String>,
}

impl Explorer {
    fn new(
        root: WeakEntity<RootWindow>,
        pad: Entity<CalculationPadView>,
        runtime: Runtime,
        selected: Option<Selection>,
        host: AnyWindowHandle,
        native: NativeWindow,
        cx: &mut Context<Self>,
    ) -> Self {
        let observer = cx.observe(&pad, |view, pad, cx| {
            if !view.open {
                return;
            }
            let runtime = pad.update(cx, |pad, _| pad.dependency_runtime());
            let retained = view
                .selected
                .and_then(|selection| selection.retain(&runtime));
            if retained != view.selected {
                view.chooser = true;
            }
            view.selected = retained;
            view.runtime = runtime;
            cx.notify();
        });
        let owner = utility_mount::MountOwner::default();
        Self {
            root,
            pad: pad.downgrade(),
            _observe: observer,
            hints: None,
            hint_observers: Vec::new(),
            host,
            identity: Some(native),
            open: true,
            native: false,
            geometry: None,
            attached_collapsed: false,
            mount: owner.attach(),
            owner,
            pending: None,
            revision: 0,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            runtime,
            selected,
            chooser: selected.is_none(),
            expanded: [false; 4],
            error: None,
        }
    }
    fn attached(&self) -> Option<MountIdentity> {
        (self.open && !self.native && self.mount.is_current()).then_some(MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }
    fn popup(&self) -> Option<RetiringHashWindow> {
        (self.open && self.native).then_some(RetiringHashWindow {
            window: self.host,
            native_window: self.identity,
        })
    }
    fn owns(&self, ticket: &Ticket, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.host != window.window_handle()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        let Some(native) = self.identity else {
            return false;
        };
        self.open
            && (self.native || !self.attached_collapsed)
            && self.pending.is_none()
            && !root.restart_admission.is_fenced()
            && self.mount.matches(&ticket.mount)
            && self.mount.is_current()
            && self.revision == ticket.revision
            && root
                .dependency_explorer
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
            && checked_native_window(window).ok().flatten() == Some(native)
            && current_foreground_identity() == Some(native.identity)
            && (self.native
                || (root.root_window == Some(self.host)
                    && root.floating_workspace_host_is_current()
                    && root.floating_workspace.mounted_identity(KEY) == self.attached()
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)))
    }
    pub(in crate::gpui_frontend) fn native_geometry(&self) -> Option<(&utility_host::ShellGeometry, AnyWindowHandle)> {
        let geometry = self.geometry.as_ref()?.shell();
        (self.open && self.native && self.identity == Some(geometry.native)
            && geometry.receipt.is_current()).then_some((geometry, self.host))
    }

    pub(in crate::gpui_frontend) fn native_geometry_slot(&mut self) -> &mut Option<utility_host::PadChildGeometry> {
        &mut self.geometry
    }

    fn attach_geometry(&mut self, setup: &utility_host::PadChildGeometrySetup) {
        if let Some(native) = self.identity {
            self.geometry = setup.attach(native, self.mount.clone());
        }
    }

    fn retire_geometry(&mut self, cx: &mut Context<Self>) {
        utility_host::retire_pad_child_geometry(
            &mut self.geometry, utility_host::PadChildKind::Dependencies, self.root.clone(), cx,
        );
    }

    fn bind(&mut self, native: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.retire_geometry(cx);
        self.mount = self.owner.attach();
        self.host = window.window_handle();
        self.identity = checked_native_window(window).ok().flatten();
        self.native = native;
        self.observe_dependency_jump(window, cx);
        self.pending = None;
        self.focus.focus(window, cx);
        self.mount_workspace(cx);
        cx.notify();
    }
    fn mount_workspace(&self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let id = cx.entity_id();
        let mount = self.attached();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .dependency_explorer
                    .as_ref()
                    .is_none_or(|view| view.entity_id() != id)
                    || root.dependencies_mount(cx) != mount
                {
                    return;
                }
                if let Some(mount) = mount {
                    root.floating_workspace.mount(KEY, mount);
                    root.seed_calculation_pad_child_attached_size(KEY);
                    root.floating_workspace.raise(KEY);
                } else {
                    root.floating_workspace.unmount(KEY);
                }
                cx.notify();
            });
        });
    }
    fn close(&mut self, cx: &mut Context<Self>) {
        self.retire_geometry(cx);
        let popup = self.popup();
        self.open = false;
        self.hints = None;
        self.hint_observers.clear();
        self.owner.retire();
        self.pending = None;
        let root = self.root.clone();
        let id = cx.entity_id();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .dependency_explorer
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == id)
                {
                    root.dependency_explorer = None;
                    root.floating_workspace.unmount(KEY);
                    cx.notify();
                }
            });
        });
        if let Some(popup) = popup {
            self.retire(popup, cx);
        }
        cx.notify();
    }
    fn retire(&self, popup: RetiringHashWindow, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let handle = popup.window;
        let native = popup.native_window;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.calculation_pad_retiring_windows.push(popup);
                cx.notify();
            });
            let _ = handle.update(cx, |_, window, _| {
                if checked_native_window(window).ok().flatten() == native {
                    window.remove_window();
                }
            });
            if wait_for_hash_window_retirement(cx, native).await {
                let _ = root.update(cx, |root, cx| {
                    root.calculation_pad_retiring_windows
                        .retain(|item| item.window != handle);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn pop_out(&mut self, origin: Option<HostAuthorityReceipt>, cx: &mut Context<Self>) {
        let owner = cx.entity();
        let mount = self.mount.clone();
        let Some(source) = self.identity else {
            return;
        };
        cx.defer(move |app| {
            let view = owner.read(app);
            let Some(root) = view.root.upgrade() else {
                return;
            };
            let state = root.read(app);
            let inherited = origin.is_some();
            let current = state.dependency_explorer.as_ref() == Some(&owner)
                && view.open
                && !view.native
                && view.mount.matches(&mount)
                && mount.is_current()
                && !state.restart_admission.is_fenced()
                && current_foreground_identity() == Some(source.identity)
                && match origin.as_ref() {
                    Some(receipt) => state.calculation_pad_view.as_ref().is_some_and(|pad| {
                        let pad = pad.read(app);
                        receipt.matches_view(pad)
                            && pad.open
                            && !pad.transition_pending
                            && receipt.host_receipt.as_ref().is_some_and(|host| {
                                state.calculation_pad_native_host_is_current(
                                    host,
                                    receipt.host,
                                    source,
                                )
                            })
                    }),
                    None => {
                        state.floating_workspace.mounted_identity(KEY) == view.attached()
                            && state.floating_workspace.focused_window() == Some(KEY)
                            && state.floating_workspace_host_is_current()
                    }
                };
            if !current {
                if inherited {
                    owner.update(app, |view, cx| view.close(cx));
                }
                return;
            }
            let Some(_permit) = state.restart_admission.admit() else {
                return;
            };
            let geometry = utility_host::PadChildGeometrySetup::new(
                state, utility_host::PadChildKind::Dependencies,
            );
            let (client, minimum) = utility_host::PadChildKind::Dependencies.native_sizes();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(
                    size(px(client.width), px(client.height)),
                    app,
                )),
                window_min_size: Some(size(px(minimum.width), px(minimum.height))),
                titlebar: Some(TitlebarOptions {
                    title: Some(TITLE.into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let candidate = owner.clone();
            let weak = owner.downgrade();
            let result = crate::gpui_frontend::open_ordinary_window(options, app, move |window, app| {
                window.on_window_should_close(app, move |window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if view.native && view.host == window.window_handle() {
                            // The platform is already removing this exact host.
                            view.native = false;
                            view.close(cx);
                        }
                    });
                    true
                });
                candidate
            });
            let error = match result {
                Ok((target, _)) => {
                    let native = target
                        .update(app, |_, window, _| checked_native_window(window).ok().flatten())
                        .ok()
                        .flatten();
                    if let Some(native) = native {
                        geometry.restore(native);
                    }
                    let moved = target
                        .update(app, |_, window, app| {
                            if native.is_none() || checked_native_window(window).ok().flatten() != native {
                                return false;
                            }
                            owner.update(app, |view, cx| {
                                if !view.open || !mount.is_current() || !view.mount.matches(&mount)
                                {
                                    return false;
                                }
                                view.bind(true, window, cx);
                                view.attach_geometry(&geometry);
                                true
                            })
                        })
                        .unwrap_or(false);
                    if moved {
                        return;
                    }
                    let _ = target.update(app, |_, window, _| window.remove_window());
                    "Could not verify the Dependency Explorer window.".into()
                }
                Err(error) => format!("Could not open Dependency Explorer: {error}"),
            };
            owner.update(app, |view, cx| {
                if inherited {
                    let _ = view
                        .pad
                        .update(cx, |pad, cx| pad.report_host_message(&error, cx));
                    view.close(cx);
                } else {
                    view.error = Some(error);
                    cx.notify();
                }
            });
        });
    }

    fn request_root(
        &mut self,
        source: NativeWindow,
        target: AnyWindowHandle,
        intent: Intent,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let owner = utility_mount::MountOwner::default();
        let receipt = owner.attach();
        let gesture = hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let Some((ack, accepted)) = root.root_visibility.request_utility_visible(
            utility_mount::UtilityKind::CalculationDependencies,
            gesture,
            receipt.clone(),
        ) else {
            self.error = Some("Could not show the launcher.".into());
            return;
        };
        self.pending = Some(Pending {
            target,
            owner,
            receipt: receipt.clone(),
            intent,
        });
        let mount = self.mount.clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            ack.wait().await;
            let revision = accepted.load(Ordering::Acquire);
            let delivered = target
                .update(cx, |_, window, app| {
                    weak.update(app, |view, cx| {
                        if !mount.is_current()
                            || !view.mount.matches(&mount)
                            || !view.open
                            || view
                                .pending
                                .as_ref()
                                .is_none_or(|pending| !pending.receipt.matches(&receipt))
                        {
                            return false;
                        }
                        let Some(native) = checked_native_window(window).ok().flatten() else {
                            return false;
                        };
                        let Some(root) = view.root.upgrade() else {
                            return false;
                        };
                        if revision == 0
                            || current_foreground_identity() != Some(native.identity)
                            || window.has_active_dialog(cx)
                            || !native_window_is_valid(source)
                            || !root
                                .read(cx)
                                .root_visibility
                                .is_current_visible_revision(revision, native)
                            || root
                                .read(cx)
                                .dependencies_destination_inner(
                                    view,
                                    &receipt,
                                    target.window_id(),
                                    cx,
                                )
                                .is_none()
                        {
                            return false;
                        }
                        let Some(pending) = view.pending.take() else {
                            return false;
                        };
                        let result = match &pending.intent {
                            Intent::Dock => {
                                let Some(popup) = view.popup() else {
                                    return false;
                                };
                                if popup.native_window != Some(source) {
                                    return false;
                                }
                                view.bind(false, window, cx);
                                view.retire(popup, cx);
                                true
                            }
                            Intent::Raise(_) => {
                                view.focus.focus(window, cx);
                                view.mount_workspace(cx);
                                true
                            }
                            Intent::Jump(jump) => view.deliver(jump, window, cx),
                        };
                        if !result {
                            view.error = Some(STALE.into());
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                })
                .unwrap_or(false);
            if !delivered {
                let _ = weak.update(cx, |view, cx| {
                    if view
                        .pending
                        .as_ref()
                        .is_some_and(|pending| pending.receipt.matches(&receipt))
                    {
                        view.pending = None;
                        view.error = Some("The launcher could not accept this request.".into());
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn deliver(&self, jump: &Jump, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let Some(pad) = self.pad.upgrade() else {
            return false;
        };
        let state = root.read(cx);
        let authority = &jump.target.host;
        if !self.open
            || !self.mount.is_current()
            || state.calculation_pad_view.as_ref() != Some(&pad)
            || state
                .dependency_explorer
                .as_ref()
                .is_none_or(|child| child.entity_id() != cx.entity_id())
            || authority.host != window.window_handle().window_id()
            || state.restart_admission.is_fenced()
            || state.action_sheet.is_some()
            || state.context_favorite_popup.is_some()
            || !self.runtime.current(jump.target.basis, jump.line)
            || !jump.target.current(pad.read(cx), jump.line, cx)
        {
            return false;
        }
        let floating = pad.read(cx).floating_mount_identity();
        match authority.presentation {
            calculation_pad_host::Presentation::Attached => {
                if state.root_window != Some(window.window_handle())
                    || !state
                        .floating_workspace
                        .is_mounted(floating_workspace::CALCULATION_PAD_WINDOW, floating)
                {
                    return false;
                }
            }
            calculation_pad_host::Presentation::Popout => {
                let Some(receipt) = authority.host_receipt.as_ref() else {
                    return false;
                };
                let Some(host) = state
                    .calculation_pad_native_host
                    .current(receipt, authority.host)
                else {
                    return false;
                };
                if host.native != authority.native {
                    return false;
                }
            }
        }
        if !pad.update(cx, |pad, cx| pad.deliver_dependency(jump, window, cx)) {
            return false;
        }
        if authority.presentation == calculation_pad_host::Presentation::Attached {
            root.update(cx, |root, cx| {
                root.raise_calculation_pad_window(authority.host, floating, window, cx)
            });
        }
        true
    }

    fn navigate(&mut self, jump: Jump, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pad) = self.pad.upgrade() else {
            return;
        };
        let host = pad.read(cx).host;
        let Some(source) = self.identity else {
            return;
        };
        if host == self.host {
            if !self.deliver(&jump, window, cx) {
                self.error = Some(STALE.into());
            }
        } else if jump.target.host.presentation == calculation_pad_host::Presentation::Attached {
            self.request_root(source, host, Intent::Jump(jump), cx);
        } else {
            let Some(root) = self.root.upgrade() else {
                return;
            };
            let state = root.read(cx);
            let authority = &jump.target.host;
            let Some(receipt) = authority.host_receipt.as_ref() else {
                return;
            };
            if !state.calculation_pad_native_host_is_current(
                receipt,
                authority.host,
                authority.native,
            ) || current_foreground_identity() != Some(source.identity)
                || set_native_window_visible(authority.native, true).is_err()
                || !matches!(current_foreground_identity(), Some(identity) if identity == source.identity || identity == authority.native.identity)
                || activate_native_window(authority.native).is_err()
                || current_foreground_identity() != Some(authority.native.identity)
            {
                self.error = Some("The Calculation Pad window could not be raised.".into());
                return;
            }
            let weak = cx.weak_entity();
            let mount = self.mount.clone();
            let revision = self.revision;
            if host
                .update(cx, |_, destination, _| {
                    destination.on_next_frame(move |window, app| {
                        let _ = weak.update(app, |view, cx| {
                            if !mount.is_current()
                                || view.revision != revision
                                || view.pending.is_some()
                            {
                                return;
                            }
                            if !view.deliver(&jump, window, cx) {
                                view.error = Some(STALE.into());
                                cx.notify();
                            }
                        });
                    });
                    destination.refresh();
                })
                .is_err()
            {
                self.error = Some(STALE.into());
            }
        }
    }

    fn act(
        &mut self,
        action: Action,
        ticket: &Ticket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.owns(ticket, window, cx) {
            return;
        }
        self.error = None;
        self.revision = self.revision.wrapping_add(1);
        match action {
            Action::Close => self.close(cx),
            Action::Host if self.native => {
                if let Some(target) = self
                    .root
                    .upgrade()
                    .and_then(|root| root.read(cx).root_window)
                    && let Some(source) = self.identity
                {
                    self.request_root(source, target, Intent::Dock, cx);
                }
            }
            Action::Host => self.pop_out(None, cx),
            Action::Chooser => self.chooser = !self.chooser,
            Action::Group(index) => self.expanded[index] = !self.expanded[index],
            Action::Line(line, intent) => {
                let Some(target) = ticket.target.clone() else {
                    return;
                };
                if !self.runtime.current(target.basis, line)
                    || !self
                        .pad
                        .upgrade()
                        .is_some_and(|pad| target.current(pad.read(cx), line, cx))
                {
                    self.error = Some(STALE.into());
                } else {
                    self.selected = Some(Selection {
                        identity: (target.basis.document, target.basis.incarnation),
                        line,
                    });
                    if intent == LineIntent::Navigate {
                        self.navigate(Jump { target, line }, window, cx);
                    }
                }
            }
        }
        cx.notify();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineIntent {
    Select,
    Navigate,
}
#[derive(Clone, Copy)]
enum Action {
    Close,
    Host,
    Chooser,
    Group(usize),
    Line(LineId, LineIntent),
}

fn describe_value(value: &CalculationValue) -> String {
    let kind = match value {
        CalculationValue::Scalar(_) => "Scalar".to_owned(),
        CalculationValue::ApproximateScalar(_) => "Approximate scalar".to_owned(),
        CalculationValue::Exact(_) => "Exact".to_owned(),
        CalculationValue::Calendar(value) => value.type_label().to_owned(),
        CalculationValue::Boolean(_) => "Boolean".to_owned(),
        CalculationValue::Sequence(_) => "Sequence".to_owned(),
        CalculationValue::Vector(_) => "Vector".to_owned(),
        CalculationValue::Integer(integer) => integer.mode().type_name().to_owned(),
        CalculationValue::DimensionalQuantity(_) => "Quantity".to_owned(),
        CalculationValue::PhysicalQuantity { .. } => "Physical quantity".to_owned(),
        CalculationValue::ExactBase { base, .. } => format!("{base:?}"),
    };
    format!(
        "{kind}: {}",
        value
            .formatted_result()
            .unwrap_or_else(|| "Unavailable".into())
    )
}
fn row_label(row: &DependencyRow) -> String {
    let text = row.assignment_name.as_deref().unwrap_or_else(|| {
        if row.source.trim().is_empty() {
            "(blank)"
        } else {
            row.source.trim()
        }
    });
    let mut chars = text.chars();
    let excerpt: String = chars.by_ref().take(64).collect();
    format!(
        "r{} · {}{}",
        row.line_index + 1,
        excerpt,
        if chars.next().is_some() { "…" } else { "" }
    )
}

fn describe_row(row: &DependencyRow) -> String {
    match &row.outcome {
        LineOutcome::Value(value) => describe_value(value),
        LineOutcome::Error(error) => error.to_string(),
        LineOutcome::Blank => "Blank line".into(),
        LineOutcome::Comment => "Comment".into(),
        LineOutcome::Definition => "Function definition".into(),
        LineOutcome::Control => "Control statement".into(),
        LineOutcome::Continuation { owner_line } => {
            format!("Continuation of line {}", owner_line + 1)
        }
    }
}

fn branch(cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_shrink_0()
        .min_w_0()
        .ml(px(9.))
        .pl(px(8.))
        .border_l_1()
        .border_color(cx.theme().border)
}

fn rows(
    group: &'static str,
    indices: Vec<usize>,
    graph: Arc<DependencySnapshot>,
    selected: Option<LineId>,
    intent: LineIntent,
    ticket: Ticket,
    paint: hints::Paint,
    cx: &Context<Explorer>,
) -> impl IntoElement + use<> {
    let owner = cx.weak_entity();
    let count = indices.len();
    gpui_kit::uniform_list(
        SharedString::from(format!("{group}-list")),
        count,
        move |range, _, app| {
            range
                .filter_map(|index| {
                    let row = graph.rows.get(*indices.get(index)?)?;
                    let line = row.id;
                    let weak = owner.clone();
                    let ticket = ticket.clone();
                    Some(
                        div().h(px(30.)).flex().items_center().min_w_0().child(
                            paint.button(
                                Button::new((group, line.get()))
                                    .small()
                                    .compact()
                                    .when(
                                        intent == LineIntent::Select && selected != Some(line),
                                        |button| button.ghost(),
                                    )
                                    .label(row_label(row))
                                    .tooltip(row.source.clone())
                                    .selected(selected == Some(line))
                                    .on_click(move |_, window, app| {
                                        let _ = weak.update(app, |view, cx| {
                                            view.act(
                                                Action::Line(line, intent),
                                                &ticket,
                                                window,
                                                cx,
                                            )
                                        });
                                    }),
                                group,
                                &row_label(row),
                                Some((index, line)),
                                app,
                            ),
                        ),
                    )
                })
                .collect::<Vec<_>>()
        },
    )
    .w_full()
    .h(px(30. * count.min(7) as f32))
    .flex_shrink_0()
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("calculation-dependencies-body")
            .role(Role::Group)
            .aria_label(TITLE)
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .text_size(px(14.))
            .line_height(px(16.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .when(self.native, |body| {
                body.track_focus(&self.focus).key_context("CalculationDependencies")
            })
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        if !self.open || self.host != window.window_handle() {
            return body;
        }
        let ticket = Ticket {
            mount: self.mount.clone(),
            revision: self.revision,
            target: self
                .pad
                .upgrade()
                .and_then(|pad| pad.read(cx).dependency_target()),
        };
        let (paint, publisher) = self.dependency_paint(&ticket, cx);
        let escape = ticket.clone();
        body = body.capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" && event.keystroke.modifiers == Modifiers::default()
            {
                cx.stop_propagation();
                if !event.is_held {
                    view.act(Action::Close, &escape, window, cx);
                }
            }
        }));
        let button = |id: &'static str, label: &str, action: Action| {
            let ticket = ticket.clone();
            Button::new(id)
                .small()
                .compact()
                .label(label.to_owned())
                .disabled(self.pending.is_some())
                .on_click(
                    cx.listener(move |view, _, window, cx| view.act(action, &ticket, window, cx)),
                )
        };
        let control = |id: &'static str, label: &str, action| {
            paint.button(button(id, label, action), id, label, None, cx)
        };
        let disclosure = |id, title: &'static str, expanded: bool, action| {
            let arrow = if expanded { "▼" } else { "▶" };
            paint.button(
                button(id, &format!("{arrow} {title}"), action)
                    .accessibility_label(title)
                    .ghost()
                    .px(px(4.)),
                id,
                title,
                None,
                cx,
            )
        };
        let line = |id: &'static str, value: &str| {
            Label::new(value.to_owned())
                .id(id)
                .whitespace_normal()
                .line_height(px(16.))
                .flex_shrink_0()
        };
        let strip = || {
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_1()
                .flex_shrink_0()
        };
        body = body
            .child(strip().child(control(
                "dependencies-host",
                if self.native { "Dock" } else { "Pop Out" },
                Action::Host,
            )))
            .child(strip().child(control("dependencies-close", "Close", Action::Close)));
        if let Some(message) = &self.error {
            body = body.child(line("dependency-error", message).text_color(cx.theme().danger));
        }
        let Some(graph) = &self.runtime.graph else {
            let status = line("dependency-status", self.runtime.message());
            return body
                .child(status.when(
                    matches!(&self.runtime.status, EvaluationStatus::Failed(_)),
                    |status| status.text_color(cx.theme().danger),
                ))
                .children(publisher);
        };
        if let Some(diagnostic) = &graph.diagnostic {
            body = body.child(
                line("dependency-diagnostic", &diagnostic.to_string())
                    .text_color(cx.theme().danger),
            );
        }
        let selected = self
            .selected
            .and_then(|selection| graph.rows.iter().find(|row| row.id == selection.line));
        if selected.is_none() {
            body = body.child(line(
                "dependency-prompt",
                "Choose a source line to inspect its relationships.",
            ));
        }
        body = body.child(strip().child(disclosure(
            "dependencies-chooser",
            "Choose source line",
            self.chooser,
            Action::Chooser,
        )));
        if self.chooser {
            body = body.child(branch(cx).child(rows(
                "dependency-chooser-rows",
                (0..graph.rows.len()).collect(),
                graph.clone(),
                selected.map(|row| row.id),
                LineIntent::Select,
                ticket.clone(),
                paint.clone(),
                cx,
            )));
        }
        let Some(row) = selected else {
            return body.children(publisher);
        };
        body = body
            .child(line("dependency-selected", &row_label(row)).font_weight(FontWeight::SEMIBOLD));
        if let Some(path) = &row.loop_iteration {
            let iteration = path
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(".");
            body = body.child(line("dependency-iteration", &format!("Source-line projection of the last execution, iteration {iteration}. An input may refer to an earlier iteration.")).text_color(cx.theme().muted_foreground));
        }
        let outcome = line("dependency-outcome", &describe_row(row));
        body = body
            .child(
                div()
                    .font_family("Consolas")
                    .flex_shrink_0()
                    .child(
                        Label::new(row.source.clone())
                            .id("dependency-source")
                            .line_height(px(16.))
                            .truncate(),
                    )
                    .id("dependency-source-tip")
                    .tooltip({
                        let source = row.source.clone();
                        move |_, app| {
                            app.new(|_| gpui_kit::component::tooltip::Tooltip::new(source.clone()))
                                .into()
                        }
                    }),
            )
            .child(match &row.outcome {
                LineOutcome::Error(_) => outcome.text_color(cx.theme().danger),
                LineOutcome::Value(_) => outcome,
                _ => outcome.text_color(cx.theme().muted_foreground),
            })
            .child(strip().child(control(
                "dependency-go",
                "Go to source",
                Action::Line(row.id, LineIntent::Navigate),
            )));
        let by_id: HashMap<_, _> = graph
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.id, index))
            .collect();
        for (index, name, header, direct, direct_group, transitive_group) in [
            (
                0,
                "Upstream inputs",
                "dependencies-up",
                &row.dependencies,
                "upstream-direct",
                "upstream-transitive",
            ),
            (
                2,
                "Downstream dependents",
                "dependencies-down",
                &row.dependents,
                "downstream-direct",
                "downstream-transitive",
            ),
        ] {
            body = body.child(strip().child(disclosure(
                header,
                name,
                self.expanded[index],
                Action::Group(index),
            )));
            if !self.expanded[index] {
                continue;
            }
            let mut relations = branch(cx).child(
                Label::new("Direct")
                    .id(("dependencies-direct-label", index))
                    .line_height(px(16.)),
            );
            for transitive in [false, true] {
                if transitive {
                    relations = relations.child(strip().child(disclosure(
                        transitive_group,
                        "Transitive",
                        self.expanded[index + 1],
                        Action::Group(index + 1),
                    )));
                    if !self.expanded[index + 1] {
                        continue;
                    }
                }
                let reachable;
                let ids = if transitive {
                    reachable = if index == 0 {
                        graph.upstream(row.id)
                    } else {
                        graph.downstream(row.id)
                    };
                    reachable.as_deref().unwrap_or_default()
                } else {
                    direct.as_slice()
                };
                let group = if transitive {
                    transitive_group
                } else {
                    direct_group
                };
                let contents = if ids.is_empty() {
                    Label::new("None")
                        .id(("dependency-none", index + usize::from(transitive)))
                        .line_height(px(16.))
                        .text_color(cx.theme().muted_foreground)
                        .into_any_element()
                } else {
                    let indices = ids.iter().filter_map(|id| by_id.get(id).copied()).collect();
                    rows(
                        group,
                        indices,
                        graph.clone(),
                        None,
                        LineIntent::Navigate,
                        ticket.clone(),
                        paint.clone(),
                        cx,
                    )
                    .into_any_element()
                };
                relations = if transitive {
                    relations.child(branch(cx).child(contents))
                } else {
                    relations.child(contents)
                };
            }
            body = body.child(relations);
        }
        body.children(publisher)
    }
}
impl RootWindow {
    pub(in crate::gpui_frontend) fn dependencies_native(
        &self,
        cx: &App,
    ) -> Option<RetiringHashWindow> {
        self.dependency_explorer.clone()?.read(cx).popup()
    }
    pub(in crate::gpui_frontend) fn dependencies_mount(&self, cx: &App) -> Option<MountIdentity> {
        self.dependency_explorer.clone()?.read(cx).attached()
    }
    pub(in crate::gpui_frontend) fn dependencies_own_focus(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.dependency_explorer.clone().is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some()
                && (state.focus.contains_focused(window, cx)
                    || state.resize_focus.is_focused(window))
        })
    }
    pub(in crate::gpui_frontend) fn dependencies_resize_focused(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.dependency_explorer.clone().is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some()
                && !state.attached_collapsed
                && state.resize_focus.is_focused(window)
        })
    }
    pub(in crate::gpui_frontend) fn focus_dependencies(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(view) = self.dependency_explorer.clone() {
            let state = view.read(cx);
            let focus = if resize && !state.attached_collapsed {
                state.resize_focus.clone()
            } else {
                state.focus.clone()
            };
            if state.attached().is_some() && (resize || !focus.contains_focused(window, cx)) {
                focus.focus(window, cx);
            }
        }
    }

    pub(in crate::gpui_frontend) fn dependencies_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> Option<FocusHandle> {
        let view = self.dependency_explorer.as_ref()?.read(cx);
        self.dependencies_destination_inner(view, receipt, window, cx)
    }
    fn dependencies_destination_inner(
        &self,
        view: &Explorer,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> Option<FocusHandle> {
        let pending = view.pending.as_ref()?;
        if self.root_window != Some(pending.target)
            || pending.target.window_id() != window
            || !view.open
            || !view.mount.is_current()
            || self.restart_admission.is_fenced()
            || !pending.receipt.matches(receipt)
            || !receipt.is_current()
        {
            return None;
        }
        match &pending.intent {
            Intent::Dock => (view.native && view.identity.is_some_and(native_window_is_valid))
                .then(|| view.focus.clone()),
            Intent::Raise(origin) => {
                let pad = self.calculation_pad_view.as_ref()?.read(cx);
                (!view.native
                    && view.host == pending.target
                    && pad.open
                    && !pad.transition_pending
                    && origin.matches_view(pad)
                    && origin
                        .liveness
                        .as_ref()
                        .is_some_and(|live| live.load(Ordering::Acquire)))
                .then(|| view.focus.clone())
            }
            Intent::Jump(jump) => {
                let pad = self.calculation_pad_view.as_ref()?.read(cx);
                (pad.host == pending.target
                    && jump.target.current(pad, jump.line, cx)
                    && self.floating_workspace.is_mounted(
                        floating_workspace::CALCULATION_PAD_WINDOW,
                        pad.floating_mount_identity(),
                    ))
                .then(|| {
                    if pad.attached_collapsed {
                        pad.attached_title_focus.clone()
                    } else {
                        pad.editor.focus_handle(cx)
                    }
                })
            }
        }
    }
    pub(in crate::gpui_frontend) fn focus_dependencies_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(focus) =
            self.dependencies_destination(receipt, window.window_handle().window_id(), cx)
        else {
            return false;
        };
        focus.focus(window, cx);
        focus.is_focused(window)
    }
}
impl RootWindow {
    pub(in crate::gpui_frontend) fn dependencies_can_resize(&self, cx: &App) -> bool {
        self.dependency_explorer.clone().is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some() && !state.attached_collapsed
        })
    }

    fn toggle_dependencies_title(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || !self.floating_workspace_host_is_current()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(view) = self.dependency_explorer.clone() else {
            return;
        };
        let state = view.read(cx);
        if state.host != window.window_handle()
            || state.pending.is_some()
            || !self
                .floating_workspace
                .prepare_title_toggle(KEY, mount, !state.attached_collapsed)
        {
            return;
        }
        view.update(cx, |state, cx| {
            state.attached_collapsed = !state.attached_collapsed;
            state.focus.focus(window, cx);
            state.revision = state.revision.wrapping_add(1);
            cx.notify();
        });
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn render_dependencies(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let view = self.dependency_explorer.clone()?;
        let state = view.read(cx);
        let mount = state.attached()?;
        let key = KEY;
        let id = view.entity_id();
        let collapsed = state.attached_collapsed;
        let focus = state.focus.clone();
        let resize_focus = state.resize_focus.clone();
        let focused = state.focus.contains_focused(window, cx) || resize_focus.is_focused(window);
        let collapse_disabled = state.pending.is_some();
        let fitted = self
            .floating_workspace
            .fit_client_window_with_compact_title(
                key,
                DEFAULT_SIZE,
                collapsed.then_some(COMPACT_TITLE),
            )?;
        let movement = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Move)?;
        let title = div()
            .id(("calculation-dependencies-title", id))
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .items_center()
            .justify_center()
            .child(
                Label::new(TITLE)
                    .id("calculation-dependencies-title-label")
                    .text_size(px(metrics.heading_text_size)),
            );
        let title = div()
            .flex()
            .flex_shrink_0()
            .h(px(ATTACHED_TITLE_HEIGHT))
            .items_center()
            .w_full()
            .px(px(metrics.panel_padding))
            .bg(appearance::to_hsla(if focused {
                palette.control_active_fill
            } else {
                palette.panel_surface
            }))
            .text_color(appearance::to_hsla(palette.primary_text))
            .child(
                Button::new(("calculation-dependencies-collapse", id))
                    .label(if collapsed { "▶" } else { "▼" })
                    .accessibility_label(if collapsed {
                        "Expand Dependency Explorer"
                    } else {
                        "Collapse Dependency Explorer"
                    })
                    .small()
                    .ghost()
                    .w(px(28.))
                    .px_0()
                    .disabled(collapse_disabled)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.toggle_dependencies_title(mount, window, cx);
                    })),
            )
            .child(floating_workspace::pointer_region(
                title,
                movement,
                if collapsed {
                    fitted.drag_visible_size()
                } else {
                    fitted
                },
                cx,
            ))
            .child(
                Button::new(("calculation-dependencies-close-title", id))
                    .label("×")
                    .accessibility_label("Close Dependency Explorer")
                    .small()
                    .ghost()
                    .w(px(28.))
                    .px_0()
                    .tab_stop(false)
                    .on_click(cx.listener(move |root, _, _, cx| {
                        if root.dependencies_mount(cx) == Some(mount)
                            && let Some(view) = root.dependency_explorer.clone()
                        {
                            view.update(cx, |view, cx| view.close(cx));
                            root.floating_workspace.unmount(key);
                            cx.notify();
                        }
                    })),
            );
        let mut content = div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden();
        if !collapsed {
            let resizing =
                self.floating_workspace
                    .reserve_capture(key, mount, PointerKind::Resize)?;
            let grip = div()
                .id(("calculation-dependencies-resize", id))
                .absolute()
                .bottom_0()
                .right_0()
                .size(px(20.))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .track_focus(&resize_focus)
                .tab_index(0)
                .role(Role::Button)
                .aria_label("Resize Dependency Explorer")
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
                .child(Label::new("↘").id("calculation-dependencies-resize-label"));
            content = content
                .child(view)
                .child(floating_workspace::pointer_region(
                    grip, resizing, fitted, cx,
                ));
        }
        Some(
            floating_workspace::floating_frame(
                SharedString::from(format!("calculation-dependencies-viewer-{id}")),
                TITLE,
                fitted.relative_to(self.root_scroll.bounds().origin),
                appearance::to_hsla(palette.window_surface),
                appearance::to_hsla(if focused {
                    palette.focus
                } else {
                    palette.control_border
                }),
                metrics.corner_radius,
                title,
                content,
            )
            // Attached opening focuses the frame before any body control.
            .track_focus(&focus)
            .key_context("CalculationDependencies")
            .when(!collapsed, |frame| {
                frame.on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key != "escape"
                        || event.keystroke.modifiers != Modifiers::default()
                        || root.dependencies_mount(cx) != Some(mount)
                    {
                        return;
                    }
                    let Some(view) = root.dependency_explorer.clone() else { return };
                    let state = view.read(cx);
                    if !state.focus.is_focused(window) { return; }
                    let ticket = Ticket {
                        mount: state.mount.clone(),
                        revision: state.revision,
                        target: None,
                    };
                    cx.stop_propagation();
                    if event.is_held { return; }
                    // The ordinary close guard reads the root after this listener releases it.
                    window.defer(cx, move |window, cx| {
                        view.update(cx, |state, cx| {
                            if state.focus.is_focused(window) {
                                state.act(Action::Close, &ticket, window, cx);
                            }
                        });
                    });
                }))
            })
            .when(collapsed, |frame| {
                frame.on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape"
                        && event.keystroke.modifiers == Modifiers::default()
                        && !event.is_held
                        && root.dependencies_mount(cx) == Some(mount)
                        && root.dependencies_own_focus(window, cx)
                        && let Some(view) = root.dependency_explorer.clone()
                    {
                        view.update(cx, |view, cx| view.close(cx));
                        cx.stop_propagation();
                    }
                }))
            })
            .capture_any_mouse_down(
                cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, _, window, cx| {
                    root.raise_floating_workspace_window(key, mount, window, cx);
                }),
            )
            .on_drag_move(cx.listener(
                move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                    let payload = event.drag(cx).clone();
                    root.update_floating_workspace_pointer_drag(
                        key,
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

#[cfg(test)]
mod tests {
    use super::{
        CalculationPadSession, EvaluationStatus, Runtime, Selection, dependency_selection,
        describe_row, row_label,
    };
    use multi_launcher::calculation_pad::{CalculationPolicy, DocumentOptions};
    use multi_launcher::platform::app_data::AppDataRoot;

    #[test]
    fn pad_dependencies_read_cached_utf8_rows_and_reject_stale_navigation() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        let source = "# Intro\r\nα = 2\r\nβ = α + 1\r\nβ * 3";
        session.replace_source(source).unwrap();
        assert!(Runtime::read(&mut session).graph.is_none());
        session.evaluation().unwrap();
        let runtime = Runtime::read(&mut session);
        let graph = runtime.graph.as_ref().unwrap();
        let position = source.find('β').unwrap();
        assert!(Selection::seed(graph, source, position + 1).is_none());
        let selected = Selection::seed(graph, source, position).unwrap();
        let row = &graph.rows[2];
        assert_eq!(row_label(row), "r3 · β");
        assert_eq!(describe_row(row), "Scalar: 3");
        assert!(runtime.current(graph.basis, selected.line));
        let selection = dependency_selection(&session, graph.basis, selected.line).unwrap();
        assert_eq!(selection.start, position);
        assert_eq!(&source[selection], "β = α + 1");
        let last = dependency_selection(&session, graph.basis, graph.rows[3].id).unwrap();
        assert_eq!(&source[last], "β * 3");
        assert_eq!(
            graph.upstream(selected.line).unwrap(),
            vec![graph.rows[1].id]
        );
        assert_eq!(
            graph.downstream(graph.rows[1].id).unwrap(),
            vec![selected.line, graph.rows[3].id]
        );
        assert_eq!(session.source(), Some(source));
        assert_eq!(session.evaluation_basis(), Some(graph.basis));
        session.replace_source("# Intro\r\nα = 2").unwrap();
        assert!(
            session
                .resolve_dependency_line(graph.document_id, graph.incarnation, selected.line)
                .is_none()
        );
        session.evaluation().unwrap();
        let updated = Runtime::read(&mut session);
        assert!(dependency_selection(&session, graph.basis, graph.rows[1].id).is_none());
        assert!(!updated.current(graph.basis, graph.rows[1].id));
        assert_eq!(selected.retain(&updated), None);
    }

    #[test]
    fn pad_dependencies_keep_selection_while_manual_results_are_outdated_without_calculating() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session
            .set_document_options(DocumentOptions {
                calculation: CalculationPolicy::Manual,
                ..Default::default()
            })
            .unwrap();
        session.replace_source("a = 3\na * 2").unwrap();
        let initial = Runtime::read(&mut session);
        assert!(initial.graph.is_none());
        assert_eq!(initial.status, EvaluationStatus::NotCalculated);
        session.request_calculate();
        let ready = Runtime::read(&mut session);
        let selected =
            Selection::seed(ready.graph.as_ref().unwrap(), session.source().unwrap(), 0).unwrap();
        session.replace_source("a = 3\na * 5").unwrap();
        let mut changed = Runtime::read(&mut session);
        let basis = ready.graph.as_ref().unwrap().basis;
        assert!(ready.current(basis, selected.line));
        assert!(!changed.current(basis, selected.line));
        assert_eq!(changed.status, EvaluationStatus::Outdated);
        assert!(changed.graph.is_none());
        assert_eq!(selected.retain(&changed), Some(selected));
        changed.status = EvaluationStatus::Pending;
        assert_eq!(selected.retain(&changed), Some(selected));
        changed.identity = None;
        assert_eq!(selected.retain(&changed), None);
        assert_eq!(selected.retain(&Runtime::inactive()), None);
        assert_eq!(session.evaluation_status(), EvaluationStatus::Outdated);
    }
}
