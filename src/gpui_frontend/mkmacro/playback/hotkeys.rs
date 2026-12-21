//! GPUI's instance-owned macro poller. Edges cross to the root before admission.
use super::*;
use multi_launcher::mkmacro::hotkeys::{MacroHotkeyAction, MacroHotkeyReceipt, MacroRouteState, MkMacroHotkeyService};
use multi_launcher::mkmacro::runtime::InvocationSource;
use multi_launcher::active_window::ExternalKeyboardTarget;
use std::{collections::BTreeMap, sync::{Mutex, OnceLock, mpsc::Sender}};
#[cfg(windows)]
pub(super) mod prompt;

#[derive(Clone)]
struct Edge {
    id: u64,
    document: Arc<MkMacroDocument>,
    generation: u64,
    target: Option<ExternalKeyboardTarget>,
    foreground: Option<ForegroundIdentity>,
    origin: Option<ForegroundIdentity>,
}

#[derive(Default)]
struct Inbox {
    pending: Option<Edge>,
    processing: bool,
    rejected: bool,
}

impl Inbox {
    fn enqueue(&mut self, edge: Edge) {
        if self.pending.is_some() || self.processing {
            self.rejected = true;
        } else {
            self.pending = Some(edge);
        }
    }
}

// Release admission even if the root or its async task is retired.
struct Flight {
    inbox: Arc<Mutex<Inbox>>,
    wake: Sender<()>,
}

impl Drop for Flight {
    fn drop(&mut self) {
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.processing = false;
            if inbox.rejected { let _ = self.wake.send(()); }
        }
    }
}

fn scoped_foreground(expected: Option<Option<usize>>, actual: Option<ForegroundIdentity>)
    -> Result<Option<ForegroundIdentity>, ()> {
    match expected {
        None => Ok(None),
        Some(Some(handle)) => actual.filter(|native| native.hwnd == handle).map(Some).ok_or(()),
        Some(None) => Err(()),
    }
}

#[derive(Default)]
pub(super) struct Owner {
    service: Mutex<Option<Arc<MkMacroHotkeyService>>>,
    wake: OnceLock<Sender<()>>,
    inbox: Arc<Mutex<Inbox>>,
    supported: Mutex<Option<(Arc<MkMacroDocument>, BTreeMap<u64, ExplicitRunKind>)>>,
    reconcile_key: Mutex<Option<String>>,
    reconcile_epoch: std::sync::atomic::AtomicU64,
}

impl Owner {
    fn forget_failed_reconcile(&self, epoch: u64) {
        if self.reconcile_epoch.load(std::sync::atomic::Ordering::Acquire) == epoch
            && let Ok(mut key) = self.reconcile_key.lock()
        {
            *key = None;
        }
    }
    pub(super) fn bind(&self, wake: Sender<()>) {
        let _ = self.wake.set(wake);
    }

