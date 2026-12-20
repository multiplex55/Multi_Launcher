//! Checked stock `tmp clear` admission and Cancel-first review.
use super::*;
use multi_launcher::actions::tempfiles::CheckedTempClear;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};

type Prepared = Arc<Mutex<Option<CheckedTempClear>>>;

#[derive(Default)]
pub(super) struct Owner {
    serial: u64,
    active: bool,
    claimed: bool,
    lease: Option<Arc<AtomicBool>>,
}

impl Owner {
    fn begin(&mut self) -> Option<(u64, Arc<AtomicBool>)> {
        if self.active { return None; }
        self.serial = self.serial.wrapping_add(1).max(1);
        self.active = true;
        self.claimed = false;
        let lease = Arc::new(AtomicBool::new(true));
        self.lease = Some(lease.clone());
        Some((self.serial, lease))
    }

    pub(super) fn current(&self, serial: u64, lease: &Arc<AtomicBool>) -> bool {
        self.active && self.serial == serial
            && self.lease.as_ref().is_some_and(|current| Arc::ptr_eq(current, lease))
            && lease.load(Ordering::Acquire)
    }

    fn claim(&mut self, serial: u64, lease: &Arc<AtomicBool>) -> bool {
        if !self.current(serial, lease) || self.claimed { return false; }
        self.claimed = true;
        true
    }

    pub(super) fn claimed(&self, serial: u64, lease: &Arc<AtomicBool>) -> bool {
        self.current(serial, lease) && self.claimed
    }

    pub(super) fn review_active(&self) -> bool {
        self.active && self.lease.as_ref().is_some_and(|lease| lease.load(Ordering::Acquire))
    }

    pub(super) fn cancel(&mut self, serial: u64, lease: &Arc<AtomicBool>) {
        if self.serial != serial || !self.lease.as_ref().is_some_and(|current| Arc::ptr_eq(current, lease)) { return; }
        self.active = false;
        self.claimed = false;
        lease.store(false, Ordering::Release);
        self.lease = None;
    }

    pub fn retire(&mut self) {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.active = false;
        self.claimed = false;
        if let Some(lease) = self.lease.take() { lease.store(false, Ordering::Release); }
    }
}

impl Drop for Owner {
    fn drop(&mut self) { self.retire(); }
}

#[derive(Clone)]
pub(super) enum Origin {
    Radial { current: Arc<dyn Fn() -> bool + Send + Sync>, launcher_query: String },
    Search { generation: u64, index: usize },
    Dashboard { card: super::dashboard::TempfilesMutationOrigin, authority: Arc<AtomicBool> },
}

impl Origin {
    pub(super) fn current(&self, root: &RootWindow, query: &str, action: &Action, window: &Window, cx: &App) -> bool {
        match self {
            Self::Radial { current, launcher_query } => {
                let effective = plugin_editor::effective_membership(root.enabled_plugins.as_ref(), root.plugin_membership_pending);
                current() && root.query.read(cx).value().as_str() == launcher_query.as_str()
                    && current_provider(query, action, effective.as_deref(), root.enabled_capabilities.as_ref())
            }
            Self::Search { generation, index } => {
                let effective = plugin_editor::effective_membership(
                    root.enabled_plugins.as_ref(), root.plugin_membership_pending,
                );
                exact_result_is_current(&root.launcher_results, *generation, *index, query, action)
                    && current_provider(query, action, effective.as_deref(), root.enabled_capabilities.as_ref())
            }
            Self::Dashboard { card, .. } => {
                self.worker_scope_current() && root.dashboard_tempfile_origin_current(&card.card, window, cx)
            }
        }
    }

    pub(super) fn worker_scope_current(&self) -> bool {
        match self {
            Self::Radial { current, .. } => current(),
            Self::Search { .. } => true,
            Self::Dashboard { card, authority } => authority.load(Ordering::Acquire) && card.current(),
        }
    }
}

#[derive(Clone)]
struct Request {
    serial: u64,
    origin: Origin,
    query: String,
    action: Action,
    source: ActivationSource,
    native: NativeWindow,
    revision: u64,
    focus: FocusHandle,
    require_confirm_destructive: bool,
    lease: Arc<AtomicBool>,
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    plugins: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    tempfile_search::current_clear(query, action, plugins, caps)
}

