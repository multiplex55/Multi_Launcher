//! Independent Examples & Reference browser. Only the retained Pad edits its session.
use super::SourceCaret as Anchor;
use super::*;
#[path = "calculation_pad_reference_jump.rs"]
mod jump;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::calculation_pad::{
    CalculationExample, DocumentIncarnation, EXAMPLE_GROUPS,
    reference::{
        self as catalog, ReferenceCategory, ReferenceId,
        insertion::{PreparedExampleInsertion, prepare_example_insertion},
    },
};

const KEY: FloatingWindowKey = FloatingWindowKey::CalculationReference;
const TITLE: &str = "Calculation Pad Examples & Reference";
const COMPACT_TITLE: PreferredWindowSize = PreferredWindowSize {
    width: 390.,
    height: ATTACHED_TITLE_HEIGHT,
};
const CHANGED: &str = "The Pad changed. Choose the insertion point again.";
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 620.,
    height: 540.,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.,
    height: 280.,
};
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 4096.,
    height: 4096.,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Functions,
    Topics,
}
impl Filter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All types",
            Self::Functions => "Functions",
            Self::Topics => "Language and usage",
        }
    }
    fn includes(self, id: ReferenceId) -> bool {
        matches!(
            (self, id),
            (Self::All, _)
                | (Self::Functions, ReferenceId::Call(_))
                | (Self::Topics, ReferenceId::Topic(_))
        )
    }
}

#[derive(Default)]
struct Browser {
    api: bool,
    filters: bool,
    category: Option<ReferenceCategory>,
    filter: Filter,
    collapsed: HashSet<usize>,
    selected: Option<ReferenceId>,
    examples_scroll: ScrollHandle,
    results_scroll: ScrollHandle,
    history: Vec<(ReferenceId, ScrollHandle, bool)>,
}
impl Browser {
    fn select_mode(&mut self, api: bool) {
        self.api = api;
    }

    fn open(&mut self, id: ReferenceId) {
        if self.history.is_empty() {
            self.selected = Some(id);
        }
        if self.history.len() == 32 {
            self.history.remove(0);
        }
        self.history.push((id, ScrollHandle::new(), false));
    }
    fn reset_results(&mut self) {
        self.selected = None;
        self.results_scroll = ScrollHandle::new();
    }
    fn results(&self, query: &str) -> impl Iterator<Item = &'static catalog::ReferenceEntry> {
        let filter = self.filter;
        catalog::search(query, self.category)
            .into_iter()
            .filter(move |entry| filter.includes(entry.id))
    }
}

struct Review {
    anchor: Anchor,
    example: CalculationExample,
    prepared: PreparedExampleInsertion,
    expanded: bool,
}

impl Review {
    fn prepare(source: &str, anchor: Anchor, example: CalculationExample) -> Result<Self, String> {
        let prepared = prepare_example_insertion(source, anchor.selection.clone(), example.source)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            anchor,
            example,
            prepared,
            expanded: false,
        })
    }
    fn needs_review(&self) -> bool {
        !self.prepared.conflicting_names.is_empty() || self.prepared.shifted_row_references
    }
    fn commit(
        self,
        live: Option<Anchor>,
        caret: &mut SourceCaretState,
        session: &mut CalculationPadSession,
    ) -> Result<bool, String> {
        if caret.confirmed(live).as_ref() != Some(&self.anchor) {
            return Err(CHANGED.into());
        }
        let changed = session
            .apply_reference_example(self.anchor.basis, self.prepared)
            .map_err(|error| error.to_string())?;
        if changed {
            *caret = SourceCaretState::default();
        }
        Ok(changed)
    }
}

impl CalculationPadView {
    fn apply_reference(
        &mut self,
        review: Review,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        if self.host.window_id() != window.window_handle().window_id()
            || checked_native_window(window).ok().flatten() != self.native
            || window.has_active_dialog(cx)
        {
            return Err(CHANGED.into());
        }
        let changed = review.commit(
            self.live_source_caret(cx),
            &mut self.source_caret,
            self.session.as_mut().ok_or(CHANGED)?,
        )?;
        if changed {
            self.revoke_copy();
            self.result_menu = None;
            self.result_context = None;
            self.last_source_result_reveal = None;
            self.completion_receipt = None;
            self.set_editor_from_session(window, cx);
            cx.notify();
        }
        Ok(changed)
    }

    pub(super) fn reconcile_reference(&mut self, cx: &mut Context<Self>) {
        if self.reference.as_ref().is_some_and(|companion| {
            !self.open
                || self.session.as_ref().is_some_and(|session| {
                    session.document_incarnation() != Some(companion.read(cx).incarnation)
                })
        }) && let Some(companion) = self.reference.take()
        {
            companion.update(cx, |view, cx| view.close(cx));
        }
    }

    pub(super) fn open_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reconcile_reference(cx);
        let Some(incarnation) = self
            .session
            .as_ref()
            .and_then(CalculationPadSession::document_incarnation)
        else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(target) = root.read(cx).root_window else {
            return;
        };
        let Some(source) = self.native else {
            return;
        };
        let Some(authority) = self.host_authority_receipt() else {
            return;
        };
        let pad = cx.entity();
        let companion = self
            .reference
            .get_or_insert_with(|| {
                let controller = root.read(cx).search_jump_mode.fresh();
                cx.new(|cx| Companion::new(pad, root.downgrade(), incarnation, controller, window, cx))
            })
            .clone();
        companion.update(cx, |view, cx| {
            if view.pending.is_some() {
                return;
            }
            if view.open && view.native {
                if view
                    .host
                    .update(cx, |_, destination, _| destination.activate_window())
                    .is_ok()
                {
                    return;
                }
                view.invalidate(cx);
            }
            if target.window_id() == window.window_handle().window_id() {
                if !view.open {
                    view.bind(false, window, cx);
                }
                view.focus.focus(window, cx);
                view.mount_workspace(cx);
            } else {
                view.request_root(source, target, authority, cx);
            }
        });
    }
}

struct Pending {
    target: AnyWindowHandle,
    owner: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    parent: HostAuthorityReceipt,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.owner.retire();
    }
}

#[derive(Clone)]
struct Ticket {
    epoch: u64,
    revision: u64,
    parent: HostAuthorityReceipt,
    anchor: Option<Anchor>,
}

pub(in crate::gpui_frontend) struct Companion {
    jump: jump::ReferenceJump,
    parent: WeakEntity<CalculationPadView>,
    root: WeakEntity<RootWindow>,
    incarnation: DocumentIncarnation,
    open: bool,
    native: bool,
    geometry: Option<utility_host::PadChildGeometry>,
    geometry_owner: utility_mount::MountOwner,
    attached_collapsed: bool,
    host: AnyWindowHandle,
    identity: Option<NativeWindow>,
    epoch: u64,
    instance: u64,
    revision: u64,
    pending: Option<Pending>,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    browser: Browser,
    examples: Entity<InputState>,
    api: Entity<InputState>,
    inputs: Vec<Subscription>,
    _observer: Subscription,
    review: Option<Review>,
    feedback: Option<String>,
    copy: Option<Arc<AtomicBool>>,
    activation: Option<Subscription>,
}

