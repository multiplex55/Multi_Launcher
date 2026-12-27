//! Retained read-only CPU Usage. Search never constructs a process sampler.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::plugins::sysinfo::cpu_list::{CpuListSampler, CpuUsageRow};
use utility_mount::{MountOwner, MountReceipt};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::CpuList;
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 244.,
    height: 127.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

/// App quit must be able to await the single driver even if the root has gone.
#[derive(Clone, Default)]
pub(super) struct Lifetime {
    driver: Rc<RefCell<Option<gpui::Task<()>>>>,
    wake: Arc<HashWakeSignal>,
    stopped: Arc<AtomicBool>,
}
impl Lifetime {
    pub(super) fn shutdown(&self) -> Option<gpui::Task<()>> {
        self.stopped.store(true, Ordering::Release);
        self.wake.close();
        self.driver.borrow_mut().take()
    }
}

pub(super) struct Host {
    owner: MountOwner,
    lifetime: Lifetime,
    parked: bool,
    pub(super) view: Option<Entity<PanelView>>,
}
impl Host {
    pub(super) fn new(lifetime: Lifetime) -> Self {
        Self {
            owner: MountOwner::default(),
            lifetime,
            parked: true,
            view: None,
        }
    }
    pub(super) fn retire(&mut self) {
        self.owner.retire();
        self.view = None;
    }
    pub(super) fn resume(&mut self) {
        if self.view.is_some() && self.parked {
            self.parked = false;
            self.lifetime.wake.notify();
        }
    }
    pub(super) fn preferred_size(&self, cx: &App) -> PreferredWindowSize {
        factory_size(self.view.as_ref().map_or(0, |view| view.read(cx).count))
    }
}

pub(super) fn factory_size(count: usize) -> PreferredWindowSize {
    PreferredWindowSize {
        width: 340.,
        height: 127. + count.min(18) as f32 * 22.,
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.retire();
        self.lifetime.wake.close();
    }
}

#[derive(Clone)]
struct Ticket {
    mount: MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    count: usize,
    revision: u64,
}
impl Ticket {
    /// Membership and capability loss revoke this exact mount synchronously
    /// before the UI publishes the new scope. Check its generation last, at
    /// worker entry, so a queued callback cannot outlive disable/re-enable.
    fn sample_if_current<T>(&self, sample: impl FnOnce() -> Option<T>) -> Option<T> {
        if self.mount.is_current() {
            sample()
        } else {
            None
        }
    }

    fn accepts(&self, current: Option<&Self>) -> bool {
        self.mount.is_current()
            && current.is_some_and(|other| {
                self.mount.matches(&other.mount)
                    && self.host == other.host
                    && self.native == other.native
                    && self.count == other.count
                    && self.revision == other.revision
            })
    }
}

fn project(rows: Vec<CpuUsageRow>) -> Vec<String> {
    rows.into_iter()
        .map(|row| format!("{:.1}% - {}", row.percent, row.name))
        .collect()
}

pub(super) struct PanelView {
    root: WeakEntity<RootWindow>,
    mount: MountReceipt,
    host: WindowId,
    count: usize,
    rows: Option<Vec<String>>,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
}
impl PanelView {
    pub(super) fn mount(&self) -> Option<MountIdentity> {
        self.mount.is_current().then(|| MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }
    fn focus_start(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }
}
impl Render for PanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = self.root.clone();
        let receipt = self.mount.clone();
        let mut list = div()
            .id("cpu-process-list")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scrollbar();
        if let Some(rows) = &self.rows {
            for (index, row) in rows.iter().enumerate() {
                list = list.child(Label::new(row.clone()).id(("cpu-usage-row", index)));
            }
        } else if self.count > 0 {
            list = list.child(Label::new("Sampling CPU usage…").id("cpu-usage-loading"));
        }
        let palette = appearance::current(cx).palette;
        div()
            .id("cpu-usage-body")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .px_2()
            .py_1()
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Label::new("Processes").id("cpu-usage-heading")),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(appearance::to_hsla(palette.control_border))
                    .pt_1()
                    .child(
                        Button::new("cpu-usage-close")
                            .small()
                            .label("Close")
                            .on_click(move |_, window, cx| {
                                let _ = root.update(cx, |root, cx| {
                                    root.close_cpu_list(&receipt, window, cx);
                                });
                            }),
                    ),
            )
    }
}

impl RootWindow {
    pub(super) fn revoke_cpu_list(&mut self, cx: &mut Context<Self>) {
        if self.cpu_list.view.is_some() {
            self.cpu_list.retire();
            self.floating_workspace.unmount(KEY);
            cx.notify();
        }
    }