pub(super) fn exact_result_is_current(
    results: &LauncherSearchResults,
    generation: u64,
    index: usize,
    query: &str,
    action: &Action,
) -> bool {
    results.resolve_result(generation, index, query).is_some_and(|row| {
        row.action == *action && row.origin == LauncherResultOrigin::Provider("tempfile".into())
    })
}

fn request_is_current(
    root: &RootWindow,
    request: &Request,
    window: &Window,
    cx: &gpui_kit::App,
) -> bool {
    root.tempfile_clear.current(request.serial, &request.lease)
        && !root.restart_admission.is_fenced()
        && window.is_window_active()
        && root.native_window == Some(request.native)
        && current_foreground_identity() == Some(request.native.identity)
        && root.root_visibility.visible.load(Ordering::Acquire)
        && root.root_visibility.active.load(Ordering::Acquire)
        && json_utility::native_host_current(
            &root.root_visibility,
            request.revision,
            Some(request.native),
            false,
        )
        && (matches!(&request.origin, Origin::Radial { .. }) || root.query.read(cx).value().as_str() == request.query)
        && request.origin.current(root, &request.query, &request.action, window, cx)
}

impl RootWindow {
    pub(super) fn start_tempfile_clear(
        &mut self,
        generation: u64,
        index: usize,
        query: String,
        action: Action,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_tempfile_clear_from(Origin::Search { generation, index }, query, action, source, window, cx);
    }

    pub(super) fn start_dashboard_tempfile_clear(
        &mut self,
        card: super::dashboard::TempfilesOrigin,
        authority: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(action) = multi_launcher::plugins::tempfile::clear_action("tmp clear") else { return; };
        let query = self.query.read(cx).value().to_string();
        let card = self.dashboard_source.tempfile_mutation_origin(card);
        self.start_tempfile_clear_from(Origin::Dashboard { card, authority }, query, action, ActivationSource::Dashboard, window, cx);
    }

    pub(super) fn start_tempfile_clear_from(
        &mut self,
        origin: Origin,
        query: String,
        action: Action,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.external_launch.operation_pending()
            || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !origin.current(self, &query, &action, window, cx)
        {
            return false;
        }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return false; };
        let Some(focus) = window.focused(cx) else { return false; };
        let Some(permit) = self.restart_admission.admit() else { return false; };
        let Some((serial, lease)) = self.tempfile_clear.begin() else { return false; };
        let request = Request {
            serial,
            origin,
            query,
            action,
            source,
            native,
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            focus: focus.clone(),
            require_confirm_destructive: self.require_confirm_destructive,
            lease: lease.clone(),
        };
        if !request_is_current(self, &request, window, &**cx)
            || !request.focus.is_focused(window)
            || !self.external_owner_is_current(Some(&request.focus), window, cx)
        {
            self.tempfile_clear.cancel(serial, &lease);
            return false;
        }

