use super::*;
use multi_launcher::hotkey::launcher_invocation::{
    exclusive_owners,
    playback_shortcuts::{PlaybackShortcutBridge, PlaybackShortcutNotice, PreparationTransition, SavedStartClaim},
};
use multi_launcher::paste_sequence::explicit_playback::ExplicitRunReceipt;
use multi_launcher::paste_sequence::reference_preview::{
    ReferencePreview, SavedRunPresentation, prepare_bound_saved_sequence_snapshot, prepare_saved_sequence_snapshot,
};
use prompt_view::{PromptAction, PromptView, render_prompt};

#[derive(Clone)]
pub(super) struct Host {
    token: Arc<()>,
    pub(super) window: AnyWindowHandle,
    pub(super) native: NativeWindow,
    pub(super) keep: bool,
    pub(super) focus: FocusHandle,
    revision: u64,
    mount: Option<utility_mount::MountReceipt>,
    pub(super) cold: Option<ColdStart>,
    pub(super) prompted: bool,
}

impl Host {
    pub(super) fn token(&self) -> Arc<()> { self.token.clone() }
}

#[derive(Clone)]
pub(super) struct ColdStart {
    pub(super) claim: SavedStartClaim,
    pub(super) bridge: Arc<PlaybackShortcutBridge>,
    live: Arc<AtomicBool>,
    visibility: RootVisibility,
    revision: u64,
    saved_revision: Option<u64>,
    temporary_reveal: Arc<Mutex<Option<NativeWindow>>>,
}

impl ColdStart {
    pub(super) fn target(&self) -> NativeWindow {
        let focus = self.claim.focus();
        NativeWindow { identity: ForegroundIdentity { hwnd: focus.hwnd as usize, process_id: focus.process_id, thread_id: focus.thread_id } }
    }

    pub(super) fn current(&self, owner: &invocation::Owner, admission: &RestartAdmission) -> bool {
        #[cfg(windows)]
        if self.visibility.has_current_visibility_request() { return false; }
        self.live.load(Ordering::Acquire) && !admission.is_fenced() && exclusive_owners() == 0
            && self.visibility.active.load(Ordering::Acquire)
            && self.visibility.request_revision.load(Ordering::Acquire) == self.revision
            && owner.saved_start_current(self.claim, &self.bridge)
    }

    pub(super) fn snapshot_current(&self, root: &multi_launcher::platform::app_data::AppDataRoot) -> bool {
        SequenceStore::new(root.path().join(PASTE_SEQUENCES_FILE)).load().is_ok_and(|snapshot|
            self.saved_revision == Some(snapshot.revision())
                && snapshot.hotkey_bindings().iter().any(|binding| binding.id() == self.claim.id()
                    && multi_launcher::hotkey::parse_hotkey(binding.chord()) == Some(self.claim.hotkey())))
    }

    fn revoke(&self) {
        self.live.store(false, Ordering::Release);
    }

    fn show_hidden_root(&self, native: NativeWindow, temporary: bool) -> bool {
        #[cfg(windows)]
        {
            if native_window_is_visible(native) != Ok(false)
                || !claim_cold_root_visibility(&self.visibility, self.revision, false)
            {
                return false;
            }
            if temporary {
                *self.temporary_reveal.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(native);
            }
            if self.visibility.is_current(self.revision, true)
                && !self.visibility.has_current_visibility_request()
                && set_native_window_visible(native, true).is_ok()
            {
                return true;
            }
            if native_window_is_visible(native) != Ok(true) {
                self.temporary_reveal.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
                self.visibility.revert_if_current(self.revision, true);
            }
            false
        }
        #[cfg(not(windows))]
        { let _ = (native, temporary); false }
    }

    pub(super) fn restore_temporary_reveal(&self) {
        let native = self.temporary_reveal.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        #[cfg(windows)]
        if let Some(native) = native && native_window_is_valid(native)
            && claim_cold_root_visibility(&self.visibility, self.revision, true) {
            let hidden = self.visibility.is_current(self.revision, false)
                && !self.visibility.has_current_visibility_request()
                && set_native_window_visible(native, false).is_ok();
            if !hidden && native_window_is_visible(native) == Ok(true) {
                self.visibility.revert_if_current(self.revision, false);
            }
        }
        #[cfg(not(windows))]
        let _ = native;
    }

    fn schedule_temporary_reveal_cleanup(&self, cx: &mut Context<RootWindow>) {
        let cold = self.clone();
        cx.spawn(async move |_, _| cold.restore_temporary_reveal()).detach();
    }
}

#[cfg(windows)]
fn claim_cold_root_visibility(visibility: &RootVisibility, revision: u64, from: bool) -> bool {
    visibility.claim_without_visibility_request(|| {
        u64::from(visibility.is_current(revision, from)
            && visibility.visible.compare_exchange(from, !from, Ordering::AcqRel, Ordering::Acquire).is_ok())
    }) == Some(1)
}