    fn cpu_list_ticket(&self, cx: &App) -> Option<Ticket> {
        let view = self.cpu_list.view.as_ref()?.read(cx);
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        if view.count == 0
            || self.restart_admission.is_fenced()
            || self.root_window?.window_id() != view.host
            || !self.floating_workspace.is_mounted(KEY, view.mount()?)
            || !json_utility::native_host_current(
                &self.root_visibility,
                revision,
                self.native_window,
                false,
            )
            || !self.sysinfo_membership_enabled()
            || !self.search_catalog.providers.sysinfo.available(
                self.enabled_plugins.as_ref(),
                self.enabled_capabilities.as_ref(),
            )
        {
            return None;
        }
        Some(Ticket {
            mount: view.mount.clone(),
            host: view.host,
            native: self.native_window,
            count: view.count,
            revision,
        })
    }

    fn ensure_cpu_list_driver(&mut self, cx: &mut Context<Self>) {
        if self.cpu_list.lifetime.driver.borrow().is_some() {
            self.cpu_list.resume();
            return;
        }
        let wake = self.cpu_list.lifetime.wake.clone();
        let stopped = self.cpu_list.lifetime.stopped.clone();
        let visibility = self.root_visibility.clone();
        let restart = self.restart_admission.clone();
        let driver = cx.spawn(async move |root, cx| {
            // A single driver owns the sampler by value. Close/reopen cannot
            // start another enumeration while its predecessor is retiring.
            let mut session: Option<(Ticket, CpuListSampler)> = None;
            while !stopped.load(Ordering::Acquire) {
                let Ok(next) = root.update(cx, |root, cx| {
                    let next = root.cpu_list_ticket(cx);
                    root.cpu_list.parked = next.is_none();
                    next
                }) else {
                    break;
                };
                if session
                    .as_ref()
                    .is_some_and(|(ticket, _)| !ticket.accepts(next.as_ref()))
                {
                    let retired = session.take();
                    cx.background_executor()
                        .spawn(async move { drop(retired) })
                        .await;
                    continue;
                }
                let Some(ticket) = next else {
                    if !wake.wait().await {
                        break;
                    }
                    continue;
                };
                let mut sampler = session
                    .take()
                    .map_or_else(|| CpuListSampler::new(ticket.count), |(_, sampler)| sampler);
                let delay = sampler.delay_until_due();
                if !delay.is_zero() {
                    cx.background_executor().timer(delay).await;
                    session = Some((ticket, sampler));
                    continue;
                }
                let work = ticket.clone();
                let visibility = visibility.clone();
                let restart = restart.clone();
                let stop = stopped.clone();
                let (sampler, rows) = cx
                    .background_executor()
                    .spawn(async move {
                        let rows = if !stop.load(Ordering::Acquire)
                            && !restart.is_fenced()
                            && json_utility::native_host_current(
                                &visibility,
                                work.revision,
                                work.native,
                                false,
                            ) {
                            work.sample_if_current(|| sampler.sample()).map(project)
                        } else {
                            None
                        };
                        (sampler, rows)
                    })
                    .await;
                if let Some(rows) = rows
                    && !stopped.load(Ordering::Acquire)
                {
                    let _ = root.update(cx, |root, cx| {
                        if ticket.accepts(root.cpu_list_ticket(cx).as_ref())
                            && let Some(view) = &root.cpu_list.view
                        {
                            view.update(cx, |panel, cx| {
                                if panel.rows.as_ref() != Some(&rows) {
                                    panel.rows = Some(rows);
                                    cx.notify();
                                }
                            });
                        }
                    });
                }
                session = Some((ticket, sampler));
            }
            if let Some(retired) = session {
                cx.background_executor()
                    .spawn(async move { drop(retired) })
                    .await;
            }
        });
        *self.cpu_list.lifetime.driver.borrow_mut() = Some(driver);
    }
}

impl RootWindow {
    pub(super) fn open_cpu_list(
        &mut self,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sysinfo_membership_enabled()
            || !self.search_catalog.providers.sysinfo.available(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            || !self.floating_workspace_host_is_current()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        if self
            .cpu_list
            .view
            .as_ref()
            .is_some_and(|view| view.read(cx).count != count)
        {
            self.cpu_list.retire();
            self.floating_workspace.unmount(KEY);
        }
        self.launcher_search_error = None;
        let view = if let Some(view) = &self.cpu_list.view {
            view.clone()
        } else {
            let receipt = self.cpu_list.owner.attach();
            let root = cx.weak_entity();
            let view = cx.new(|cx| PanelView {
                root,
                mount: receipt,
                host: window.window_handle().window_id(),
                count,
                rows: None,
                focus: cx.focus_handle().tab_stop(true),
                resize_focus: cx.focus_handle(),
            });
            self.cpu_list.view = Some(view.clone());
            view
        };
        let Some(mount) = view.read(cx).mount() else {
            return;
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace
                .mount_at_initial_position(KEY, mount, Some((16., 16.)));
            self.seed_attached_utility_size(KEY, cx);
        }
        self.floating_workspace.raise(KEY);
        if count > 0 {
            self.ensure_cpu_list_driver(cx);
        }
        view.update(cx, |view, cx| view.focus_start(window, cx));
        cx.notify();
    }

    pub(super) fn focus_cpu_list(&self, resize: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &self.cpu_list.view
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            view.update(cx, |view, cx| {
                if resize {
                    view.resize_focus.focus(window, cx);
                } else if !view.owns_focus(window, cx) {
                    view.focus_start(window, cx);
                }
            });
        }
    }

