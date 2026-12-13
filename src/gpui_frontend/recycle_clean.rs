//! Admission and confirmation for the stock Recycle Bin Search result.
use super::*;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::recycle::RecyclePlugin;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Reviewing,
    Approved,
    Revoked,
}

#[derive(Default)]
pub(super) struct Owner {
    serial: u64,
    phase: Phase,
    effect: Option<(Arc<AtomicBool>, Arc<external_launch::EffectGate>)>,
}

impl Owner {
    fn begin(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.phase = Phase::Reviewing;
        self.serial
    }

    fn reviewing(&self, serial: u64) -> bool {
        self.serial == serial && self.phase == Phase::Reviewing
    }

    fn approve(&mut self, serial: u64) -> bool {
        if !self.reviewing(serial) {
            return false;
        }
        self.phase = Phase::Approved;
        true
    }

    fn take_approval(&mut self, serial: u64) -> bool {
        if self.serial != serial || self.phase != Phase::Approved {
            return false;
        }
        self.phase = Phase::Idle;
        true
    }

    fn dismiss(&mut self, serial: u64) -> bool {
        if self.serial != serial || !matches!(self.phase, Phase::Reviewing | Phase::Revoked) {
            return false;
        }
        self.phase = Phase::Idle;
        true
    }

    fn bind_effect(&mut self) -> (Arc<AtomicBool>, Arc<external_launch::EffectGate>) {
        self.retire();
        let authority = (
            Arc::new(AtomicBool::new(true)),
            Arc::new(external_launch::EffectGate::default()),
        );
        self.effect = Some(authority.clone());
        authority
    }

    pub(super) fn retire(&mut self) {
        // Linearize retirement against the worker's final claim. Once entered,
        // the Shell result still owns settlement through the pending permit.
        if let Some((catalog, gate)) = self.effect.take() {
            gate.revoke_pending();
            catalog.store(false, Ordering::Release);
        }
        // A stale open dialog must still accept its own Cancel and title Close.
        if self.phase != Phase::Idle {
            self.phase = Phase::Revoked;
        }
    }
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        parse_action(action),
        Ok(Command::Storage(StorageCommand::RecycleClean))
    ) && search_providers::search_routed(
        [&RecyclePlugin as &dyn Plugin],
        query,
        enabled,
        capabilities,
    )
    .iter()
    .any(|(name, row)| name == "recycle" && row == action)
}

fn explicit_activation(origin: LauncherResultActivationOrigin, source: ActivationSource) -> bool {
    matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    )
}

fn exact_result(
    results: &LauncherSearchResults,
    generation: u64,
    index: usize,
    query: &str,
    action: &Action,
) -> bool {
    results
        .resolve_result(generation, index, query)
        .is_some_and(|row| {
            matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "recycle")
                && row.action == *action
        })
}

struct Request {
    generation: u64,
    index: usize,
    epoch: u64,
    query: String,
    action: Action,
    source: ActivationSource,
    native: NativeWindow,
    revision: u64,
    focus: FocusHandle,
    require_confirmation: bool,
}

/// The originating Search row crosses the worker boundary without GPUI handles.
/// The external transport retains the exact focus, query and native window.
#[derive(Clone)]
pub(super) struct Delivery {
    generation: u64,
    index: usize,
    epoch: u64,
    generation_signal: Arc<AtomicU64>,
    epoch_signal: Arc<AtomicU64>,
    require_confirmation: bool,
    source: ActivationSource,
    query: String,
}

impl Delivery {
    fn matches(&self, query: &str, action: &Action, source: ActivationSource) -> bool {
        self.generation_signal.load(Ordering::Acquire) == self.generation
            && self.epoch_signal.load(Ordering::Acquire) == self.epoch
            && self.source == source
            && matches!(source, ActivationSource::Click | ActivationSource::Enter)
            && self.query == query
            && current_provider(query, action, None, None)
    }

    pub(super) fn claim(
        &self,
        gate: &external_launch::EffectGate,
        query: &str,
        action: &Action,
        source: ActivationSource,
        current: impl FnOnce() -> bool,
    ) -> bool {
        gate.claim(|| self.matches(query, action, source) && current())
    }

