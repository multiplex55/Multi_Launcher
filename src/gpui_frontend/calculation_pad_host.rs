//! Checked native presentation for the retained Calculation Pad workspace.
use super::*;

pub(super) const NATIVE_DEFAULT_SIZE: (f32, f32) = (1080.0, 760.0);
pub(super) const NATIVE_MINIMUM_SIZE: (f32, f32) = (500.0, 380.0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Presentation {
    Attached,
    Popout,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FocusTarget {
    Source,
    FindQuery,
    FindReplacement,
    GoTo,
    SaveAs,
    DocumentDecision(usize),
    ComparisonInput(usize),
    EditableInputValue(multi_launcher::calculation_pad::LineId),
    EditableInputConfiguration(multi_launcher::calculation_pad::LineId, usize),
    Format(usize),
    Result(multi_launcher::calculation_pad::LineId),
    ResultContext,
    Resize,
    Pad,
}

#[derive(Clone)]
pub(super) struct TransitionReceipt {
    pub mount: utility_mount::MountReceipt,
    pub transition: u64,
    pub source_mode: Presentation,
    pub source_presentation: u64,
    pub source_window: WindowId,
    pub source_native: NativeWindow,
    pub source_visibility_revision: u64,
    pub destination_window: WindowId,
}

#[derive(Clone)]
pub(super) struct HostReceipt {
    pub mount: utility_mount::MountReceipt,
    pub transition: u64,
    pub presentation: u64,
    pub window: WindowId,
}

pub(super) fn transition_receipt_current(
    issued: &TransitionReceipt,
    current_transition: u64,
    current_mode: Presentation,
    current_presentation: u64,
    current_mount: &utility_mount::MountReceipt,
    current_source: WindowId,
    destination: WindowId,
) -> bool {
    issued.transition == current_transition
        && issued.source_mode == current_mode
        && issued.source_presentation == current_presentation
        && issued.mount.matches(current_mount)
        && issued.mount.is_current()
        && issued.source_window == current_source
        && issued.destination_window == destination
}

pub(super) fn host_receipt_current(
    issued: &HostReceipt,
    current: &HostReceipt,
    window: WindowId,
) -> bool {
    host_receipt_matches_exact(issued, current)
        && issued.mount.is_current()
        && current.window == window
}

pub(super) fn host_receipt_matches_exact(issued: &HostReceipt, current: &HostReceipt) -> bool {
    issued.mount.matches(&current.mount)
        && issued.transition == current.transition
        && issued.presentation == current.presentation
        && issued.window == current.window
}

/// The observer has its own mount owner. Check it independently from the
/// editor's native host receipt when a reset is resumed.
pub(super) fn reset_receipts_current(
    issued_geometry: &utility_mount::MountReceipt,
    current_geometry: &utility_mount::MountReceipt,
    issued_host: &HostReceipt,
    current_host: &HostReceipt,
    window: WindowId,
) -> bool {
    issued_geometry.is_current()
        && issued_geometry.matches(current_geometry)
        && host_receipt_current(issued_host, current_host, window)
}

pub(super) fn lost_host_waits_for_settlement(
    transition_pending: bool,
    issued_work_pending: bool,
) -> bool {
    transition_pending || issued_work_pending
}

pub(super) fn positive_dock_ack_current(
    accepted_revision: u64,
    current_revision: u64,
    has_newer_request: bool,
    root_visible: bool,
    root_foreground: bool,
    source_valid: bool,
    destination_current: bool,
    admission_open: bool,
) -> bool {
    accepted_revision != 0
        && accepted_revision == current_revision
        && !has_newer_request
        && root_visible
        && root_foreground
        && source_valid
        && destination_current
        && admission_open
}

pub(super) fn lost_host_recovery_current(
    issued: &HostReceipt,
    current: &HostReceipt,
    closed_window: WindowId,
    presentation: Presentation,
    open: bool,
    transition_pending: bool,
    issued_work_pending: bool,
) -> bool {
    host_receipt_current(issued, current, closed_window)
        && presentation == Presentation::Popout
        && open
        && !transition_pending
        && !issued_work_pending
}

pub(super) struct NativeHost {
    pub window: AnyWindowHandle,
    pub native: NativeWindow,
    pub view: Entity<CalculationPadNativeWindow>,
    pub receipt: HostReceipt,
    pub liveness: Arc<AtomicBool>,
    pub geometry_owner: utility_mount::MountOwner,
    pub geometry: Option<utility_host::ShellGeometry>,
    pub _window_closed_subscription: Subscription,
}

impl NativeHost {
    pub fn current(&self, receipt: &HostReceipt, window: WindowId) -> bool {
        host_receipt_current(&self.receipt, receipt, window)
            && self.window.window_id() == window
            && self.liveness.load(Ordering::Acquire)
    }
}

#[derive(Default)]
pub(super) struct HostOwner {
    host: Option<NativeHost>,
    pending_reveal: Option<utility_host::ForegroundDelivery>,
    reveal_serial: u64,
}

impl HostOwner {
    /// A newer raise retires the previous delivery before it can change focus.
    pub fn begin_reveal(&mut self) -> u64 {
        self.pending_reveal = None;
        self.reveal_serial = self.reveal_serial.wrapping_add(1).max(1);
        self.reveal_serial
    }

    pub fn reveal_current(&self, serial: u64) -> bool {
        serial != 0 && self.reveal_serial == serial
    }

    pub fn install_reveal(&mut self, serial: u64, delivery: utility_host::ForegroundDelivery) {
        if self.reveal_current(serial) {
            self.pending_reveal = Some(delivery);
        }
    }

    pub fn finish_reveal(&mut self, serial: u64) -> bool {
        if !self.reveal_current(serial) {
            return false;
        }
        self.begin_reveal();
        true
    }

    pub fn get(&self) -> Option<&NativeHost> {
        self.host.as_ref()
    }

    pub fn get_mut(&mut self) -> Option<&mut NativeHost> {
        self.host.as_mut()
    }

    pub fn current(&self, receipt: &HostReceipt, window: WindowId) -> Option<&NativeHost> {
        self.host
            .as_ref()
            .filter(|host| host.current(receipt, window))
    }

    pub fn exact(&self, receipt: &HostReceipt, window: WindowId, native: NativeWindow) -> bool {
        self.host.as_ref().is_some_and(|host| {
            host_receipt_matches_exact(receipt, &host.receipt)
                && host.window.window_id() == window
                && host.native == native
        })
    }

    pub fn install_if_empty(&mut self, host: NativeHost) -> Result<(), NativeHost> {
        if self.host.is_some() {
            return Err(host);
        }
        self.host = Some(host);
        Ok(())
    }

    pub fn mark_lost(
        &mut self,
        receipt: &HostReceipt,
        window: WindowId,
        native: NativeWindow,
    ) -> bool {
        let Some(host) = self.host.as_ref().filter(|host| {
            host_receipt_matches_exact(receipt, &host.receipt)
                && host.native == native
                && host.window.window_id() == window
        }) else {
            return false;
        };
        host.liveness.store(false, Ordering::Release);
        self.begin_reveal();
        true
    }

    pub fn remove_current(&mut self, receipt: &HostReceipt) -> Option<NativeHost> {
        let current = self.host.as_ref().is_some_and(|host| {
            host_receipt_current(&host.receipt, receipt, host.window.window_id())
        });
        let removed = current.then(|| self.host.take()).flatten();
        if let Some(host) = &removed {
            host.liveness.store(false, Ordering::Release);
            host.geometry_owner.retire();
            self.begin_reveal();
        }
        removed
    }

    pub fn remove_exact(&mut self, receipt: &HostReceipt) -> Option<NativeHost> {
        let exact = self
            .host
            .as_ref()
            .is_some_and(|host| host_receipt_matches_exact(receipt, &host.receipt));
        let removed = exact.then(|| self.host.take()).flatten();
        if let Some(host) = &removed {
            host.liveness.store(false, Ordering::Release);
            host.geometry_owner.retire();
            self.begin_reveal();
        }
        removed
    }
}

pub(super) struct DockAcknowledgement {
    pub signal: Arc<HashWakeSignal>,
    pub accepted_revision: Arc<AtomicU64>,
}

impl DockAcknowledgement {
    pub fn accept(&self, revision: u64) {
        self.accepted_revision.store(revision, Ordering::Release);
        self.signal.notify();
    }
}

impl Drop for DockAcknowledgement {
    fn drop(&mut self) {
        if self.accepted_revision.load(Ordering::Acquire) == 0 {
            self.signal.close();
        }
    }
}

pub(super) struct DockReveal {
    pub gesture: hash_dock::Gesture,
    pub receipt: TransitionReceipt,
    pub acknowledgement: DockAcknowledgement,
}

pub(super) struct CalculationPadNativeWindow {
    pub transition: u64,
    pub native: Option<NativeWindow>,
    pub setup_error: Option<String>,
    pub editor: Option<Entity<calculation_pad::CalculationPadView>>,
    pub body_scroll: ScrollHandle,
}

impl CalculationPadNativeWindow {
    pub fn set_editor(&mut self, editor: Option<Entity<calculation_pad::CalculationPadView>>) {
        self.editor = editor;
    }
}

impl Render for CalculationPadNativeWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let host = div()
            .id(SharedString::from(format!(
                "calculation-pad-native-host-{}",
                self.transition
            )))
            .key_context("CalculationPadWindow")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0));
        if let Some(editor) = self.editor.clone() {
            host.child(
                div()
                    .id("calculation-pad-native-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .child(editor),
            )
        } else if let Some(error) = &self.setup_error {
            host.child(Label::new(error.clone()))
        } else {
            host.child(Label::new("Preparing Calculation Pad…"))
        }
    }
}