#[cfg(all(test, windows))]
mod tests {
    use super::{RootVisibility, claim_cold_root_visibility};

    #[test]
    fn cold_prompt_visibility_restores_only_its_unsuperseded_hidden_edge() {
        let visibility = RootVisibility::new();
        let (tx, _rx) = std::sync::mpsc::channel();
        visibility.bind_request_sender(tx);
        assert!(visibility.activate());
        let (hidden, _) = visibility.set_visible(false);
        assert!(claim_cold_root_visibility(&visibility, hidden, false));
        assert!(visibility.is_current(hidden, true));
        assert!(claim_cold_root_visibility(&visibility, hidden, true));
        assert!(visibility.is_current(hidden, false));

        assert!(claim_cold_root_visibility(&visibility, hidden, false));
        let (newer, _) = visibility.set_visible(true);
        assert!(!claim_cold_root_visibility(&visibility, hidden, true));
        assert!(visibility.is_current(newer, true));
        assert!(visibility.request_external_hide(newer));
        assert!(!claim_cold_root_visibility(&visibility, newer, true));
        assert!(visibility.is_current(newer, true));
    }
}

#[path = "named_reveal.rs"]
mod named_reveal;

pub(in crate::gpui_frontend) struct NamedRun {
    reveal_live: Option<Arc<()>>,
    token: Arc<()>,
    presentation: Option<SavedRunPresentation>,
    preflight: Option<ReferencePreview>,
    prompt: Option<PromptView>,
    host: Option<Host>,
    keep: bool,
    running: bool,
    receipt: Option<ExplicitRunReceipt>,
    status: Option<&'static str>,
    cold: Option<ColdStart>,
}

impl Drop for NamedRun {
    fn drop(&mut self) {
        if let Some(cold) = &self.cold { cold.revoke(); }
    }
}

impl NamedRun {
    pub(super) fn blocks_membership_change(&self) -> bool {
        self.running || self.status.is_none()
    }

    pub(super) fn preparing_in_editor(&self) -> bool {
        self.keep && self.presentation.is_some() && !self.running && self.status.is_none()
    }

    pub(super) fn attribution(&self) -> Option<String> {
        let presentation = self.presentation.as_ref().filter(|_| self.keep)?;
        Some(match self.status {
            Some(status) => format!("Saved sequence: {} · {status}", presentation.name),
            None => format!("Saved sequence: {}", presentation.name),
        })
    }