fn reference_close_allowed(held: bool, reviewing: bool, pending: bool, composing: bool) -> bool {
    !held && !reviewing && !pending && !composing
}

fn reference_target_matches(native: bool, collapsed: bool, title_only: bool) -> bool {
    (!native && collapsed) == title_only
}

impl Companion {
    pub(super) fn blocks_pad_shortcut(&self, held: bool, cx: &App) -> bool {
        self.open && !reference_close_allowed(held, self.review.is_some(),
            self.pending.is_some() || self.copy.is_some(),
            self.api.read(cx).has_active_composition() || self.examples.read(cx).has_active_composition())
    }

    fn input(
        api: bool,
        value: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        cx.new(|cx| {
            let input = InputState::new(window, cx).default_value(value);
            if api {
                input
                    .character_limit(128)
                    .placeholder("Name, type or concept")
            } else {
                input.placeholder("Function, keyword, or example")
            }
        })
    }
    fn new(
        pad: Entity<CalculationPadView>,
        root: WeakEntity<RootWindow>,
        incarnation: DocumentIncarnation,
        controller: JumpModeController,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observer = cx.observe(&pad, |view, pad, cx| {
            let pad = pad.read(cx);
            if view.review.as_ref().is_some_and(|review| {
                pad.confirmed_source_caret(cx).as_ref() != Some(&review.anchor)
            }) {
                view.review = None;
                view.feedback = Some(CHANGED.into());
                view.revision = view.revision.wrapping_add(1);
            }
            if view.open {
                cx.notify();
            }
        });
        Self {
            jump: jump::ReferenceJump::new(controller, cx),
            parent: pad.downgrade(),
            root,
            incarnation,
            open: false,
            native: false,
            geometry: None,
            geometry_owner: utility_mount::MountOwner::default(),
            attached_collapsed: false,
            host: window.window_handle(),
            identity: None,
            epoch: 0,
            instance: utility_mount::MountOwner::default()
                .attach()
                .owner_identity(),
            revision: 0,
            pending: None,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            browser: Browser::default(),
            examples: Self::input(false, "".into(), window, cx),
            api: Self::input(true, "".into(), window, cx),
            inputs: Vec::new(),
            _observer: observer,
            review: None,
            feedback: None,
            copy: None,
            activation: None,
        }
    }
    fn invalidate(&mut self, cx: &mut Context<Self>) {
        self.jump.invalidate();
        self.retire_geometry(cx);
        self.epoch = self.epoch.wrapping_add(1).max(1);
        self.open = false;
        self.review = None;
        self.pending = None;
        self.inputs.clear();
        if let Some(copy) = self.copy.take() {
            copy.store(false, Ordering::Release);
        }
        self.activation = None;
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
            self.geometry = setup.attach(native, self.geometry_owner.attach());
        }
    }

    fn retire_geometry(&mut self, cx: &mut Context<Self>) {
        utility_host::retire_pad_child_geometry(
            &mut self.geometry, utility_host::PadChildKind::Reference, self.root.clone(), cx,
        );
        self.geometry_owner.retire();
    }

    fn bind(&mut self, native: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.invalidate(cx);
        self.host = window.window_handle();
        self.identity = checked_native_window(window).ok().flatten();
        self.native = native;
        self.open = true;
        self.jump.observe(&self.focus, window, cx);
        self.examples = Self::input(false, self.examples.read(cx).value(), window, cx);
        self.api = Self::input(true, self.api.read(cx).value(), window, cx);
        for input in [&self.examples, &self.api] {
            let epoch = self.epoch;
            self.inputs.push(cx.subscribe_in(
                input,
                window,
                move |view, input, event: &InputEvent, window, cx| {
                    if !view.open
                        || (!view.native && view.attached_collapsed)
                        || view.epoch != epoch
                        || view.pending.is_some()
                        || view.review.is_some()
                    {
                        return;
                    }
                    if matches!(event, InputEvent::Change) {
                        if input == &view.api {
                            view.browser.reset_results();
                        }
                        view.revision = view.revision.wrapping_add(1);
                        cx.notify();
                    } else if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) && input == &view.api
                        && view.browser.api
                        && view.browser.history.is_empty()
                        && !input.read(cx).has_active_composition()
                        && let Some(ticket) = view.ticket(cx)
                        && view.accepts(&ticket, window, cx)
                    {
                        let id = view
                            .browser
                            .results(&input.read(cx).value())
                            .next()
                            .map(|entry| entry.id);
                        if let Some(id) = id {
                            view.browser.open(id);
                            view.changed(cx);
                        }
                    }
                },
            ));
        }
        self.focus.focus(window, cx);
        cx.notify();
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.revision = self.revision.wrapping_add(1);
        cx.notify();
    }
    fn attached(&self) -> Option<MountIdentity> {
        (self.open && !self.native).then_some(MountIdentity {
            generation: self.epoch,
            session_epoch: self.instance,
        })
    }
    fn popup(&self) -> Option<RetiringHashWindow> {
        (self.open && self.native).then_some(RetiringHashWindow {
            window: self.host,
            native_window: self.identity,
        })
    }

    fn ticket(&self, cx: &App) -> Option<Ticket> {
        let pad = self.parent.upgrade()?;
        let pad = pad.read(cx);
        Some(Ticket {
            epoch: self.epoch,
            revision: self.revision,
            parent: pad.host_authority_receipt()?,
            anchor: pad.confirmed_source_caret(cx),
        })
    }
    fn parent_current(&self, authority: &HostAuthorityReceipt, cx: &App) -> bool {
        let Some(pad) = self.parent.upgrade() else {
            return false;
        };
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        if root.calculation_pad_view.as_ref() != Some(&pad) {
            return false;
        }
        let pad = pad.read(cx);
        pad.open
            && !pad.transition_pending
            && !pad.admission.is_fenced()
            && authority.matches_view(pad)
            && native_window_is_valid(authority.native)
            && pad
                .session
                .as_ref()
                .and_then(CalculationPadSession::document_incarnation)
                == Some(self.incarnation)
            && match authority.presentation {
                calculation_pad_host::Presentation::Attached => {
                    root.root_window == Some(pad.host)
                        && root.native_window == Some(authority.native)
                }
                calculation_pad_host::Presentation::Popout => {
                    authority
                        .liveness
                        .as_ref()
                        .is_some_and(|live| live.load(Ordering::Acquire))
                        && authority.host_receipt.as_ref().is_some_and(|receipt| {
                            root.calculation_pad_native_host_is_current(
                                receipt,
                                authority.host,
                                authority.native,
                            )
                        })
                }
            }
    }
    fn accepts(&self, ticket: &Ticket, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.accepts_target(ticket, false, window, cx)
    }
    fn accepts_target(&self, ticket: &Ticket, title_only: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(native) = self.identity else {
            return false;
        };
        if !self.parent.upgrade().is_some_and(|pad| {
            pad.read(cx)
                .reference
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
        }) || !self.open
            || !reference_target_matches(self.native, self.attached_collapsed, title_only)
            || self.pending.is_some()
            || ticket.epoch != self.epoch
            || ticket.revision != self.revision
            || self.host != window.window_handle()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity)
            || !self.parent_current(&ticket.parent, cx)
        {
            return false;
        }
        self.native
            || self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window == Some(self.host)
                    && root.native_window == Some(native)
                    && root.floating_workspace.mounted_identity(KEY) == self.attached()
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root
                        .root_visibility
                        .current_visible_revision(native)
                        .is_some()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }
    fn mount_workspace(&self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let mount = self.attached();
        let instance = self.instance;
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if let Some(mount) = mount {
                    if root.reference_mount(cx) != Some(mount) {
                        return;
                    }
                    root.floating_workspace.mount(KEY, mount);
                    root.seed_calculation_pad_child_attached_size(KEY);
                    root.floating_workspace.raise(KEY);
                } else if root
                    .reference_mount(cx)
                    .is_none_or(|current| current.session_epoch == instance)
                {
                    root.floating_workspace.unmount(KEY);
                }
                cx.notify();
            });
        });
    }
    fn close(&mut self, cx: &mut Context<Self>) {
        let popup = self.popup();
        self.invalidate(cx);
        self.feedback = None;
        self.mount_workspace(cx);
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
    fn pop_out(&mut self, cx: &mut Context<Self>) {
        // Kit may render the new root synchronously. Release this entity's borrow
        // before mounting the same retained browser in its destination.
        let view = cx.entity();
        let epoch = self.epoch;
        let Some(source) = self.identity else {
            return;
        };
        cx.defer(move |app| {
            let state = view.read(app);
            if !state.open
                || state.native
                || state.epoch != epoch
                || state.pending.is_some()
                || current_foreground_identity() != Some(source.identity)
                || !state
                    .ticket(app)
                    .is_some_and(|ticket| state.parent_current(&ticket.parent, app))
            {
                return;
            }
            let weak = view.downgrade();
            let candidate = view.clone();
            let Some(root) = state.root.upgrade() else { return; };
            let root_state = root.read(app);
            let geometry = utility_host::PadChildGeometrySetup::new(
                root_state, utility_host::PadChildKind::Reference,
            );
            let (client, minimum) = utility_host::PadChildKind::Reference.native_sizes();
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
            match crate::gpui_frontend::open_ordinary_window(options, app, move |window, app| {
                window.on_window_should_close(app, move |window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if view.native && view.host == window.window_handle() {
                            view.invalidate(cx);
                            view.feedback = None;
                            cx.notify();
                        }
                    });
                    true
                });
                candidate
            }) {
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
                            view.update(app, |view, cx| {
                                if !view.open || view.epoch != epoch || view.native {
                                    return false;
                                }
                                view.bind(true, window, cx);
                                view.attach_geometry(&geometry);
                                view.mount_workspace(cx);
                                true
                            })
                        })
                        .unwrap_or(false);
                    if !moved {
                        let _ = target.update(app, |_, window, _| window.remove_window());
                        view.update(app, |view, cx| {
                            view.feedback = Some("Could not verify the reference window.".into());
                            cx.notify();
                        });
                    }
                }
                Err(error) => view.update(app, |view, cx| {
                    view.feedback = Some(format!("Could not pop out {TITLE}: {error}"));
                    cx.notify();
                }),
            }
        });
    }
    fn request_root(
        &mut self,
        source: NativeWindow,
        target: AnyWindowHandle,
        parent: HostAuthorityReceipt,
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
            utility_mount::UtilityKind::CalculationReference,
            gesture,
            receipt.clone(),
        ) else {
            self.feedback = Some("Could not show the launcher.".into());
            return;
        };
        self.pending = Some(Pending {
            target,
            owner,
            receipt: receipt.clone(),
            parent,
        });
        let epoch = self.epoch;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            ack.wait().await;
            let revision = accepted.load(Ordering::Acquire);
            let complete = target
                .update(cx, |_, window, app| {
                    weak.update(app, |view, cx| {
                        if view.epoch != epoch
                            || !view.destination(&receipt, target.window_id(), cx)
                        {
                            return false;
                        }
                        let Some(native) = checked_native_window(window).ok().flatten() else {
                            return false;
                        };
                        if revision == 0
                            || current_foreground_identity() != Some(native.identity)
                            || window.has_active_dialog(cx)
                            || !view.root.upgrade().is_some_and(|root| {
                                root.read(cx)
                                    .root_visibility
                                    .is_current_visible_revision(revision, native)
                            })
                        {
                            return false;
                        }
                        let popup = view.popup();
                        if popup.is_some()
                            && (!native_window_is_valid(source) || view.identity != Some(source))
                        {
                            return false;
                        }
                        view.bind(false, window, cx);
                        view.mount_workspace(cx);
                        if let Some(popup) = popup {
                            view.retire(popup, cx);
                        }
                        true
                    })
                    .unwrap_or(false)
                })
                .unwrap_or(false);
            if !complete {
                let _ = weak.update(cx, |view, cx| {
                    if view
                        .pending
                        .as_ref()
                        .is_some_and(|pending| pending.receipt.matches(&receipt))
                    {
                        view.pending = None;
                        let message = "Could not show the attached reference window.";
                        view.feedback = Some(message.into());
                        if !view.open {
                            let _ = view.parent.update(cx, |pad, cx| {
                                pad.message = Some(message.into());
                                cx.notify();
                            });
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
    fn destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> bool {
        self.pending.as_ref().is_some_and(|pending| {
            pending.receipt.matches(receipt)
                && receipt.is_current()
                && pending.target.window_id() == window
                && self.parent_current(&pending.parent, cx)
        })
    }

    fn copy(
        &mut self,
        text: &'static str,
        parent: HostAuthorityReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(native) = self.identity else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(permit) = root.read(cx).restart_admission.admit() else {
            return;
        };
        let lease = Arc::new(AtomicBool::new(true));
        let allowed = root.update(cx, |root, cx| {
            if root.clipboard_modify_startup.pending
                || root
                    .clipboard_modify_view
                    .as_ref()
                    .is_some_and(|view| view.read(cx).blocks_close())
                || !root
                    .external_launch
                    .begin_auxiliary_effect(lease.clone(), true)
            {
                return false;
            }
            if let Some(view) = &root.clipboard_modify_view {
                view.update(cx, |view, cx| {
                    view.retire_read_for_effect();
                    cx.notify();
                });
            }
            true
        });
        if !allowed {
            self.feedback = Some("Another clipboard action is active.".into());
            return;
        }
        self.copy = Some(lease.clone());
        let active = lease.clone();
        self.activation = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                active.store(false, Ordering::Release);
            }
        }));
        let guard = lease.clone();
        let admission = root.read(cx).restart_admission.clone();
        let visibility = root.read(cx).root_visibility.clone();
        let attached = !self.native;
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let task = cx.background_executor().spawn(async move {
            let current = || {
                guard.load(Ordering::Acquire)
                    && !admission.is_fenced()
                    && parent.mount.is_current()
                    && parent.host_epoch_guard.load(Ordering::Acquire) == parent.host_epoch
                    && parent
                        .liveness
                        .as_ref()
                        .is_none_or(|live| live.load(Ordering::Acquire))
                    && native_window_is_valid(parent.native)
                    && native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity)
                    && (!attached || visibility.is_current_visible_revision(revision, native))
            };
            external_launch::copy_if_current(&ArboardClipboardBackend, text, &current)
        });
        let root = root.downgrade();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = root.update(cx, |root, cx| settle_copy_effect(root, &lease, cx));
            let _ = weak.update(cx, |view, cx| {
                if view
                    .copy
                    .as_ref()
                    .is_some_and(|copy| Arc::ptr_eq(copy, &lease))
                {
                    view.copy = None;
                    view.activation = None;
                    view.feedback = Some(
                        result
                            .err()
                            .unwrap_or_else(|| "Copied to clipboard.".into()),
                    );
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn insert(
        &mut self,
        example: Option<CalculationExample>,
        ticket: &Ticket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pad = self.parent.upgrade().ok_or(CHANGED)?;
        let state = pad.read(cx);
        let host = state.host;
        let current = state.confirmed_source_caret(cx).ok_or(CHANGED)?;
        if ticket.anchor.as_ref() != Some(&current) {
            return Err(CHANGED.into());
        }
        let review = match example {
            Some(example) => {
                let source = state
                    .session
                    .as_ref()
                    .and_then(CalculationPadSession::source)
                    .ok_or(CHANGED)?;
                let review = Review::prepare(source, current, example)?;
                if review.needs_review() {
                    self.review = Some(review);
                    return Ok(());
                }
                review
            }
            None => self.review.take().ok_or(CHANGED)?,
        };
        let changed = if host == window.window_handle() {
            pad.update(cx, |pad, cx| pad.apply_reference(review, window, cx))
        } else {
            host.update(cx, |_, parent_window, app| {
                pad.update(app, |pad, cx| {
                    pad.apply_reference(review, parent_window, cx)
                })
            })
            .map_err(|_| CHANGED)?
        }?;
        self.feedback = Some(
            if changed {
                "Example inserted into the Pad. Use Undo in the source editor to remove it."
            } else {
                "The example matches the selected source."
            }
            .into(),
        );
        Ok(())
    }

    fn act(
        &mut self,
        action: Command,
        ticket: &Ticket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(ticket, window, cx) {
            return;
        }
        if self.review.is_some()
            && !matches!(
                action,
                Command::Cancel | Command::Confirm | Command::Source | Command::Close
            )
        {
            return;
        }
        self.feedback = None;
        match action {
            Command::Close => self.close(cx),
            Command::Host => {
                if self.examples.read(cx).has_active_composition()
                    || self.api.read(cx).has_active_composition()
                {
                    self.feedback = Some("Finish text composition before changing windows.".into());
                } else if self.native {
                    if let Some(target) = self
                        .root
                        .upgrade()
                        .and_then(|root| root.read(cx).root_window)
                        && let Some(native) = self.identity
                    {
                        self.request_root(native, target, ticket.parent.clone(), cx);
                    }
                } else {
                    self.pop_out(cx);
                }
            }
            Command::Mode(api) => self.browser.select_mode(api),
            Command::Filters => self.browser.filters = !self.browser.filters,
            Command::Group(index) => {
                if !self.browser.collapsed.remove(&index) {
                    self.browser.collapsed.insert(index);
                }
            }
            Command::Clear => {
                let input = if self.browser.api {
                    &self.api
                } else {
                    &self.examples
                };
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
            Command::Category(category) => {
                self.browser.category = category;
                self.browser.reset_results();
            }
            Command::Filter(filter) => {
                self.browser.filter = filter;
                self.browser.reset_results();
            }
            Command::Open(id) => self.browser.open(id),
            Command::Results => self.browser.history.clear(),
            Command::Back => {
                self.browser.history.pop();
            }
            Command::Units => {
                if let Some((_, _, expanded)) = self.browser.history.last_mut() {
                    *expanded = !*expanded;
                }
            }
            Command::Copy(text) => self.copy(text, ticket.parent.clone(), window, cx),
            Command::Insert(_) | Command::Confirm => {
                let example = if let Command::Insert(example) = action {
                    Some(example)
                } else {
                    None
                };
                if let Err(error) = self.insert(example, ticket, window, cx) {
                    self.review = None;
                    self.feedback = Some(error);
                }
            }
            Command::Source => {
                if let Some(review) = &mut self.review {
                    review.expanded = !review.expanded;
                }
            }
            Command::Cancel => self.review = None,
        }
        self.changed(cx);
    }
}

#[derive(Clone, Copy)]
enum Command {
    Close,
    Host,
    Mode(bool),
    Filters,
    Clear,
    Group(usize),
    Category(Option<ReferenceCategory>),
    Filter(Filter),
    Open(ReferenceId),
    Results,
    Back,
    Units,
    Copy(&'static str),
    Insert(CalculationExample),
    Confirm,
    Source,
    Cancel,
}

fn row() -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .flex_shrink_0()
}
fn column() -> gpui::Div {
    div().flex().flex_col().gap_1().flex_shrink_0().min_w_0()
}
// Kit's default Label ID is the call site. Helpers and repeated rows must
// supply identities explicitly, including when several results have equal text.
fn text(id: impl Into<ElementId>, value: impl Into<SharedString>) -> impl IntoElement {
    Label::new(value)
        .id(id)
        .whitespace_normal()
        .min_w_0()
        .line_height(px(16.))
}
fn code(id: impl Into<ElementId>, value: &'static str) -> impl IntoElement {
    div().font_family("Consolas").child(text(id, value))
}

fn example_label_ids(group: usize, item: usize) -> [SharedString; 4] {
    ["title", "source", "expected", "explanation"]
        .map(|field| SharedString::from(format!("reference-example-{group}-{item}-{field}")))
}

impl Render for Companion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("calculation-reference-body")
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
            .when(self.native, |body| body.track_focus(&self.focus).key_context("CalculationReference"))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        if !self.open || window.window_handle() != self.host {
            return body;
        }
        let Some(ticket) = self.ticket(cx) else {
            return body.child(text("reference-wait", "Waiting for Calculation Pad…"));
        };
        let paint = self.begin_reference_jump(&ticket, window, cx);
        let keyboard = ticket.clone();
        body = body.capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            if pad_close_shortcut(&event.keystroke.key, event.keystroke.modifiers)
                && view.focus.contains_focused(window, cx)
            {
                window.prevent_default();
                cx.stop_propagation();
                if !view.blocks_pad_shortcut(event.is_held, cx) {
                    view.act(Command::Close, &keyboard, window, cx);
                }
                return;
            }
            if event.keystroke.key == "escape"
                && event.keystroke.modifiers == Modifiers::default()
                && !view.api.read(cx).has_active_composition()
                && !view.examples.read(cx).has_active_composition()
            {
                cx.stop_propagation();
                if !event.is_held {
                    let action = if view.review.is_some() {
                        Command::Cancel
                    } else {
                        Command::Close
                    };
                    view.act(action, &keyboard, window, cx);
                }
            }
        }));
        let button = |id: String, label: &str, action: Command| {
            let ticket = ticket.clone();
            Button::new(SharedString::from(id))
                .small()
                .compact()
                .label(label.to_owned())
                .disabled(
                    self.pending.is_some()
                        || (self.copy.is_some()
                            && matches!(action, Command::Copy(_) | Command::Host)),
                )
                .on_click(
                    cx.listener(move |view, _, window, cx| view.act(action, &ticket, window, cx)),
                )
        };
        if let Some(message) = &self.feedback {
            body = body.child(text("reference-feedback", message.clone()));
        }
        if let Some(review) = &self.review {
            let valid = ticket.anchor.as_ref() == Some(&review.anchor);
            let mut panel = column()
                .child(text("review-heading", "Review insertion"))
                .child(text("review-title", review.example.title))
                .child(button("source".into(), "Example source", Command::Source));
            if review.expanded {
                panel = panel.child(code("review-example", review.example.source));
            }
            if !review.prepared.conflicting_names.is_empty() {
                panel = panel
                    .child(text("review-conflicts", "Names already used in the draft"))
                    .child(text(
                        "review-names",
                        review.prepared.conflicting_names.join(", "),
                    ));
            }
            if review.prepared.shifted_row_references {
                panel = panel.child(text(
                    "review-shifted",
                    "Existing physical row references may point at different results.",
                ));
            }
            if !valid {
                panel = panel.child(text("review-stale", CHANGED));
            }
            return body
                .child(
                    div()
                        .id("review-scroll")
                        .overflow_y_scroll()
                        .flex_1()
                        .child(panel),
                )
                .child(
                    row()
                        .child(
                            button("confirm".into(), "Confirm Insert", Command::Confirm)
                                .disabled(!valid),
                        )
                        .child(button("cancel".into(), "Cancel insertion", Command::Cancel)),
                );
        }
        BrowserPane {
            jump: paint.as_ref().map(|paint| (&self.jump, paint)),
            browser: &self.browser,
            examples: &self.examples,
            api: &self.api,
            native: self.native,
            can_insert: ticket.anchor.is_some(),
        }
        .render(body, button, cx)
        .children(paint.map(|draft| self.jump.publish(draft, cx)))
    }
}

