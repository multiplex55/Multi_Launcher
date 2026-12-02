use super::*;
use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PreparationTransition;
use multi_launcher::paste_sequence::explicit_playback::ExplicitRunReceipt;
use multi_launcher::paste_sequence::reference_preview::{
    ReferencePreview, SavedRunPresentation, prepare_saved_sequence_snapshot,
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
}

impl Host {
    pub(super) fn token(&self) -> Arc<()> { self.token.clone() }
}

pub(in crate::gpui_frontend) struct NamedRun {
    token: Arc<()>,
    presentation: Option<SavedRunPresentation>,
    preflight: Option<ReferencePreview>,
    prompt: Option<PromptView>,
    host: Option<Host>,
    keep: bool,
    running: bool,
    receipt: Option<ExplicitRunReceipt>,
    status: Option<&'static str>,
}

impl NamedRun {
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
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn activate_named_paste(
        &mut self, id: SequenceId, action: Action, source: ActivationSource, query: String,
        generation: u64, epoch: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.can_start_named_paste() || self.named_preparation_active() {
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
            token: token.clone(), presentation: None, preflight: None, prompt: None, host: None,
            keep: false, running: false, receipt: None, status: None,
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
                        editor.update(cx, |editor, cx| { editor.open = true; editor.suspended = false; cx.notify(); });
                        if root.paste_sequences_popup.is_some() {
                            root.reveal_paste_sequences_popup_for(Some(token.clone()), cx);
                            return;
                        }
                        root.raise_paste_sequences_workspace(window, cx);
                        host_mount = Some(editor.read(cx).receipt());
                    } else {
                        let saved_revision = snapshot.revision();
                        let weak = cx.weak_entity();
                        let admission = root.restart_admission.clone();
                        let editor = cx.new(|cx| {
                            let mut editor = PasteSequencesView::new(weak, admission, Some(native), invocation, Ok(snapshot), window, cx);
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
            && self.named_paste.as_ref().is_some_and(|run| run.status.is_none())
            && self.root_visibility.request_revision.load(Ordering::Acquire) == host.revision
            && self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains(PROVIDER))
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), PROVIDER)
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
        if current_foreground_identity() != Some(native.identity) || !native_window_is_valid(native)
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx) {
            self.refuse_named_token(token, "The saved sequence prompt host changed.", cx);
            return;
        }
        if !self.move_named_preparation(token, window.window_handle(), native) {
            self.cancel_named_preparation(token, window, cx);
            return;
        }
        let Some(run) = self.named_paste.as_mut().filter(|run| Arc::ptr_eq(token, &run.token) && run.status.is_none()) else { return; };
        let focus = window.focused(cx).unwrap_or_else(|| self.query.read(cx).focus_handle(cx).clone());
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let host = Host { token: token.clone(), window: window.window_handle(), native, keep: run.keep, focus, revision, mount };
        run.host = Some(host.clone());
        let Some(preflight) = run.preflight.take() else { return; };
        match preflight {
            ReferencePreview::Ready(content) => self.submit_named_ready(content, host, cx),
            ReferencePreview::Prompt(flow) => {
                run.prompt = Some(PromptView::new(token.clone(), None, flow, Some(host.focus.clone()), window, cx));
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
                        render_prompt(prompt, app, move |action, window, app| {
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
        if matches!(action, PromptAction::Submit) && !self.named_work_current(host, cx) { return; }
        let Some(run) = &mut self.named_paste else { return; };
        let Some(prompt) = run.prompt.as_mut().filter(|prompt| Arc::ptr_eq(&prompt.stage, stage)) else { return; };
        if matches!(action, PromptAction::Cancel) {
            run.prompt = None;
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
        prompt.error = None;
        let host = host.clone();
        let stage = stage.clone();
        window.refresh();
        cx.spawn(async move |root, cx| {
            let result = cx.background_executor().spawn(async move { flow.submit(&values) }).await;
            let _ = host.window.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    if !root.named_host_current(&host, cx) { return; }
                    if root.preparation_cancelled(&host.token) { root.cancel_named_preparation(&host.token, window, cx); return; }
                    let may_start = root.named_work_current(&host, cx)
                        && window.is_window_active() && current_foreground_identity() == Some(host.native.identity);
                    let Some(run) = &mut root.named_paste else { return; };
                    let Some(prompt) = run.prompt.as_mut().filter(|prompt| Arc::ptr_eq(&prompt.stage, &stage)) else { return; };
                    match result {
                        Ok(ReferencePreview::Ready(content)) => {
                            run.prompt = None;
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
                            let next = PromptView::new(host.token.clone(), None, flow, Some(host.focus.clone()), window, cx);
                            next.initial_focus(cx).focus(window, cx);
                            run.prompt = Some(next);
                        }
                        Err(error) => {
                            prompt.description = error.prompt.describe();
                            prompt.flow = Some(error.prompt);
                            prompt.error = Some(error.message);
                        }
                    }
                    window.refresh();
                    cx.notify();
                });
            });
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
            run.preflight = None;
            run.running = false;
            run.status = Some("Cancelled");
            cx.notify();
        }
    }

    fn submit_named_ready(&mut self, mut content: multi_launcher::paste_sequence::reference_preview::ReferencePreviewReady, host: Host, cx: &mut Context<Self>) {
        let Some(ready) = content.playback.take() else { return; };
        if !self.start_named_paste(ready, host.clone(), cx) {
            self.named_start_refused(&host, "The saved sequence did not start. Select its Search result to retry.", cx);
        } else if let Some(run) = &mut self.named_paste {
            run.running = true;
        }
    }
}
