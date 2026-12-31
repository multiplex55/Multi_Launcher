//! Retained sensitivity table companion for the current Calculation Pad.
use super::*;
#[path = "calculation_pad_sensitivity_jump.rs"]
mod sensitivity_jump;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::calculation_pad::{
    DocumentId, DocumentIncarnation, LineId, LiteralInput, Sampling, SensitivityBasis,
    SensitivityDefinition, SensitivitySettings, SensitivityStatus, SensitivityTable, TableExport,
};
const KEY: FloatingWindowKey = FloatingWindowKey::CalculationSensitivity;
const TITLE: &str = "Sensitivity Tables";
const COMPACT_TITLE: PreferredWindowSize = PreferredWindowSize {
    width: 258.,
    height: ATTACHED_TITLE_HEIGHT,
};
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 700.,
    height: 560.,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.,
    height: 280.,
};
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 4096.,
    height: 4096.,
};
type Identity = (DocumentId, DocumentIncarnation);
fn resolve_input<'a>(
    inputs: &'a [(LineId, LiteralInput)],
    selected: Option<&(LineId, String)>,
) -> Option<&'a (LineId, LiteralInput)> {
    let (id, name) = selected?;
    inputs
        .iter()
        .find(|(candidate, input)| candidate == id && input.name == *name)
}

fn default_definition(inputs: &[(LineId, LiteralInput)], watches: &[String]) -> Option<SensitivitySettings> {
    let (id, input) = inputs.first()?;
    Some(SensitivitySettings {
        input_name: input.name.clone(),
        definition: SensitivityDefinition {
            input: *id, start: input.value.clone(), end: input.value.clone(),
            sampling: Sampling::Count(5), outputs: watches.iter().take(8).cloned().collect(),
        },
    })
}

fn current_default_definition(session: &CalculationPadSession) -> Option<SensitivitySettings> {
    let ids = session.line_ids()?;
    let inputs = calculation_pad::literal_inputs(session.source()?).into_iter()
        .filter_map(|input| ids.get(input.line).copied().map(|id| (id, input)))
        .collect::<Vec<_>>();
    default_definition(&inputs, &session.view_metadata()?.watches)
}

fn change_definition(session: &mut CalculationPadSession, settings: Option<SensitivitySettings>) -> Result<(), String> {
    let mut view = session.view_metadata().cloned().ok_or("No document is open.")?;
    view.sensitivity = settings;
    // The metadata owner retires the matching worker and result authority when
    // the definition changes or is removed.
    session.set_view_metadata(view).map_err(str::to_owned)
}
const STALE: &str = "The Pad changed. Review the current sensitivity settings.";
const RESULT_ROW_HEIGHT: f32 = 26.;
const RESULT_VISIBLE_ROWS: usize = 10;

fn sensitivity_result_rows<R: IntoElement>(
    count: usize,
    render: impl Fn(std::ops::Range<usize>, &mut Window, &mut App) -> Vec<R> + 'static,
) -> impl IntoElement {
    // The surrounding panel scrolls vertically. Keep the list's own viewport
    // from collapsing when its controls consume the available height.
    gpui_kit::uniform_list("sensitivity-rows", count, render)
        .w_full()
        .h(px(RESULT_ROW_HEIGHT * count.min(RESULT_VISIBLE_ROWS) as f32))
        .flex_shrink_0()
}

#[derive(Clone)]
struct Runtime {
    identity: Option<Identity>,
    host: Option<HostAuthorityReceipt>,
    revision: Option<u64>,
    settings: Option<SensitivitySettings>,
    inputs: Vec<(LineId, LiteralInput)>,
    watches: Vec<String>,
    active: Option<SensitivityBasis>,
    status: SensitivityStatus,
    table: Option<Arc<SensitivityTable>>,
}
impl Runtime {
    fn read(pad: &CalculationPadView) -> Self {
        let session = pad
            .session
            .as_ref()
            .filter(|s| pad.open && !pad.transition_pending && s.pending_transition().is_none());
        let identity = session.and_then(|s| s.current_id().zip(s.document_incarnation()));
        let inputs = session
            .map(|s| {
                let ids = s.line_ids().unwrap_or_default();
                calculation_pad::literal_inputs(s.source().unwrap_or_default())
                    .into_iter()
                    .filter_map(|input| ids.get(input.line).copied().map(|id| (id, input)))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            identity,
            host: pad.host_authority_receipt(),
            revision: session.and_then(|s| s.revision()),
            inputs,
            settings: session
                .and_then(|s| s.view_metadata())
                .and_then(|v| v.sensitivity.clone()),
            watches: session
                .and_then(|s| s.view_metadata())
                .map(|v| v.watches.clone())
                .unwrap_or_default(),
            active: session.and_then(|s| s.active_sensitivity_basis()),
            status: session.map_or(SensitivityStatus::Idle, |s| s.sensitivity_status()),
            table: session.and_then(|s| s.sensitivity_table()),
        }
    }
}

fn table_basis_current(
    basis: &SensitivityBasis,
    settings: Option<&SensitivitySettings>,
    draft: Option<&SensitivitySettings>,
    active: Option<&SensitivityBasis>,
    status: &SensitivityStatus,
) -> bool {
    *status == SensitivityStatus::Ready
        && active == Some(basis)
        && settings == draft
        && settings.is_some_and(|settings| {
            settings.input_name == basis.input_name && settings.definition == basis.definition
        })
}

fn matches_published_settings(
    identity: Option<Identity>,
    settings: Option<&SensitivitySettings>,
    published: Option<&(Identity, SensitivitySettings)>,
) -> bool {
    published.is_some_and(|(expected_identity, expected_settings)| {
        identity == Some(*expected_identity) && settings == Some(expected_settings)
    })
}

fn latest_settings<'a>(
    identity: Option<Identity>,
    observed: Option<&'a SensitivitySettings>,
    published: Option<&'a (Identity, SensitivitySettings)>,
) -> Option<&'a SensitivitySettings> {
    published
        .filter(|(published_identity, _)| Some(*published_identity) == identity)
        .map(|(_, settings)| settings)
        .or(observed)
}