    pub(super) fn install(&self, store: Arc<MkMacroStore>, reserved: &[(&str, &str)]) -> Result<(), String> {
        let wake = self.wake.get().ok_or_else(|| "Macro hotkey event pump is unavailable".to_owned())?.clone();
        let inbox = self.inbox.clone();
        let mut service = self.service.lock().map_err(|_| "Macro hotkey owner is unavailable".to_owned())?;
        if let Some(existing) = service.as_ref() {
            if !existing.uses_store(&store) { return Err("Macro hotkey store changed".into()); }
            return existing.replace_reserved(reserved);
        }
        *service = Some(Arc::new(MkMacroHotkeyService::with_document_trigger(store, reserved,
            Arc::new(move |id, document, generation, resolved_foreground| {
                let native = current_foreground_identity();
                let Ok(foreground) = scoped_foreground(resolved_foreground, native) else { return; };
                let target = native.and_then(|native|
                    ExternalKeyboardTarget::capture(native.hwnd, native.process_id, native.thread_id));
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.enqueue(Edge { id, document: document.clone(), generation, target, foreground, origin: native });
                    drop(inbox);
                    let _ = wake.send(());
                }
            }))));
        drop(service);
        multi_launcher::mkmacro::runtime::notify_shared_hotkey_routes_changed();
        Ok(())
    }

    pub(super) fn replace_reserved(&self, reserved: &[(&str, &str)]) -> Result<(), String> {
        let service = self.service.lock().map_err(|_| "Macro hotkey owner is unavailable".to_owned())?.clone()
            .ok_or_else(|| "Macro hotkey service is unavailable".to_owned())?;
        service.replace_reserved(reserved)
    }

    pub(super) fn receipt(&self) -> Result<Option<MacroHotkeyReceipt>, String> {
        let service = self.service.lock().map_err(|_| "Macro hotkey owner is unavailable".to_owned())?.clone();
        let Some(service) = service else { return Ok(None); };
        let mut receipt = service.route_receipt()?;
        let mut supported = self.supported.lock().map_err(|_| "Macro hotkey classification is unavailable".to_owned())?;
        if !supported.as_ref().is_some_and(|(document, _)| Arc::ptr_eq(document, &receipt.document)) {
            let ids = receipt.document.macros.iter().filter_map(|item|
                PreparedExplicitRun::required_kind(&receipt.document, item.id).ok().map(|kind| (item.id, kind))
            ).collect();
            *supported = Some((receipt.document.clone(), ids));
        }
        let ids = &supported.as_ref().unwrap().1;
        let mut routes = receipt.routes.to_vec();
        for route in &mut routes {
            if let MacroHotkeyAction::Playback(id) = route.action
                && route.state == MacroRouteState::Active && !receipt_kind_is_unconditional(ids.get(&id).copied())
            { route.state = MacroRouteState::Unavailable; }
        }
        receipt.routes = routes.into();
        Ok(Some(receipt))
    }

    fn route_current(&self, edge: &Edge) -> bool {
        let service = self.service.lock().ok().and_then(|service| service.clone());
        service.as_ref().and_then(|service| service.route_receipt().ok()).is_some_and(|receipt| {
            receipt.generation == edge.generation && Arc::ptr_eq(&receipt.document, &edge.document)
                && receipt.routes.iter().any(|route| route.action == MacroHotkeyAction::Playback(edge.id)
                    && route.state == MacroRouteState::Active)
        })
    }

    fn current(&self, edge: &Edge) -> bool {
        if !self.route_current(edge) { return false; }
        let Some(foreground) = edge.foreground else { return true; };
        if current_foreground_identity() != Some(foreground) { return false; }
        let service = self.service.lock().ok().and_then(|service| service.clone());
        service.is_some_and(|service| service.matches_foreground_route(edge.id, foreground.hwnd))
            && current_foreground_identity() == Some(foreground)
    }

    // Admission holds the playback lock. Only read the polling owner and
    // native foreground identity here, without querying window metadata.
    fn claim_current(&self, edge: &Edge) -> bool {
        let service = self.service.lock().ok().and_then(|service| service.clone());
        service.and_then(|service| service.route_receipt().ok()).is_some_and(|receipt| {
            receipt.generation == edge.generation && Arc::ptr_eq(&receipt.document, &edge.document)
                && receipt.routes.iter().any(|route| route.action == MacroHotkeyAction::Playback(edge.id)
                    && route.state == MacroRouteState::Active)
        }) && edge.foreground.is_none_or(|foreground| current_foreground_identity() == Some(foreground))
    }

    pub(super) fn shutdown(&self) -> Result<(), String> {
        if let Ok(mut inbox) = self.inbox.lock() { inbox.pending = None; inbox.rejected = false; }
        let service = self.service.lock().map_err(|_| "Macro hotkey owner is unavailable".to_owned())?.take();
        service.map_or(Ok(()), |service| service.shutdown_checked())
    }
}

fn receipt_kind_is_unconditional(kind: Option<ExplicitRunKind>) -> bool {
    // A keyboard route needs a captured, writable native Edit target. The
    // directory has no such target and cannot acknowledge it as active.
    matches!(kind, Some(ExplicitRunKind::NoInput | ExplicitRunKind::Prompt | ExplicitRunKind::LauncherQuery))
}

fn needs_parameters(edge: &Edge) -> anyhow::Result<bool> {
    let item = edge.document.macros.iter().find(|item| item.id == edge.id)
        .ok_or_else(|| anyhow::anyhow!("The macro was removed."))?;
    let prepared = multi_launcher::mkmacro::prepare_parameters(
        &item.signature.parameters, &item.signature.outputs, &Default::default())?;
    Ok(!prepared.missing.is_empty())
}

impl Services {
    pub(in crate::gpui_frontend) fn install_hotkeys(&self, store: Arc<MkMacroStore>, reserved: &[(&str, &str)]) -> Result<(), String> {
        self.hotkeys.install(store, reserved)
    }

    pub(in crate::gpui_frontend) fn replace_hotkey_reservations(&self, reserved: &[(&str, &str)]) -> Result<(), String> {
        self.hotkeys.replace_reserved(reserved)
    }