    pub(super) fn current(
        &self,
        root: &RootWindow,
        request: &external_launch::Request,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        let enabled = plugin_editor::effective_membership(
            root.enabled_plugins.as_ref(),
            root.plugin_membership_pending,
        );
        window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !root.dashboard_body_owned(cx)
            && root.require_confirm_destructive == self.require_confirmation
            && self.matches(&request.query, &request.action, request.source)
            && exact_result(
                &root.launcher_results,
                self.generation,
                self.index,
                &self.query,
                &request.action,
            )
            && current_provider(
                &self.query,
                &request.action,
                enabled.as_deref(),
                root.enabled_capabilities.as_ref(),
            )
    }
}

impl Request {
    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        let enabled = plugin_editor::effective_membership(
            root.enabled_plugins.as_ref(),
            root.plugin_membership_pending,
        );
        root.root_window
            .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && root.native_window == Some(self.native)
            && window.is_window_active()
            && !window.has_active_prompt()
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(
                &root.root_visibility,
                self.revision,
                Some(self.native),
                false,
            )
            && !root.restart_admission.is_fenced()
            && !root.external_launch.operation_pending()
            && root.require_confirm_destructive == self.require_confirmation
            && root.search_command_epoch == self.epoch
            && root.query.read(cx).value().as_str() == self.query
            && exact_result(
                &root.launcher_results,
                self.generation,
                self.index,
                &self.query,
                &self.action,
            )
            && current_provider(
                &self.query,
                &self.action,
                enabled.as_deref(),
                root.enabled_capabilities.as_ref(),
            )
    }
}