struct BrowserPane<'a> {
    jump: Option<(&'a jump::ReferenceJump, &'a jump::Draft)>,
    browser: &'a Browser,
    examples: &'a Entity<InputState>,
    api: &'a Entity<InputState>,
    native: bool,
    can_insert: bool,
}

fn mode_buttons(
    browser: &Browser,
    button: impl Fn(String, &str, Command) -> Button,
    cx: &App,
) -> [Button; 2] {
    [
        ("examples", "Grouped Examples", false),
        ("api", "API Reference", true),
    ]
    .map(|(id, label, api)| {
        let selected = browser.api == api;
        // Kit's selected state only controls styling. Expose the same choice to
        // assistive technology and use the selectable-value palette, not primary.
        button(id.into(), label, Command::Mode(api))
            .selected(selected)
            .toggled(selected)
            .when(selected, |button| {
                button
                    .bg(cx.theme().selection)
                    .text_color(cx.theme().list_active_border)
            })
            .when(!selected, |button| button.ghost())
    })
}

impl BrowserPane<'_> {
    fn render(
        self,
        mut body: gpui::Stateful<gpui::Div>,
        button: impl Fn(String, &str, Command) -> Button,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let wrap = |button: Button, role: jump::Target| {
            if let Some((jump, draft)) = self.jump {
                jump.button(button, role, draft, cx)
            } else {
                button.into_any_element()
            }
        };
        let search = |input: &Entity<InputState>, label: &'static str| {
            let field = Input::new(input).small().aria_label(label);
            if let Some((jump, draft)) = self.jump {
                jump.search(field, self.browser.api, label, draft, cx)
            } else {
                field.into_any_element()
            }
        };
        let host = || {
            wrap(button(
                "host".into(),
                if self.native { "Dock" } else { "Pop Out" },
                Command::Host,
            ), jump::Target::Host)
        };
        let scroll = |handle: &ScrollHandle| {
            div()
                .id("reference-content")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(handle)
                .flex()
                .flex_col()
                .gap_1()
        };
        let [examples, api] = mode_buttons(self.browser, &button, cx);
        let mut tabs = row().child(wrap(examples, jump::Target::Examples)).child(wrap(api, jump::Target::Api));
        if self.browser.api {
            tabs = tabs.child(host());
        }
        body = body.child(tabs);
        if !self.browser.api {
            let query = self.examples.read(cx).value();
            body = body
                .child(
                    row()
                        .child(text("examples-search-heading", "Search"))
                        .child(
                            div()
                                .flex_1()
                                .max_w(gpui::relative(0.72))
                                .min_w(px(80.))
                                .child(
                                    search(self.examples, "Search examples"),
                                ),
                        )
                        .child(wrap(button("clear".into(), "Clear", Command::Clear), jump::Target::Clear)),
                )
                .child(row().child(host()))
                .child(
                    div()
                        .my(px(3.))
                        .h(px(1.))
                        .flex_shrink_0()
                        .bg(cx.theme().border),
                );
            let mut list = scroll(&self.browser.examples_scroll);
            let mut found = false;
            for (index, group) in EXAMPLE_GROUPS.iter().enumerate() {
                let mut examples = group
                    .examples
                    .iter()
                    .enumerate()
                    .filter(|(_, example)| example.matches(group.title, &query))
                    .peekable();
                if examples.peek().is_none() {
                    continue;
                }
                found = true;
                let grouped = query.trim().is_empty();
                if grouped {
                    let collapsed = self.browser.collapsed.contains(&index);
                    let label = format!("{} {}", if collapsed { "▶" } else { "▼" }, group.title);
                    list = list.child(
                        row().child(
                            wrap(button(format!("group-{index}"), &label, Command::Group(index))
                                .accessibility_label(group.title)
                                .ghost()
                                .px(px(4.)), jump::Target::Group(index)),
                        ),
                    );
                    if collapsed {
                        continue;
                    }
                } else {
                    list = list.child(text(("examples-group", index), group.title));
                }
                let mut cards = column().items_start().when(grouped, |cards| {
                    cards
                        .ml(px(9.))
                        .pl(px(8.))
                        .border_l_1()
                        .border_color(cx.theme().border)
                });
                for (item, example) in examples {
                    let [title, source, expected, explanation] = example_label_ids(index, item);
                    cards = cards.child(
                        column()
                            .self_start()
                            .max_w_full()
                            .p(px(6.))
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded(px(4.))
                            .child(
                                row().child(text(title, example.title)).child(
                                    wrap(button(
                                        format!("copy-{index}-{item}"),
                                        "Copy example",
                                        Command::Copy(example.source),
                                    )
                                    .h(px(22.)), jump::Target::Example(index, item)),
                                ),
                            )
                            .child(code(source, example.source))
                            .child(text(expected, format!("→ {}", example.result_text())))
                            .child(
                                Label::new(example.explanation)
                                    .id(explanation)
                                    .whitespace_normal()
                                    .line_height(px(16.))
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    );
                }
                list = list.child(cards);
            }
            if !found {
                list = list
                    .child(text("examples-empty", "No matching examples."))
                    .child(wrap(button("clear-empty".into(), "Clear search", Command::Clear), jump::Target::ClearEmpty));
            }
            return body.child(list);
        }
        if let Some((id, handle, expanded)) = self.browser.history.last()
            && let Some(entry) = catalog::entry(*id)
        {
            let mut back = row().child(button(
                "results".into(),
                "Back to results",
                Command::Results,
            ));
            if self.browser.history.len() > 1 {
                back = back.child(button(
                    "previous".into(),
                    "Back to previous entry",
                    Command::Back,
                ));
            }
            let mut detail = scroll(handle)
                .child(
                    Label::new(id.name())
                        .id("api-name")
                        .text_size(px(17.))
                        .line_height(px(20.)),
                )
                .child(text("api-category", entry.category.label()))
                .child(code("api-signature", entry.signature()))
                .child(text("api-summary", entry.summary));
            for (index, (title, description)) in [
                ("Parameters", entry.parameters),
                ("Returns", entry.returns),
                ("Limits and errors", entry.limits),
            ]
            .into_iter()
            .enumerate()
            {
                detail = detail.child(
                    column()
                        .mt_1()
                        .child(text(("api-section", index), title))
                        .child(text(("api-description", index), description)),
                );
            }
            if !entry.aliases.is_empty() {
                detail = detail
                    .child(text("api-spellings", "Other spellings"))
                    .child(text("api-aliases", entry.aliases.join(", ")));
            }
            if entry.unit_definitions().next().is_some() {
                detail = detail.child(
                    button("units".into(), "Accepted units and aliases", Command::Units)
                        .selected(*expanded),
                );
                if *expanded {
                    for (index, unit) in entry.unit_definitions().enumerate() {
                        detail = detail
                            .child(text(("api-unit", index), unit.symbol))
                            .child(text(("api-unit-aliases", index), unit.aliases.join(", ")));
                        if !unit.case_sensitive_aliases.is_empty() {
                            detail = detail
                                .child(text(("api-unit-case", index), "Case-sensitive aliases"))
                                .child(text(
                                    ("api-unit-case-aliases", index),
                                    unit.case_sensitive_aliases.join(", "),
                                ));
                        }
                    }
                }
            }
            detail = detail.child(
                div()
                    .my(px(2.))
                    .h(px(1.))
                    .flex_shrink_0()
                    .bg(cx.theme().border),
            );
            for (index, example) in std::iter::once(&entry.example)
                .chain(entry.variants)
                .enumerate()
            {
                detail = detail.child(
                    column()
                        .child(text(
                            ("api-example-title", index),
                            if index == 0 { "Example" } else { example.title },
                        ))
                        .child(code(("api-example-source", index), example.source))
                        .child(text(
                            ("api-example-result", index),
                            format!("Expected result  {}", example.result_text()),
                        ))
                        .child(
                            row()
                                .child(button(
                                    format!("copy-{index}"),
                                    "Copy Example",
                                    Command::Copy(example.source),
                                ))
                                .child(
                                    button(
                                        format!("insert-{index}"),
                                        "Insert Example into Pad",
                                        Command::Insert(*example),
                                    )
                                    .disabled(!self.can_insert),
                                ),
                        ),
                );
            }
            if !self.can_insert {
                detail = detail.child(
                    Label::new("Place the caret in the Pad source to enable insertion.")
                        .id("api-caret-hint")
                        .whitespace_normal()
                        .line_height(px(16.))
                        .text_color(cx.theme().muted_foreground),
                );
            }
            if !entry.related.is_empty() {
                let mut related = row();
                for (index, id) in entry.related.iter().enumerate() {
                    related = related.child(button(
                        format!("related-{index}"),
                        id.name(),
                        Command::Open(*id),
                    ));
                }
                detail = detail
                    .child(text("api-related", "Related entries"))
                    .child(related);
            }
            return body.child(back).child(detail);
        }
        body = body.child(
            row()
                .child(
                    div().flex_1().min_w(px(80.)).child(
                        search(self.api, "Search API reference"),
                    ),
                )
                .child(wrap(button("clear-api".into(), "Clear search", Command::Clear), jump::Target::ClearApi)),
        );
        let filters = format!(
            "Filters · {} · {}",
            self.browser
                .category
                .map_or("All categories", ReferenceCategory::label),
            self.browser.filter.label()
        );
        body = body.child(row().child(
            button("filters".into(), &filters, Command::Filters).selected(self.browser.filters),
        ));
        let mut list = scroll(&self.browser.results_scroll);
        if self.browser.filters {
            let mut categories = row().child(
                button("all".into(), "All categories", Command::Category(None))
                    .selected(self.browser.category.is_none()),
            );
            for category in ReferenceCategory::ALL {
                categories = categories.child(
                    button(
                        format!("category-{}", category as u8),
                        category.label(),
                        Command::Category(Some(category)),
                    )
                    .selected(self.browser.category == Some(category)),
                );
            }
            let mut types = row();
            for filter in [Filter::All, Filter::Functions, Filter::Topics] {
                types = types.child(
                    button(
                        format!("type-{}", filter as u8),
                        filter.label(),
                        Command::Filter(filter),
                    )
                    .selected(self.browser.filter == filter),
                );
            }
            list = list.child(categories).child(types);
        }
        let mut found = false;
        for entry in self.browser.results(&self.api.read(cx).value()) {
            found = true;
            list = list.child(
                row().child(
                    button(
                        format!("entry-{:?}", entry.id),
                        entry.signature(),
                        Command::Open(entry.id),
                    )
                    .selected(self.browser.selected == Some(entry.id))
                    .tooltip(entry.summary),
                ),
            );
        }
        if !found {
            list = list.child(text("api-empty", "No matching API entries."));
        }
        body.child(list)
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn reference_geometry_view(&self, cx: &App) -> Option<Entity<Companion>> {
        let pad = self.calculation_pad_view.as_ref()?.read(cx);
        let session = pad.session.as_ref()?;
        let view = pad.reference.as_ref()?;
        (pad.open && !pad.transition_pending && !pad.admission.is_fenced()
            && session.document_incarnation() == Some(view.read(cx).incarnation)).then(|| view.clone())
    }

    pub(in crate::gpui_frontend) fn reference_view(&self, cx: &App) -> Option<Entity<Companion>> {
        self.calculation_pad_view
            .as_ref()?
            .read(cx)
            .reference
            .clone()
    }
    pub(in crate::gpui_frontend) fn reference_native(
        &self,
        cx: &App,
    ) -> Option<RetiringHashWindow> {
        self.reference_view(cx)?.read(cx).popup()
    }
    pub(in crate::gpui_frontend) fn reference_mount(&self, cx: &App) -> Option<MountIdentity> {
        self.reference_view(cx)?.read(cx).attached()
    }
    pub(in crate::gpui_frontend) fn reference_owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.reference_view(cx).is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some()
                && (state.focus.contains_focused(window, cx)
                    || state.resize_focus.is_focused(window))
        })
    }
    pub(in crate::gpui_frontend) fn reference_resize_focused(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.reference_view(cx).is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some()
                && !state.attached_collapsed
                && state.resize_focus.is_focused(window)
        })
    }
    pub(in crate::gpui_frontend) fn focus_reference(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(view) = self.reference_view(cx) {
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
    pub(in crate::gpui_frontend) fn reference_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> Option<FocusHandle> {
        let view = self.reference_view(cx)?;
        let state = view.read(cx);
        let pending = state.pending.as_ref()?;
        let pad = self.calculation_pad_view.as_ref()?.read(cx);
        (self.root_window == Some(pending.target)
            && pending.target.window_id() == window
            && pending.receipt.matches(receipt)
            && receipt.is_current()
            && pad.open
            && !pad.transition_pending
            && pending.parent.matches_view(pad)
            && pad
                .session
                .as_ref()
                .and_then(CalculationPadSession::document_incarnation)
                == Some(state.incarnation))
        .then(|| state.focus.clone())
    }
    pub(in crate::gpui_frontend) fn focus_reference_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(focus) =
            self.reference_destination(receipt, window.window_handle().window_id(), cx)
        else {
            return false;
        };
        focus.focus(window, cx);
        focus.is_focused(window)
    }
}
impl RootWindow {
    pub(in crate::gpui_frontend) fn reference_can_resize(&self, cx: &App) -> bool {
        self.reference_view(cx).is_some_and(|view| {
            let state = view.read(cx);
            state.attached().is_some() && !state.attached_collapsed
        })
    }

