//! Checked note removal from Search and Quick Notes Browse.
use super::*;
use multi_launcher::plugins::note::{self, CheckedNoteRemovalOutcome, CheckedNoteRemovalRow, Note};

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    version: u64,
    note: &Note,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    current_route(query, action, note, enabled, capabilities)
        && version == note::note_version()
}

fn current_route(
    query: &str,
    action: &Action,
    note: &Note,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    direct_remove_query(query)
        && enabled.is_none_or(|set| set.contains("notes"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "notes")
        && action == &note::note_remove_action(note)
        && matches!(
            parse_action(action),
            Ok(Command::Note(multi_launcher::commands::NoteCommand::Remove { slug }))
                if slug == note.slug
        )
}

fn direct_remove_query(query: &str) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    let Some(rest) = multi_launcher::common::strip_prefix_ci(&effective, "notes")
        .or_else(|| multi_launcher::common::strip_prefix_ci(&effective, "note"))
    else {
        return false;
    };
    rest.split_whitespace()
        .next()
        .is_some_and(|command| command.eq_ignore_ascii_case("rm"))
}

fn target_owned_by_draft(slug: &str, editor_slugs: &[String], quick_notes_slug: Option<&str>) -> bool {
    editor_slugs.iter().any(|owned| owned == slug) || quick_notes_slug == Some(slug)
}

fn note_removal_success_message(note: &Note) -> String {
    format!(
        "Removed note {} ({} words)",
        note.alias.as_deref().unwrap_or(&note.title),
        note.content.split_whitespace().count(),
    )
}

fn context_remove_slug(
    item: &multi_launcher::universal_actions::UniversalAction,
    action: &Action,
) -> Option<String> {
    use multi_launcher::commands::NoteCommand;
    use multi_launcher::universal_actions::{
        ActionSafety, ActionTarget, UniversalActionOperation, action_ids,
    };
    if !item.is_available()
        || !item.effective_presentation(ActionSurface::ContextMenu).visible
        || item.safety != ActionSafety::Destructive
        || item.id != action_ids::NOTE_REMOVE
    {
        return None;
    }
    match (&item.target, &item.operation) {
        (
            ActionTarget::Note { slug: target },
            UniversalActionOperation::Command {
                command: Command::Note(NoteCommand::Remove { slug }),
                original_action,
            },
        ) if !slug.is_empty() && slug == target && original_action == action => Some(slug.clone()),
        _ => None,
    }
}

fn context_source_note(receipt: &ContextFavoriteReceipt) -> Option<(u64, Arc<Note>)> {
    match &receipt.result.origin {
        LauncherResultOrigin::Note { version, note }
        | LauncherResultOrigin::OmniNote { version, note } => Some((*version, note.clone())),
        LauncherResultOrigin::LinkNote(link) => Some((link.version, link.note.clone())),
        _ => None,
    }
}

#[derive(Clone)]
struct SearchBinding {
    serial: u64,
    generation: u64,
    index: usize,
    query: String,
    effective_query: String,
    action: Action,
    version: u64,
    note: Arc<Note>,
    context: Option<ContextSource>,
}

#[derive(Clone)]
struct ContextSource {
    receipt: ContextFavoriteReceipt,
    epoch: Arc<AtomicU64>,
}

impl ContextSource {
    fn current(&self, root: &RootWindow) -> bool {
        self.current_in(
            &root.launcher_results,
            root.root_visibility.request_revision.load(Ordering::Acquire),
        )
    }

    fn current_in(&self, results: &LauncherSearchResults, revision: u64) -> bool {
        self.epoch.load(Ordering::Acquire) == self.receipt.serial
            && self.receipt.matches(results, results.query.as_str(), revision)
    }
}

#[derive(Default)]
pub(super) struct Owner {
    serial: u64,
    active: bool,
    claimed: bool,
    target_slug: Option<String>,
    binding: Option<SearchBinding>,
    lease: Option<Arc<AtomicBool>>,
    effect_gate: Option<Arc<external_launch::EffectGate>>,
    permit: Option<EffectPermit>,
    focus_guard: Option<Subscription>,
    activation_guard: Option<Subscription>,
}

impl Owner {
    pub(super) fn blocks_membership_change(&self) -> bool {
        self.active
    }

    pub(super) fn retire_membership(&mut self) {
        self.revoke();
    }

    fn revoke(&mut self) {
        if let Some(lease) = &self.lease {
            lease.store(false, Ordering::Release);
        }
        if let Some(gate) = &self.effect_gate {
            gate.revoke_pending();
        }
    }

    pub(super) fn revoke_if_query_changed(&mut self, query: &str) {
        if self.active
            && self
                .binding
                .as_ref()
                .is_some_and(|binding| binding.query != query)
        {
            self.revoke();
        }
    }

    fn rebind_result(&mut self, serial: u64, generation: u64, index: usize) {
        if self.active && self.binding.as_ref().is_some_and(|binding| binding.serial == serial) {
            if let Some(binding) = self.binding.as_mut() {
                binding.generation = generation;
                binding.index = index;
            }
        }
    }

    fn revoke_stale_result(&mut self) {
        if self.effect_gate.as_ref().is_some_and(|gate| gate.is_entered()) {
            return;
        }
        self.revoke();
    }

    fn claim(&mut self, serial: u64) -> bool {
        if !self.active || self.serial != serial || self.claimed {
            return false;
        }
        self.claimed = true;
        true
    }

    fn cancel(&mut self, serial: u64) {
        if self.active && self.serial == serial {
            self.finish(serial);
        }
    }