        let blur_lease = lease.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| {
            blur_lease.store(false, Ordering::Release);
        });
        let worker_lease = lease.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let revision = request.revision;
        let worker_origin = request.origin.clone();
        let task = cx.background_executor().spawn(async move {
            multi_launcher::actions::tempfiles::prepare_checked_tempfile_clear_if(|| {
                worker_lease.load(Ordering::Acquire)
                    && worker_origin.worker_scope_current()
                    && !admission.is_fenced()
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
            })
        });
        let host = window.window_handle();
        cx.spawn(async move |weak, cx| {
            let prepared = task.await;
            let _permit = permit;
            drop(blur);
            let _ = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |root, cx| {
                    if !request_is_current(root, &request, window, &**cx)
                        || !lease.load(Ordering::Acquire)
                        || !request.focus.is_focused(window)
                        || window.has_active_dialog(cx)
                        || root.external_launch.operation_pending()
                        || !root.external_owner_is_current(Some(&request.focus), window, cx)
                    {
                        root.tempfile_clear.cancel(request.serial, &lease);
                        return;
                    }
                    match prepared {
                        Ok(receipt) => {
                            let prepared = Arc::new(Mutex::new(Some(receipt)));
                            if request.require_confirm_destructive {
                                root.show_tempfile_clear_review(request, prepared, window, cx);
                            } else if root.tempfile_clear.claim(request.serial, &lease) {
                                root.begin_tempfile_clear_effect(request, prepared, window, cx);
                            }
                        }
                        Err(error) => {
                            root.tempfile_clear.cancel(request.serial, &lease);
                            root.launcher_search_error = Some(format!(
                                "Could not review temporary files: {error}"
                            ));
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
        true
    }

    fn begin_tempfile_clear_effect(
        &mut self,
        request: Request,
        prepared: Prepared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !request_is_current(self, &request, window, &**cx)
            || !self.tempfile_clear.claimed(request.serial, &request.lease)
            || window.has_active_dialog(cx)
            || !request.focus.is_focused(window)
            || !self.external_owner_is_current(Some(&request.focus), window, cx)
            || self.external_launch.operation_pending()
        {
            self.tempfile_clear.cancel(request.serial, &request.lease);
            return;
        }
        let receipt = prepared.lock().ok().and_then(|mut receipt| receipt.take());
        let Some(receipt) = receipt else {
            self.tempfile_clear.cancel(request.serial, &request.lease);
            self.launcher_search_error = Some("Temporary-file clear review expired; search again.".into());
            cx.notify();
            return;
        };
        let catalog = match &request.origin {
            Origin::Search { .. } | Origin::Radial { .. } => Arc::new(AtomicBool::new(true)),
            Origin::Dashboard { authority, .. } => authority.clone(),
        };
        let guard = external_launch::OmniGuard {
            catalog,
            lease: request.lease.clone(),
            effect_gate: Arc::new(external_launch::EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: request.revision,
            native: request.native,
            admission: self.restart_admission.clone(),
        };
        self.start_checked_tempfile_clear(
            request.action,
            receipt,
            guard,
            request.serial,
            request.origin,
            request.query,
            request.source,
            window,
            cx,
        );
    }

    fn show_tempfile_clear_review(
        &mut self,
        request: Request,
        prepared: Prepared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = prepared.lock().ok().and_then(|receipt| receipt.as_ref().map(CheckedTempClear::file_count)).unwrap_or(0);
        let path = prepared.lock().ok().and_then(|receipt| receipt.as_ref().map(|receipt| receipt.storage_path().display().to_string())).unwrap_or_else(|| "the configured temporary-file directory".into());
        let cancel_focus = cx.focus_handle();
        let dialog_focus = cx.focus_handle();
        let root = cx.entity().downgrade();
        let first = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) { cancel_focus.focus(window, cx); }
            let valid = root.upgrade().is_some_and(|root| request_is_current(&root.read(cx), &request, window, &*cx));
            let cancel = root.clone();
            let accept = root.clone();
            let keys = root.clone();
            let escape = root.clone();
            let request = request.clone();
            let cancel_request = request.clone();
            let chosen = request.clone();
            let serial = request.serial;
            let lease = request.lease.clone();
            let escape_lease = request.lease.clone();
            let prepared = prepared.clone();
            let cancel_focus = cancel_focus.clone();
            let dialog_focus = dialog_focus.clone();
            let key_owner = dialog_focus.clone();
            let dashboard = matches!(&request.origin, Origin::Dashboard { .. });
            let preview = format!("Remove {count} direct file(s) from {path}? Nested folders and reparse entries will be kept.");
            let theme = appearance::current(cx);
            let metrics = theme.metrics;
            let text = appearance::to_hsla(theme.palette.primary_text);
            let warning = appearance::to_hsla(theme.palette.warning);
            let error = appearance::to_hsla(theme.palette.error);
            let border = appearance::to_hsla(theme.palette.control_border);
            let title_fill = appearance::to_hsla(theme.palette.control_active_fill);
            let body_padding = px(metrics.window_padding);
            let title_height = px(metrics.row_min_height + 2.0 * (metrics.panel_padding + metrics.stroke_width));
            let button_height = px(metrics.row_min_height);
            let body_line_height = px(metrics.line_height);
            let metadata_line_height = px(metrics.small_text_size + metrics.item_spacing_y);
            let close = root.clone();
            let close_lease = request.lease.clone();
            let cancel_button = Button::new("tempfile-clear-cancel").label("Cancel").track_focus(&cancel_focus)
                .when(dashboard, |button| button.small().h(button_height).tab_stop(true))
                .on_click(move |_, window, cx| {
                    let _ = cancel.update(cx, |root, cx| {
                        root.tempfile_clear.cancel(cancel_request.serial, &cancel_request.lease);
                        window.close_dialog(cx);
                        cx.notify();
                    });
                });
            let confirm_button = Button::new("tempfile-clear-confirm").label(if dashboard { "Confirm" } else { "Clear" }).disabled(!valid)
                .when(dashboard, |button| button
                    .small()
                    .h(button_height)
                    .tab_stop(true)
                    .tooltip(preview.clone()))
                .on_click(move |_, window, cx| {
                    let _ = accept.update(cx, |root, cx| {
                        if !request_is_current(root, &chosen, window, &**cx)
                            || !dialog_focus.contains_focused(window, cx)
                            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                            || context_stack_has_primary(&window.context_stack(), "AlertDialog")
                            || !root.tempfile_clear.claim(chosen.serial, &chosen.lease)
                        {
                            return;
                        }
                        let receipt = prepared.lock().ok().and_then(|mut receipt| receipt.take());
                        let Some(receipt) = receipt else {
                            root.tempfile_clear.cancel(chosen.serial, &chosen.lease);
                            window.close_dialog(cx);
                            root.launcher_search_error = Some("Temporary-file clear review expired; search again.".into());
                            cx.notify();
                            return;
                        };
                        window.close_dialog(cx);
                        let weak = cx.entity().downgrade();
                        let chosen = chosen.clone();
                        let prepared = Arc::new(Mutex::new(Some(receipt)));
                        window.defer(cx, move |window, cx| {
                            let _ = weak.update(cx, |root, cx| {
                                root.begin_tempfile_clear_effect(chosen, prepared, window, cx);
                            });
                        });
                    });
                });
            let buttons = div().flex().flex_wrap().gap_2()
                .when(dashboard, |buttons| buttons.gap(px(metrics.item_spacing_x)));
            let buttons = if dashboard {
                let emphasized = div().relative().child(confirm_button).when(valid, |button| button.child(
                    div().absolute().left(px(2.0)).top(px(5.0)).bottom(px(5.0)).w(px(2.0)).rounded_full().bg(error),
                ));
                buttons.child(emphasized).child(cancel_button)
            } else {
                buttons.child(cancel_button).child(confirm_button)
            };
            let body = div()
                .flex().flex_col().gap_2()
                .when(dashboard, |body| body.p(body_padding).gap(px(metrics.item_spacing_y)))
                .child(Label::new(if !valid {
                    if dashboard {
                        "The temporary-file result changed. Cancel and refresh."
                    } else {
                        "The temporary-file result changed. Cancel and search again."
                    }.to_owned()
                } else if dashboard {
                    "Clear temp files".to_owned()
                } else {
                    preview
                }).when(dashboard, |label| label
                    .text_size(px(metrics.body_text_size)).line_height(body_line_height)))
                .when(dashboard, |body| body
                    .child(Label::new("Triggered by dashboard")
                        .text_size(px(metrics.small_text_size)).line_height(metadata_line_height)
                        .text_color(text.opacity(0.65)))
                    .child(div().flex().items_center().gap(px(metrics.item_spacing_x))
                        .child(div().size(px(7.0)).rounded_full().bg(warning))
                        .child(Label::new("This action cannot be undone.")
                            .text_size(px(metrics.body_text_size)).line_height(body_line_height)
                            .text_color(warning)))
                    .child(div().mt(px(metrics.section_spacing))
                        .mb(px((metrics.item_spacing_y - metrics.stroke_width).max(0.0)))
                        .h(px(metrics.stroke_width)).bg(border)))
                .child(buttons);
            dialog
                .when(!dashboard, |dialog| dialog.title("Clear temporary files?"))
                .when(dashboard, |dialog| dialog
                    .centered().width(px(340.0)).overlay(false).p_0()
                    .entrance(gpui_kit::component::dialog::DialogEntrance::Fade)
                    .min_h(px(0.0)).rounded(px(metrics.corner_radius)).overflow_hidden().shadow_lg())
                .keyboard(false)
                .close_button(false)
                .overlay_closable(false)
                .child(div().track_focus(&key_owner)
                    .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers != Modifiers::default() || !key_owner.contains_focused(window, cx) { return; }
                        let escape_key = event.keystroke.key == "escape";
                        if !escape_key && !(event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space")) { return; }
                        let _ = keys.update(cx, |root, cx| {
                            if root.tempfile_clear.current(serial, &lease) {
                                window.prevent_default();
                                cx.stop_propagation();
                                if escape_key && !event.is_held {
                                    root.tempfile_clear.cancel(serial, &lease);
                                    root.pane_escape_latched = true;
                                    window.close_dialog(cx);
                                    cx.notify();
                                }
                            }
                        });
                    })
                    .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| {
                        let _ = escape.update(cx, |root, cx| {
                            root.tempfile_clear.cancel(serial, &escape_lease);
                            root.pane_escape_latched = true;
                            window.close_dialog(cx);
                            cx.stop_propagation();
                            cx.notify();
                        });
                    })
                    .flex().flex_col()
                    .when(dashboard, |dialog| dialog.child(
                        div().relative().flex().items_center().justify_center().h(title_height)
                            .w_full().pr(button_height).bg(title_fill)
                            .child(Label::new("Confirm destructive action").text_size(px(metrics.heading_text_size)))
                            .child(Button::new("dashboard-tempfile-clear-close")
                                .accessibility_label("Close confirmation")
                                .small().ghost().tab_stop(true).w(px(24.0)).px_0()
                                .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
                                    let inset = point(px(2.0), px(2.0));
                                    let top_left = bounds.origin + inset;
                                    let bottom_right = bounds.bottom_right() - inset;
                                    let mut mark = gpui::PathBuilder::stroke(px(metrics.stroke_width));
                                    mark.move_to(top_left);
                                    mark.line_to(bottom_right);
                                    mark.move_to(point(bottom_right.x, top_left.y));
                                    mark.line_to(point(top_left.x, bottom_right.y));
                                    if let Ok(mark) = mark.build() {
                                        window.paint_path(mark, text);
                                    }
                                }).size(px(metrics.icon_size)))
                                .absolute().right(px(metrics.panel_padding))
                                .on_click(move |_, window, cx| {
                                    let _ = close.update(cx, |root, cx| {
                                        root.tempfile_clear.cancel(serial, &close_lease);
                                        window.close_dialog(cx);
                                        cx.notify();
                                    });
                                }))))
                    .child(body))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Owner, exact_result_is_current};
    use super::super::{LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
    use std::sync::atomic::Ordering;

    #[::core::prelude::v1::test]
    fn radial_clear_scope_retires_with_its_invocation() {
        let live = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let worker = live.clone();
        let origin = super::Origin::Radial { current: std::sync::Arc::new(move || worker.load(std::sync::atomic::Ordering::Acquire)),
            launcher_query: "unrelated launcher query".into() };
        assert!(origin.worker_scope_current());
        live.store(false, std::sync::atomic::Ordering::Release);
        assert!(!origin.worker_scope_current());
    }
    #[::core::prelude::v1::test]
    fn direct_clear_result_requires_exact_generation_query_action_and_provider() {
        let action = multi_launcher::plugins::tempfile::clear_action("tmp clear").unwrap();
        let mut results = LauncherSearchResults::default();
        results.generation = 7;
        results.query = "tmp clear".into();
        results.actions.push(LauncherSearchResult {
            action: action.clone(),
            origin: LauncherResultOrigin::Provider("tempfile".into()),
            display_label: None,
            hide_description: false,
        });
        assert!(exact_result_is_current(&results, 7, 0, "tmp clear", &action));
        assert!(!exact_result_is_current(&results, 6, 0, "tmp clear", &action));
        assert!(!exact_result_is_current(&results, 7, 0, "tmp clear extra", &action));
        let mut forged = action.clone(); forged.label.push('!');
        assert!(!exact_result_is_current(&results, 7, 0, "tmp clear", &forged));
        results.actions[0].origin = LauncherResultOrigin::Saved;
        assert!(!exact_result_is_current(&results, 7, 0, "tmp clear", &action));
    }

    #[::core::prelude::v1::test]
    fn owner_claims_once_and_retirement_revokes_the_lease() {
        let mut owner = Owner::default();
        let (serial, lease) = owner.begin().unwrap();
        assert!(owner.current(serial, &lease));
        assert!(owner.begin().is_none());
        assert!(owner.claim(serial, &lease));
        assert!(!owner.claim(serial, &lease));
        owner.retire();
        assert!(!lease.load(Ordering::Acquire));
        assert!(!owner.current(serial, &lease));
    }
}