impl RootWindow {
    pub(super) fn start_recycle_clean(
        &mut self,
        generation: u64,
        index: usize,
        query: String,
        action: Action,
        source: ActivationSource,
        origin: LauncherResultActivationOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !explicit_activation(origin, source)
            || !self.launcher_result_activation_is_live(origin, window, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let (Some(native), Some(focus)) = (self.native_window, window.focused(cx)) else {
            return;
        };
        let request = Request {
            generation,
            index,
            epoch: self.search_command_epoch,
            query,
            action,
            source,
            native,
            revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            focus,
            require_confirmation: self.require_confirm_destructive,
        };
        if !request.current(self, window, cx)
            || !self.external_owner_is_current(Some(&request.focus), window, cx)
        {
            return;
        }
        self.fresh_search_enter = None;
        self.retire_search_jump_mode();
        if request.require_confirmation {
            self.review_recycle_clean(request, window, cx);
        } else {
            self.deliver_recycle_clean(&request, window, cx);
        }
    }

    fn deliver_recycle_clean(
        &mut self,
        request: &Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !request.current(self, window, cx)
            || window.has_active_dialog(cx)
            || !request.focus.is_focused(window)
            || !self.external_owner_is_current(Some(&request.focus), window, cx)
        {
            return;
        }
        let delivery = Delivery {
            generation: request.generation,
            index: request.index,
            epoch: request.epoch,
            generation_signal: self.launcher_results.generation_signal.clone(),
            epoch_signal: self.search_command_epoch_signal.clone(),
            require_confirmation: request.require_confirmation,
            source: request.source,
            query: request.query.clone(),
        };
        let (catalog, effect_gate) = self.recycle_clean.bind_effect();
        let guard = external_launch::OmniGuard {
            catalog,
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate,
            visibility: self.root_visibility.clone(),
            revision: request.revision,
            native: request.native,
            admission: self.restart_admission.clone(),
        };
        self.start_checked_recycle_clean(
            request.action.clone(),
            delivery,
            guard,
            request.query.clone(),
            request.source,
            window,
            cx,
        );
    }

    fn review_recycle_clean(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let serial = self.recycle_clean.begin();
        let request = Rc::new(request);
        let root = cx.entity().downgrade();
        let dialog_focus = cx.focus_handle();
        let close_focus = cx.focus_handle();
        let confirm_focus = cx.focus_handle();
        let cancel_focus = cx.focus_handle();
        let first = Cell::new(true);
        let blur = cx.on_focus_out(&dialog_focus, window, move |root, _, _, cx| {
            if root.recycle_clean.reviewing(serial) {
                root.recycle_clean.retire();
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, move |root, window, cx| {
            if !window.is_window_active() && root.recycle_clean.serial == serial {
                root.recycle_clean.retire();
                cx.notify();
            }
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            // Keep the focus guards alive for this dialog, including nested modals.
            let _guards = (&blur, &activation);
            if first.replace(false) {
                cancel_focus.focus(window, cx);
            }
            let valid = root.upgrade().is_some_and(|view| {
                let root = view.read(cx);
                root.recycle_clean.reviewing(serial) && request.current(root, window, cx)
            });
            let dismiss = {
                let root = root.clone();
                let focus = dialog_focus.clone();
                move |escape: bool, window: &mut Window, cx: &mut App| {
                    if !review_owns_focus(&focus, window, cx) {
                        return;
                    }
                    let _ = root.update(cx, |root, cx| {
                        if root.recycle_clean.dismiss(serial) {
                            if escape {
                                root.pane_escape_latched = true;
                                cx.stop_propagation();
                            }
                            window.close_dialog(cx);
                            cx.notify();
                        }
                    });
                }
            };
            let escape = dismiss.clone();
            let escape_action = dismiss.clone();
            let title_close = dismiss.clone();
            let keys = dialog_focus.clone();
            let confirm_owner = dialog_focus.clone();
            let buttons = if valid {
                vec![
                    confirm_focus.clone(),
                    cancel_focus.clone(),
                    close_focus.clone(),
                ]
            } else {
                vec![cancel_focus.clone(), close_focus.clone()]
            };
            let confirm_root = root.clone();
            let chosen = request.clone();
            let theme = appearance::current(cx);
            let metrics = theme.metrics;
            let palette = theme.palette;
            let text = appearance::to_hsla(palette.primary_text);
            let warning = appearance::to_hsla(palette.warning);
            let confirm = Button::new("recycle-clean-confirm")
                .small()
                .h(px(metrics.row_min_height))
                .track_focus(&confirm_focus)
                .tab_stop(true)
                .label("Confirm")
                .disabled(!valid)
                .on_click(move |_, window, cx| {
                    if !review_owns_focus(&confirm_owner, window, cx) {
                        return;
                    }
                    let _ = confirm_root.update(cx, |root, cx| {
                        if !chosen.current(root, window, cx)
                            || !root.recycle_clean.reviewing(serial)
                        {
                            return;
                        }
                        let Some(permit) = root.restart_admission.admit() else {
                            return;
                        };
                        if !root.recycle_clean.approve(serial) {
                            return;
                        }
                        // Kit restores the issuing focus when the dialog closes. Check
                        // that exact owner again before the launch worker takes over.
                        window.close_dialog(cx);
                        let weak = cx.entity().downgrade();
                        let chosen = chosen.clone();
                        window.defer(cx, move |window, cx| {
                            let _permit = permit;
                            let _ = weak.update(cx, |root, cx| {
                                if root.recycle_clean.take_approval(serial) {
                                    root.deliver_recycle_clean(&chosen, window, cx);
                                }
                            });
                        });
                    });
                });
            let title = div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .w_full()
                .h(px(
                    metrics.row_min_height + 2.0 * (metrics.panel_padding + metrics.stroke_width)
                ))
                .pr(px(metrics.row_min_height))
                .bg(appearance::to_hsla(palette.control_active_fill))
                .child(
                    Label::new("Confirm destructive action")
                        .text_size(px(metrics.heading_text_size)),
                )
                .child(
                    Button::new("recycle-clean-close")
                        .small()
                        .ghost()
                        .tab_stop(true)
                        .track_focus(&close_focus)
                        .absolute()
                        .right(px(metrics.panel_padding))
                        .size(px(28.0))
                        .px_0()
                        .accessibility_label("Close confirmation")
                        .child(
                            Label::new("×")
                                .id("recycle-clean-close-glyph")
                                .text_size(px(20.0)),
                        )
                        .on_click(move |_, window, cx| title_close(false, window, cx)),
                );
            let body = div()
                .flex()
                .flex_col()
                .p(px(metrics.window_padding))
                .gap(px(metrics.item_spacing_y))
                .child(
                    Label::new(if valid {
                        "Empty recycle bin"
                    } else {
                        "The Recycle Bin result changed. Cancel and search again."
                    })
                    .text_size(px(metrics.body_text_size))
                    .line_height(px(metrics.line_height)),
                )
                .child(
                    Label::new(format!("Triggered by {}", request.source.label()))
                        .text_size(px(metrics.small_text_size))
                        .line_height(px(metrics.small_text_size + metrics.item_spacing_y))
                        .text_color(text.opacity(0.65)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(metrics.item_spacing_x))
                        .child(div().size(px(7.0)).rounded_full().bg(warning))
                        .child(
                            Label::new("This action cannot be undone.")
                                .text_color(warning)
                                .text_size(px(metrics.body_text_size))
                                .line_height(px(metrics.line_height)),
                        ),
                )
                .child(
                    div()
                        .mt(px(metrics.section_spacing))
                        .mb(px((metrics.item_spacing_y - metrics.stroke_width).max(0.0)))
                        .h(px(metrics.stroke_width))
                        .bg(appearance::to_hsla(palette.control_border)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(metrics.item_spacing_x))
                        .child(div().relative().child(confirm).when(valid, |button| {
                            button.child(
                                div()
                                    .absolute()
                                    .left(px(2.0))
                                    .top(px(5.0))
                                    .bottom(px(5.0))
                                    .w(px(2.0))
                                    .rounded_full()
                                    .bg(appearance::to_hsla(palette.error)),
                            )
                        }))
                        .child(
                            Button::new("recycle-clean-cancel")
                                .small()
                                .h(px(metrics.row_min_height))
                                .track_focus(&cancel_focus)
                                .tab_stop(true)
                                .label("Cancel")
                                .on_click(move |_, window, cx| dismiss(false, window, cx)),
                        ),
                );
            dialog
                .centered()
                .width(px(340.0))
                .overlay(false)
                .overlay_closable(false)
                .keyboard(false)
                .close_button(false)
                .p_0()
                .min_h(px(0.0))
                .entrance(gpui_kit::component::dialog::DialogEntrance::Fade)
                .rounded(px(metrics.corner_radius))
                .overflow_hidden()
                .shadow_lg()
                .child(
                    div()
                        .id("recycle-clean-review")
                        .track_focus(&dialog_focus)
                        .flex()
                        .flex_col()
                        .bg(appearance::to_hsla(palette.window_surface))
                        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                            if !review_owns_focus(&keys, window, cx) {
                                return;
                            }
                            let key = event.keystroke.key.as_str();
                            let modifiers = event.keystroke.modifiers;
                            let is_escape = key == "escape" && modifiers == Modifiers::default();
                            if is_escape || event.is_held && matches!(key, "enter" | "space") {
                                window.prevent_default();
                                cx.stop_propagation();
                                if is_escape && !event.is_held {
                                    escape(true, window, cx);
                                }
                            } else if key == "tab"
                                && !modifiers.control
                                && !modifiers.alt
                                && !modifiers.platform
                            {
                                window.prevent_default();
                                cx.stop_propagation();
                                let current =
                                    buttons.iter().position(|button| button.is_focused(window));
                                let next = match (current, modifiers.shift) {
                                    (Some(index), true) => {
                                        (index + buttons.len() - 1) % buttons.len()
                                    }
                                    (Some(index), false) => (index + 1) % buttons.len(),
                                    (None, true) => buttons.len() - 1,
                                    (None, false) => 0,
                                };
                                buttons[next].focus(window, cx);
                            }
                        })
                        .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| {
                            escape_action(true, window, cx);
                        })
                        .child(title)
                        .child(body),
                )
        });
    }
}