    fn close_cpu_list(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.cpu_list.view.as_ref() else {
            return false;
        };
        let presenter = view.read(cx);

        if !receipt.is_current()
            || !presenter.mount.matches(receipt)
            || presenter.host != window.window_handle().window_id()
            || !presenter
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        self.cpu_list.retire();
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_cpu_list_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.cpu_list.view.as_ref().map(|view| view.read(cx)) else {
            return false;
        };
        if !view.owns_focus(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let receipt = view.mount.clone();
        if !held && !self.pane_escape_latched {
            if !self.close_cpu_list(&receipt, window, cx) {
                return false;
            }
            self.pane_escape_latched = true;
        }
        window.prevent_default();
        true
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    if root.cpu_list.parked && root.cpu_list_ticket(cx).is_some() {
        root.cpu_list.resume();
    }
    let view = root.cpu_list.view.as_ref()?;
    let state = view.read(cx);
    let receipt = state.mount.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "CPU Usage";
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("cpu-list-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("cpu-list-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("cpu-list-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_cpu_list(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("cpu-list-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("CpuListResize")
        .child(Label::new("↘"))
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
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "cpu-list-frame".into(),
            title_text,
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .key_context("CpuListPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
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

#[cfg(test)]
mod tests {
    use super::{CpuUsageRow, Host, Lifetime, MountOwner, Ticket, project};
    use std::sync::atomic::Ordering;
    #[test]
    fn cpu_list_completion_requires_same_visible_host_mount_and_count() {
        let owner = MountOwner::default();
        let ticket = Ticket {
            mount: owner.attach(),
            host: gpui_kit::WindowId::from(7),
            native: None,
            revision: 13,
            count: 2,
        };
        let rows = project(vec![
            CpuUsageRow {
                name: "First".into(),
                percent: 12.25,
            },
            CpuUsageRow {
                name: "Second".into(),
                percent: 0.04,
            },
        ]);
        assert_eq!(rows, ["12.2% - First", "0.0% - Second"]);
        assert!(ticket.accepts(Some(&ticket)));
        assert!(!ticket.accepts(None));
        for stale in [
            Ticket {
                host: gpui_kit::WindowId::from(8),
                ..ticket.clone()
            },
            Ticket {
                revision: 14,
                ..ticket.clone()
            },
            Ticket {
                count: 3,
                ..ticket.clone()
            },
        ] {
            assert!(!ticket.accepts(Some(&stale)));
        }
        let replacement = Ticket {
            mount: owner.attach(),
            ..ticket.clone()
        };
        assert!(!ticket.accepts(Some(&replacement)));
        assert!(!ticket.accepts(Some(&ticket)));
        assert!(replacement.accepts(Some(&replacement)));
    }

    #[test]
    fn queued_cpu_list_sample_cannot_survive_scope_loss_and_reenable() {
        let mut host = Host::new(Lifetime::default());
        let ticket = Ticket {
            mount: host.owner.attach(),
            host: gpui_kit::WindowId::from(7),
            native: None,
            revision: 13,
            count: 2,
        };
        let queued = ticket.clone();
        let (release, held) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            held.recv().unwrap();
            queued.sample_if_current(|| Some("enumerated"))
        });
        host.retire();
        let replacement = Ticket {
            mount: host.owner.attach(),
            ..ticket
        };
        release.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), None);
        assert_eq!(
            replacement.sample_if_current(|| Some("fresh")),
            Some("fresh")
        );
    }

    #[test]
    fn cpu_list_close_retires_receipts_and_quit_closes_the_driver_wake() {
        let lifetime = Lifetime::default();
        let mut host = Host::new(lifetime.clone());
        let first = host.owner.attach();
        host.retire();
        assert!(!first.is_current());
        let next = host.owner.attach();
        assert!(next.is_current());
        assert!(!lifetime.stopped.load(Ordering::Acquire));
        drop(host);
        assert!(!next.is_current());
        assert!(lifetime.shutdown().is_none());
        assert!(lifetime.stopped.load(Ordering::Acquire));
        assert!(lifetime.wake.state.lock().unwrap().closed);
    }
}