// A root listener already owns the parent entity. Close the child after that
// lease ends because child cleanup can read the parent again.
pub(super) fn defer_pad_companion_close<Parent: 'static, Child: 'static>(
    cx: &mut Context<Parent>,
    child: Entity<Child>,
    current: impl Fn(&Parent, &App) -> bool + 'static,
    close: impl FnOnce(&mut Child, &mut Context<Child>) + 'static,
) {
    let parent = cx.weak_entity();
    cx.defer(move |app| {
        let Some(parent) = parent.upgrade() else { return; };
        if current(parent.read(app), app) {
            child.update(app, close);
        }
    });
}
impl CalculationPadView {
    pub(super) fn open_sensitivity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        if let Some(view) = root
            .read(cx)
            .sensitivity_explorer
            .clone()
            .filter(|view| view.read(cx).open)
        {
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
        let runtime = Runtime::read(self);
        let host = window.window_handle();
        let inherited = self.presentation == calculation_pad_host::Presentation::Popout;
        let child = cx.new(|cx| {
            SensitivityView::new(
                root.downgrade(),
                pad,
                root.read(cx).search_jump_mode.fresh(),
                runtime,
                host,
                origin.native,
                window,
                cx,
            )
        });
        root.update(cx, |root, cx| {
            root.sensitivity_explorer = Some(child.clone());
            cx.notify();
        });
        child.update(cx, |view, cx| {
            if inherited {
                view.pop_out(Some(origin), cx);
            } else {
                view.mount_workspace(cx);
                view.focus.focus(window, cx);
            }
        });
    }
}
enum Intent {
    Dock,
    Raise(HostAuthorityReceipt),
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
}

pub(in crate::gpui_frontend) struct SensitivityView {
    jump: sensitivity_jump::Jump,
    root: WeakEntity<RootWindow>,
    pad: WeakEntity<CalculationPadView>,
    _observe: Subscription,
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
    inputs: Vec<Entity<InputState>>,
    _input_observers: Vec<Subscription>,
    draft_identity: Option<Identity>,
    published_settings: Option<(Identity, SensitivitySettings)>,
    step_mode: bool,
    selected_input: Option<(LineId, String)>,
    input_chooser: bool,
    watch_chooser: bool,
    error: Option<String>,
}
impl SensitivityView {
    fn new(
        root: WeakEntity<RootWindow>,
        pad: Entity<CalculationPadView>,
        controller: JumpModeController,
        runtime: Runtime,
        host: AnyWindowHandle,
        native: NativeWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observer = cx.observe(&pad, |view, pad, cx| {
            if !view.open {
                return;
            }
            let runtime = Runtime::read(pad.read(cx));
            if view.runtime.identity != runtime.identity
                || view.runtime.settings != runtime.settings
            {
                let own = matches_published_settings(
                    runtime.identity, runtime.settings.as_ref(), view.published_settings.as_ref(),
                );
                if !own { view.draft_identity = None; }
                view.published_settings = None;
            } else if matches_published_settings(
                runtime.identity, runtime.settings.as_ref(), view.published_settings.as_ref(),
            ) {
                view.published_settings = None;
            }
            view.runtime = runtime;
            view.revision = view.revision.wrapping_add(1);
            cx.notify();
        });
        let inputs: Vec<_> = (0..11)
            .map(|_| cx.new(|cx| InputState::new(window, cx)))
            .collect();
        let input_observers = Self::observe_inputs(&inputs, cx);
        let owner = utility_mount::MountOwner::default();
        let focus = cx.focus_handle();
        Self {
            jump: sensitivity_jump::Jump::new(controller, &focus, &inputs, window, cx),
            root,
            pad: pad.downgrade(),
            _observe: observer,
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
            focus,
            resize_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            runtime,
            inputs,
            _input_observers: input_observers,
            draft_identity: None,
            published_settings: None,
            step_mode: false,
            selected_input: None,
            input_chooser: false,
            watch_chooser: false,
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
                .sensitivity_explorer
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
            &mut self.geometry, utility_host::PadChildKind::Sensitivity, self.root.clone(), cx,
        );
    }

    fn bind(&mut self, native: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.retire_geometry(cx);
        let values: Vec<_> = self
            .inputs
            .iter()
            .map(|input| input.read(cx).value().to_string())
            .collect();
        self.inputs = values
            .into_iter()
            .map(|value| {
                cx.new(|cx| {
                    let mut input = InputState::new(window, cx);
                    input.set_value(value, window, cx);
                    input
                })
            })
            .collect();
        self._input_observers = Self::observe_inputs(&self.inputs, cx);
        self.mount = self.owner.attach();
        self.jump.rebind(&self.focus, &self.inputs, window, cx);
        self.host = window.window_handle();
        self.identity = checked_native_window(window).ok().flatten();
        self.native = native;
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
                    .sensitivity_explorer
                    .as_ref()
                    .is_none_or(|view| view.entity_id() != id)
                    || root.sensitivity_mount(cx) != mount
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
        self.publish_draft(cx);
        self.retire_geometry(cx);
        self.cancel_pending(cx);
        let popup = self.popup();
        self.open = false;
        self.owner.retire();
        self.pending = None;
        let root = self.root.clone();
        let id = cx.entity_id();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .sensitivity_explorer
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == id)
                {
                    root.sensitivity_explorer = None;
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
            let current = state.sensitivity_explorer.as_ref() == Some(&owner)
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
                state, utility_host::PadChildKind::Sensitivity,
            );
            let (client, minimum) = utility_host::PadChildKind::Sensitivity.native_sizes();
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
                    "Could not verify the Sensitivity Tables window.".into()
                }
                Err(error) => format!("Could not open Sensitivity Tables: {error}"),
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
            utility_mount::UtilityKind::CalculationSensitivity,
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
                                .sensitivity_destination_inner(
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
}