fn review_owns_focus(focus: &FocusHandle, window: &mut Window, cx: &mut App) -> bool {
    window.is_window_active()
        && !window.has_active_prompt()
        && window.has_active_dialog(cx)
        && focus.contains_focused(window, cx)
        && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
        && !context_stack_has_primary(&window.context_stack(), "AlertDialog")
}

#[cfg(test)]
mod tests {
    use super::{
        ActivationSource, Arc, AtomicBool, AtomicU64, Delivery, ForegroundIdentity, HashMap,
        HashSet, LauncherResultActivationOrigin, LauncherResultOrigin, LauncherSearchResult,
        LauncherSearchResults, NativeWindow, Ordering, Owner, Plugin, RecyclePlugin,
        RestartAdmission, RootVisibility, WindowId, current_provider, exact_result,
        explicit_activation, external_launch, parse_installed_search_invocation,
    };

    #[test]
    fn recycle_clean_requires_explicit_current_stock_search_result() {
        let action = RecyclePlugin.search("rec").pop().unwrap();
        let plugins = HashSet::from(["recycle".to_owned()]);
        for query in ["rec", " ReC ", "!id:unrelated rec"] {
            assert!(
                current_provider(query, &action, Some(&plugins), None),
                "expected the stock row for {query:?}"
            );
        }
        for query in [
            "record",
            "rec extra",
            "!id:recycle:clean rec",
            "-id:unrelated rec",
        ] {
            assert!(
                !current_provider(query, &action, Some(&plugins), None),
                "unexpected stock row for {query:?}"
            );
        }
        assert!(!current_provider(
            "rec",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let denied = HashMap::from([("recycle".to_owned(), vec![])]);
        assert!(!current_provider(
            "rec",
            &action,
            Some(&plugins),
            Some(&denied)
        ));
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(!current_provider("rec", &forged, None, None));
        let mut results = LauncherSearchResults::default();
        results.generation = 5;
        results.query = "rec".into();
        results.actions.push(LauncherSearchResult {
            action: action.clone(),
            origin: LauncherResultOrigin::Provider("recycle".into()),
            display_label: None,
            hide_description: false,
        });
        assert!(exact_result(&results, 5, 0, "rec", &action));
        assert!(!exact_result(&results, 4, 0, "rec", &action));
        assert!(!exact_result(&results, 5, 1, "rec", &action));
        assert!(!exact_result(&results, 5, 0, "REC", &action));
        assert!(!exact_result(&results, 5, 0, "rec", &forged));
        results.actions[0].origin = LauncherResultOrigin::Saved;
        assert!(!exact_result(&results, 5, 0, "rec", &action));
        use LauncherResultActivationOrigin::*;
        assert!(explicit_activation(
            DeferredSearchEnter,
            ActivationSource::Enter
        ));
        assert!(explicit_activation(ResultWidget, ActivationSource::Click));
        assert!(!explicit_activation(
            DeferredGesture,
            ActivationSource::Enter
        ));
        assert!(!explicit_activation(
            DashboardQuickTool,
            ActivationSource::Dashboard
        ));
        assert!(!explicit_activation(ResultWidget, ActivationSource::Macro));
        assert!(parse_installed_search_invocation(action, ActivationSource::Gesture).is_err());
    }

    #[test]
    fn recycle_clean_worker_claim_binds_row_epoch_source_and_retires_before_entry() {
        let mut owner = Owner::default();
        let action = RecyclePlugin.search("rec").pop().unwrap();
        let source = ActivationSource::Enter;
        let delivery = Delivery {
            generation: 3,
            index: 0,
            epoch: 8,
            generation_signal: Arc::new(AtomicU64::new(3)),
            epoch_signal: Arc::new(AtomicU64::new(8)),
            require_confirmation: true,
            source,
            query: "rec".into(),
        };
        let (catalog, gate) = owner.bind_effect();
        let current = || catalog.load(Ordering::Acquire);
        assert!(!delivery.claim(&gate, "REC", &action, source, current));
        assert!(!delivery.claim(&gate, "rec", &action, ActivationSource::Click, current));
        assert!(!delivery.claim(&gate, "rec", &action, source, || false));
        delivery.generation_signal.store(4, Ordering::Release);
        assert!(!delivery.claim(&gate, "rec", &action, source, current));
        delivery.generation_signal.store(3, Ordering::Release);
        delivery.epoch_signal.store(9, Ordering::Release);
        assert!(!delivery.claim(&gate, "rec", &action, source, current));
        delivery.epoch_signal.store(8, Ordering::Release);
        owner.retire();
        assert!(!current());
        assert!(!delivery.claim(&gate, "rec", &action, source, || true));
        let (_, gate) = owner.bind_effect();
        assert!(delivery.claim(&gate, "rec", &action, source, || true));
        owner.retire();
        assert!(gate.is_entered());
        assert!(!delivery.claim(&gate, "rec", &action, source, || true));
    }

    #[test]
    fn recycle_clean_transport_revokes_unentered_work_and_fences_entered_settlement() {
        use external_launch::{
            ExternalLaunch, OmniGuard, RunCommand, Settings, Stamp, WorkerResult,
        };
        use multi_launcher::commands::{CommandBus, LauncherRunPreferences};

        for enter in [false, true] {
            let mut owner = Owner::default();
            let (catalog, effect_gate) = owner.bind_effect();
            let admission = Arc::new(RestartAdmission::default());
            let guard = OmniGuard {
                catalog,
                lease: Arc::new(AtomicBool::new(true)),
                effect_gate: effect_gate.clone(),
                visibility: RootVisibility::new(),
                revision: 1,
                native: NativeWindow {
                    identity: ForegroundIdentity {
                        hwnd: 1,
                        process_id: 2,
                        thread_id: 3,
                    },
                },
                admission: admission.clone(),
            };
            let source = ActivationSource::Click;
            let delivery = Delivery {
                generation: 1,
                index: 0,
                epoch: 1,
                generation_signal: Arc::new(AtomicU64::new(1)),
                epoch_signal: Arc::new(AtomicU64::new(1)),
                require_confirmation: false,
                source,
                query: "rec".into(),
            };
            let request = external_launch::Request {
                action: RecyclePlugin.search("rec").pop().unwrap(),
                command: RunCommand::RecycleClean {
                    delivery: delivery.clone(),
                    guard: guard.clone(),
                },
                history_label: None,
                query: "rec".into(),
                source,
                settings: Settings {
                    preserve_command: false,
                    clear_query_after_run: false,
                    hide_after_run: false,
                    history_limit: 10,
                    enable_toasts: true,
                    show_error_toasts: true,
                    show_inline_errors: true,
                    toast_duration: 1.0,
                    clipboard_modify_hide_after_apply: false,
                },
            };
            let stamp = Stamp {
                root: WindowId::from(1),
                generation: 1,
                visibility_revision: 1,
                query: request.query.clone(),
                focus: None,
            };
            let mut external = ExternalLaunch::default();
            let ticket = external.begin(&admission, stamp, &request).unwrap();
            let claim = || {
                delivery.claim(
                    &effect_gate,
                    &request.query,
                    &request.action,
                    source,
                    || guard.lease.load(Ordering::Acquire) && guard.catalog.load(Ordering::Acquire),
                )
            };
            if enter {
                assert!(claim());
            }
            external.retire_on_os_deactivation();
            assert!(!guard.lease.load(Ordering::Acquire));
            assert!(!claim());
            assert_eq!(effect_gate.is_entered(), enter);
            assert_eq!(admission.pending_effects(), 1);
            let outcome = CommandBus.complete_checked_recycle_clean(
                &request.action,
                source,
                LauncherRunPreferences {
                    clear_query_after_run: false,
                    hide_after_run: false,
                    refocus: true,
                },
                if enter {
                    Ok(())
                } else {
                    Err(anyhow::anyhow!("revoked"))
                },
            );
            let receipt = external
                .finish(
                    ticket,
                    request,
                    WorkerResult {
                        outcome,
                        history_error: None,
                        usage_result: None,
                    },
                )
                .unwrap();
            assert_eq!(receipt.result.outcome.is_ok(), enter);
            assert_eq!(admission.pending_effects(), 1);
            drop(receipt);
            assert_eq!(admission.pending_effects(), 0);
        }
    }

    #[test]
    fn recycle_clean_cancel_revoke_and_repeated_approval_are_one_shot() {
        let mut owner = Owner::default();
        let canceled = owner.begin();
        assert!(owner.dismiss(canceled));
        assert!(!owner.approve(canceled));
        let stale = owner.begin();
        owner.retire();
        assert!(!owner.approve(stale));
        assert!(owner.dismiss(stale));
        let interrupted = owner.begin();
        assert!(owner.approve(interrupted));
        owner.retire();
        assert!(!owner.take_approval(interrupted));
        let current = owner.begin();
        assert!(!owner.dismiss(interrupted));
        assert!(owner.approve(current));
        assert!(!owner.approve(current));
        assert!(!owner.dismiss(current));
        assert!(owner.take_approval(current));
        assert!(!owner.take_approval(current));
    }
}