    pub(super) fn revoke_cold(&self) {
        if let Some(cold) = &self.cold { cold.revoke(); }
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn handle_named_prompt_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> Option<bool> {
        let run = self.named_paste.as_ref()?;
        let host = run.host.as_ref().filter(|host| window.window_handle() == host.window)?;
        let prompt = run.prompt.as_ref()?;
        if !Arc::ptr_eq(&prompt.token, &host.token) || !window.is_window_active()
            || !self.named_host_current(host, cx)
            || !super::super::scoped_jump::host_matches(Some(host.native), true, true, true, receipt)
        {
            prompt.reset_jump();
            return Some(false);
        }
        Some(prompt.handle_jump(receipt, window, cx))
    }

    pub(in crate::gpui_frontend) fn activate_saved_hotkey(
        &mut self, notice: PlaybackShortcutNotice, bridge: Arc<PlaybackShortcutBridge>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_admit_saved_start() || window.has_active_dialog(cx) || exclusive_owners() != 0 {
            return false;
        }
        let Some(native) = self.native_window else { return false; };
        let Some(foreground) = current_foreground_identity() else { return false; };
        let focus = multi_launcher::paste_sequence::admission::PasteFocus {
            hwnd: foreground.hwnd as isize, process_id: foreground.process_id, thread_id: foreground.thread_id,
        };
        let Some(permit) = self.restart_admission.admit() else { return false; };
        let Some(claim) = bridge.claim_saved_start(notice, focus, std::process::id()) else { return false; };
        let token = Arc::new(());
        if !self.register_cold_preparation(token.clone(), window.window_handle(), native, focus) {
            self.sync_playback_shortcut_scope();
            return false;
        }
        let cold = ColdStart {
            claim, bridge, live: Arc::new(AtomicBool::new(true)), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), saved_revision: None,
            temporary_reveal: Arc::new(Mutex::new(None)),
        };
        self.named_paste = Some(NamedRun {
            reveal_live: None, token: token.clone(), presentation: None, preflight: None, prompt: None, host: None,
            keep: false, running: false, receipt: None, status: None, cold: Some(cold.clone()),
        });
        let profile = self.app_data_root.clone();
        let settings_path = self.settings_path.clone();
        let owner = self.invocation.clone();
        let admission = self.restart_admission.clone();
        cx.spawn_in(window, async move |root, cx| {
            let _permit = permit;
            let original = cold.target();
            let prepared = if cold.current(&owner, &admission) {
                // The capture runs in the accepting UI apartment without an App/window borrow.
                match multi_launcher::paste_sequence::capture_protected_saved_start_invocation(claim.focus()) {
                    Ok(invocation) => {
                        let context = invocation.clone();
                        cx.background_executor().spawn(async move {
                            let keep = multi_launcher::settings::Settings::load(&settings_path)
                                .map_err(|_| "Playback Settings could not be read.".to_owned())?
                                .paste_sequence.keep_dialog_visible_during_playback;
                            let snapshot = SequenceStore::new(profile.path().join(PASTE_SEQUENCES_FILE))
                                .load().map_err(|error| format!("Saved sequence could not be loaded: {error}"))?;
                            let prepared = prepare_bound_saved_sequence_snapshot(&profile, &snapshot, claim, context)
                                .map_err(|error| error.to_string())?;
                            Ok((invocation, keep, snapshot, prepared))
                        }).await
                    }
                    Err(error) => Err(error.to_string()),
                }
            } else { Err("Saved sequence shortcut ownership changed.".into()) };
            let staged = root.update_in(cx, |root, window, cx| {
                if root.preparation_cancelled(&token) { root.cancel_named_preparation(&token, window, cx); return None; }
                if !root.cold_preflight_current(&token, &cold) || current_foreground_identity() != Some(original.identity) {
                    root.discard_named_token(&token, cx);
                    return None;
                }
                let (invocation, keep, snapshot, prepared) = match prepared {
                    Ok(prepared) => prepared,
                    Err(error) => { root.refuse_named_token(&token, &error, cx); return None; }
                };
                let prompted = matches!(&prepared.preflight, ReferencePreview::Prompt(_));
                if window.has_active_dialog(cx) {
                    root.discard_named_token(&token, cx);
                    return None;
                }
                let revision = snapshot.revision();
                let mut host = (window.window_handle(), native, None);
                let mut popout = None;
                if keep {
                    let editor = root.paste_sequences.clone().filter(|editor| {
                        let editor = editor.read(cx);
                        editor.open || editor.suspended
                    });
                    let fresh = editor.is_none();
                    let editor = if let Some(editor) = editor {
                        if editor.read(cx).busy() || editor.read(cx).rehosting || editor.read(cx).draft_blocked() {
                            root.refuse_named_token(&token, WAIT, cx);
                            return None;
                        }
                        editor
                    } else {
                        let weak = cx.weak_entity();
                        let jump_controller = root.search_jump_mode.fresh();
                        let editor = cx.new(|cx| {
                            let mut editor = PasteSequencesView::new(weak, admission.clone(), Some(native), Some(invocation), Ok(snapshot), jump_controller, window, cx);
                            editor.select(claim.id(), revision, window, cx);
                            editor
                        });
                        root.paste_sequences = Some(editor.clone());
                        editor
                    };
                    let current = editor.read(cx);
                    let Some(editor_native) = current.native.filter(|native| native_window_is_valid(*native)) else {
                        root.refuse_named_token(&token, WAIT, cx);
                        return None;
                    };
                    let mount = current.receipt();
                    if fresh && UtilityToolKey::parse(TOOL).ok().is_some_and(|key| root.utility_presentations.preference(key)
                        == Some(multi_launcher::settings::RememberedPresentation::Popout)) {
                        popout = Some((editor.clone(), mount));
                    } else {
                        host = (current.host, editor_native, Some(mount));
                    }
                    editor.update(cx, |editor, cx| { editor.open = true; editor.suspended = false; cx.notify(); });
                    root.sync_paste_sequences_workspace_mount(cx);
                }
                let run = root.named_paste.as_mut()?;
                run.keep = keep;
                run.presentation = Some(prepared.presentation);
                run.preflight = Some(prepared.preflight);
                run.cold.as_mut()?.saved_revision = Some(revision);
                Some((host, prompted, keep, popout))
            }).ok().flatten();
            let Some(((host, host_native, mount), prompted, keep, popout)) = staged else { return; };
            let current = |foreground| cold.current(&owner, &admission)
                && native_window_is_valid(host_native)
                && mount.as_ref().is_none_or(utility_mount::MountReceipt::is_current)
                && current_foreground_identity() == Some(foreground);
            let allowed = root.update_in(cx, |root, window, cx| {
                root.cold_preflight_current(&token, &cold)
                    && !root.cancel_named_preparation_if_accepted(&token, window, cx)
            }).unwrap_or(false) && host.update(cx, |_, window, app| !window.has_active_dialog(app)).unwrap_or(false);
            let should_show = prompted || (keep && popout.is_none());
            let was_visible = should_show.then(|| native_window_is_visible(host_native).ok()).flatten();
            let shown = allowed && current(original.identity) && (!should_show
                || was_visible == Some(true)
                || (was_visible == Some(false) && if host_native == native {
                    cold.show_hidden_root(native, prompted && (!keep || popout.is_some()))
                } else { set_native_window_visible(host_native, true).is_ok() }));
            let presented = shown && current(original.identity)
                && (!prompted || (activate_native_window(host_native).is_ok() && current(host_native.identity)));
            let mut delivered = false;
            if presented {
                let _ = host.update(cx, |_, window, app| {
                    let _ = root.update(app, |root, cx| {
                        if !root.cold_preflight_current(&token, &cold) { return; }
                        root.present_named_paste(&token, host_native, mount, window, cx);
                        if let Some((editor, mount)) = popout
                            && root.named_paste.as_ref().is_some_and(|run| Arc::ptr_eq(&run.token, &token)
                                && run.status.is_none() && run.host.is_some())
                        {
                            let window = window.window_handle().window_id();
                            let owner = cx.weak_entity();
                            let token = token.clone();
                            cx.defer(move |app| {
                                let current = owner.upgrade().is_some_and(|owner| {
                                    let root = owner.read(app);
                                    root.named_paste.as_ref().is_some_and(|run| Arc::ptr_eq(&run.token, &token)
                                        && run.status.is_none() && run.cold.as_ref().is_some_and(|cold|
                                            cold.current(&root.invocation, &root.restart_admission)))
                                });
                                if current {
                                    editor.update(app, |editor, cx| {
                                        if editor.mounted(window, false) && editor.mount.matches(&mount) {
                                            editor.request_rehost_with_activation(true, false, cx);
                                        }
                                    });
                                }
                            });
                        }
                        delivered = true;
                    });
                });
            }
            if !delivered {
                let _ = root.update_in(cx, |root, window, cx| {
                    if !root.cancel_named_preparation_if_accepted(&token, window, cx) {
                        root.discard_named_token(&token, cx);
                    }
                });
                cold.restore_temporary_reveal();
            }
        }).detach();
        true
    }