impl RootWindow {
    fn calculation_pad_transition_source_current(
        &self,
        editor: &Entity<calculation_pad::CalculationPadView>,
        receipt: &TransitionReceipt,
        cx: &App,
    ) -> bool {
        self.calculation_pad_view.as_ref().is_some_and(|current| {
            current.entity_id() == editor.entity_id()
                && current.read(cx).transition_matches(receipt)
                && current.read(cx).gesture_open_current(self, cx)
        }) && match receipt.source_mode {
            Presentation::Attached => {
                self.root_window
                    .is_some_and(|root| root.window_id() == receipt.source_window)
                    && self.native_window == Some(receipt.source_native)
                    && self
                        .root_visibility
                        .request_revision
                        .load(Ordering::Acquire)
                        == receipt.source_visibility_revision
                    && json_utility::native_host_current(
                        &self.root_visibility,
                        receipt.source_visibility_revision,
                        Some(receipt.source_native),
                        false,
                    )
            }
            Presentation::Popout => self.calculation_pad_view.as_ref().is_some_and(|view| {
                view.read(cx).native_host_receipt().is_some_and(|host| {
                    self.calculation_pad_native_host_is_current(
                        &host,
                        receipt.source_window,
                        receipt.source_native,
                    )
                })
            }),
        }
    }

    fn cancel_calculation_pad_rehost(
        &mut self,
        editor: &Entity<calculation_pad::CalculationPadView>,
        receipt: &TransitionReceipt,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let current = self.calculation_pad_view.as_ref().is_some_and(|view| {
            view.entity_id() == editor.entity_id() && view.read(cx).transition_matches(receipt)
        });
        if current {
            editor.update(cx, |view, cx| view.cancel_transition(receipt.transition, message, cx));
            let owner = cx.entity().downgrade();
            let editor = editor.clone();
            let editor_id = editor.entity_id();
            let receipt = receipt.clone();
            cx.spawn(async move |_, cx| {
                let owner_current = owner
                    .update(cx, |root, cx| {
                        root.calculation_pad_view.as_ref().is_some_and(|view| {
                            view.entity_id() == editor_id
                                && view.read(cx).format_retry_after_cancel_is_current(&receipt)
                        })
                    })
                    .unwrap_or(false);
                if owner_current {
                    let _ = editor.update(cx, |view, cx| {
                        view.load_format_after_cancelled_transition(&receipt, cx)
                    });
                }
            })
            .detach();
        }
    }