    fn finish(&mut self, serial: u64) {
        if self.serial != serial {
            return;
        }
        if let Some(lease) = self.lease.take() {
            lease.store(false, Ordering::Release);
        }
        if let Some(gate) = self.effect_gate.take() {
            gate.revoke_pending();
        }
        self.active = false;
        self.claimed = false;
        self.target_slug = None;
        self.binding = None;
        self.permit = None;
        self.focus_guard = None;
        self.activation_guard = None;
    }

    pub(super) fn revoke_if_slug(&mut self, slug: &str) {
        if self.active && self.target_slug.as_deref() == Some(slug) {
            self.revoke();
        }
    }
}

#[derive(Clone)]
struct BrowseSource {
    view: WeakEntity<quick_notes::QuickNotesView>,
    receipt: quick_notes::BrowseNoteReceipt,
    generation: Arc<AtomicU64>,
    expected_generation: u64,
    popout: bool,
}

#[derive(Clone)]
struct Request {
    serial: u64,
    generation: u64,
    index: usize,
    query: String,
    effective_query: String,
    action: Action,
    version: u64,
    note: Arc<Note>,
    native: NativeWindow,
    host: WindowId,
    revision: u64,
    focus: FocusHandle,
    require_confirm_destructive: bool,
    browse: Option<BrowseSource>,
    context: Option<ContextSource>,
}

#[derive(Clone)]
struct WorkerAuthority {
    version: u64,
    native: NativeWindow,
    revision: u64,
    browse: Option<(utility_mount::MountReceipt, Arc<AtomicU64>, u64, bool)>,
    context: Option<(Arc<AtomicU64>, u64)>,
}

impl From<&Request> for WorkerAuthority {
    fn from(request: &Request) -> Self {
        Self {
            version: request.version,
            native: request.native,
            revision: request.revision,
            browse: request.browse.as_ref().map(|browse| (
                browse.receipt.mount.clone(), browse.generation.clone(), browse.expected_generation, browse.popout,
            )),
            context: request.context.as_ref().map(|context| (context.epoch.clone(), context.receipt.serial)),
        }
    }
}

fn worker_authority_current(
    authority: &WorkerAuthority,
    lease: &AtomicBool,
    visibility: &RootVisibility,
    admission: &RestartAdmission,
) -> bool {
    lease.load(Ordering::Acquire)
        && authority.context.as_ref().is_none_or(|(epoch, expected)| epoch.load(Ordering::Acquire) == *expected)
        && authority.browse.as_ref().is_none_or(|(mount, generation, expected, _)| {
            mount.is_current() && generation.load(Ordering::Acquire) == *expected
        })
        && note::note_version() == authority.version
        && !admission.is_fenced()
        && current_foreground_identity() == Some(authority.native.identity)
        && json_utility::native_host_current(
            visibility,
            authority.revision,
            Some(authority.native),
            authority.browse.as_ref().is_some_and(|(_, _, _, popout)| *popout),
        )
}

impl RootWindow {
    fn note_remove_target_is_draft_owned(&self, note: &Note, cx: &App) -> bool {
        let editor_slugs = self.note_editors.owned_removal_slugs(cx);
        let quick_notes_slug = self.quick_notes_view.as_ref().and_then(|view| {
            view.read(cx)
                .owns_removal_slug(&note.slug, cx)
                .then(|| note.slug.clone())
        });
        target_owned_by_draft(
            &note.slug,
            &editor_slugs,
            quick_notes_slug.as_deref(),
        ) || self.note_editors.reservation_blocks_note(note)
    }