impl SensitivityView {
    fn observe_inputs(inputs: &[Entity<InputState>], cx: &mut Context<Self>) -> Vec<Subscription> {
        inputs.iter().map(|input| cx.subscribe(input, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.revision = view.revision.wrapping_add(1);
                cx.notify();
                view.queue_publish(cx);
            }
        })).collect()
    }

    fn queue_publish(&self, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let mount = self.mount.clone();
        cx.defer(move |app| {
            let _ = view.update(app, |view, cx| {
                if view.open && mount.is_current() && view.mount.matches(&mount) {
                    view.publish_draft(cx);
                }
            });
        });
    }

    fn publish_draft(&mut self, cx: &mut Context<Self>) {
        let Some(identity) = self.runtime.identity else { return; };
        if !self.open || self.draft_identity != Some(identity) || self.runtime.settings.is_none() {
            return;
        }
        let Ok(settings) = self.draft(cx) else { return; };
        if self.latest_settings() == Some(&settings) {
            return;
        }
        let published = settings.clone();
        let result = self.with_session(cx, |session| {
            change_definition(session, Some(settings))
        });
        match result {
            Ok(()) => {
                // Keep the input entities and caret when our update is observed.
                self.published_settings = Some((identity, published));
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn latest_settings(&self) -> Option<&SensitivitySettings> {
        latest_settings(
            self.runtime.identity,
            self.runtime.settings.as_ref(),
            self.published_settings.as_ref(),
        )
    }

    fn current_table(&self, cx: &App) -> Option<&Arc<SensitivityTable>> {
        let draft = self.draft(cx).ok()?;
        self.runtime.table.as_ref().filter(|table| {
            table_basis_current(
                &table.basis,
                self.runtime.settings.as_ref(),
                Some(&draft),
                self.runtime.active.as_ref(),
                &self.runtime.status,
            )
        })
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft_identity == self.runtime.identity {
            return;
        }
        self.draft_identity = self.runtime.identity;
        let settings = self.runtime.settings.as_ref();
        self.selected_input = settings
            .map(|s| (s.definition.input, s.input_name.clone()))
            .or_else(|| {
                self.runtime
                    .inputs
                    .first()
                    .map(|(id, i)| (*id, i.name.clone()))
            });
        self.input_chooser = false;
        self.step_mode =
            settings.is_some_and(|s| matches!(s.definition.sampling, Sampling::Step(_)));
        let start = settings
            .map(|s| s.definition.start.clone())
            .unwrap_or_else(|| {
                self.runtime
                    .inputs
                    .first()
                    .map_or("0".into(), |(_, i)| i.value.clone())
            });
        let end = settings
            .map(|s| s.definition.end.clone())
            .unwrap_or_else(|| start.clone());
        let sample = settings.map_or("5".into(), |s| match &s.definition.sampling {
            Sampling::Step(v) => v.clone(),
            Sampling::Count(n) => n.to_string(),
        });
        let outputs = settings
            .map(|s| s.definition.outputs.clone())
            .unwrap_or_else(|| self.runtime.watches.iter().take(8).cloned().collect());
        for (index, value) in [start, end, sample]
            .into_iter()
            .chain((0..8).map(|i| outputs.get(i).cloned().unwrap_or_default()))
            .enumerate()
        {
            self.inputs[index].update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }
    fn draft(&self, cx: &App) -> Result<SensitivitySettings, String> {
        let (id, input) = resolve_input(&self.runtime.inputs, self.selected_input.as_ref())
            .ok_or("Choose an eligible literal input.")?;
        let value = |i: usize| self.inputs[i].read(cx).value().to_string();
        let sampling = if self.step_mode {
            Sampling::Step(value(2))
        } else {
            let count = value(2).parse::<usize>().ok().filter(|count| (1..=1000).contains(count))
                .ok_or("Enter a sample count between 1 and 1000.")?;
            Sampling::Count(count)
        };
        let outputs: Vec<String> = (3..11)
            .filter_map(|i| {
                let v = value(i);
                if v.trim().is_empty() {
                    None
                } else {
                    Some(v.trim().to_owned())
                }
            })
            .collect();
        if outputs.iter().any(|name| {
                calculation_pad::watch_name(&format!("{{{name}}}")).as_ref() != Some(name)
            })
            || outputs
                .iter()
                .enumerate()
                .any(|(i, name)| outputs[..i].contains(name))
        {
            return Err("Choose at most eight distinct valid output names.".into());
        }
        let start = value(0);
        let end = value(1);
        let valid_text = |text: &str| text.len() <= 256 && !text.chars().any(char::is_control);
        if !valid_text(&start) || !valid_text(&end)
            || matches!(&sampling, Sampling::Step(step) if !valid_text(step))
        {
            return Err("Sensitivity values must be at most 256 bytes without control characters.".into());
        }
        Ok(SensitivitySettings {
            input_name: input.name.clone(),
            definition: SensitivityDefinition {
                input: *id,
                start,
                end,
                sampling,
                outputs,
            },
        })
    }
    fn apply(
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
        let publish = matches!(&action, Action::PickInput(..) | Action::PickWatch(_) | Action::Mode(_));
        match action {
            Action::Close => {
                self.close(cx);
                return;
            }
            Action::Host if self.native => {
                if let Some(target) = self.root.upgrade().and_then(|r| r.read(cx).root_window)
                    && let Some(source) = self.identity
                {
                    self.request_root(source, target, Intent::Dock, cx);
                }
            }
            Action::Host => self.pop_out(None, cx),
            Action::Input => self.input_chooser = !self.input_chooser,
            Action::PickInput(id, name) => {
                if resolve_input(&self.runtime.inputs, Some(&(id, name.clone()))).is_some() {
                    self.selected_input = Some((id, name));
                    self.input_chooser = false;
                }
            }
            Action::Watches => self.watch_chooser = !self.watch_chooser,
            Action::PickWatch(name) => {
                if self.runtime.watches.contains(&name) {
                    let existing =
                        (3..11).find(|&i| self.inputs[i].read(cx).value().as_str() == name);
                    let empty =
                        (3..11).find(|&i| self.inputs[i].read(cx).value().trim().is_empty());
                    if let Some(index) = existing {
                        self.inputs[index].update(cx, |input, cx| input.set_value("", window, cx));
                    } else if let Some(index) = empty {
                        self.inputs[index]
                            .update(cx, |input, cx| input.set_value(name, window, cx));
                    } else {
                        self.error = Some("Choose at most eight outputs.".into());
                    }
                }
            }
            Action::Mode(step) => {
                if self.step_mode != step {
                    self.step_mode = step;
                    self.inputs[2].update(cx, |i, cx| {
                        i.set_value(if step { "1" } else { "5" }, window, cx)
                    });
                }
            }
            Action::Create | Action::Remove => {
                let create = matches!(action, Action::Create);
                let result = self.with_session(cx, |session| {
                    let present = session.view_metadata().ok_or("No document is open.")?.sensitivity.is_some();
                    if present == create { return Err(STALE.into()); }
                    let settings = if create {
                        Some(current_default_definition(session).ok_or("Choose an eligible literal input to begin.")?)
                    } else { None };
                    change_definition(session, settings)
                });
                match result { Ok(()) => self.draft_identity = None, Err(e) => self.error = Some(e) }
            }
            Action::Save | Action::Generate => match self.draft(cx) {
                Err(e) => self.error = Some(e),
                Ok(settings) => {
                    let generate = matches!(action, Action::Generate);
                    let changed = self.latest_settings() != Some(&settings);
                    let result = self.with_session(cx, |s| {
                        let mut view = s.view_metadata().cloned().ok_or("No document is open.")?;
                        if view.sensitivity.as_ref() != Some(&settings) {
                            view.sensitivity = Some(settings.clone());
                            s.set_view_metadata(view).map_err(str::to_owned)?;
                            s.sensitivity_definition_changed(&settings.definition);
                        }
                        if generate {
                            return Ok(s.request_sensitivity(settings.definition.clone()).map(|_| ()));
                        }
                        Ok(Ok(()))
                    });
                    match result {
                        Ok(generation) => {
                            if changed && let Some(identity) = self.runtime.identity {
                                self.published_settings = Some((identity, settings));
                            }
                            if let Err(e) = generation { self.error = Some(e); }
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
            },
            Action::Cancel(basis) => {
                let _ = self.with_session(cx, |s| {
                    s.cancel_sensitivity(&basis);
                    Ok(())
                });
            }
            Action::Copy(basis, format) => {
                if !self.current_table(cx).is_some_and(|table| table.basis == basis) {
                    self.error = Some(STALE.into());
                } else {
                    let result = self.with_session(cx, |s| {
                        checked_export(s, &basis, format, |text| {
                            ArboardClipboardBackend
                                .write_text(text)
                                .map_err(|e| e.to_string())
                        })
                    });
                    match result {
                        Ok(()) => {}
                        Err(e) => self.error = Some(e),
                    }
                }
            }
        }
        if publish { self.queue_publish(cx); }
        self.revision = self.revision.wrapping_add(1);
        cx.notify();
    }
    fn with_session<T>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut CalculationPadSession) -> Result<T, String>,
    ) -> Result<T, String> {
        let pad = self.pad.upgrade().ok_or(STALE)?;
        let root = self.root.upgrade().ok_or(STALE)?;
        if root.read(cx).calculation_pad_view.as_ref() != Some(&pad) {
            return Err(STALE.into());
        }
        let expected = self.runtime.clone();
        let published = self.published_settings.clone();
        pad.update(cx, |pad, cx| {
            let current = Runtime::read(pad);
            if current.identity.is_none()
                || current.identity != expected.identity
                || current.revision != expected.revision
                || !expected
                    .host
                    .as_ref()
                    .is_some_and(|host| host.matches_view(pad))
                || (current.settings != expected.settings
                    && !matches_published_settings(current.identity, current.settings.as_ref(), published.as_ref()))
                || pad.admission.is_fenced()
                || pad.transition_pending
            {
                return Err(STALE.into());
            }
            let result = f(pad.session.as_mut().ok_or(STALE)?);
            cx.notify();
            result
        })
    }
    fn cancel_pending(&mut self, cx: &mut Context<Self>) {
        if let Some(basis) = self.runtime.active.clone() {
            let _ = self.with_session(cx, |s| {
                s.cancel_sensitivity(&basis);
                Ok(())
            });
        }
    }
}

fn checked_export(
    session: &CalculationPadSession,
    basis: &SensitivityBasis,
    format: TableExport,
    write: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    let settings = session.view_metadata().and_then(|v| v.sensitivity.as_ref());
    if !settings
        .is_some_and(|s| s.input_name == basis.input_name && s.definition == basis.definition)
    {
        return Err(STALE.into());
    }
    let table = session
        .sensitivity_table()
        .filter(|t| t.basis == *basis)
        .ok_or(STALE)?;
    write(&calculation_pad::export_table(&table, format))
}

#[cfg(test)]
mod tests {
    use super::{
        CalculationPadSession, Sampling, SensitivityDefinition, SensitivitySettings,
        SensitivityStatus, TableExport, WeakEntity, calculation_pad, checked_export,
        defer_pad_companion_close, latest_settings, matches_published_settings, resolve_input, table_basis_current,
    };
    use multi_launcher::platform::app_data::AppDataRoot;
    use std::{sync::mpsc, time::Duration};

    #[cfg(debug_assertions)]
    #[test]
    fn sensitivity_result_rows_do_not_collapse_under_panel_controls() {
        use super::*;
        struct Fixture;
        impl Render for Fixture {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(320.)).h(px(160.)).flex().flex_col()
                    .child(div().h(px(120.)).flex_shrink_0())
                    .child(sensitivity_result_rows(5, |range, _, _| {
                        range.map(|i| div().h(px(RESULT_ROW_HEIGHT))
                            .debug_selector(move || format!("sensitivity-test-row-{i}"))
                            .child(format!("Row {i}"))).collect::<Vec<_>>()
                    }))
            }
        }
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, _) = app.update(|cx| gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|_| Fixture)
        }).unwrap());
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let first = visual.debug_bounds("sensitivity-test-row-0").expect("first result row");
        let last = visual.debug_bounds("sensitivity-test-row-4").expect("last result row");
        assert_eq!(first.size.height, px(super::RESULT_ROW_HEIGHT));
        assert_eq!(last.bottom() - first.top(), px(5. * super::RESULT_ROW_HEIGHT));
    }

    #[test]
    fn sensitivity_live_edit_preserves_own_draft_and_retires_previous_work() {
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("x = 1\ny = x * 2").unwrap();
        let mut settings = SensitivitySettings {
            input_name: "x".into(),
            definition: SensitivityDefinition {
                input: session.line_id(0).unwrap(), start: "1".into(), end: "3".into(),
                sampling: Sampling::Count(3), outputs: vec!["y".into()],
            },
        };
        let mut view = session.view_metadata().unwrap().clone();
        view.watches = vec!["y".into()];
        session.set_view_metadata(view).unwrap();
        super::change_definition(&mut session, Some(settings.clone())).unwrap();
        let basis = session.request_sensitivity(settings.definition.clone()).unwrap();
        settings.definition.end = "4".into();
        super::change_definition(&mut session, Some(settings.clone())).unwrap();
        let identity = session.current_id().zip(session.document_incarnation()).unwrap();
        let published = (identity, settings.clone());
        let saved = session.view_metadata().unwrap();
        assert_eq!(saved.sensitivity.as_ref(), Some(&settings));
        assert_eq!(saved.watches, vec!["y"]);
        assert!(session.active_sensitivity_basis().is_none());
        assert!(checked_export(&session, &basis, TableExport::Csv, |_| panic!("stale export")).is_err());
        assert!(matches_published_settings(Some(identity), saved.sensitivity.as_ref(), Some(&published)));
        let mut external = settings.clone();
        external.definition.end = "5".into();
        // A rapid edit back to the observed value must still supersede an
        // earlier publication whose observer has not run yet.
        assert_eq!(latest_settings(Some(identity), Some(&external), Some(&published)), Some(&settings));
        assert_eq!(latest_settings(None, Some(&external), Some(&published)), Some(&external));
        assert!(!matches_published_settings(Some(identity), Some(&external), Some(&published)));
        assert!(!matches_published_settings(None, Some(&settings), Some(&published)));
        assert!(!matches_published_settings(Some(identity), None, Some(&published)));
    }

    #[test]
    fn deferred_companion_close_releases_parent_and_rejects_stale_generation() {
        use gpui_kit::AppContext;
        struct Parent { generation: u64 }
        struct Child { parent: WeakEntity<Parent>, closed: bool }
        let app = gpui_test::TestAppContext::single();
        let (parent, child) = app.update(|cx| {
            let parent = cx.new(|_| Parent { generation: 1 });
            let child = cx.new(|_| Child { parent: parent.downgrade(), closed: false });
            (parent, child)
        });
        app.update(|cx| {
            parent.update(cx, |parent, cx| {
                defer_pad_companion_close(cx, child.clone(), |parent, _| parent.generation == 1,
                    |child, _| child.closed = true);
                parent.generation = 2;
            });
        });
        app.update(|cx| assert!(!child.read(cx).closed));
        app.update(|cx| {
            parent.update(cx, |_, cx| {
                defer_pad_companion_close(cx, child.clone(), |parent, _| parent.generation == 2,
                    |child, cx| {
                        assert_eq!(child.parent.upgrade().unwrap().read(cx).generation, 2);
                        child.closed = true;
                    });
            });
        });
        app.update(|cx| assert!(child.read(cx).closed));
    }

    #[::core::prelude::v1::test]
    fn definition_lifecycle_preserves_metadata_and_retires_old_work() {
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("x = 1\ny = x * 2").unwrap();
        let input = calculation_pad::literal_inputs(session.source().unwrap()).remove(0);
        let inputs = vec![(session.line_id(input.line).unwrap(), input)];
        let watches: Vec<_> = (0..10).map(|i| format!("w{i}")).collect();
        assert!(super::default_definition(&[], &watches).is_none());
        let settings = super::default_definition(&inputs, &watches).unwrap();
        assert_eq!(settings.input_name, "x");
        assert_eq!(settings.definition.start, settings.definition.end);
        assert!(matches!(settings.definition.sampling, Sampling::Count(5)));
        assert_eq!(settings.definition.outputs, watches[..8]);
        let mut view = session.view_metadata().unwrap().clone();
        view.watches = vec!["y".into()];
        session.set_view_metadata(view).unwrap();
        let mut settings = settings;
        settings.definition.end = "3".into();
        settings.definition.outputs = vec!["y".into()];
        super::change_definition(&mut session, Some(settings.clone())).unwrap();
        let basis = session.request_sensitivity(settings.definition.clone()).unwrap();
        super::change_definition(&mut session, None).unwrap();
        assert!(session.active_sensitivity_basis().is_none());
        assert!(checked_export(&session, &basis, TableExport::Csv, |_| panic!("retired copy")).is_err());
        assert_eq!(session.view_metadata().unwrap().watches, vec!["y"]);
        super::change_definition(&mut session, Some(settings)).unwrap();
        assert!(checked_export(&session, &basis, TableExport::Csv, |_| panic!("reopened copy")).is_err());
        session.replace_source("x = 4\ny = x * 2").unwrap();
        assert!(checked_export(&session, &basis, TableExport::Csv, |_| panic!("stale document")).is_err());
    }

    #[::core::prelude::v1::test]
    fn create_defaults_use_current_watches_not_the_rendered_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("x = 1\ny = x * 2").unwrap();
        let mut view = session.view_metadata().unwrap().clone();
        view.watches = vec!["old".into()];
        session.set_view_metadata(view).unwrap();
        let rendered = super::current_default_definition(&session).unwrap();
        let mut view = session.view_metadata().unwrap().clone();
        view.watches = vec!["new".into()];
        session.set_view_metadata(view).unwrap();
        let current = super::current_default_definition(&session).unwrap();
        assert_eq!(rendered.definition.outputs, vec!["old"]);
        assert_eq!(current.definition.outputs, vec!["new"]);
        super::change_definition(&mut session, Some(current)).unwrap();
        assert_eq!(session.view_metadata().unwrap().sensitivity.as_ref().unwrap().definition.outputs, vec!["new"]);
    }

    #[test]
    fn selected_input_survives_reordering_and_rejects_removal_or_rename() {
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("x = 1\ny = 2\nz = 3").unwrap();
        let ids = [
            session.line_id(0).unwrap(),
            session.line_id(1).unwrap(),
            session.line_id(2).unwrap(),
        ];
        let literals = calculation_pad::literal_inputs(session.source().unwrap());
        let selected = Some((ids[1], "y".to_owned()));
        let reordered = vec![
            (ids[2], literals[2].clone()),
            (ids[0], literals[0].clone()),
            (ids[1], literals[1].clone()),
        ];
        assert_eq!(
            resolve_input(&reordered, selected.as_ref()).unwrap().0,
            ids[1]
        );
        let removed = &reordered[..2];
        assert!(resolve_input(removed, selected.as_ref()).is_none());
        let mut renamed = reordered;
        renamed[2].1.name = "other".into();
        assert!(resolve_input(&renamed, selected.as_ref()).is_none());
    }

    #[test]
    fn sensitivity_table_visibility_requires_matching_draft_and_active_basis() {
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("x = 1\ny = x * 2").unwrap();
        let settings = SensitivitySettings {
            input_name: "x".into(),
            definition: SensitivityDefinition {
                input: session.line_id(0).unwrap(), start: "1".into(), end: "3".into(),
                sampling: Sampling::Count(3), outputs: vec!["y".into()],
            },
        };
        let mut view = session.view_metadata().unwrap().clone();
        view.sensitivity = Some(settings.clone());
        session.set_view_metadata(view).unwrap();
        let basis = session.request_sensitivity(settings.definition.clone()).unwrap();
        let ready = SensitivityStatus::Ready;
        assert!(table_basis_current(&basis, Some(&settings), Some(&settings), Some(&basis), &ready));
        let mut changed = settings.clone();
        changed.definition.end = "4".into();
        assert!(!table_basis_current(&basis, Some(&settings), Some(&changed), Some(&basis), &ready));
        assert!(!table_basis_current(&basis, Some(&changed), Some(&changed), Some(&basis), &ready));
        assert!(!table_basis_current(&basis, None, None, Some(&basis), &ready));
        assert!(!table_basis_current(&basis, Some(&settings), None, Some(&basis), &ready));
        let mut newer = basis.clone();
        newer.generation += 1;
        assert!(!table_basis_current(&basis, Some(&settings), Some(&settings), Some(&newer), &ready));
        for status in [SensitivityStatus::Pending { completed: 1, total: 3 },
            SensitivityStatus::Outdated, SensitivityStatus::Canceled, SensitivityStatus::Idle,
            SensitivityStatus::Failed("failed".into())] {
            assert!(!table_basis_current(&basis, Some(&settings), Some(&settings), Some(&basis), &status));
        }
    }

    #[test]
    fn retained_generate_copy_and_stale_guards_in_manual_mode() {
        let directory = tempfile::tempdir().unwrap();
        let root =
            AppDataRoot::from_settings_path(directory.path().join("data/settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("x = 1\ny = x * 2").unwrap();
        session
            .set_document_options(calculation_pad::DocumentOptions {
                calculation: calculation_pad::CalculationPolicy::Manual,
                ..Default::default()
            })
            .unwrap();
        let settings = SensitivitySettings {
            input_name: "x".into(),
            definition: SensitivityDefinition {
                input: session.line_id(0).unwrap(),
                start: "1".into(),
                end: "3".into(),
                sampling: Sampling::Count(3),
                outputs: vec!["y".into()],
            },
        };
        let mut view = session.view_metadata().unwrap().clone();
        view.sensitivity = Some(settings.clone());
        session.set_view_metadata(view).unwrap();
        let (wake, wakes) = mpsc::channel();
        session.enable_background_evaluation(move || {
            let _ = wake.send(());
        });
        let canceled = session
            .request_sensitivity(settings.definition.clone())
            .unwrap();
        assert!(session.cancel_sensitivity(&canceled));
        let basis = session.request_sensitivity(settings.definition).unwrap();
        assert!(!session.cancel_sensitivity(&canceled));
        for _ in 0..20 {
            wakes.recv_timeout(Duration::from_secs(10)).unwrap();
            session.poll_sensitivity();
            if session.sensitivity_status() == SensitivityStatus::Ready {
                break;
            }
        }
        let table = session.sensitivity_table().expect("completed table");
        let saved = session.view_metadata().unwrap().sensitivity.as_ref().unwrap();
        assert!(table_basis_current(&table.basis, Some(saved), Some(saved),
            session.active_sensitivity_basis().as_ref(), &session.sensitivity_status()));
        let mut writes = Vec::new();
        assert!(
            checked_export(&session, &canceled, TableExport::Csv, |s| {
                writes.push(s.to_owned());
                Ok(())
            })
            .is_err()
        );
        checked_export(&session, &basis, TableExport::Csv, |s| {
            writes.push(s.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(writes.len(), 1);
        session.replace_source("x = 4\ny = x * 2").unwrap();
        assert!(
            checked_export(&session, &basis, TableExport::Table, |_| panic!(
                "stale clipboard write"
            ))
            .is_err()
        );
    }
}
#[derive(Clone)]
enum Action {
    Close,
    Host,
    Input,
    PickInput(LineId, String),
    Watches,
    PickWatch(String),
    Mode(bool),
    Create,
    Remove,
    Save,
    Generate,
    Cancel(SensitivityBasis),
    Copy(SensitivityBasis, TableExport),
}
impl Render for SensitivityView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_inputs(window, cx);
        let ticket = Ticket {
            mount: self.mount.clone(),
            revision: self.revision,
        };
        let publisher = self.begin_jump(&ticket, window, cx);
        let compact = |element: AnyElement| div().flex().self_start().child(element).into_any_element();
        let button = |id: &'static str, label: String, action: Action| {
            let ticket = ticket.clone();
            let enabled = self.pending.is_none() && self.jump_enabled(&action, cx);
            let button = Button::new(id)
                .small()
                .label(label.clone())
                .disabled(!enabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.apply(action.clone(), &ticket, window, cx)
                }));
            compact(self.jump.button(button, id, &label, enabled, cx))
        };
        let mut body = div()
            .id("sensitivity-body")
            .key_context("CalculationSensitivity")
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .when(self.native, |d| d.track_focus(&self.focus))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(button(
                        "sensitivity-host",
                        if self.native { "Dock" } else { "Pop out" }.into(),
                        Action::Host,
                    ))
                    .child(button("sensitivity-close", "Close".into(), Action::Close)),
            );
        if !self.open || self.host != window.window_handle() {
            return body;
        }
        let escape = ticket.clone();
        body = body.capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape"
                && event.keystroke.modifiers == Modifiers::default()
                && !event.is_held
            {
                view.apply(Action::Close, &escape, window, cx);
                cx.stop_propagation();
            }
        }));
        if self.runtime.identity.is_none() {
            return body.children(publisher).child(
                Label::new("Open a Calculation Pad to use sensitivity tables.")
                    .id("sensitivity-unavailable"),
            );
        }
        if self.runtime.settings.is_none() {
            body = body.child(button("sensitivity-create", "Create table definition".into(), Action::Create));
            if self.runtime.inputs.is_empty() {
                body = body.child(Label::new("Choose an eligible literal input to begin."));
            }
            if let Some(error) = &self.error { body = body.child(Label::new(error.clone())); }
            return body.children(publisher);
        }
        body = body.child(button("sensitivity-remove", "Remove table definition".into(), Action::Remove));
        let input = resolve_input(&self.runtime.inputs, self.selected_input.as_ref())
            .map_or("Input unavailable".into(), |(_, i)| {
                format!("{} · line {}", i.name, i.line + 1)
            });
        body = body
            .child(button(
                "sensitivity-input",
                format!("Input: {input}"),
                Action::Input,
            ))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(button(
                        "sensitivity-step",
                        "Step".into(),
                        Action::Mode(true),
                    ))
                    .child(button(
                        "sensitivity-count",
                        "Sample count".into(),
                        Action::Mode(false),
                    )),
            );
        if self.input_chooser {
            for (id, input) in &self.runtime.inputs {
                let ticket = ticket.clone();
                let id = *id;
                let name = input.name.clone();
                body = body.child(
                    compact(self.jump.button(Button::new(("sensitivity-input-choice", id.get()))
                        .small()
                        .label(format!("{} · line {}", name, input.line + 1))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.apply(Action::PickInput(id, name.clone()), &ticket, window, cx);
                        })), &format!("input/{}", id.get()), &input.name, true, cx)),
                );
            }
        }
        for (i, label) in [
            "Start",
            "End",
            if self.step_mode {
                "Step value"
            } else {
                "Sample count"
            },
        ]
        .into_iter()
        .enumerate()
        {
            body = body.child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(Label::new(label).id(("sensitivity-sampling-label", i)))
                    .child(
                        self.jump.input(Input::new(&self.inputs[i])
                            .small()
                            .w(px(120.))
                            .aria_label(label), i, label, &self.inputs[i], cx),
                    ),
            );
        }
        body =
            body.child(Label::new("Outputs (up to eight names)").id("sensitivity-outputs-heading"));
        body = body.child(button(
            "sensitivity-watches",
            "Choose watched outputs".into(),
            Action::Watches,
        ));
        if self.watch_chooser {
            for (index, name) in self.runtime.watches.iter().enumerate() {
                let ticket = ticket.clone();
                let name = name.clone();
                let action_name = name.clone();
                body = body.child(
                    compact(self.jump.button(Button::new(("sensitivity-watch-choice", index))
                        .small()
                        .label(name)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.apply(Action::PickWatch(action_name.clone()), &ticket, window, cx);
                        })), &format!("watch/{index}"), &self.runtime.watches[index], true, cx)),
                );
            }
        }
        for i in 3..11 {
            let row = div()
                .flex()
                .gap_1()
                .child(Label::new(format!("Output {}", i - 2)).id(("sensitivity-output-label", i)))
                .child(
                    self.jump.input(Input::new(&self.inputs[i])
                        .small()
                        .w(px(160.))
                        .aria_label(format!("Output {}", i - 2)), i, &format!("Output {}", i - 2), &self.inputs[i], cx),
                );
            body = body.child(row);
        }
        body = body.child(
            div()
                .flex()
                .gap_1()
                .child(button("sensitivity-save", "Apply".into(), Action::Save))
                .child(button(
                    "sensitivity-generate",
                    "Generate".into(),
                    Action::Generate,
                )),
        );
        match &self.runtime.status {
            SensitivityStatus::Pending { completed, total } => {
                body = body.child(
                    Label::new(format!("Generating {completed}/{total}")).id("sensitivity-status"),
                );
                if let Some(basis) = self.runtime.active.clone() {
                    body = body.child(button(
                        "sensitivity-cancel",
                        "Cancel".into(),
                        Action::Cancel(basis),
                    ));
                }
            }
            SensitivityStatus::Failed(e) => {
                body = body.child(Label::new(e.clone()).id("sensitivity-status"));
            }
            SensitivityStatus::Outdated => {
                body = body.child(
                    Label::new("Results are outdated. Generate again.").id("sensitivity-status"),
                );
            }
            SensitivityStatus::Canceled => {
                body = body.child(Label::new("Canceled").id("sensitivity-status"));
            }
            _ => {}
        }
        if let Some(e) = &self.error {
            body = body.child(Label::new(e.clone()).id("sensitivity-error"));
        }
        let current = self.current_table(cx).cloned();
        let mut exports = div().flex().gap_1();
        for (id, label, format) in [
            ("sensitivity-copy-table", "Copy table", TableExport::Table),
            ("sensitivity-copy-csv", "Copy CSV", TableExport::Csv),
            ("sensitivity-copy-markdown", "Copy Markdown", TableExport::Markdown),
        ] {
            exports = if let Some(table) = &current {
                exports.child(button(id, label.into(), Action::Copy(table.basis.clone(), format)))
            } else {
                exports.child(Button::new(id).small().label(label).disabled(true))
            };
        }
        body = body.child(exports);
        if let Some(table) = current {
            let row_count = table.rows.len();
            body = body.child(
                Label::new(calculation_pad::table_header(&table).join(" | "))
                    .id("sensitivity-table-header"),
            );
            body = body.child(
                sensitivity_result_rows(row_count, move |range, _, _| {
                    range
                        .map(|i| {
                            div().h(px(RESULT_ROW_HEIGHT)).w_full().flex_shrink_0().child(
                                Label::new(calculation_pad::table_row(&table.rows[i]).join(" | "))
                                    .id(("sensitivity-table-row", i)),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            );
        } else {
            body = body.child(Label::new("Copy is available for a current completed table.")
                .id("sensitivity-no-current-table"));
        }
        body.children(publisher)
    }
}
impl RootWindow {
    pub(in crate::gpui_frontend) fn sensitivity_native(
        &self,
        cx: &App,
    ) -> Option<RetiringHashWindow> {
        self.sensitivity_explorer.clone()?.read(cx).popup()
    }
    pub(in crate::gpui_frontend) fn sensitivity_mount(&self, cx: &App) -> Option<MountIdentity> {
        self.sensitivity_explorer.clone()?.read(cx).attached()
    }
    pub(in crate::gpui_frontend) fn sensitivity_own_focus(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.sensitivity_explorer.clone().is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some()
                && (state.focus.contains_focused(window, cx)
                    || state.resize_focus.is_focused(window))
        })
    }
    pub(in crate::gpui_frontend) fn sensitivity_resize_focused(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.sensitivity_explorer.clone().is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some()
                && !state.attached_collapsed
                && state.resize_focus.is_focused(window)
        })
    }
    pub(in crate::gpui_frontend) fn focus_sensitivity(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(view) = self.sensitivity_explorer.clone() {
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

    pub(in crate::gpui_frontend) fn sensitivity_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> Option<FocusHandle> {
        let view = self.sensitivity_explorer.as_ref()?.read(cx);
        self.sensitivity_destination_inner(view, receipt, window, cx)
    }
    fn sensitivity_destination_inner(
        &self,
        view: &SensitivityView,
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
        }
    }
    pub(in crate::gpui_frontend) fn focus_sensitivity_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(focus) =
            self.sensitivity_destination(receipt, window.window_handle().window_id(), cx)
        else {
            return false;
        };
        focus.focus(window, cx);
        focus.is_focused(window)
    }
}
impl RootWindow {
    fn close_attached_sensitivity(&mut self, mount: MountIdentity, cx: &mut Context<Self>) {
        if self.sensitivity_mount(cx) != Some(mount) { return; }
        let Some(view) = self.sensitivity_explorer.clone() else { return; };
        let expected = view.clone();
        defer_pad_companion_close(cx, view, move |state, app| {
            state.sensitivity_explorer.as_ref() == Some(&expected)
                && state.sensitivity_mount(app) == Some(mount)
        }, |view, cx| view.close(cx));
    }