    #[cfg(windows)]
    pub(super) fn start_calculation_pad_rehost(
        &mut self,
        editor: Entity<calculation_pad::CalculationPadView>,
        mut receipt: TransitionReceipt,
        target: Presentation,
        focus: FocusTarget,
        source_window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modal = source_window.has_active_dialog(cx);
        let gesture_current = editor.read(cx).gesture_source_current(self, source_window, cx, modal);
        if !self
            .calculation_pad_view
            .as_ref()
            .is_some_and(|view| view.entity_id() == editor.entity_id())
            || !self.calculation_pad_transition_source_current(&editor, &receipt, cx)
            || !gesture_current
            || source_window.window_handle().window_id() != receipt.source_window
            || source_window.has_active_dialog(cx)
            || !source_window.is_window_active()
            || current_foreground_identity() != Some(receipt.source_native.identity)
        {
            self.cancel_calculation_pad_rehost(
                &editor,
                &receipt,
                "Calculation Pad's native source changed before its transition started.",
                cx,
            );
            return;
        }
        let (Some(root_window), Some(root_native)) = (self.root_window, self.native_window) else {
            self.cancel_calculation_pad_rehost(
                &editor,
                &receipt,
                "The launcher has no checked native window; Calculation Pad stayed in its current host.",
                cx,
            );
            return;
        };
        if !native_window_is_valid(root_native) {
            self.cancel_calculation_pad_rehost(
                &editor,
                &receipt,
                "The launcher native window could not be verified; Calculation Pad stayed in its current host.",
                cx,
            );
            return;
        }
        let Some(operation) = self.restart_admission.admit() else {
            self.cancel_calculation_pad_rehost(
                &editor,
                &receipt,
                "Calculation Pad cannot change windows while the launcher is restarting.",
                cx,
            );
            return;
        };
        let transition_guard = editor.read(cx).transition_guard();
        let root = cx.entity().downgrade();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let editor_for_task = editor.clone();
        let tool_key = self.calculation_pad_tool_key;

        match target {
            Presentation::Attached => {
                if receipt.source_mode != Presentation::Popout
                    || receipt.source_window == root_window.window_id()
                {
                    self.cancel_calculation_pad_rehost(
                        &editor,
                        &receipt,
                        "Calculation Pad is not hosted in a separate native window.",
                        cx,
                    );
                    return;
                }
                let Some(host_receipt) = editor.read(cx).native_host_receipt() else {
                    self.cancel_calculation_pad_rehost(
                        &editor,
                        &receipt,
                        "Calculation Pad's native host changed before docking.",
                        cx,
                    );
                    return;
                };
                if host_receipt.window != receipt.source_window
                    || !self.calculation_pad_native_host_is_current(
                        &host_receipt,
                        receipt.source_window,
                        receipt.source_native,
                    )
                {
                    self.cancel_calculation_pad_rehost(
                        &editor,
                        &receipt,
                        "Activate this Calculation Pad window before docking it.",
                        cx,
                    );
                    return;
                }
                receipt.destination_window = root_window.window_id();
                let prepared =
                    update_kit_window_content(root_window, &editor, cx, |view, window, cx| {
                        view.prepare_transition_destination(receipt.clone(), window, cx)
                    });
                let prepare_error = match prepared {
                    Ok(Ok(())) => None,
                    Ok(Err(error)) => Some(error),
                    Err(error) => Some(format!(
                        "Could not prepare docked Calculation Pad editors: {error}"
                    )),
                };
                if let Some(error) = prepare_error {
                    self.cancel_calculation_pad_rehost(&editor, &receipt, error, cx);
                    return;
                }
                let gesture = hash_dock::Gesture {
                    source: receipt.source_native,
                    foreground_authorized: current_foreground_identity()
                        == Some(receipt.source_native.identity),
                    visibility_revision: visibility.request_revision.load(Ordering::Acquire),
                };
                let Some((signal, accepted_revision)) =
                    visibility.request_calculation_pad_visible(gesture, receipt.clone())
                else {
                    self.cancel_calculation_pad_rehost(
                        &editor,
                        &receipt,
                        "The launcher could not accept the checked Calculation Pad Dock request.",
                        cx,
                    );
                    return;
                };
                let worker_visibility = visibility.clone();
                let worker_root = root.clone();
                let worker_admission = admission.clone();
                let worker_transition_guard = Arc::clone(&transition_guard);
                cx.spawn(async move |_, cx| {
                    let _operation = operation;
                    let notified = signal.wait().await;
                    let accepted = accepted_revision.load(Ordering::Acquire);
                    let positive = notified
                        && accepted != 0
                        && accepted == worker_visibility.request_revision.load(Ordering::Acquire)
                        && !worker_visibility.has_current_established_request()
                        && worker_visibility.is_current_visible_revision(accepted, root_native)
                        && current_foreground_identity() == Some(root_native.identity)
                        && native_window_is_valid(receipt.source_native)
                        && !worker_admission.is_fenced()
                        && worker_root.update(cx, |root, cx| {
                            root.calculation_pad_transition_owner_current(&editor_for_task, &receipt, cx)
                                && root.calculation_pad_native_host_is_current(
                                    &host_receipt,
                                    receipt.source_window,
                                    receipt.source_native,
                                )
                                && editor_for_task.read(cx).transition_destination_prepared(
                                    &receipt,
                                    root_window.window_id(),
                                )
                        }).unwrap_or(false);
                    let committed = if positive {
                        worker_root.update(cx, |root, cx| {
                            if worker_transition_guard.load(Ordering::Acquire) != receipt.transition
                                || !root.calculation_pad_transition_owner_current(&editor_for_task, &receipt, cx)
                                || !worker_visibility.is_current_visible_revision(accepted, root_native)
                                || current_foreground_identity() != Some(root_native.identity)
                                || root.restart_admission.is_fenced()
                                || !editor_for_task.read(cx).transition_destination_prepared(&receipt, root_window.window_id())
                            {
                                return Err("Calculation Pad Dock was superseded before its checked host switch.".to_owned());
                            }
                            let workspace_mount = editor_for_task.read(cx).floating_mount_identity();
                            let committed_receipt = editor_for_task.update(cx, |view, cx| {
                                view.commit_transition(
                                    &receipt,
                                    Presentation::Attached,
                                    root_window,
                                    root_native,
                                    None,
                                    true,
                                    cx,
                                )
                            })?;
                            root.floating_workspace.mount(
                                floating_workspace::CALCULATION_PAD_WINDOW,
                                workspace_mount,
                            );
                            root.drain_calculation_pad_native_geometry(cx, true);
                            let Some(old_host) = root.calculation_pad_native_host.remove_current(&host_receipt) else {
                                return Err("Calculation Pad native host changed during its accepted Dock switch.".to_owned());
                            };
                            #[cfg(windows)]
                            root.queue_window_level(cx);
                            root.calculation_pad_retiring_windows.push(RetiringHashWindow {
                                window: old_host.window,
                                native_window: Some(old_host.native),
                            });
                            old_host.view.update(cx, |host, _| host.set_editor(None));
                            root.remember_host_presentation("calculation-pad", RememberedPresentation::Docked, cx);
                            cx.notify();
                            Ok((old_host, committed_receipt))
                        }).ok().and_then(Result::ok)
                    } else {
                        None
                    };
                    if let Some((old_host, committed_receipt)) = committed {
                        if let Some(root_view) = worker_root.upgrade() {
                            let _ = update_kit_window_content(
                                root_window,
                                &root_view,
                                cx,
                                |root, window, cx| {
                                    root.restore_calculation_pad_focus_after_dock(
                                        &editor_for_task,
                                        &committed_receipt,
                                        focus,
                                        accepted,
                                        root_native,
                                        window,
                                        cx,
                                    )
                                },
                            );
                        }
                        let retiring = RetiringHashWindow { window: old_host.window, native_window: Some(old_host.native) };
                        let retired = remove_and_wait_for_hash_window(cx, retiring).await;
                        if !retired {
                            let _ = worker_root.update(cx, |root, cx| {
                                if let Some(view) = &root.calculation_pad_view {
                                    view.update(cx, |view, cx| {
                                view.report_host_message(
                                    "Calculation Pad was docked, but its previous native window has not retired.",
                                    cx,
                                );
                                    });
                                }
                            });
                        }
                        if retired {
                            let closed = old_host.window.window_id();
                            let _ = worker_root.update(cx, |root, cx| {
                                root.calculation_pad_retiring_windows.retain(|item| item.window.window_id() != closed);
                                cx.notify();
                            });
                        }
                    } else {
                        let message = if !notified || accepted == 0 || !positive {
                            "The launcher could not confirm the Calculation Pad Dock reveal. The native editor remains open and editable.".to_owned()
                        } else {
                            "Calculation Pad could not complete the checked Dock switch. The native editor remains open and editable.".to_owned()
                        };
                        let _ = worker_root.update(cx, |root, cx| {
                            root.cancel_calculation_pad_rehost(&editor_for_task, &receipt, message, cx);
                            cx.notify();
                        });
                    }
                }).detach();
            }
            Presentation::Popout => {
                if receipt.source_mode != Presentation::Attached
                    || receipt.source_window != root_window.window_id()
                    || self.native_window != Some(receipt.source_native)
                    || self.calculation_pad_native_host.get().is_some()
                {
                    self.cancel_calculation_pad_rehost(
                        &editor,
                        &receipt,
                        "Calculation Pad source changed before its popout could be prepared.",
                        cx,
                    );
                    return;
                }
                let window_size = NATIVE_DEFAULT_SIZE;
                let title = "Calculation Pad";
                let gesture_guard = editor.read(cx).gesture_worker_guard();
                cx.spawn(async move |_, cx| {
                    let _operation = operation;
                    let geometry = root.update(cx, |root, _| {
                        root.utility_size_store.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .effective_native_geometry(tool_key)
                    }).ok().flatten();
                    let editor_for_build = editor_for_task.clone();
                    let root_for_build = root.clone();
                    let receipt_for_build = receipt.clone();
                    let options = cx.update(|app| WindowOptions {
                        window_bounds: Some(WindowBounds::centered(size(px(window_size.0), px(window_size.1)), app)),
                        window_min_size: Some(size(px(NATIVE_MINIMUM_SIZE.0), px(NATIVE_MINIMUM_SIZE.1))),
                        titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
                        show: false,
                        focus: false,
                        ..Default::default()
                    });
                    let opened = cx.update(|app| gpui_kit::open_window(options, app, move |window, app| {
                        let native = checked_native_window(window).ok().flatten();
                        let mut destination_receipt = receipt_for_build.clone();
                        destination_receipt.destination_window = window.window_handle().window_id();
                        let setup_error = if native.is_none() {
                            Some("Calculation Pad popout did not provide a checked Windows handle.".to_owned())
                        } else {
                            editor_for_build.update(app, |view, cx| {
                                view.prepare_transition_destination(destination_receipt, window, cx)
                            }).err()
                        };
                        let host_receipt = HostReceipt {
                            mount: receipt_for_build.mount.clone(),
                            transition: receipt_for_build.transition,
                            presentation: receipt_for_build.source_presentation.wrapping_add(1).max(1),
                            window: window.window_handle().window_id(),
                        };
                        let close_root = root_for_build.clone();
                        let body_scroll = editor_for_build.read(app).floating_body_scroll_handle();
                        window.on_window_should_close(app, move |window, app| {
                            let Some(root) = close_root.upgrade() else { return true; };
                            let editor = root.update(app, |root, _| {
                                root.calculation_pad_native_host.current(
                                    &host_receipt,
                                    window.window_handle().window_id(),
                                ).and_then(|_| root.calculation_pad_view.clone())
                            });
                            let Some(editor) = editor else { return true; };
                            let close_receipt = host_receipt.clone();
                            window.defer(app, move |window, app| {
                                let _ = editor.update(app, |view, cx| {
                                    view.request_native_close(&close_receipt, window, cx);
                                });
                            });
                            false
                        });
                        app.new(|_| CalculationPadNativeWindow {
                            transition: receipt_for_build.transition,
                            native,
                            setup_error,
                            editor: None,
                            body_scroll,
                        })
                    }));
                    let (candidate_window, candidate_view) = match opened {
                        Ok(opened) => opened,
                        Err(error) => {
                            let _ = root.update(cx, |root, cx| root.cancel_calculation_pad_rehost(
                                &editor_for_task,
                                &receipt,
                                format!("Could not open Calculation Pad popout: {error}"),
                                cx,
                            ));
                            return;
                        }
                    };
                    let (candidate_native, setup_error) = cx.update(|app| {
                        let host = candidate_view.read(app);
                        (host.native, host.setup_error.clone())
                    });
                    let Some(candidate_native) = candidate_native.filter(|native| native_window_is_valid(*native)) else {
                        let _ = candidate_window.update(cx, |_, window, _| window.remove_window());
                        let message = setup_error.unwrap_or_else(|| "Calculation Pad popout has no checked native window.".into());
                        let _ = root.update(cx, |root, cx| root.cancel_calculation_pad_rehost(&editor_for_task, &receipt, message, cx));
                        return;
                    };
                    let mut destination_receipt = receipt.clone();
                    destination_receipt.destination_window = candidate_window.window_id();
                    let prepared = setup_error.is_none()
                        && cx.update(|app| editor_for_task.read(app).transition_destination_prepared(&destination_receipt, candidate_window.window_id()));
                    if !prepared {
                        let _ = candidate_window.update(cx, |_, window, _| window.remove_window());
                        let message = setup_error.unwrap_or_else(|| "Could not prepare Calculation Pad's five destination editors.".into());
                        let _ = root.update(cx, |root, cx| root.cancel_calculation_pad_rehost(&editor_for_task, &receipt, message, cx));
                        return;
                    }
                    let source_current = root.update(cx, |root, cx| {
                        let gesture_current = gesture_guard.as_ref().is_none_or(|(gesture, lease)| {
                            gesture.worker_current(&root.root_visibility) && lease.load(Ordering::Acquire)
                                && root_window.update(cx, |_, window, app| {
                                    let modal = window.has_active_dialog(app);
                                    editor_for_task.read(app).gesture_source_current(root, window, app, modal)
                                }).unwrap_or(false)
                        });
                        root.calculation_pad_transition_source_current(&editor_for_task, &receipt, cx)
                            && gesture_current
                            && root.root_window.is_some_and(|root| root.window_id() == receipt.source_window)
                            && root.native_window == Some(receipt.source_native)
                    }).unwrap_or(false)
                        && receipt.source_visibility_revision == visibility.request_revision.load(Ordering::Acquire)
                        && current_foreground_identity() == Some(receipt.source_native.identity)
                        && !admission.is_fenced();
                    let restored = source_current && checked_geometry_target(candidate_native)
                        .is_some_and(|target| restore_native_window_geometry(target, geometry,
                            (NATIVE_MINIMUM_SIZE.0 as i32, NATIVE_MINIMUM_SIZE.1 as i32), 1.0).is_ok());
                    let activated = restored
                        && set_native_window_visible(candidate_native, true).is_ok()
                        && current_foreground_identity() == Some(receipt.source_native.identity)
                        && activate_for_secondary_window_if(
                            &transition_guard,
                            receipt.transition,
                            candidate_native,
                            Some(receipt.source_native.identity),
                            &|| {
                                transition_guard.load(Ordering::Acquire) == receipt.transition
                                    && gesture_guard.as_ref().is_none_or(|(gesture, lease)|
                                        lease.load(Ordering::Acquire) && gesture.worker_current(&visibility))
                                    && visibility.request_revision.load(Ordering::Acquire) == receipt.source_visibility_revision
                                    && current_foreground_identity() == Some(receipt.source_native.identity)
                                    && native_window_is_valid(receipt.source_native)
                                    && native_window_is_valid(candidate_native)
                                    && !admission.is_fenced()
                            },
                        )
                        && current_foreground_identity() == Some(candidate_native.identity)
                        && native_window_is_valid(candidate_native);
                    if !activated {
                        let _ = candidate_window.update(cx, |_, window, _| window.remove_window());
                        if current_foreground_identity() == Some(candidate_native.identity)
                            && native_window_is_valid(receipt.source_native)
                        {
                            let _ = activate_native_window(receipt.source_native);
                        }
                        let message = if !restored {
                            "Calculation Pad popout geometry could not be checked or restored; the attached editor remains available.".to_owned()
                        } else {
                            "Calculation Pad popout could not activate from its checked source window; the attached editor remains available.".to_owned()
                        };
                        let _ = root.update(cx, |root, cx| root.cancel_calculation_pad_rehost(&editor_for_task, &receipt, message, cx));
                        return;
                    }
                    let liveness = Arc::new(AtomicBool::new(true));
                    let committed = root.update(cx, |root, cx| {
                        let source_current = root.calculation_pad_transition_owner_current(&editor_for_task, &receipt, cx)
                            && editor_for_task.read(cx).gesture_open_current(root, cx)
                            && gesture_guard.as_ref().is_none_or(|(gesture, _)| gesture.worker_current(&visibility))
                            && root.root_window.is_some_and(|root| root.window_id() == receipt.source_window)
                            && root.native_window == Some(receipt.source_native)
                            && visibility.request_revision.load(Ordering::Acquire) == receipt.source_visibility_revision
                            && current_foreground_identity() == Some(candidate_native.identity)
                            && native_window_is_valid(candidate_native)
                            && root.calculation_pad_native_host.get().is_none()
                            && !root.restart_admission.is_fenced();
                        if !source_current || !editor_for_task.read(cx).transition_destination_prepared(&destination_receipt, candidate_window.window_id()) {
                            return Err("Calculation Pad source changed before its popout switch.".to_owned());
                        }
                        let expected_host_receipt = HostReceipt {
                            mount: receipt.mount.clone(),
                            transition: receipt.transition,
                            presentation: receipt.source_presentation.wrapping_add(1).max(1),
                            window: candidate_window.window_id(),
                        };
                        let geometry_owner = utility_mount::MountOwner::default();
                        let geometry_mount = geometry_owner.attach();
                        let geometry = utility_host::ShellGeometry::attach(
                            candidate_native,
                            tool_key,
                            geometry_mount,
                            Arc::clone(&root.hash_geometry_sequence),
                            Arc::clone(&root.hash_wake_signal),
                        ).ok();
                        let geometry_unavailable = geometry.is_none();
                        let subscription = root.observe_calculation_pad_native_close(
                            candidate_window,
                            candidate_native,
                            expected_host_receipt.clone(),
                            cx,
                        );
                        let host = NativeHost {
                            window: candidate_window,
                            native: candidate_native,
                            view: candidate_view.clone(),
                            receipt: expected_host_receipt.clone(),
                            liveness: Arc::clone(&liveness),
                            geometry_owner,
                            geometry,
                            _window_closed_subscription: subscription,
                        };
                        if let Err(host) = root.calculation_pad_native_host.install_if_empty(host) {
                            host.view.update(cx, |host, _| host.set_editor(None));
                            return Err("A newer Calculation Pad native host replaced the candidate.".to_owned());
                        }
                        let committed_receipt = editor_for_task.update(cx, |view, cx| {
                            view.commit_transition(
                                &destination_receipt,
                                Presentation::Popout,
                                candidate_window,
                                candidate_native,
                                Some(Arc::clone(&liveness)),
                                true,
                                cx,
                            )
                        });
                        let committed_receipt = match committed_receipt {
                            Ok(committed_receipt)
                                if host_receipt_current(
                                    &expected_host_receipt,
                                    &committed_receipt,
                                    candidate_window.window_id(),
                                ) => committed_receipt,
                            Ok(_) => {
                                if let Some(host) = root.calculation_pad_native_host.remove_exact(&expected_host_receipt) {
                                    host.view.update(cx, |host, _| host.set_editor(None));
                                }
                                return Err("Calculation Pad popout receipt changed during its host switch.".to_owned());
                            }
                            Err(error) => {
                                if let Some(host) = root.calculation_pad_native_host.remove_exact(&expected_host_receipt) {
                                    host.view.update(cx, |host, _| host.set_editor(None));
                                }
                                return Err(error);
                            }
                        };
                        #[cfg(windows)]
                        root.watch_utility_level(candidate_window, Some(candidate_native), |root, id, native, app| {
                            root.calculation_pad_view.as_ref().is_some_and(|view| {
                                view.read(app).native_host_receipt().is_some_and(|receipt|
                                    root.calculation_pad_native_host_is_current(&receipt, id, native))
                            })
                        }, cx);
                        root.floating_workspace.unmount(floating_workspace::CALCULATION_PAD_WINDOW);
                        candidate_view.update(cx, |host, _| host.set_editor(Some(editor_for_task.clone())));
                        if geometry_unavailable {
                            editor_for_task.update(cx, |view, cx| view.report_host_message(
                                "Calculation Pad is open, but native move and resize persistence is unavailable.",
                                cx,
                            ));
                        }
                        root.remember_host_presentation("calculation-pad", RememberedPresentation::Popout, cx);
                        cx.notify();
                        Ok(committed_receipt)
                    }).ok().and_then(Result::ok);
                    if let Some(host_receipt) = committed {
                        let gesture_settled = gesture_guard.as_ref().is_none_or(|(gesture, _)| {
                            root.update(cx, |root, cx| gesture.current(root, cx)
                                && root.calculation_pad_native_host_is_current(&host_receipt, candidate_window.window_id(), candidate_native)
                                && current_foreground_identity() == Some(candidate_native.identity)).unwrap_or(false)
                        });
                        let _ = update_kit_window_content(candidate_window, &editor_for_task, cx, |view, window, cx| {
                            if window.window_handle().window_id() == candidate_window.window_id()
                                && (gesture_guard.is_none() || gesture_settled && window.is_window_active()
                                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu")) {
                                view.finish_popout_mount(&host_receipt, focus, window, cx);
                            }
                        });
                    } else {
                        let _ = candidate_window.update(cx, |_, window, _| window.remove_window());
                        if current_foreground_identity() == Some(candidate_native.identity)
                            && native_window_is_valid(receipt.source_native)
                        {
                            let _ = activate_native_window(receipt.source_native);
                        }
                        let _ = root.update(cx, |root, cx| root.cancel_calculation_pad_rehost(
                            &editor_for_task,
                            &receipt,
                            "Calculation Pad popout could not commit; the attached editor remains available.",
                            cx,
                        ));
                    }
                }).detach();
            }
        }
    }