    fn toggle_reference_title(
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
        let Some(view) = self.reference_view(cx) else {
            return;
        };
        let state = view.read(cx);
        if state.host != window.window_handle()
            || state.pending.is_some()
            || state.api.read(cx).has_active_composition()
            || state.examples.read(cx).has_active_composition()
        {
            return;
        }
        if !self
            .floating_workspace
            .prepare_title_toggle(KEY, mount, !state.attached_collapsed)
        {
            return;
        }
        view.update(cx, |state, cx| {
            state.attached_collapsed = !state.attached_collapsed;
            state.focus.focus(window, cx);
            state.changed(cx);
        });
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn render_reference(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let view = self.reference_view(cx)?;
        let state = view.read(cx);
        let mount = state.attached()?;
        let key = KEY;
        let id = view.entity_id();
        let collapsed = state.attached_collapsed;
        let focus = state.focus.clone();
        let resize_focus = state.resize_focus.clone();
        let focused = state.focus.contains_focused(window, cx) || resize_focus.is_focused(window);
        let collapse_disabled = state.pending.is_some()
            || state.api.read(cx).has_active_composition()
            || state.examples.read(cx).has_active_composition();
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
            .id(("calculation-reference-title", id))
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .items_center()
            .justify_center()
            .child(
                Label::new(TITLE)
                    .id("calculation-reference-title-label")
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
                Button::new(("calculation-reference-collapse", id))
                    .label(if collapsed { "▶" } else { "▼" })
                    .accessibility_label(if collapsed {
                        "Expand Calculation Pad Examples & Reference"
                    } else {
                        "Collapse Calculation Pad Examples & Reference"
                    })
                    .small()
                    .ghost()
                    .w(px(28.))
                    .px_0()
                    .disabled(collapse_disabled)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.toggle_reference_title(mount, window, cx);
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
                Button::new(("calculation-reference-close-title", id))
                    .label("×")
                    .accessibility_label("Close Calculation Pad Examples & Reference")
                    .small()
                    .ghost()
                    .w(px(28.))
                    .px_0()
                    .tab_stop(false)
                    .on_click(cx.listener(move |root, _, _, cx| {
                        if root.reference_mount(cx) == Some(mount)
                            && let Some(view) = root.reference_view(cx)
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
                .id(("calculation-reference-resize", id))
                .absolute()
                .bottom_0()
                .right_0()
                .size(px(20.))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .track_focus(&resize_focus)
                .tab_index(0)
                .role(Role::Button)
                .aria_label("Resize Calculation Pad Examples & Reference")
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
                .child(Label::new("↘").id("calculation-reference-resize-label"));
            content = content
                .child(view)
                .child(floating_workspace::pointer_region(
                    grip, resizing, fitted, cx,
                ));
        }
        Some(
            floating_workspace::floating_frame(
                SharedString::from(format!("calculation-reference-viewer-{id}")),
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
            // Opening the attached companion focuses the frame before any child input.
            // Its key context must be on that same focus owner for immediate Jump.
            .track_focus(&focus)
            .key_context("CalculationReference")
            .when(collapsed, |frame| {
                frame.on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if pad_close_shortcut(&event.keystroke.key, event.keystroke.modifiers)
                        && root.reference_mount(cx) == Some(mount)
                        && root.reference_owns_focus(window, cx)
                        && let Some(view) = root.reference_view(cx)
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                        let state = view.read(cx);
                        if state.blocks_pad_shortcut(event.is_held, cx) { return; }
                        let Some(ticket) = state.ticket(cx) else { return; };
                        // Parent authority reads the root after this root listener releases it.
                        window.defer(cx, move |window, cx| {
                            view.update(cx, |state, cx| {
                                if state.attached() == Some(mount)
                                    && state.focus.contains_focused(window, cx)
                                    && !state.blocks_pad_shortcut(false, cx)
                                    && state.accepts_target(&ticket, true, window, cx)
                                {
                                    state.close(cx);
                                }
                            });
                        });
                        return;
                    }
                    if event.keystroke.key == "escape"
                        && event.keystroke.modifiers == Modifiers::default()
                        && !event.is_held
                        && root.reference_mount(cx) == Some(mount)
                        && root.reference_owns_focus(window, cx)
                        && let Some(view) = root.reference_view(cx)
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
        Anchor, Browser, CalculationPadSession, CalculationPolicy, DocumentOptions, EXAMPLE_GROUPS,
        Filter, ReferenceId, Review, SourceCaretState, catalog, example_label_ids,
    };
    use multi_launcher::platform::app_data::AppDataRoot;

    #[test]
    fn pad_reference_close_title_only_accepts_collapsed_attached_host() {
        use super::reference_target_matches;
        assert!(reference_target_matches(false, true, true));
        assert!(!reference_target_matches(false, true, false));
        assert!(!reference_target_matches(false, false, true));
        assert!(!reference_target_matches(true, true, true));
        assert!(reference_target_matches(true, false, false));
    }

    #[test]
    fn pad_reference_close_preserves_insertion_review_and_busy_inputs() {
        use super::reference_close_allowed;
        assert!(reference_close_allowed(false, false, false, false));
        assert!(!reference_close_allowed(true, false, false, false));
        assert!(!reference_close_allowed(false, true, false, false));
        assert!(!reference_close_allowed(false, false, true, false));
        assert!(!reference_close_allowed(false, false, false, true));
    }

    #[test]
    fn pad_reference_hosted_mode_selector_retains_both_panes() {
        use super::*;

        struct Host {
            browser: Browser,
            examples: Entity<InputState>,
            api: Entity<InputState>,
            examples_focus: FocusHandle,
        }

        impl Render for Host {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                // Exercise the real browser below the native foreground/ticket gate.
                let button = |id: String, label: &str, action: Command| {
                    Button::new(SharedString::from(id.clone()))
                        .small()
                        .compact()
                        .label(label.to_owned())
                        .debug_selector(|| id)
                        .when(matches!(action, Command::Mode(false)), |button| {
                            button.track_focus(&self.examples_focus)
                        })
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let Command::Mode(api) = action else {
                                panic!("expected a mode command");
                            };
                            view.browser.select_mode(api);
                            cx.notify();
                        }))
                };
                BrowserPane {
                    jump: None,
                    browser: &self.browser,
                    examples: &self.examples,
                    api: &self.api,
                    native: false,
                    can_insert: false,
                }
                .render(
                    div().id("browser").size_full().flex().flex_col(),
                    button,
                    cx,
                )
            }
        }

        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, view) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Host {
                    browser: Browser::default(),
                    examples: cx.new(|cx| InputState::new(window, cx).default_value("sum")),
                    api: cx.new(|cx| InputState::new(window, cx).default_value("pop")),
                    examples_focus: cx.focus_handle(),
                })
            })
            .unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        let check = |visual: &mut gpui_test::VisualTestContext, api: bool| {
            visual.update(|window, cx| {
                window.draw(cx).clear(cx);
                let host = view.read(cx);
                let buttons = mode_buttons(
                    &host.browser,
                    |id, _, _| Button::new(SharedString::from(id)),
                    cx,
                );
                for (mut button, selected) in buttons.into_iter().zip([!api, api]) {
                    assert_eq!(button.is_selected(), selected);
                    assert_eq!(
                        button.style().background,
                        selected.then(|| cx.theme().selection.into())
                    );
                }
                assert_eq!(&*host.examples.read(cx).value(), "sum");
                assert_eq!(&*host.api.read(cx).value(), "pop");
            });
            assert_eq!(visual.debug_bounds("clear").is_some(), !api);
            assert_eq!(visual.debug_bounds("clear-api").is_some(), api);
            assert_eq!(visual.debug_bounds("filters").is_some(), api);
        };
        check(&mut visual, false);
        let api = visual.debug_bounds("api").unwrap();
        visual.simulate_click(api.center(), Modifiers::default());
        check(&mut visual, true);
        visual.update(|window, cx| {
            let focus = view.read(cx).examples_focus.clone();
            focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        let keystroke = Keystroke::parse("enter").unwrap();
        visual.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        visual.simulate_event(KeyUpEvent { keystroke });
        check(&mut visual, false);
    }

    #[test]
    fn pad_reference_first_paint_has_distinct_accessible_labels_for_the_full_catalog() {
        let mut ids = std::collections::HashSet::new();
        for (group, entries) in EXAMPLE_GROUPS.iter().enumerate() {
            for (item, _) in entries.examples.iter().enumerate() {
                for id in example_label_ids(group, item) {
                    assert!(ids.insert(id.clone()), "Repeated reference label {id}");
                }
            }
        }
        assert_eq!(
            ids.len(),
            4 * EXAMPLE_GROUPS
                .iter()
                .map(|group| group.examples.len())
                .sum::<usize>()
        );
    }

    #[test]
    fn pad_reference_catalog_filters_and_history_keep_the_original_result() {
        let mut browser = Browser::default();
        let first = browser.results("pop").next().unwrap().id;
        assert_eq!(first, ReferenceId::Call("pop"));
        browser.filter = Filter::Topics;
        assert!(
            browser
                .results("")
                .all(|entry| matches!(entry.id, ReferenceId::Topic(_)))
        );
        browser.open(first);
        for _ in 0..35 {
            browser.open(ReferenceId::Topic("Chart axes"));
        }
        assert_eq!(browser.history.len(), 32);
        assert_eq!(browser.selected, Some(first));
        browser.reset_results();
        assert!(browser.selected.is_none());
    }

    #[test]
    fn pad_reference_review_validates_utf8_and_commits_one_manual_undo() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session
            .set_document_options(DocumentOptions {
                calculation: CalculationPolicy::Manual,
                ..Default::default()
            })
            .unwrap();
        let source = "α = 1\r\nβ = 2\r\nr2";
        session.replace_source(source).unwrap();
        let position = source.find('β').unwrap();
        let anchor = Anchor {
            basis: session.evaluation_basis().unwrap(),
            selection: position..position,
            reversed: false,
            host_epoch: 1,
            mount: 1,
            transition: 0,
            document_revision: 1,
        };
        let sample = catalog::entry(ReferenceId::Topic("Chart axes"))
            .unwrap()
            .example;
        let mut stale = anchor.clone();
        stale.selection = 1..1;
        assert!(Review::prepare(source, stale.clone(), sample).is_err());
        let prepare = || Review::prepare(source, anchor.clone(), sample).unwrap();
        assert!(prepare().needs_review());
        let mut caret = SourceCaretState::default();
        assert!(
            prepare()
                .commit(Some(anchor.clone()), &mut caret, &mut session)
                .is_err()
        );
        caret.placed = Some(anchor.clone());
        assert!(
            prepare()
                .commit(Some(stale), &mut caret, &mut session)
                .is_err()
        );
        let mut moved = anchor.clone();
        moved.host_epoch += 1;
        assert!(
            prepare()
                .commit(Some(moved), &mut caret, &mut session)
                .is_err()
        );
        assert_eq!(session.source(), Some(source));
        assert!(
            prepare()
                .commit(Some(anchor.clone()), &mut caret, &mut session)
                .unwrap()
        );
        assert!(caret.confirmed(Some(anchor.clone())).is_none());
        assert!(session.source().unwrap().starts_with("α = 1\r\n"));
        assert!(session.source().unwrap().ends_with("β = 2\r\nr2"));
        // A replayed local receipt still cannot bypass the session basis check.
        caret.placed = Some(anchor.clone());
        assert!(
            prepare()
                .commit(Some(anchor.clone()), &mut caret, &mut session)
                .is_err()
        );
        session.advance_automatic();
        assert!(session.shared_evaluation().is_none());
        assert!(session.undo());
        assert_eq!(session.source(), Some(source));
    }
}