    fn note_remove_projection_is_current(&self, binding: &SearchBinding) -> bool {
        if let Some(context) = &binding.context {
            return context.current(self)
                && self.notes_membership_enabled()
                && !self.plugin_membership_uncertain
                && binding.version == note::note_version()
                && context_source_note(&context.receipt).is_some_and(|(version, note)|
                    version == binding.version && Arc::ptr_eq(&note, &binding.note))
                && binding.action == note::note_remove_action(&binding.note);
        }
        current_provider(
            &binding.query,
            &binding.action,
            binding.version,
            &binding.note,
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        ) && self
            .search_catalog
            .providers
            .note_remove_source(&binding.effective_query, &binding.action)
            .is_some_and(|(version, note)| {
                version == binding.version && Arc::ptr_eq(&note, &binding.note)
            })
            && !self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "notes")
    }

    pub(super) fn revalidate_note_remove_provider(&mut self) {
        let Some(binding) = self.note_remove.binding.clone() else {
            return;
        };
        if !self.note_remove_projection_is_current(&binding) {
            self.note_remove.revoke();
        }
    }

    pub(super) fn reconcile_note_remove_results(&mut self, query: &str) {
        let Some(binding) = self.note_remove.binding.clone() else {
            return;
        };
        if query != binding.query {
            self.note_remove.revoke();
            return;
        }
        if !self.note_remove_projection_is_current(&binding) {
            self.note_remove.revoke_stale_result();
            return;
        }
        // Context removal stays bound to the clicked publication. A refresh
        // retires its menu authority, even if the same row appears again.
        if binding.context.is_some() {
            return;
        }
        let matching = self
            .launcher_results
            .actions
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.action == binding.action
                    && matches!(&row.origin, LauncherResultOrigin::NoteRemove { version, note }
                        if *version == binding.version && Arc::ptr_eq(note, &binding.note))
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if let [index] = matching.as_slice() {
            self.note_remove.rebind_result(
                binding.serial,
                self.launcher_results.generation,
                *index,
            );
        } else {
            self.note_remove.revoke_stale_result();
        }
    }

    fn browse_remove_host_is_current(
        &self,
        request: &Request,
        browse: &BrowseSource,
        window: &Window,
    ) -> bool {
        self.note_remove.active
            && self.note_remove.serial == request.serial
            && self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("notes"))
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "notes")
            && !self.restart_admission.is_fenced()
            && browse.receipt.mount.is_current()
            && window.window_handle().window_id() == request.host
            && window.is_window_active()
            && current_foreground_identity() == Some(request.native.identity)
            && json_utility::native_host_current(
                &self.root_visibility, request.revision, Some(request.native), browse.popout,
            )
    }

    fn note_remove_request_is_current(
        &self,
        request: &Request,
        window: &Window,
        cx: &App,
    ) -> bool {
        if let Some(browse) = &request.browse {
            return self.browse_remove_host_is_current(request, browse, window)
                && browse.generation.load(Ordering::Acquire) == browse.expected_generation
                && browse.view.upgrade().is_some_and(|view| {
                    view.read(cx).browse_removal_source_is_current(&browse.receipt, window, cx)
                })
                && note::note_version() == request.version
                && !self.note_remove_target_is_draft_owned(&request.note, cx);
        }
        let Some(binding) = self
            .note_remove
            .binding
            .as_ref()
            .filter(|binding| binding.serial == request.serial)
        else {
            return false;
        };
        self.note_remove.active
            && self.note_remove.serial == request.serial
            && binding.query == request.query
            && binding.action == request.action
            && binding.version == request.version
            && Arc::ptr_eq(&binding.note, &request.note)
            && !self.restart_admission.is_fenced()
            && self.root_window.is_some_and(|host| host.window_id() == request.host)
            && window.window_handle().window_id() == request.host
            && window.is_window_active()
            && self.native_window == Some(request.native)
            && current_foreground_identity() == Some(request.native.identity)
            && json_utility::native_host_current(
                &self.root_visibility,
                request.revision,
                Some(request.native),
                false,
            )
            && self.query.read(cx).value().as_str() == request.query
            && self
                .launcher_results
                .resolve_result(binding.generation, binding.index, &request.query)
                .is_some_and(|row| {
                    if let Some(context) = &request.context {
                        context.current(self)
                            && row == context.receipt.result
                            && self.context_note_current(&context.receipt, &request.note.slug, cx)
                    } else {
                        row.action == request.action
                            && matches!(&row.origin, LauncherResultOrigin::NoteRemove { version, note }
                                if *version == request.version && Arc::ptr_eq(note, &request.note))
                    }
                })
            && self.note_remove_projection_is_current(binding)
            && !self.note_remove_target_is_draft_owned(&request.note, cx)
    }

    fn note_remove_search_focus_is_current(
        &self,
        request: &Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.note_remove_request_is_current(request, window, cx)
            && !window.has_active_dialog(cx)
            && request.focus.is_focused(window)
            && (request.browse.as_ref().is_some_and(|browse| browse.popout)
                || self.external_owner_is_current(Some(&request.focus), window, cx))
    }

    fn note_remove_completion_is_live(
        &self,
        request: &Request,
        lease: &AtomicBool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(browse) = &request.browse {
            return lease.load(Ordering::Acquire)
                && self.browse_remove_host_is_current(request, browse, window)
                && request.focus.is_focused(window);
        }
        lease.load(Ordering::Acquire)
            && self.note_remove.active
            && self.note_remove.serial == request.serial
            && (request.context.is_some() || current_route(
                    &request.query,
                    &request.action,
                    &request.note,
                    self.enabled_plugins.as_ref(),
                    self.enabled_capabilities.as_ref(),
                ))
            && !self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "notes")
            && !self.note_remove_target_is_draft_owned(&request.note, cx)
            && !self.restart_admission.is_fenced()
            && self.root_window.is_some_and(|host| host.window_id() == request.host)
            && window.window_handle().window_id() == request.host
            && window.is_window_active()
            && self.native_window == Some(request.native)
            && current_foreground_identity() == Some(request.native.identity)
            && json_utility::native_host_current(
                &self.root_visibility,
                request.revision,
                Some(request.native),
                false,
            )
            && self.query.read(cx).value().as_str() == request.query
            && request.focus.is_focused(window)
            && self.external_owner_is_current(Some(&request.focus), window, cx)
    }

    pub(super) fn start_note_remove(
        &mut self,
        generation: u64,
        index: usize,
        query: String,
        action: Action,
        version: u64,
        note: Arc<Note>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.notes_membership_enabled() || self.note_remove.active
            || self.external_launch.operation_pending()
            || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || self.note_remove_target_is_draft_owned(&note, cx)
        {
            return;
        }
        let effective_query = multi_launcher::common::query::split_action_filters(&query).0;
        if !current_provider(
            &query,
            &action,
            version,
            &note,
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        ) || !self
            .search_catalog
            .providers
            .note_remove_source(&effective_query, &action)
            .is_some_and(|(current_version, current_note)| {
                current_version == version && Arc::ptr_eq(&current_note, &note)
            })
            || self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "notes")
        {
            return;
        }
        let Some(native) = self
            .native_window
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return;
        };
        let Some(focus) = window.focused(cx) else {
            return;
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let serial = self.note_remove.serial.wrapping_add(1).max(1);
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let request = Request {
            serial,
            generation,
            index,
            query,
            effective_query,
            action,
            version,
            note,
            native,
            host: window.window_handle().window_id(),
            revision,
            focus: focus.clone(),
            require_confirm_destructive: self.require_confirm_destructive,
            browse: None,
            context: None,
        };
        self.prepare_remove(request, permit, window, cx);
    }

    pub(super) fn context_note_remove_choice(
        &self,
        item: &multi_launcher::universal_actions::UniversalAction,
        receipt: &ContextFavoriteReceipt,
        cx: &App,
    ) -> Option<context_authoring::Choice> {
        let slug = context_remove_slug(item, &receipt.result.action)?;
        let (_, note) = context_source_note(receipt)?;
        (self.notes_membership_enabled()
            && self.context_note_current(receipt, &slug, cx)
            && note.slug == slug
            && !self.note_remove_target_is_draft_owned(&note, cx))
            .then_some(context_authoring::Choice::RemoveNote)
    }

    pub(super) fn start_context_note_remove(
        &mut self,
        receipt: ContextFavoriteReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((version, note)) = context_source_note(&receipt) else { return; };
        if !self.context_favorite_is_live(&receipt, window, cx)
            || !self.notes_membership_enabled()
            || !self.context_note_current(&receipt, &note.slug, cx)
            || self.note_remove_target_is_draft_owned(&note, cx)
            || self.note_remove.active
            || self.external_launch.operation_pending()
            || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let (Some(native), Some(focus), Some(permit)) =
            (self.native_window, window.focused(cx), self.restart_admission.admit())
        else { return; };
        if receipt.native != Some(native)
            || checked_native_window(window) != Ok(Some(native))
            || current_foreground_identity() != Some(native.identity)
        {
            return;
        }
        let query = receipt.invocation.history_query.clone();
        let request = Request {
            serial: self.note_remove.serial.wrapping_add(1).max(1),
            generation: receipt.generation,
            index: receipt.row,
            effective_query: multi_launcher::common::query::split_action_filters(&query).0,
            query,
            action: note::note_remove_action(&note),
            version,
            note,
            native,
            host: window.window_handle().window_id(),
            revision: receipt.visibility_revision,
            focus,
            require_confirm_destructive: self.require_confirm_destructive,
            browse: None,
            context: Some(ContextSource { receipt, epoch: self.context_favorite_epoch.clone() }),
        };
        self.prepare_remove(request, permit, window, cx);
    }

    pub(super) fn start_browse_note_remove(
        &mut self,
        view: WeakEntity<quick_notes::QuickNotesView>,
        receipt: quick_notes::BrowseNoteReceipt,
        generation: Arc<AtomicU64>,
        expected_generation: u64,
        native: Option<NativeWindow>,
        popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.notes_search_enabled() || self.note_remove.active || self.external_launch.operation_pending()
            || window.has_active_dialog(cx)
            || !view.upgrade().is_some_and(|view| {
                view.read(cx).browse_removal_source_is_current(&receipt, window, cx)
            })
            || self.note_remove_target_is_draft_owned(&receipt.note, cx)
        {
            return;
        }
        let (Some(native), Some(focus), Some(permit)) =
            (native, window.focused(cx), self.restart_admission.admit())
        else {
            return;
        };
        let request = Request {
            serial: self.note_remove.serial.wrapping_add(1).max(1),
            generation: 0,
            index: 0,
            query: String::new(),
            effective_query: String::new(),
            action: note::note_remove_action(&receipt.note),
            version: receipt.version,
            note: Arc::new(receipt.note.clone()),
            native,
            host: window.window_handle().window_id(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            focus,
            require_confirm_destructive: self.require_confirm_destructive,
            browse: Some(BrowseSource { view, receipt, generation, expected_generation, popout }),
            context: None,
        };
        self.prepare_remove(request, permit, window, cx);
    }

    fn prepare_remove(
        &mut self,
        request: Request,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let serial = request.serial;
        let focus = request.focus.clone();
        let lease = Arc::new(AtomicBool::new(true));
        let effect_gate = Arc::new(external_launch::EffectGate::default());
        self.note_remove.serial = serial;
        self.note_remove.active = true;
        self.note_remove.claimed = false;
        self.note_remove.target_slug = Some(request.note.slug.clone());
        self.note_remove.binding = request.browse.is_none().then(|| SearchBinding {
            serial,
            generation: request.generation,
            index: request.index,
            query: request.query.clone(),
            effective_query: request.effective_query.clone(),
            action: request.action.clone(),
            version: request.version,
            note: request.note.clone(),
            context: request.context.clone(),
        });
        self.note_remove.lease = Some(lease.clone());
        self.note_remove.effect_gate = Some(effect_gate.clone());
        self.note_remove.permit = None;
        let revoked = lease.clone();
        let revoke_gate = effect_gate.clone();
        self.note_remove.focus_guard = Some(cx.on_blur(&focus, window, move |_, _, _| {
            revoke_gate.revoke_pending();
            revoked.store(false, Ordering::Release);
        }));
        let inactive = lease.clone();
        let inactive_gate = effect_gate.clone();
        self.note_remove.activation_guard = Some(cx.observe_window_activation(
            window,
            move |_, window, _| {
                if !window.is_window_active() {
                    inactive_gate.revoke_pending();
                    inactive.store(false, Ordering::Release);
                }
            },
        ));
        if !self.note_remove_search_focus_is_current(&request, window, cx) {
            self.note_remove.finish(serial);
            return;
        }

        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let authority = WorkerAuthority::from(&request);
        let worker_action = request.action.clone();
        let worker_note = request.note.clone();
        let worker_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let prepared = note::prepare_checked_note_removal_if(
                &worker_action,
                &worker_note,
                authority.version,
                || {
                    worker_authority_current(
                        &authority,
                        &worker_lease,
                        &visibility,
                        &admission,
                    )
                },
            );
            (permit, prepared)
        });
        let host = window.window_handle();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (permit, prepared) = task.await;
            let _ = host.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| {
                    if !root.note_remove_search_focus_is_current(&request, window, cx)
                        || !lease.load(Ordering::Acquire)
                    {
                        root.note_remove.finish(serial);
                        return;
                    }
                    match prepared {
                        Ok(checked) => {
                            root.note_remove.permit = Some(permit);
                            if request.require_confirm_destructive {
                                root.show_note_remove_review(
                                    request,
                                    checked,
                                    lease,
                                    window,
                                    cx,
                                );
                            } else if root.note_remove.claim(serial) {
                                root.begin_note_remove_effect(
                                    request,
                                    checked,
                                    lease,
                                    window,
                                    cx,
                                );
                            } else {
                                root.note_remove.finish(serial);
                            }
                        }
                        Err(error) => {
                            root.note_remove.finish(serial);
                            root.launcher_search_error = Some(format!(
                                "Could not prepare note removal: {error:#}"
                            ));
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn show_note_remove_review(
        &mut self,
        request: Request,
        checked: CheckedNoteRemovalRow,
        lease: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cancel_focus = cx.focus_handle();
        let owner = cx.focus_handle();
        let root = cx.entity().downgrade();
        let first = Cell::new(true);
        let checked = Arc::new(Mutex::new(Some(checked)));
        self.note_remove.focus_guard = None;
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                cancel_focus.focus(window, cx);
            }
            let valid = root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.note_remove_request_is_current(&request, window, cx)
                    && lease.load(Ordering::Acquire)
            });
            let cancel = root.clone();
            let accept = root.clone();
            let keys = root.clone();
            let escape = root.clone();
            let request_for_accept = request.clone();
            let checked_for_cancel = checked.clone();
            let checked_for_accept = checked.clone();
            let lease_for_accept = lease.clone();
            let serial = request.serial;
            let cancel_focus = cancel_focus.clone();
            let owner = owner.clone();
            let key_owner = owner.clone();
            dialog
                .title("Remove note?")
                .keyboard(false)
                .close_button(false)
                .overlay_closable(false)
                .child(
                    div()
                        .track_focus(&owner)
                        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers != Modifiers::default()
                                || !key_owner.contains_focused(window, cx)
                            {
                                return;
                            }
                            let escape_key = event.keystroke.key == "escape";
                            if !escape_key
                                && !(event.is_held
                                    && matches!(event.keystroke.key.as_str(), "enter" | "space"))
                            {
                                return;
                            }
                            let _ = keys.update(cx, |root, cx| {
                                if root.note_remove.active
                                    && root.note_remove.serial == serial
                                {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    if escape_key && !event.is_held {
                                        root.note_remove.cancel(serial);
                                        root.pane_escape_latched = true;
                                        window.close_dialog(cx);
                                        cx.notify();
                                    }
                                }
                            });
                        })
                        .capture_action(
                            move |_: &gpui_kit::base::input::Escape, window, cx| {
                                let _ = escape.update(cx, |root, cx| {
                                    if root.note_remove.active
                                        && root.note_remove.serial == serial
                                    {
                                        root.note_remove.cancel(serial);
                                        root.pane_escape_latched = true;
                                        window.close_dialog(cx);
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                });
                            },
                        )
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(Label::new(if valid {
                            format!(
                                "Remove {} from Notes?",
                                request.note.alias.as_ref().unwrap_or(&request.note.title)
                            )
                        } else {
                            "This Remove selection changed. Cancel and select the note again."
                                .to_owned()
                        }))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("note-remove-cancel")
                                        .label("Cancel")
                                        .track_focus(&cancel_focus)
                                        .on_click(move |_, window, cx| {
                                            let _ = cancel.update(cx, |root, cx| {
                                                if root.note_remove.active
                                                    && root.note_remove.serial == serial
                                                {
                                                    root.note_remove.cancel(serial);
                                                    if let Ok(mut checked) = checked_for_cancel.lock() {
                                                        checked.take();
                                                    }
                                                    window.close_dialog(cx);
                                                    cx.notify();
                                                }
                                            });
                                        }),
                                )
                                .child(
                                    Button::new("note-remove-confirm")
                                        .label("Remove")
                                        .disabled(!valid)
                                        .on_click(move |_, window, cx| {
                                            let _ = accept.update(cx, |root, cx| {
                                                if !owner.contains_focused(window, cx)
                                                    || context_stack_has_primary(
                                                        &window.context_stack(),
                                                        "PopupMenu",
                                                    )
                                                    || context_stack_has_primary(
                                                        &window.context_stack(),
                                                        "AlertDialog",
                                                    )
                                                    || !lease_for_accept.load(Ordering::Acquire)
                                                    || !root.note_remove_request_is_current(
                                                        &request_for_accept,
                                                        window,
                                                        cx,
                                                    )
                                                    || !root.note_remove.claim(serial)
                                                {
                                                    return;
                                                }
                                                let Some(checked) = checked_for_accept
                                                    .lock()
                                                    .ok()
                                                    .and_then(|mut checked| checked.take())
                                                else {
                                                    root.note_remove.finish(serial);
                                                    return;
                                                };
                                                window.close_dialog(cx);
                                                let weak = cx.entity().downgrade();
                                                let request = request_for_accept.clone();
                                                let lease = lease_for_accept.clone();
                                                window.defer(cx, move |window, cx| {
                                                    let _ = weak.update(cx, |root, cx| {
                                                        root.begin_note_remove_effect(
                                                            request,
                                                            checked,
                                                            lease,
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                });
                                            });
                                        }),
                                ),
                        ),
                )
        });
    }

    fn begin_note_remove_effect(
        &mut self,
        request: Request,
        checked: CheckedNoteRemovalRow,
        lease: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.note_remove.claimed
            || !self.note_remove_search_focus_is_current(&request, window, cx)
            || !lease.load(Ordering::Acquire)
        {
            self.note_remove.finish(request.serial);
            return;
        }
        let Some(permit) = self.note_remove.permit.take() else {
            self.note_remove.finish(request.serial);
            return;
        };
        let Some(effect_gate) = self.note_remove.effect_gate.clone() else {
            self.note_remove.finish(request.serial);
            return;
        };
        if self.note_remove.focus_guard.is_none() {
            let revoked = lease.clone();
            let revoke_gate = effect_gate.clone();
            self.note_remove.focus_guard = Some(cx.on_blur(
                &request.focus,
                window,
                move |_, _, _| {
                    revoke_gate.revoke_pending();
                    revoked.store(false, Ordering::Release);
                },
            ));
        }
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let notes_wake = self.search_catalog.providers.notes_wake.clone();
        let authority = WorkerAuthority::from(&request);
        let worker_lease = lease.clone();
        let reservation_registry = self.note_editors.save_reservation_registry();
        let reserved_slug = request.note.slug.clone();
        let reserved_path = request.note.path.clone();
        let task = cx.background_executor().spawn(async move {
            let is_current = || {
                worker_authority_current(
                    &authority,
                    &worker_lease,
                    &visibility,
                    &admission,
                ) && !super::note_editor::reservation_blocks_note(
                    &reservation_registry,
                    &reserved_slug,
                    &reserved_path,
                )
            };
            let before_effect = || {
                effect_gate.claim(|| {
                    worker_authority_current(
                        &authority,
                        &worker_lease,
                        &visibility,
                        &admission,
                    ) && !super::note_editor::reservation_blocks_note(
                        &reservation_registry,
                        &reserved_slug,
                        &reserved_path,
                    )
                })
            };
            let outcome = note::remove_checked_note_with_effect(
                checked,
                is_current,
                before_effect,
            );
            match &outcome {
                Ok(CheckedNoteRemovalOutcome::Removed(removed))
                | Ok(CheckedNoteRemovalOutcome::CommittedButCachePublicationFailed {
                    removed,
                    ..
                })
                | Ok(CheckedNoteRemovalOutcome::CommittedButNameReappeared {
                    removed,
                    ..
                }) => {
                    notes_wake.notify();
                    multi_launcher::toast_log::append_toast_log(
                        &note_removal_success_message(removed),
                    );
                }
                Ok(CheckedNoteRemovalOutcome::EffectUncertain { .. }) => {
                    notes_wake.notify();
                }
                Err(_) => {}
            }
            (permit, outcome)
        });
        let host = window.window_handle();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (_permit, outcome) = task.await;
            let _ = host.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| {
                    if !root.note_remove.active || root.note_remove.serial != request.serial {
                        return;
                    }
                    let live = root.note_remove_completion_is_live(
                        &request,
                        &lease,
                        window,
                        cx,
                    );
                    root.note_remove.finish(request.serial);
                    if !live {
                        return;
                    }
                    let success_message = match &outcome {
                        Ok(CheckedNoteRemovalOutcome::Removed(removed))
                        | Ok(CheckedNoteRemovalOutcome::CommittedButCachePublicationFailed {
                            removed,
                            ..
                        })
                        | Ok(CheckedNoteRemovalOutcome::CommittedButNameReappeared {
                            removed,
                            ..
                        }) => Some(note_removal_success_message(removed)),
                        _ => None,
                    };
                    if let Some(message) = success_message
                        .filter(|_| root.external_launch_preferences.enable_toasts)
                    {
                        root.note_removal_notification(
                            request.serial,
                            message,
                            root.external_launch_preferences.toast_duration,
                            window,
                            cx,
                        );
                    }
                    match outcome {
                        Ok(CheckedNoteRemovalOutcome::Removed(_)) => {
                            root.finish_note_removal_success(&request, window, cx);
                        }
                        Ok(CheckedNoteRemovalOutcome::CommittedButCachePublicationFailed {
                            removed,
                            cache_error,
                        }) => {
                            root.launcher_search_error = Some(format!(
                                "Removed '{}', but Notes could not refresh its cache: {cache_error:#}. Inspect Notes before trying again.",
                                removed.title
                            ));
                            cx.notify();
                        }
                        Ok(CheckedNoteRemovalOutcome::CommittedButNameReappeared {
                            removed,
                            current,
                        }) => {
                            root.finish_note_removal_success(&request, window, cx);
                            root.launcher_search_error = Some(format!(
                                "Removed '{}', but another note now uses the same slug as '{}'. Review Notes before removing it again.",
                                removed.title, current.title
                            ));
                            cx.notify();
                        }
                        Ok(CheckedNoteRemovalOutcome::EffectUncertain { note, error }) => {
                            root.launcher_search_error = Some(format!(
                                "The removal effect for '{}' is uncertain: {error:#}. Inspect Notes before trying again.",
                                note.title
                            ));
                            cx.notify();
                        }
                        Err(error) => {
                            root.launcher_search_error = Some(format!(
                                "Could not remove note: {error:#}"
                            ));
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn finish_note_removal_success(
        &mut self,
        request: &Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.launcher_search_error = None;
        if let Some(view) = self.quick_notes_view.clone() {
            view.update(cx, |view, cx| view.refresh(cx));
        }
        if request.browse.is_some() {
            cx.notify();
            return;
        }
        self.refresh_launcher_results_with_viewport(request.query.clone(), false, cx);
        if self.query.read(cx).value().as_str() != request.query
            || self.native_window != Some(request.native)
            || current_foreground_identity() != Some(request.native.identity)
            || !json_utility::native_host_current(
                &self.root_visibility,
                request.revision,
                Some(request.native),
                false,
            )
            || window.has_active_dialog(cx)
            || !window.is_window_active()
        {
            cx.notify();
            return;
        }
        self.open_quick_notes(window, cx);
        if self.query.read(cx).value().as_str() == request.query
            && self.native_window == Some(request.native)
            && current_foreground_identity() == Some(request.native.identity)
            && json_utility::native_host_current(
                &self.root_visibility,
                request.revision,
                Some(request.native),
                false,
            )
        {
            self.query.focus_handle(cx).focus(window, cx);
            self.root_scroll.scroll_to_top_of_item(ROOT_SCROLL_SEARCH_ITEM);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ContextSource, Owner, context_remove_slug, context_source_note, current_provider,
        external_launch, note, target_owned_by_draft,
    };
    use super::super::{
        ActivationSource, ActionSurface, ContextFavoriteReceipt, LauncherResultOrigin,
        LauncherSearchResults, UniversalActionInvocationContext, WindowId,
    };
    use multi_launcher::{actions::Action, plugins::note::Note};
    use multi_launcher::universal_actions::{
        ActionAvailability, ActionPresentationOverride, ActionResolutionContext, ActionSafety,
        ActionTarget, ActionTargetResolver, ActionTargetResolverContext, UniversalActionRegistry,
        action_ids,
    };
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering}};

    fn note(slug: &str) -> Note {
        Note {
            title: "Alpha".into(),
            path: "alpha.md".into(),
            content: "# Alpha".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: slug.into(),
            alias: Some("Plan".into()),
            aliases: vec!["Plan".into()],
            entity_refs: Vec::new(),
        }
    }

    fn action(note: &Note) -> Action {
        note::note_remove_action(note)
    }

    #[::core::prelude::v1::test]
    fn context_remove_requires_the_visible_destructive_action_for_the_exact_row() {
        let row = Action {
            label: "Alpha".into(), desc: "Note".into(),
            action: "note:open:alpha".into(), args: None,
        };
        let aliases = HashMap::new();
        let resolver = ActionTargetResolverContext::new(&aliases, &aliases, &[]);
        let resolved = ActionTargetResolver.resolve(&row, &resolver);
        let context = ActionResolutionContext::new(ActionSurface::ContextMenu, "note");
        let items = UniversalActionRegistry.resolve(&resolved, &context);
        let item = items.iter().find(|item| item.id == action_ids::NOTE_REMOVE).unwrap();
        assert_eq!(context_remove_slug(item, &row).as_deref(), Some("alpha"));
        for other in items.iter().filter(|other| other.id != action_ids::NOTE_REMOVE) {
            assert!(context_remove_slug(other, &row).is_none());
        }
        let mut changed = row.clone();
        changed.action = "note:open:beta".into();
        assert!(context_remove_slug(item, &changed).is_none());
        let mut forged = item.clone();
        forged.target = ActionTarget::Note { slug: "beta".into() };
        assert!(context_remove_slug(&forged, &row).is_none());
        forged = item.clone();
        forged.safety = ActionSafety::Normal;
        assert!(context_remove_slug(&forged, &row).is_none());
        forged = item.clone();
        forged.availability = ActionAvailability::Disabled { reason: "Unavailable".into() };
        assert!(context_remove_slug(&forged, &row).is_none());
        forged = item.clone();
        forged.presentation.surface_overrides.insert(ActionSurface::ContextMenu,
            ActionPresentationOverride { visible: Some(false), ..Default::default() });
        assert!(context_remove_slug(&forged, &row).is_none());
    }

    #[::core::prelude::v1::test]
    fn context_remove_binds_clicked_row_and_retires_on_refresh_or_menu_change() {
        let first = Action { label: "First".into(), desc: "Note".into(),
            action: "note:open:first".into(), args: None };
        let clicked = Action { label: "Clicked".into(), desc: "Note".into(),
            action: "note:open:alpha".into(), args: None };
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("note".into(), vec![first, clicked], Default::default(), 5);
        results.selected = Some(0);
        let target = Arc::new(note("alpha"));
        let version = note::note_version();
        results.actions[1].origin = LauncherResultOrigin::Note { version, note: target.clone() };
        let receipt = ContextFavoriteReceipt {
            serial: 7, generation: results.generation, row: 1,
            invocation: UniversalActionInvocationContext { history_query: "note".into(),
                ..UniversalActionInvocationContext::legacy(ActionSurface::ContextMenu, ActivationSource::Click) },
            result: results.actions[1].clone(), host: WindowId::from(1), native: None,
            visibility_revision: 3, previous_focus: None, initiating_focus: None, timer_watch: None,
        };
        let epoch = Arc::new(AtomicU64::new(7));
        let source = ContextSource { receipt, epoch: epoch.clone() };
        assert!(source.current_in(&results, 3));
        let (_, bound) = context_source_note(&source.receipt).unwrap();
        assert!(Arc::ptr_eq(&bound, &target));
        assert!(!source.current_in(&results, 4));
        epoch.store(8, Ordering::Release);
        assert!(!source.current_in(&results, 3));
        epoch.store(7, Ordering::Release);
        let rows = results.actions.clone();
        results.replace("note".into(), rows, Default::default(), 5);
        assert!(!source.current_in(&results, 3));
    }

    #[test]
    fn exact_remove_provider_rejects_disabled_stale_and_forged_rows() {
        let note = note("alpha");
        let action = action(&note);
        let version = note::note_version();
        assert!(current_provider("note rm Plan", &action, version, &note, None, None));
        assert!(!current_provider(
            "note rm Plan",
            &action,
            version,
            &note,
            Some(&HashSet::new()),
            None,
        ));
        assert!(!current_provider(
            "note rm Plan",
            &action,
            version,
            &note,
            None,
            Some(&HashMap::from([("notes".into(), Vec::new())])),
        ));
        assert!(!current_provider("kind:omni o note rm Plan", &action, version, &note, None, None));
        assert!(!current_provider("note open Plan", &action, version, &note, None, None));
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(!current_provider("note rm Plan", &forged, version, &note, None, None));
        let mut other = note.clone();
        other.slug = "other".into();
        assert!(!current_provider("note rm Plan", &action, version, &other, None, None));
        assert!(!current_provider(
            "note rm Plan",
            &action,
            version.wrapping_sub(1),
            &note,
            None,
            None,
        ));
    }

    #[test]
    fn draft_gate_blocks_only_the_exact_target() {
        assert!(target_owned_by_draft("alpha", &["alpha".to_owned()], None));
        assert!(target_owned_by_draft("alpha", &[], Some("alpha")));
        assert!(!target_owned_by_draft("alpha", &["beta".to_owned()], None));
        assert!(!target_owned_by_draft("alpha", &[], Some("beta")));
        assert!(!target_owned_by_draft("alpha", &[], None));
    }

    #[test]
    fn every_open_editor_blocks_removal_of_its_slug_or_new_draft_target() {
        let editors = vec!["first".to_owned(), "target-slug".to_owned(), "third".to_owned()];
        assert!(target_owned_by_draft("target-slug", &editors, None));
        assert!(target_owned_by_draft("first", &editors, None));
        assert!(!target_owned_by_draft("unrelated", &editors, None));
    }

    #[test]
    fn first_save_reservation_blocks_only_the_exact_remove_destination() {
        let mut target = note("renamed");
        target.path = "notes/renamed.md".into();
        let registry = super::super::note_editor::save_registry_with_reservation_for_test(
            super::super::floating_workspace::NoteEditorWindowId(8),
            super::super::note_editor::SaveReservation {
                attempt: 4,
                slug: target.slug.clone(),
                path: target.path.clone(),
            },
        );
        assert!(super::super::note_editor::reservation_blocks_note(
            &registry,
            &target.slug,
            &target.path,
        ));
        assert!(!super::super::note_editor::reservation_blocks_note(
            &registry,
            &target.slug,
            std::path::Path::new("other/alpha.md"),
        ));
    }

    #[test]
    fn confirmation_owner_claims_once_and_target_draft_revokes_the_lease() {
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(external_launch::EffectGate::default());
        let mut owner = Owner {
            serial: 7,
            active: true,
            claimed: false,
            target_slug: Some("alpha".into()),
            lease: Some(lease.clone()),
            effect_gate: Some(gate.clone()),
            ..Owner::default()
        };
        assert!(owner.claim(7));
        assert!(!owner.claim(7));
        owner.revoke_if_slug("beta");
        assert!(lease.load(Ordering::Acquire));
        owner.revoke_if_slug("alpha");
        assert!(!lease.load(Ordering::Acquire));
        assert!(!gate.claim(|| true));
    }

    #[test]
    fn query_change_revokes_pending_selection_and_result_rebind_preserves_exact_receipt() {
        let target = Arc::new(note("alpha"));
        let lease = Arc::new(AtomicBool::new(true));
        let mut owner = Owner {
            serial: 11,
            active: true,
            target_slug: Some("alpha".into()),
            binding: Some(super::SearchBinding {
                serial: 11,
                generation: 4,
                index: 2,
                query: "note rm Plan".into(),
                effective_query: "note rm Plan".into(),
                action: action(&target),
                version: note::note_version(),
                note: target,
                context: None,
            }),
            lease: Some(lease.clone()),
            effect_gate: Some(Arc::new(external_launch::EffectGate::default())),
            ..Owner::default()
        };
        owner.rebind_result(11, 9, 0);
        let binding = owner.binding.as_ref().unwrap();
        assert_eq!((binding.generation, binding.index), (9, 0));
        owner.revoke_if_query_changed("note rm Plan");
        assert!(lease.load(Ordering::Acquire));
        owner.revoke_if_query_changed("note rm Other");
        assert!(!lease.load(Ordering::Acquire));
        assert!(!owner.effect_gate.as_ref().unwrap().claim(|| true));
    }

    #[test]
    fn stale_result_after_effect_entry_keeps_settlement_lease() {
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(external_launch::EffectGate::default());
        let mut owner = Owner {
            active: true,
            lease: Some(lease.clone()),
            effect_gate: Some(gate.clone()),
            ..Owner::default()
        };
        assert!(gate.claim(|| true));
        owner.revoke_stale_result();
        assert!(lease.load(Ordering::Acquire));
    }

    #[test]
    fn stock_removal_success_feedback_uses_alias_and_word_count() {
        let note = note("alpha");
        assert_eq!(
            super::note_removal_success_message(&note),
            "Removed note Plan (2 words)",
        );
    }
}