    #[cfg(not(windows))]
    pub(super) fn start_calculation_pad_rehost(
        &mut self,
        editor: Entity<calculation_pad::CalculationPadView>,
        receipt: TransitionReceipt,
        _target: Presentation,
        _focus: FocusTarget,
        _source_window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_calculation_pad_rehost(
            &editor,
            &receipt,
            "Native Calculation Pad windows are available on Windows only.",
            cx,
        );
    }

    fn observe_calculation_pad_native_close(
        &mut self,
        window: AnyWindowHandle,
        native: NativeWindow,
        receipt: HostReceipt,
        cx: &mut Context<RootWindow>,
    ) -> Subscription {
        let owner = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        let id = window.window_id();
        cx.on_window_closed(move |app, closed| {
            if closed != id { return; }
            let Some(operation) = admission.admit() else { return; };
            let task_owner = owner.clone();
            let receipt = receipt.clone();
            let _ = owner.update(app, move |root, cx| {
                if !root.calculation_pad_native_host.mark_lost(&receipt, closed, native) {
                    return;
                }
                root.calculation_pad_retiring_windows.push(RetiringHashWindow {
                    window,
                    native_window: Some(native),
                });
                let task_owner = task_owner.clone();
                cx.spawn(async move |_, cx| {
                    let _operation = operation;
                    loop {
                        let Some(root) = task_owner.upgrade() else { return; };
                        let pending = root.update(cx, |root, cx| {
                            root.calculation_pad_native_host.get().is_some_and(|host| {
                                host_receipt_matches_exact(&receipt, &host.receipt)
                                    && host.receipt.window == closed
                                    && host.native == native
                                    && !host.liveness.load(Ordering::Acquire)
                            }) && root.calculation_pad_view.as_ref().is_some_and(|view| {
                                let view = view.read(cx);
                                view.native_host_receipt().is_some_and(|current| {
                                    host_receipt_current(&receipt, &current, closed)
                                })
                                    && lost_host_waits_for_settlement(
                                        view.transition_pending(),
                                        view.has_issued_host_work(),
                                    )
                            })
                        });
                        if !native_window_is_valid(native) && !pending {
                            break;
                        }
                        cx.background_executor().timer(Duration::from_millis(40)).await;
                    }
                    let Some(root) = task_owner.upgrade() else { return; };
                    let _ = root.update(cx, |root, cx| {
                        let Some(editor) = root.calculation_pad_view.clone() else {
                            root.remove_lost_calculation_pad_host(&receipt, window, native, cx);
                            return;
                        };
                        let host_is_exact = root.calculation_pad_native_host.get().is_some_and(|host| {
                            host_receipt_matches_exact(&receipt, &host.receipt)
                                && host.receipt.window == closed
                                && host.native == native
                                && !host.liveness.load(Ordering::Acquire)
                        });
                        let view = editor.read(cx);
                        let current = host_is_exact
                            && view.native_host_receipt().is_some_and(|current| {
                                lost_host_recovery_current(
                                    &receipt,
                                    &current,
                                    closed,
                                    view.presentation(),
                                    view.open,
                                    view.transition_pending(),
                                    view.has_issued_host_work(),
                                )
                            });
                        if !current {
                            root.remove_lost_calculation_pad_host(&receipt, window, native, cx);
                            return;
                        }
                        let Some(root_window) = root.root_window else { return; };
                        let transition = editor.update(cx, |view, cx| view.begin_lost_host_recovery(&receipt, root_window.window_id(), cx));
                        if let Err(error) = transition {
                            editor.update(cx, |view, cx| view.report_host_message(
                                format!("Calculation Pad's native window closed, but recovery could not start: {error}"),
                                cx,
                            ));
                            return;
                        }
                        let mut recovery = transition.unwrap();
                        recovery.destination_window = root_window.window_id();
                        let prepared = update_kit_window_content(root_window, &editor, cx, |view, window, cx| {
                            view.prepare_recovery_destination(recovery.clone(), window, cx)
                        });
                        if !matches!(prepared, Ok(Ok(()))) {
                            editor.update(cx, |view, cx| {
                                view.cancel_transition(recovery.transition, "Calculation Pad's retained draft is still available, but launcher recovery could not prepare its controls.", cx);
                            });
                            root.remove_lost_calculation_pad_host(&receipt, window, native, cx);
                            return;
                        }
                        let Some(root_native) = root.native_window.filter(|native| native_window_is_valid(*native)) else {
                            return;
                        };
                        let workspace_mount = editor.read(cx).floating_mount_identity();
                        let committed = editor.update(cx, |view, cx| {
                            view.commit_transition(&recovery, Presentation::Attached, root_window, root_native, None, true, cx)
                        });
                        if let Err(error) = committed {
                            editor.update(cx, |view, cx| view.report_host_message(
                                format!("Calculation Pad's window closed, but its retained draft could not be attached: {error}"),
                                cx,
                            ));
                            return;
                        }
                        root.floating_workspace.mount(floating_workspace::CALCULATION_PAD_WINDOW, workspace_mount);
                        root.remove_lost_calculation_pad_host(&receipt, window, native, cx);
                        editor.update(cx, |view, cx| view.report_unexpected_host_recovery(cx));
                        cx.notify();
                    });
                }).detach();
            });
        })
    }