    pub(in crate::gpui_frontend) fn uninstall_hotkeys(&self) -> Result<(), String> {
        self.hotkeys.shutdown()
    }

    pub(in crate::gpui_frontend) fn hotkey_receipts(&self) -> Result<Vec<MacroHotkeyReceipt>, String> {
        let mut receipts = Vec::new();
        if let Some(receipt) = self.hotkeys.receipt()? { receipts.push(receipt); }
        if let Some(receipt) = self.shortcuts.route_receipt()? { receipts.push(receipt); }
        Ok(receipts)
    }
}

impl RootWindow {
    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn reconcile_mkmacro_hotkeys(&mut self, cx: &mut Context<Self>) {
        use multi_launcher::hotkey::launcher_invocation::{RelatedAction, PasteSequenceHotkeyAction};
        use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcut;
        let lifetime = self.mkmacro_playback.lifetime.clone();
        let enabled = self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("mkmacro"))
            && self.plugin_membership_pending.is_none() && !self.plugin_membership_uncertain;
        let routes = self.invocation.directory_routes();
        let related = self.invocation.directory_related();
        let playback = self.invocation.playback_installation().filter(|_| !self.invocation.playback_edit_blocked())
            .map(|(_, installation)| (installation.generation, installation.routes));
        let radial = self.radial_runtime.directory_document();
        let key = format!("{enabled}|{}|{:?}|{related:?}|{playback:?}|{:?}|{}",
            self.restart_admission.is_fenced(), routes, radial.revision, self.settings_path);
        if self.mkmacro_playback.hotkey_prompt.as_ref().is_some_and(|host|
            !enabled || self.restart_admission.is_fenced() || !host.current_route(&lifetime.hotkeys))
            && let Some(host) = self.mkmacro_playback.hotkey_prompt.take()
        { host.retire(cx); }
        let Ok(mut previous) = lifetime.hotkeys.reconcile_key.lock() else { return; };
        if previous.as_ref() == Some(&key) { return; }
        *previous = Some(key.clone());
        let epoch = lifetime.hotkeys.reconcile_epoch.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
        drop(previous);
        if let Some(host) = self.mkmacro_playback.hotkey_prompt.take() {
            host.retire(cx);
        }
        // Retire the previous reservation set before preparing a replacement.
        if let Err(error) = lifetime.uninstall_hotkeys() {
            lifetime.hotkeys.forget_failed_reconcile(epoch);
            self.launcher_search_error = Some(format!("Macro hotkey retirement failed: {error}"));
            tracing::warn!(%error, "Macro hotkey retirement failed");
            return;
        }
        if !enabled || routes.is_none() || self.restart_admission.is_fenced() { return; }
        let Some(permit) = self.restart_admission.admit() else {
            lifetime.hotkeys.forget_failed_reconcile(epoch);
            return;
        };
        let profile = self.app_data_root.clone();
        let settings_path = self.settings_path.clone();
        cx.spawn(async move |root, cx| {
            let worker_lifetime = lifetime.clone();
            let loaded = cx.background_executor().spawn(async move {
                let settings = multi_launcher::settings::Settings::load(&settings_path).map_err(|error| error.to_string())?;
                let candidates = super::super::super::invocation_reconfigure::document_route_reservations(&profile, &settings, &radial)?;
                let accepted = candidates.into_iter().filter(|route| {
                    related.iter().any(|binding| binding.hotkey == route.hotkey && binding.action == RelatedAction::PasteSequence(route.action.clone()))
                        || playback.as_ref().is_some_and(|(_, routes)| routes.iter().any(|binding| {
                            let action = match binding.shortcut {
                                PlaybackShortcut::Next => PasteSequenceHotkeyAction::Next,
                                PlaybackShortcut::Cancel => PasteSequenceHotkeyAction::Cancel,
                                PlaybackShortcut::Start(id) => PasteSequenceHotkeyAction::Start(id),
                            };
                            binding.hotkey == route.hotkey && action == route.action
                        }))
                }).collect::<Vec<_>>();
                let mut reserved = crate::reserved_launcher_hotkeys_with_sequences(&settings, &accepted);
                reserved.extend(crate::radial_global_hotkey_reservations(&settings, &radial));
                let store = worker_lifetime.source.open(profile.path().to_owned()).map_err(|error| error.to_string())?;
                Ok::<_, String>((store, reserved))
            }).await;
            let _ = root.update(cx, |root, _| {
                if root.restart_admission.is_fenced()
                    || lifetime.hotkeys.reconcile_epoch.load(std::sync::atomic::Ordering::Acquire) != epoch
                    || !lifetime.hotkeys.reconcile_key.lock().ok()
                    .is_some_and(|current| current.as_ref() == Some(&key)) { return; }
                match loaded {
                    Ok((store, reserved)) => {
                        let pair = runtime_for_store(&lifetime, store.clone());
                        if !Arc::ptr_eq(pair.store(), &store) {
                            lifetime.hotkeys.forget_failed_reconcile(epoch);
                            root.launcher_search_error = Some("Macro hotkey store changed.".into());
                            return;
                        }
                        let refs = reserved.iter().map(|(name, chord)| (name.as_str(), chord.as_str())).collect::<Vec<_>>();
                        if let Err(error) = lifetime.install_hotkeys(store, &refs) {
                            lifetime.hotkeys.forget_failed_reconcile(epoch);
                            root.launcher_search_error = Some(format!("Macro hotkey installation failed: {error}"));
                            tracing::warn!(%error, "Macro hotkey installation failed");
                        }
                    }
                    Err(error) => {
                        // Retry on a subsequent external wake. Do not wake here.
                        lifetime.hotkeys.forget_failed_reconcile(epoch);
                        root.launcher_search_error = Some(format!("Macro hotkey reservations unavailable: {error}"));
                        tracing::warn!(%error, "Macro hotkey reservations unavailable");
                    }
                }
            });
            drop(permit);
        }).detach();
    }

    /// Called by the root event pump after a hotkey edge wakes it.
    pub(in crate::gpui_frontend) fn drain_mkmacro_hotkey(&mut self, cx: &mut Context<Self>) {
        let lifetime = self.mkmacro_playback.lifetime.clone();
        let Ok(mut inbox) = lifetime.hotkeys.inbox.lock() else { return; };
        if std::mem::take(&mut inbox.rejected) {
            self.launcher_search_error = Some("A macro hotkey is already being handled.".into());
        }
        if inbox.processing { return; }
        let Some(edge) = inbox.pending.take() else { return; };
        inbox.processing = true;
        drop(inbox);
        let Some(wake) = lifetime.hotkeys.wake.get().cloned() else { return; };
        let flight = Flight { inbox: lifetime.hotkeys.inbox.clone(), wake };
        if !lifetime.hotkeys.current(&edge) || self.restart_admission.is_fenced()
            || self.enabled_plugins.as_ref().is_some_and(|plugins| !plugins.contains("mkmacro"))
            || self.mkmacro_playback.active_id().is_some()
            || recorder_blocks_playback(&lifetime)
        { return; }
        #[cfg(windows)]
        match needs_parameters(&edge) {
            Ok(true) => {
                if self.mkmacro_playback.hotkey_prompt.is_some() { return; }
                let broker = multi_launcher::mkmacro::invocation_prompt::production_invocation_prompt_broker();
                let lease = match broker.reserve_checked() {
                    Ok(lease) => lease,
                    Err(error) => { self.launcher_search_error = Some(error.to_string()); return; }
                };
                match prompt::Host::open(edge, flight, lease, cx) {
                    Ok(host) => self.mkmacro_playback.hotkey_prompt = Some(host),
                    Err(error) => self.launcher_search_error = Some(error),
                }
                return;
            }
            Err(error) => { self.launcher_search_error = Some(error.to_string()); return; }
            Ok(false) => {}
        }
        self.start_hotkey_edge(edge, flight, None, None, cx);
    }

    fn start_hotkey_edge(&mut self, edge: Edge, flight: Flight,
        values: Option<multi_launcher::mkmacro::MkInvocationValues>,
        lease: Option<multi_launcher::mkmacro::invocation_prompt::CheckedPromptLease>, cx: &mut Context<Self>) {
        let lifetime = self.mkmacro_playback.lifetime.clone();
        if !lifetime.hotkeys.current(&edge) || self.restart_admission.is_fenced()
            || self.enabled_plugins.as_ref().is_some_and(|plugins| !plugins.contains("mkmacro"))
            || self.plugin_membership_pending.is_some() || self.plugin_membership_uncertain
            || self.mkmacro_playback.active_id().is_some() || recorder_blocks_playback(&lifetime)
        { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(pair) = lifetime.get().cloned() else { return; };
        let lease = lease.map(Arc::new);
        cx.spawn(async move |root, cx| {
            let _flight = flight;
            let (edge, prepared) = cx.background_executor().spawn(async move {
                let prepared = (|| -> anyhow::Result<PreparedExplicitRun> {
                    let baseline = pair.store().authoring_baseline()?;
                    anyhow::ensure!(Arc::ptr_eq(baseline.document(), &edge.document), "The macro document changed.");
                    Ok(match values {
                        Some(values) => PreparedExplicitRun::compile_with_arguments(&baseline, edge.id,
                            false, &multi_launcher::mkmacro::MkInvocationSubset::Whole, values)?,
                        None => PreparedExplicitRun::compile(&baseline, edge.id)?,
                    })
                })();
                (edge, prepared)
            }).await;
            let _ = root.update(cx, |root, cx| {
                if !lifetime.hotkeys.current(&edge) || root.restart_admission.is_fenced()
                    || root.enabled_plugins.as_ref().is_some_and(|plugins| !plugins.contains("mkmacro"))
                    || root.plugin_membership_pending.is_some() || root.plugin_membership_uncertain
                    || lease.as_ref().is_some_and(|lease| !lease.is_current())
                    || recorder_blocks_playback(&lifetime)
                { return; }
                let result = prepared.and_then(|prepared| -> anyhow::Result<u64> {
                    anyhow::ensure!(root.mkmacro_playback.active_id().is_none(), "A macro is already running.");
                    let pair = lifetime.get().ok_or_else(|| anyhow::anyhow!("Macro runtime unavailable."))?;
                    let target = if prepared.kind() == ExplicitRunKind::Keyboard {
                        Some(edge.target.filter(|target| target.is_current())
                            .ok_or_else(|| anyhow::anyhow!("The original keyboard target changed."))?)
                    } else { None };
                    let admission = root.restart_admission.clone();
                    let claim_lifetime = lifetime.clone();
                    let claim_edge = edge.clone();
                    let claim_lease = lease.clone();
                    let run = pair.playback().start_explicit_with_source(prepared, target,
                        move || !admission.is_fenced()
                            && claim_lease.as_ref().is_none_or(|lease| lease.is_current())
                            && claim_lifetime.hotkeys.claim_current(&claim_edge), InvocationSource::Hotkey)?;
                    let id = run.id();
                    root.mkmacro_playback.active = Some(run);
                    root.mkmacro_playback.hotkey_prompt_lease = lease;
                    root.mkmacro_playback.named_run = None;
                    root.mkmacro_playback.status = Some("Macro running.".into());
                    Ok(id)
                });
                match result {
                    Ok(id) => root.poll_mkmacro_run(id, cx),
                    Err(error) => root.launcher_search_error = Some(error.to_string()),
                }
                cx.notify();
            });
            drop(permit);
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Edge, Inbox, ExplicitRunKind, ForegroundIdentity, MkMacroDocument, Arc,
        receipt_kind_is_unconditional, scoped_foreground};

    fn native(hwnd: usize) -> ForegroundIdentity {
        ForegroundIdentity { hwnd, process_id: 10, thread_id: 20 }
    }

    fn edge(id: u64) -> Edge {
        Edge { id, document: Arc::new(MkMacroDocument::default()), generation: 1,
            target: None, foreground: None, origin: None }
    }

    #[::core::prelude::v1::test]
    fn scoped_edge_rejects_a_foreground_change_and_missing_snapshot() {
        assert_eq!(scoped_foreground(Some(Some(1)), Some(native(1))), Ok(Some(native(1))));
        assert_eq!(scoped_foreground(Some(Some(1)), Some(native(2))), Err(()));
        assert_eq!(scoped_foreground(Some(None), Some(native(2))), Err(()));
        assert_eq!(scoped_foreground(None, Some(native(2))), Ok(None));
    }

    #[::core::prelude::v1::test]
    fn pending_and_processing_edges_preserve_first_admission() {
        let mut inbox = Inbox::default();
        inbox.enqueue(edge(1));
        inbox.enqueue(edge(2));
        assert_eq!(inbox.pending.as_ref().map(|edge| edge.id), Some(1));
        assert!(inbox.rejected);
        inbox.pending.take();
        inbox.processing = true;
        inbox.rejected = false;
        inbox.enqueue(edge(3));
        assert!(inbox.pending.is_none() && inbox.rejected);
    }

    #[::core::prelude::v1::test]
    fn keyboard_receipt_requires_a_native_target_and_is_not_unconditional() {
        assert!(!receipt_kind_is_unconditional(Some(ExplicitRunKind::Keyboard)));
        assert!(!receipt_kind_is_unconditional(None));
        assert!(receipt_kind_is_unconditional(Some(ExplicitRunKind::NoInput)));
    }
}