    fn cold_preflight_current(&self, token: &Arc<()>, cold: &ColdStart) -> bool {
        self.playback_shortcut_owner_current()
            && self.named_paste.as_ref().is_some_and(|run| Arc::ptr_eq(&run.token, token)
                && run.status.is_none() && !run.running)
            && cold.current(&self.invocation, &self.restart_admission)
    }

    fn cancel_named_preparation_if_accepted(&mut self, token: &Arc<()>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.preparation_cancelled(token) && self.cancel_named_preparation(token, window, cx)
    }

    pub(in crate::gpui_frontend) fn dismiss_revoked_cold_preparation(&self, cx: &mut Context<Self>) {
        let Some(run) = self.named_paste.as_ref().filter(|run| run.status.is_none() && !run.running) else { return; };
        let (Some(cold), Some(host), Some(prompt)) = (&run.cold, &run.host, &run.prompt) else { return; };
        if cold.current(&self.invocation, &self.restart_admission) { return; }
        let host = host.clone();
        let stage = prompt.stage.clone();
        cx.spawn(async move |root, cx| {
            if host.window.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    root.named_prompt_action(&host, &stage, PromptAction::Cancel, window, cx);
                });
            }).is_err() && let Some(cold) = &host.cold {
                cold.restore_temporary_reveal();
            }
        }).detach();
    }

    pub(in crate::gpui_frontend) fn activate_named_paste(
        &mut self, id: SequenceId, action: Action, source: ActivationSource, query: String,
        generation: u64, epoch: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.playback_shortcut_owner_current() || !self.can_start_named_paste() || self.named_preparation_active() {
            self.launcher_search_error = Some("Finish the current Paste Sequences run first.".into());
            cx.notify();
            return;
        }
        let Some(native) = self.native_window else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let token = Arc::new(());
        if !self.register_named_preparation(token.clone(), window.window_handle(), native) {
            self.launcher_search_error = Some("Finish the current Paste Sequences preparation first.".into());
            cx.notify();
            return;
        }
        self.named_paste = Some(NamedRun {
            reveal_live: None, token: token.clone(), presentation: None, preflight: None, prompt: None, host: None,
            keep: false, running: false, receipt: None, status: None, cold: None,
        });
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let origin = visibility.snippet_origin.lock().ok().and_then(|value| value.as_ref()
            .filter(|(issued, _)| *issued == revision).map(|(_, origin)| origin.clone()));
        let profile = self.app_data_root.clone();
        let settings_path = self.settings_path.clone();
        cx.spawn_in(window, async move |root, cx| {
            let _permit = permit;
            let current = |root: &RootWindow, window: &mut Window, cx: &mut App| {
                !window.has_active_dialog(cx)
                    && root.playback_shortcut_owner_current()
                    && root.named_paste.as_ref().is_some_and(|run| Arc::ptr_eq(&run.token, &token) && run.status.is_none())
                    && !root.restart_admission.is_fenced()
                    && root.search_command_epoch == epoch && root.launcher_results.generation == generation
                    && root.query.read(cx).value().as_str() == query && root.native_window == Some(native)
                    && window.is_window_active()
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
                    && current_foreground_identity() == Some(native.identity)
                    && !root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == PROVIDER)
                    && root.search_catalog.providers.paste_sequence_row_current(&query, &action,
                        root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
            };
            if !root.update_in(cx, |root, window, cx| current(root, window, cx)).unwrap_or(false) {
                let _ = root.update(cx, |root, cx| root.discard_named_token(&token, cx));
                return;
            }
            // Capture protected invocation in the accepting UI apartment, outside App/window leases.
            let invocation = match multi_launcher::paste_sequence::capture_protected_sequence_invocation(source, true, origin) {
                Ok(invocation) => invocation,
                Err(error) => {
                    let _ = root.update_in(cx, |root, window, cx| {
                        if root.preparation_cancelled(&token) { root.cancel_named_preparation(&token, window, cx); }
                        else if current(root, window, cx) { root.refuse_named_token(&token, &error, cx); }
                        else { root.discard_named_token(&token, cx); }
                    });
                    return;
                }
            };
            let context = invocation.clone();
            let prepared = cx.background_executor().spawn(async move {
                let keep = multi_launcher::settings::Settings::load(&settings_path)
                    .map_err(|_| "Playback Settings could not be read.".to_owned())?
                    .paste_sequence.keep_dialog_visible_during_playback;
                let snapshot = SequenceStore::new(profile.path().join(PASTE_SEQUENCES_FILE))
                    .load().map_err(|error| format!("Saved sequence could not be loaded: {error}"))?;
                let prepared = prepare_saved_sequence_snapshot(&profile, &snapshot, id, context)
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>((keep, snapshot, prepared))
            }).await;
            let _ = root.update_in(cx, |root, window, cx| {
                if root.preparation_cancelled(&token) { root.cancel_named_preparation(&token, window, cx); return; }
                if !current(root, window, cx) { root.discard_named_token(&token, cx); return; }
                let (keep, snapshot, prepared) = match prepared {
                    Ok(prepared) => prepared,
                    Err(error) => { root.refuse_named_token(&token, &error, cx); return; }
                };
                let Some(run) = &mut root.named_paste else { return; };
                run.keep = keep;
                run.presentation = Some(prepared.presentation);
                run.preflight = Some(prepared.preflight);

                let mut host_mount = None;
                if keep {
                    if root.paste_sequences.as_ref().is_some_and(|editor| {
                        let editor = editor.read(cx);
                        editor.busy() || editor.rehosting
                    }) {
                        root.refuse_named_token(&token, WAIT, cx);
                        return;
                    }
                    if let Some(editor) = root.paste_sequences.clone().filter(|editor| {
                        let editor = editor.read(cx);
                        editor.open || editor.suspended
                    }) {
                        if editor.read(cx).busy() || editor.read(cx).rehosting || editor.read(cx).draft_blocked() {
                            root.refuse_named_token(&token, WAIT, cx);
                            return;
                        }
                        if root.paste_sequences_popup.is_some() {
                            if !root.reveal_named_editor(token.clone(), window, cx) {
                                root.refuse_named_token(&token, "The saved sequence editor could not take focus.", cx);
                            }
                            return;
                        }
                        editor.update(cx, |editor, cx| { editor.open = true; editor.suspended = false; cx.notify(); });
                        root.raise_paste_sequences_workspace(window, cx);
                        host_mount = Some(editor.read(cx).receipt());
                    } else {
                        let saved_revision = snapshot.revision();
                        let weak = cx.weak_entity();
                        let admission = root.restart_admission.clone();
                        let jump_controller = root.search_jump_mode.fresh();
                        let editor = cx.new(|cx| {
                            let mut editor = PasteSequencesView::new(weak, admission, Some(native), Some(invocation), Ok(snapshot), jump_controller, window, cx);
                            editor.select(id, saved_revision, window, cx);
                            editor
                        });
                        root.paste_sequences = Some(editor.clone());
                        root.raise_paste_sequences_workspace(window, cx);
                        if UtilityToolKey::parse(TOOL).ok().is_some_and(|key| root.utility_presentations.preference(key)
                            == Some(multi_launcher::settings::RememberedPresentation::Popout)) {
                            let mount = editor.read(cx).receipt();
                            let host = window.window_handle().window_id();
                            cx.defer(move |app| editor.update(app, |editor, cx| {
                                if editor.mounted(host, false) && editor.mount.matches(&mount) {
                                    editor.request_rehost_with_activation(true, false, cx);
                                }
                            }));
                        } else {
                            host_mount = Some(editor.read(cx).receipt());
                        }
                    }
                }
                root.present_named_paste(&token, native, host_mount, window, cx);
            });
        }).detach();
    }

    pub(super) fn named_preparation_active(&self) -> bool {
        self.named_paste.as_ref().is_some_and(|run| !run.running && run.status.is_none()
            && run.host.as_ref().is_none_or(|host| native_window_is_valid(host.native)
                && host.mount.as_ref().is_none_or(utility_mount::MountReceipt::is_current)))
    }

    pub(super) fn named_work_current(&self, host: &Host, cx: &App) -> bool {
        self.named_host_current(host, cx)
            && host.cold.as_ref().is_none_or(|cold| cold.current(&self.invocation, &self.restart_admission))
            && self.named_paste.as_ref().is_some_and(|run| run.status.is_none())
            && self.root_visibility.request_revision.load(Ordering::Acquire) == host.revision
            && self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains(PROVIDER))
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), PROVIDER)
            && !self.plugin_membership_uncertain
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == PROVIDER)
    }

    pub(super) fn named_host_current(&self, host: &Host, cx: &App) -> bool {
        !self.restart_admission.is_fenced() && native_window_is_valid(host.native)
            && self.named_paste.as_ref().and_then(|run| run.host.as_ref()).is_some_and(|current|
                Arc::ptr_eq(&current.token, &host.token) && current.window == host.window && current.native == host.native)
            && host.mount.as_ref().map_or_else(|| self.native_window == Some(host.native), |mount| {
                self.paste_sequences.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    view.mounted(host.window.window_id(), view.popout) && view.mount.matches(mount)
                        && mount.is_current() && view.native == Some(host.native) && !view.rehosting
                })
            })
    }

    pub(super) fn named_hide_current(&self, token: &Arc<()>, source: NativeWindow, cx: &App) -> bool {
        self.named_paste.as_ref().and_then(|run| run.host.as_ref()).is_some_and(|host| {
            Arc::ptr_eq(&host.token, token) && !host.keep && host.mount.is_none()
                && host.native == source && self.named_host_current(host, cx)
        })
    }

    fn discard_named_token(&mut self, token: &Arc<()>, cx: &mut Context<Self>) -> bool {
        if self.finish_preparation(token) == PreparationTransition::Cancelled {
            self.mark_named_preparation_cancelled(token, cx);
            return false;
        }
        if self.named_paste.as_ref().is_some_and(|run| Arc::ptr_eq(&run.token, token) && run.status != Some("Cancelled")) {
            if let Some(cold) = self.named_paste.as_ref().and_then(|run| run.cold.as_ref()) {
                cold.schedule_temporary_reveal_cleanup(cx);
            }
            if let Some(prompt) = self.named_paste.as_mut().and_then(|run| run.prompt.take()) {
                self.search_jump_mode = prompt.take_jump();
            }
            self.named_paste = None;
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn refuse_named_token(&mut self, token: &Arc<()>, error: &str, cx: &mut Context<Self>) {
        if self.discard_named_token(token, cx) {
            self.launcher_search_error = Some(error.to_owned());
            cx.notify();
        }
    }

    pub(super) fn named_start_refused(&mut self, host: &Host, error: &'static str, cx: &mut Context<Self>) {
        let outcome = self.finish_preparation(&host.token);
        if error == "Cancelled" || outcome == PreparationTransition::Cancelled {
            self.mark_named_preparation_cancelled(&host.token, cx);
            return;
        }
        let Some(run) = self.named_paste.as_mut().filter(|run| Arc::ptr_eq(&run.token, &host.token)) else { return; };
        if run.status == Some("Cancelled") { return; }
        run.revoke_cold();
        if let Some(cold) = &run.cold { cold.schedule_temporary_reveal_cleanup(cx); }
        run.status = Some(error);
        if !run.keep { self.launcher_search_error = Some(error.into()); }
        cx.notify();
    }

    pub(super) fn accept_named_playback(&mut self, host: &Host, receipt: &ExplicitRunReceipt) {
        if let Some(run) = self.named_paste.as_mut().filter(|run| Arc::ptr_eq(&run.token, &host.token)) {
            run.receipt = Some(receipt.clone());
        }
    }

    pub(super) fn publish_named_runtime_error(&mut self, receipt: &ExplicitRunReceipt, error: &'static str, cx: &mut Context<Self>) {
        let Some(run) = self.named_paste.as_mut().filter(|run| run.receipt.as_ref() == Some(receipt)) else { return; };
        if !run.keep {
            self.launcher_search_error = Some(error.into());
            cx.notify();
        }
    }

    pub(super) fn present_named_paste(
        &mut self, token: &Arc<()>, native: NativeWindow, mount: Option<utility_mount::MountReceipt>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(run) = self.named_paste.as_ref().filter(|run| Arc::ptr_eq(token, &run.token) && run.status.is_none()) else { return; };
        let prompted = matches!(&run.preflight, Some(ReferencePreview::Prompt(_)));
        let foreground = run.cold.as_ref().filter(|_| !prompted).map_or(native, ColdStart::target);
        let cold = run.cold.clone();
        if current_foreground_identity() != Some(foreground.identity) || !native_window_is_valid(native)
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx) {
            self.refuse_named_token(token, "The saved sequence prompt host changed.", cx);
            return;
        }
        if cold.is_some() && !prompted {
            if self.cancel_named_preparation_if_accepted(token, window, cx) { return; }
        } else if !self.move_named_preparation(token, window.window_handle(), native) {
            self.cancel_named_preparation(token, window, cx);
            return;
        }
        let Some(run) = self.named_paste.as_mut().filter(|run| Arc::ptr_eq(token, &run.token) && run.status.is_none()) else { return; };
        let focus = window.focused(cx).unwrap_or_else(|| self.query.read(cx).focus_handle(cx).clone());
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let host = Host { token: token.clone(), window: window.window_handle(), native, keep: run.keep, focus, revision, mount, cold, prompted };
        run.reveal_live = None;
        run.host = Some(host.clone());
        let Some(preflight) = run.preflight.take() else { return; };
        match preflight {
            ReferencePreview::Ready(content) => self.submit_named_ready(content, host, cx),
            ReferencePreview::Prompt(flow) => {
                run.prompt = Some(PromptView::new(token.clone(), None, flow, Some(host.focus.clone()),
                    prompt_view::take_jump_controller(&mut self.search_jump_mode), window, cx));
                let owner = cx.weak_entity();
                let first = std::cell::Cell::new(true);
                window.open_dialog(cx, move |dialog, window, app| {
                    let owner_entity = owner.upgrade();
                    let prompt = owner_entity.as_ref().and_then(|owner| {
                        let root = owner.read(app);
                        if root.named_host_current(&host, app) { root.named_paste.as_ref()?.prompt.as_ref() } else { None }
                    });
                    let title = prompt.map_or_else(|| "Prepare Sequence".to_owned(), |prompt| {
                        let spec = &prompt.description;
                        format!("Prepare Sequence — Step {} of {} — {}", spec.step_index + 1, spec.step_count, spec.alias)
                    });
                    let focus = first.replace(false).then(|| prompt.map(|prompt| prompt.initial_focus(app))).flatten();
                    let surfaces = prompt.map(|prompt| {
                        let stage = prompt.stage.clone();
                        let owner = owner.clone();
                        let host = host.clone();
                        let current_host = host.clone();
                        let current_stage = stage.clone();
                        render_prompt(prompt, app, owner.clone(), move |root, app, window| {
                            window.window_handle() == current_host.window
                                && root.named_host_current(&current_host, app)
                                && root.named_paste.as_ref().and_then(|run| run.prompt.as_ref())
                                    .is_some_and(|prompt| Arc::ptr_eq(&prompt.token, &current_host.token)
                                        && Arc::ptr_eq(&prompt.stage, &current_stage))
                        }, move |action, window, app| {
                            let _ = owner.update(app, |root, cx| root.named_prompt_action(&host, &stage, action, window, cx));
                        })
                    });
                    if let Some(focus) = focus { focus.focus(window, app); }
                    let panel = dialog.title(title).width(px(620.0)).keyboard(false).close_button(false).overlay_closable(false);
                    if let Some((body, footer)) = surfaces {
                        panel.child(body).footer(footer)
                    } else { panel }
                });
                cx.notify();
            }
        }
    }

    fn named_prompt_action(&mut self, host: &Host, stage: &Arc<()>, action: PromptAction, window: &mut Window, cx: &mut Context<Self>) {
        if window.window_handle() != host.window || !self.named_host_current(host, cx) { return; }
        if matches!(action, PromptAction::Submit) && self.preparation_cancelled(&host.token) {
            self.cancel_named_preparation(&host.token, window, cx);
            return;
        }
        let stale_cold = host.cold.is_some() && !self.named_work_current(host, cx);
        if matches!(action, PromptAction::Submit) && !stale_cold && !self.named_work_current(host, cx) { return; }
        let Some(run) = &mut self.named_paste else { return; };
        let Some(prompt) = run.prompt.as_mut().filter(|prompt| Arc::ptr_eq(&prompt.stage, stage)) else { return; };
        if matches!(action, PromptAction::Cancel) || stale_cold {
            run.revoke_cold();
            if let Some(cold) = &run.cold { cold.schedule_temporary_reveal_cleanup(cx); }
            if let Some(prompt) = run.prompt.take() {
                self.search_jump_mode = prompt.take_jump();
            }
            run.status = Some("Cancelled");
            window.close_dialog(cx);
            if window.is_window_active() && current_foreground_identity() == Some(host.native.identity) {
                host.focus.focus(window, cx);
            }
            self.retire_preparation(&host.token);
            cx.notify();
            return;
        }
        if current_foreground_identity() != Some(host.native.identity) { return; }
        let values = prompt.values(cx);
        let Some(flow) = prompt.flow.take() else { return; };
        prompt.reset_jump();
        prompt.error = None;
        let host = host.clone();
        let stage = stage.clone();
        window.refresh();
        cx.spawn(async move |root, cx| {
            let result = cx.background_executor().spawn(async move { flow.submit(&values) }).await;
            let delivered = host.window.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    if !root.named_host_current(&host, cx) {
                        if let Some(cold) = &host.cold { cold.schedule_temporary_reveal_cleanup(cx); }
                        return;
                    }
                    if root.preparation_cancelled(&host.token) { root.cancel_named_preparation(&host.token, window, cx); return; }
                    if host.cold.is_some() && !root.named_work_current(&host, cx) {
                        root.named_prompt_action(&host, &stage, PromptAction::Cancel, window, cx);
                        return;
                    }
                    let may_start = root.named_work_current(&host, cx)
                        && window.is_window_active() && current_foreground_identity() == Some(host.native.identity);
                    let Some(run) = &mut root.named_paste else { return; };
                    let Some(prompt) = run.prompt.as_mut().filter(|prompt| Arc::ptr_eq(&prompt.stage, &stage)) else { return; };
                    match result {
                        Ok(ReferencePreview::Ready(content)) => {
                            if let Some(prompt) = run.prompt.take() {
                                root.search_jump_mode = prompt.take_jump();
                            }
                            window.close_dialog(cx);
                            if window.is_window_active() && current_foreground_identity() == Some(host.native.identity) {
                                host.focus.focus(window, cx);
                            }
                            if may_start {
                                root.submit_named_ready(content, host.clone(), cx);
                            } else {
                                root.named_start_refused(&host, "The saved sequence prompt lost its current host. Select its Search result to retry.", cx);
                            }
                        }
                        Ok(ReferencePreview::Prompt(flow)) => {
                            let next = PromptView::new(host.token.clone(), None, flow, Some(host.focus.clone()),
                                prompt.take_jump(), window, cx);
                            next.initial_focus(cx).focus(window, cx);
                            run.prompt = Some(next);
                        }
                        Err(error) => {
                            prompt.description = error.prompt.describe();
                            prompt.flow = Some(error.prompt);
                            prompt.error = Some(error.message);
                            prompt.reset_jump();
                        }
                    }
                    window.refresh();
                    cx.notify();
                });
            });
            if delivered.is_err() && let Some(cold) = &host.cold { cold.restore_temporary_reveal(); }
        }).detach();
    }

    pub(super) fn cancel_named_preparation(&mut self, token: &Arc<()>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(run) = self.named_paste.as_ref().filter(|run| Arc::ptr_eq(&run.token, token)
            && run.receipt.is_none() && run.status.is_none()) else { return false; };
        if let Some(prompt) = &run.prompt {
            let Some(host) = run.host.clone().filter(|host| host.window == window.window_handle()
                && self.named_host_current(host, cx)) else { return false; };
            let stage = prompt.stage.clone();
            self.named_prompt_action(&host, &stage, PromptAction::Cancel, window, cx);
            return true;
        }
        self.retire_preparation(token);
        self.mark_named_preparation_cancelled(token, cx);
        true
    }

    fn mark_named_preparation_cancelled(&mut self, token: &Arc<()>, cx: &mut Context<Self>) {
        if let Some(run) = self.named_paste.as_mut().filter(|run| Arc::ptr_eq(&run.token, token) && run.receipt.is_none()) {
            run.revoke_cold();
            if let Some(cold) = &run.cold { cold.schedule_temporary_reveal_cleanup(cx); }
            run.preflight = None;
            run.running = false;
            run.reveal_live = None;
            run.status = Some("Cancelled");
            cx.notify();
        }
    }

    fn submit_named_ready(&mut self, mut content: multi_launcher::paste_sequence::reference_preview::ReferencePreviewReady, host: Host, cx: &mut Context<Self>) {
        let Some(ready) = content.playback.take() else {
            if host.cold.is_some() {
                self.named_start_refused(&host, "The saved sequence is unavailable for playback.", cx);
            }
            return;
        };
        if !self.start_named_paste(ready, host.clone(), cx) {
            self.named_start_refused(&host, if host.cold.is_some() { "The saved sequence shortcut did not start." }
                else { "The saved sequence did not start. Select its Search result to retry." }, cx);
        } else if let Some(run) = &mut self.named_paste {
            run.running = true;
        }
    }
}