    fn remove_lost_calculation_pad_host(
        &mut self,
        receipt: &HostReceipt,
        window: AnyWindowHandle,
        native: NativeWindow,
        cx: &mut Context<Self>,
    ) {
        let exact = self.calculation_pad_native_host.get().is_some_and(|host| {
            host_receipt_matches_exact(receipt, &host.receipt)
                && host.receipt.window == receipt.window
                && host.native == native
        });
        if exact {
            self.drain_calculation_pad_native_geometry(cx, true);
            if let Some(host) = self.calculation_pad_native_host.remove_exact(receipt) {
                host.view.update(cx, |host, _| host.set_editor(None));
            }
        }
        self.calculation_pad_retiring_windows.retain(|retiring| {
            retiring.window.window_id() != window.window_id()
                || retiring.native_window != Some(native)
        });
        cx.notify();
    }

    pub(super) fn drain_calculation_pad_native_geometry(
        &mut self,
        cx: &mut Context<Self>,
        detach: bool,
    ) {
        let Some(host) = self.calculation_pad_native_host.get_mut() else { return; };
        let receipt = host.receipt.clone();
        let native = host.native;
        let sample = host.geometry.as_ref().and_then(utility_host::ShellGeometry::take);
        let pending_reset = if detach { None } else {
            host.geometry.as_mut().and_then(utility_host::ShellGeometry::take_ready_reset)
        };
        if detach { drop(host.geometry.take()); }
        if let Some((sample, factory)) = sample {
            let mut store = self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let factory = if store.native_reset_size_is_current(self.calculation_pad_tool_key) {
                utility_host::reset_factory_outer_size(native, NATIVE_DEFAULT_SIZE)
            } else {
                store.effective_native_geometry(self.calculation_pad_tool_key).is_none().then_some(factory).flatten()
            };
            let result = store.observe_native_geometry(self.calculation_pad_tool_key, sample, factory);
            drop(store);
            match result {
                Ok(Some(_)) => self.start_utility_size_ack_poll(cx),
                Err(error) => {
                    if let Some(view) = self.calculation_pad_view.clone() {
                        let message =
                            format!("Could not save Calculation Pad window geometry: {error}");
                        view.update(cx, |view, cx| {
                            if view.native_host_receipt().is_some_and(|host| {
                                host_receipt_current(&receipt, &host, receipt.window)
                            }) {
                                view.report_host_message(message, cx);
                            }
                        });
                    }
                }
                _ => {}
            }
        }
        if let Some(revision) = pending_reset {
            self.schedule_dedicated_native_reset(utility_host::DedicatedResetHost::CalculationPad, revision, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FocusTarget, HostReceipt, Presentation, TransitionReceipt, host_receipt_current,
        lost_host_recovery_current, lost_host_waits_for_settlement,
        positive_dock_ack_current, reset_receipts_current, transition_receipt_current,
    };
    use crate::gpui_frontend::{floating_workspace::MountIdentity, utility_mount::MountOwner};
    use gpui_kit::WindowId;
    use std::sync::{Arc, atomic::AtomicBool};

    fn native(hwnd: usize) -> crate::gpui_frontend::NativeWindow {
        crate::gpui_frontend::NativeWindow {
            identity: crate::gpui_frontend::ForegroundIdentity {
                hwnd,
                process_id: 2,
                thread_id: 3,
            },
        }
    }

    #[test]
    fn retained_raise_cannot_finish_a_superseding_delivery() {
        let mut host = super::HostOwner::default();
        assert!(!host.reveal_current(0));
        let first = host.begin_reveal();
        let second = host.begin_reveal();
        assert!(!host.reveal_current(first));
        assert!(!host.finish_reveal(first));
        assert!(host.reveal_current(second));
        assert!(host.finish_reveal(second));
        assert!(!host.reveal_current(second));
        assert!(!host.finish_reveal(second));
    }

    #[::core::prelude::v1::test]
    fn native_reset_checks_geometry_and_editor_mounts_independently() {
        let geometry_owner = MountOwner::default();
        let editor_owner = MountOwner::default();
        let geometry = geometry_owner.attach();
        let editor = editor_owner.attach();
        assert!(!geometry.matches(&editor));
        let window = WindowId::from(11);
        let host = HostReceipt { mount: editor.clone(), transition: 4, presentation: 2, window };
        assert!(reset_receipts_current(&geometry, &geometry, &host, &host, window));
        let replacement_geometry = geometry_owner.attach();
        assert!(!reset_receipts_current(&geometry, &replacement_geometry, &host, &host, window));
        let host = HostReceipt { mount: editor_owner.attach(), ..host };
        let replaced_host = HostReceipt { mount: editor_owner.attach(), ..host.clone() };
        assert!(!reset_receipts_current(&replacement_geometry, &replacement_geometry, &host, &replaced_host, window));
        assert!(!reset_receipts_current(&replacement_geometry, &replacement_geometry, &replaced_host, &replaced_host, WindowId::from(12)));
    }

    #[test]
    fn calculation_pad_transition_receipts_bind_mount_source_and_destination() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let source = WindowId::from(10);
        let destination = WindowId::from(11);
        let issued = TransitionReceipt {
            mount: mount.clone(),
            transition: 4,
            source_mode: Presentation::Attached,
            source_presentation: 2,
            source_window: source,
            source_native: native(1),
            source_visibility_revision: 1,
            destination_window: destination,
        };
        assert!(transition_receipt_current(
            &issued,
            4,
            Presentation::Attached,
            2,
            &mount,
            source,
            destination
        ));
        assert!(!transition_receipt_current(
            &issued,
            5,
            Presentation::Attached,
            2,
            &mount,
            source,
            destination
        ));
        assert!(!transition_receipt_current(
            &issued,
            4,
            Presentation::Popout,
            2,
            &mount,
            source,
            destination
        ));
        assert!(!transition_receipt_current(
            &issued,
            4,
            Presentation::Attached,
            3,
            &mount,
            source,
            destination
        ));
        assert!(!transition_receipt_current(
            &issued,
            4,
            Presentation::Attached,
            2,
            &mount,
            destination,
            source
        ));
        let next_mount = owner.attach();
        assert!(!transition_receipt_current(
            &issued,
            4,
            Presentation::Attached,
            2,
            &next_mount,
            source,
            destination
        ));
    }

    #[test]
    fn calculation_pad_host_receipts_reject_stale_window_and_generation() {
        let mount = MountOwner::default().attach();
        let current = HostReceipt {
            mount: mount.clone(),
            transition: 7,
            presentation: 8,
            window: WindowId::from(9),
        };
        assert!(host_receipt_current(&current, &current, current.window));
        assert!(!host_receipt_current(
            &current,
            &current,
            WindowId::from(10)
        ));
        let newer = HostReceipt {
            transition: 8,
            ..current.clone()
        };
        assert!(!host_receipt_current(&current, &newer, current.window));
        assert_ne!(FocusTarget::Source, FocusTarget::SaveAs);
        let _ = Arc::new(AtomicBool::new(true));
        let _ = MountIdentity {
            generation: 1,
            session_epoch: 0,
        };
    }

    #[test]
    fn calculation_pad_dock_needs_a_positive_current_reveal() {
        assert!(positive_dock_ack_current(
            12, 12, false, true, true, true, true, true
        ));
        assert!(!positive_dock_ack_current(
            0, 12, false, true, true, true, true, true
        ));
        assert!(!positive_dock_ack_current(
            12, 13, false, true, true, true, true, true
        ));
        assert!(!positive_dock_ack_current(
            12, 12, true, true, true, true, true, true
        ));
        assert!(!positive_dock_ack_current(
            12, 12, false, false, true, true, true, true
        ));
        assert!(!positive_dock_ack_current(
            12, 12, false, true, false, true, true, true
        ));
        assert!(!positive_dock_ack_current(
            12, 12, false, true, true, false, true, true
        ));
        assert!(!positive_dock_ack_current(
            12, 12, false, true, true, true, false, true
        ));
        assert!(!positive_dock_ack_current(
            12, 12, false, true, true, true, true, false
        ));
    }

    #[test]
    fn lost_calculation_pad_host_recovers_only_after_its_exact_work_settles() {
        let mount = MountOwner::default().attach();
        let receipt = HostReceipt {
            mount,
            transition: 21,
            presentation: 22,
            window: WindowId::from(23),
        };
        assert!(lost_host_recovery_current(
            &receipt,
            &receipt,
            receipt.window,
            Presentation::Popout,
            true,
            false,
            false,
        ));
        assert!(!lost_host_recovery_current(
            &receipt,
            &receipt,
            WindowId::from(24),
            Presentation::Popout,
            true,
            false,
            false,
        ));
        assert!(!lost_host_recovery_current(
            &receipt,
            &HostReceipt {
                transition: 20,
                ..receipt.clone()
            },
            receipt.window,
            Presentation::Popout,
            true,
            false,
            false,
        ));
        assert!(!lost_host_recovery_current(
            &receipt,
            &receipt,
            receipt.window,
            Presentation::Attached,
            true,
            false,
            false,
        ));
        assert!(!lost_host_recovery_current(
            &receipt,
            &receipt,
            receipt.window,
            Presentation::Popout,
            false,
            false,
            false,
        ));
        assert!(!lost_host_recovery_current(
            &receipt,
            &receipt,
            receipt.window,
            Presentation::Popout,
            true,
            true,
            false,
        ));
        assert!(!lost_host_recovery_current(
            &receipt,
            &receipt,
            receipt.window,
            Presentation::Popout,
            true,
            false,
            true,
        ));
    }

    #[test]
    fn lost_calculation_pad_host_waits_for_pending_dock_or_worker_settlement() {
        assert!(!lost_host_waits_for_settlement(false, false));
        assert!(lost_host_waits_for_settlement(true, false));
        assert!(lost_host_waits_for_settlement(false, true));
        assert!(lost_host_waits_for_settlement(true, true));
    }
}