    pub(in crate::gpui_frontend) fn sensitivity_can_resize(&self, cx: &App) -> bool {
        self.sensitivity_explorer.clone().is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some() && !state.attached_collapsed
        })
    }

    fn toggle_sensitivity_title(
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
        let Some(view) = self.sensitivity_explorer.clone() else {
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

    pub(in crate::gpui_frontend) fn render_sensitivity(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let view = self.sensitivity_explorer.clone()?;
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
            .id(("calculation-sensitivity-title", id))
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .items_center()
            .justify_center()
            .child(
                Label::new(TITLE)
                    .id("calculation-sensitivity-title-label")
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
                Button::new(("calculation-sensitivity-collapse", id))
                    .label(if collapsed { "▶" } else { "▼" })
                    .accessibility_label(if collapsed {
                        "Expand Sensitivity Tables"
                    } else {
                        "Collapse Sensitivity Tables"
                    })
                    .small()
                    .ghost()
                    .w(px(28.))
                    .px_0()
                    .disabled(collapse_disabled)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.toggle_sensitivity_title(mount, window, cx);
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
                Button::new(("calculation-sensitivity-close-title", id))
                    .label("×")
                    .accessibility_label("Close Sensitivity Tables")
                    .small()
                    .ghost()
                    .w(px(28.))
                    .px_0()
                    .tab_stop(false)
                    .on_click(cx.listener(move |root, _, _, cx| {
                        root.close_attached_sensitivity(mount, cx);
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
                .id(("calculation-sensitivity-resize", id))
                .absolute()
                .bottom_0()
                .right_0()
                .size(px(20.))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .track_focus(&resize_focus)
                .tab_index(0)
                .role(Role::Button)
                .aria_label("Resize Sensitivity Tables")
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
                .child(Label::new("↘").id("calculation-sensitivity-resize-label"));
            content = content
                .child(view)
                .child(floating_workspace::pointer_region(
                    grip, resizing, fitted, cx,
                ));
        }
        Some(
            floating_workspace::floating_frame(
                SharedString::from(format!("calculation-sensitivity-viewer-{id}")),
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
            .track_focus(&focus)
            .key_context("CalculationSensitivity")
            .when(collapsed, |frame| {
                frame.on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape"
                        && event.keystroke.modifiers == Modifiers::default()
                        && !event.is_held
                        && root.sensitivity_mount(cx) == Some(mount)
                        && root.sensitivity_own_focus(window, cx)
                    {
                        root.close_attached_sensitivity(mount, cx);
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
