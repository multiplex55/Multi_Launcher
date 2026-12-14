//! A single attached, read-only Data & Recovery host. Only explicit opens and
//! Refresh submit work. The shared service owns catalog construction and I/O.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::base::Selectable as _;
use multi_launcher::{
    commands::DataCommand,
    persistence::{
        DataRequestId, DataService, DataServiceFailure, DataServiceRequest, DataServiceResult,
        SafeStartupDiagnostic, StoreHealthReport,
    },
    plugin::Plugin,
    plugins::data::DataPlugin,
    settings::Settings,
};
use utility_mount::{MountOwner, MountReceipt};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::DataHealth;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 760.,
    height: 560.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.,
    height: 220.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

/// Stock metadata, restricted to commands that this read-only host can deliver.
pub(super) struct HealthProvider;

fn is_health_action(action: &Action) -> bool {
    action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::Data(DataCommand::Dialog | DataCommand::Health))
        )
}

impl Plugin for HealthProvider {
    fn name(&self) -> &str {
        DataPlugin.name()
    }
    fn description(&self) -> &str {
        DataPlugin.description()
    }
    fn capabilities(&self) -> &[&str] {
        DataPlugin.capabilities()
    }
    fn query_prefixes(&self) -> &[&str] {
        DataPlugin.query_prefixes()
    }
    fn commands(&self) -> Vec<Action> {
        DataPlugin
            .commands()
            .into_iter()
            .filter(is_health_action)
            .collect()
    }
    fn search(&self, query: &str) -> Vec<Action> {
        DataPlugin
            .search(query)
            .into_iter()
            .filter(is_health_action)
            .collect()
    }
}

pub(super) fn current_row(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    is_health_action(action)
        && search_providers::search_routed(
            [&HealthProvider as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "data" && row == *action)
}

pub(super) fn current_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    if !matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    ) {
        return false;
    }
    let LauncherResultOrigin::Provider(provider) = &result.origin else {
        return false;
    };
    provider == "data" && current_row(query, &result.action, enabled, capabilities)
}

#[derive(Clone, Default)]
pub(super) struct Lifetime {
    driver: Rc<RefCell<Option<gpui::Task<()>>>>,
    wake: Arc<HashWakeSignal>,
}
impl Lifetime {
    pub(super) fn shutdown(&self) -> Option<gpui::Task<()>> {
        self.wake.close();
        self.driver.borrow_mut().take()
    }
}

#[derive(Default)]
struct Scan {
    queued: bool,
    active: Option<DataRequestId>,
}
impl Scan {
    fn busy(&self) -> bool {
        self.queued || self.active.is_some()
    }
    fn queue(&mut self) -> bool {
        if self.busy() {
            return false;
        }
        self.queued = true;
        true
    }
    fn settle(&mut self, mount: &MountReceipt, id: DataRequestId) -> bool {
        if !mount.is_current() || self.active != Some(id) {
            return false;
        }
        self.active = None;
        true
    }
}

pub(super) struct Host {
    owner: MountOwner,
    lifetime: Lifetime,
    settings: Box<Settings>,
    startup_diagnostics: Vec<SafeStartupDiagnostic>,
    // The driver holds the other reference and always drains it off the UI thread.
    service: Rc<RefCell<Option<DataService>>>,
    retiring: bool,
    pub(super) view: Option<PanelView>,
}
impl Host {
    pub(super) fn new(
        lifetime: Lifetime,
        settings: Box<Settings>,
        startup_diagnostics: Vec<SafeStartupDiagnostic>,
    ) -> Self {
        Self {
            owner: MountOwner::default(),
            lifetime,
            settings,
            startup_diagnostics,
            service: Rc::default(),
            retiring: false,
            view: None,
        }
    }
    pub(super) fn retire(&mut self) {
        self.owner.retire();
        if let Some(id) = self.view.take().and_then(|view| view.report.scan.active)
            && let Some(service) = self.service.borrow().as_ref()
        {
            service.cancel(id);
            // A coalesced request joining an already canceled active operation
            // would never be published. Drain that worker before reopening.
            self.retiring = true;
            self.lifetime.wake.notify();
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.retire();
        self.lifetime.wake.close();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Health,
    Diagnostics,
}

#[derive(Clone, Copy)]
enum ReportAction {
    Select(Section),
    Refresh,
}

#[derive(Default)]
struct Report {
    section: Section,
    scan: Scan,
    error: Option<String>,
    rows: Vec<StoreHealthReport>,
}

impl Report {
    // Changing section only changes what is presented. An accepted Health
    // request belongs to this mount, including while Diagnostics is visible.
    fn apply(&mut self, action: ReportAction) -> bool {
        match action {
            ReportAction::Select(section) => self.section = section,
            ReportAction::Refresh if self.section == Section::Health && self.scan.queue() => {
                self.error = None;
                return true;
            }
            ReportAction::Refresh => {}
        }
        false
    }
}

pub(super) struct PanelView {
    mount: MountReceipt,
    host: WindowId,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    report: Report,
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
}

async fn drain_service(service: DataService, cx: &mut AsyncApp) {
    cx.background_executor()
        .spawn(async move { drop(service) })
        .await;
}
impl RootWindow {
    fn data_health_allowed(&self) -> bool {
        self.enabled_plugins
            .as_ref()
            .is_none_or(|enabled| enabled.contains("data"))
            && !self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "data")
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                "data",
            )
    }
    pub(super) fn revoke_data_health(&mut self, cx: &mut Context<Self>) {
        if self.data_health.view.is_some() && !self.data_health_allowed() {
            self.data_health.retire();
            self.floating_workspace.unmount(KEY);
            cx.notify();
        }
    }
    fn ensure_data_health_driver(&mut self, cx: &mut Context<Self>) {
        let wake = self.data_health.lifetime.wake.clone();
        if self.data_health.lifetime.driver.borrow().is_none() {
            let service = self.data_health.service.clone();
            let signal = wake.clone();
            let driver = cx.spawn(async move |root, cx| {
                while signal.wait().await {
                    let Ok(retired) = root.update(cx, |root, cx| {
                        if std::mem::take(&mut root.data_health.retiring) {
                            return service.borrow_mut().take();
                        }
                        root.poll_data_health(cx);
                        None
                    }) else {
                        break;
                    };
                    if let Some(retired) = retired {
                        drain_service(retired, cx).await;
                        signal.notify();
                    }
                }
                let last = service.borrow_mut().take();
                if let Some(last) = last {
                    drain_service(last, cx).await;
                }
            });
            self.data_health
                .lifetime
                .driver
                .borrow_mut()
                .replace(driver);
        }
        wake.notify();
    }

    fn poll_data_health(&mut self, cx: &mut Context<Self>) {
        if !self.data_health_allowed() || self.restart_admission.is_fenced() {
            self.data_health.retire();
            self.floating_workspace.unmount(KEY);
            cx.notify();
            return;
        }
        let Some(view) = self.data_health.view.as_mut() else {
            return;
        };
        if self
            .root_window
            .is_none_or(|host| host.window_id() != view.host)
            || !view
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
        {
            return;
        }
        let mut slot = self.data_health.service.borrow_mut();
        if std::mem::take(&mut view.report.scan.queued) {
            let Some(_permit) = self.restart_admission.admit() else {
                view.report.error = Some("Storage Health is unavailable during restart.".into());
                cx.notify();
                return;
            };
            if slot.is_none() {
                let wake = self.data_health.lifetime.wake.clone();
                match DataService::start_lazy(
                    self.app_data_root.clone(),
                    self.data_health.settings.as_ref().clone(),
                    move || wake.notify(),
                ) {
                    Ok(service) => *slot = Some(service),
                    Err(error) => {
                        view.report.error =
                            Some(format!("Could not start Storage Health: {error}"));
                        cx.notify();
                        return;
                    }
                }
            }
            if let Some(service) = slot.as_ref() {
                match service.submit(DataServiceRequest::ScanHealth) {
                    Ok(submission) => view.report.scan.active = Some(submission.request_id),
                    Err(error) => {
                        view.report.error =
                            Some(format!("Could not request Storage Health: {error:?}"));
                        self.data_health.retiring = true;
                        self.data_health.lifetime.wake.notify();
                    }
                }
                cx.notify();
            }
        }
        let Some(service) = slot.as_ref() else {
            return;
        };
        for completion in service.drain_results() {
            if completion.request != DataServiceRequest::ScanHealth
                || !view.report.scan.settle(&view.mount, completion.request_id)
            {
                continue;
            }
            match completion.result {
                Ok(DataServiceResult::Health(rows)) => {
                    view.report.rows = rows;
                    view.report.error = None;
                }
                Err(DataServiceFailure::Operation(error)) => view.report.error = Some(error),
                Err(DataServiceFailure::Panicked) => {
                    view.report.error = Some("Storage Health worker failed.".into())
                }
                Ok(_) => view.report.error = Some("Unexpected Storage Health response.".into()),
            }
            cx.notify();
        }
    }
    fn data_health_host_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.floating_workspace_host_is_current()
            && self
                .root_window
                .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }
    pub(super) fn open_data_health(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.data_health_allowed() || !self.data_health_host_current(window, cx) {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        self.launcher_search_error = None;
        let opening = self.data_health.view.is_none();
        let view = self.data_health.view.get_or_insert_with(|| PanelView {
            mount: self.data_health.owner.attach(),
            host: window.window_handle().window_id(),
            focus: cx.focus_handle().tab_stop(true),
            resize_focus: cx.focus_handle(),
            report: Report::default(),
        });
        let Some(mount) = view.mount() else {
            return;
        };
        if view.host != window.window_handle().window_id() {
            return;
        }
        self.floating_workspace
            .mount_at_initial_position(KEY, mount, Some((16., 16.)));
        self.floating_workspace.raise(KEY);
        view.focus.focus(window, cx);
        view.report.section = Section::Health;
        if opening && view.report.scan.queue() {
            self.ensure_data_health_driver(cx);
        }
        cx.notify();
    }
    fn apply_data_report_action(
        &mut self,
        receipt: &MountReceipt,
        action: ReportAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.data_health_allowed()
            || !self.data_health_host_current(window, cx)
            || self.restart_admission.is_fenced()
            || self.floating_workspace.focused_window() != Some(KEY)
        {
            return;
        }
        let Some(view) = self.data_health.view.as_mut() else {
            return;
        };
        if !view.mount.matches(receipt)
            || !view
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !view.owns_focus(window, cx)
        {
            return;
        }
        if view.report.apply(action) {
            self.ensure_data_health_driver(cx);
        }
        cx.notify();
    }
    pub(super) fn focus_data_health(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.data_health.view
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            if resize {
                view.resize_focus.focus(window, cx);
            } else if !view.owns_focus(window, cx) {
                view.focus.focus(window, cx);
            }
        }
    }
    fn close_data_health(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.data_health.view.as_ref() else {
            return false;
        };

        if !receipt.is_current()
            || !view.mount.matches(receipt)
            || view.host != window.window_handle().window_id()
            || !view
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
        self.data_health.retire();
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_data_health_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.data_health.view.as_ref() else {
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
            if !self.close_data_health(&receipt, window, cx) {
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
    let state = root.data_health.view.as_ref()?;
    let receipt = state.mount.clone();
    let refresh_receipt = receipt.clone();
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
    let title_text = "Data & Recovery";
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("data-health-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("data-health-title")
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
            Button::new("data-health-frame-close")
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
                        root.close_data_health(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("data-health-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("DataHealthResize")
        .child(Label::new("↘").id("data-health-resize-label"))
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
    let mut tabs = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .px_2()
        .pt_2()
        .pb_1()
        .border_b_1()
        .border_color(appearance::to_hsla(palette.control_border));
    for (id, section, label) in [
        ("data-section-health", Section::Health, "Storage Health"),
        (
            "data-section-diagnostics",
            Section::Diagnostics,
            "Diagnostics",
        ),
    ] {
        let target = state.mount.clone();
        tabs = tabs.child(
            Button::new(id)
                .label(label)
                .small()
                .ghost()
                .selected(state.report.section == section)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.apply_data_report_action(
                        &target,
                        ReportAction::Select(section),
                        window,
                        cx,
                    );
                })),
        );
    }
    let content = match state.report.section {
        Section::Health => data_health_view::render_storage_health(
            &state.report.rows,
            state.report.scan.busy(),
            state.report.error.as_deref(),
            cx,
            cx.listener(move |root, _, window, cx| {
                root.apply_data_report_action(&refresh_receipt, ReportAction::Refresh, window, cx);
            }),
        ),
        Section::Diagnostics => data_health_view::render_diagnostics(
            &root.app_data_root,
            &root.data_health.startup_diagnostics,
            &state.report.rows,
            state.report.scan.busy(),
            state.report.error.is_some(),
            cx,
        ),
    };
    let body = div()
        .relative()
        .flex_col()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .id("data-health-workspace")
        .role(Role::Group)
        .aria_label("Data & Recovery")
        .track_focus(&state.focus)
        .child(tabs)
        .child(div().flex_1().min_h_0().min_w_0().child(content))
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "data-health-frame".into(),
            title_text,
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .key_context("DataHealthPane")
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
    use super::{
        DataPlugin, DataRequestId, MountOwner, Plugin, Report, ReportAction, Scan, Section,
        current_row,
    };
    use std::collections::{HashMap, HashSet};
    #[test]
    fn data_health_exact_stock_rows_exclude_backup_folder_and_stale_authority() {
        let rows = DataPlugin.search("data");
        assert_eq!(rows.len(), 4);
        let allowed = rows
            .iter()
            .filter(|row| current_row("data", row, None, None))
            .map(|row| row.action.as_str())
            .collect::<Vec<_>>();
        assert_eq!(allowed, ["data:dialog", "data:health"]);
        let health = &rows[1];
        assert!(current_row("DATA HEALTH !id:unrelated", health, None, None));
        assert!(!current_row(
            "data health !id:data:health",
            health,
            None,
            None
        ));
        assert!(!current_row("data health", &rows[0], None, None));
        assert!(!current_row(
            "data health",
            health,
            Some(&HashSet::new()),
            None
        ));
        assert!(!current_row(
            "data health",
            health,
            None,
            Some(&HashMap::from([("data".into(), vec![])]))
        ));
        let mut forged = health.clone();
        forged.label = "data backup".into();
        assert!(!current_row("data health", &forged, None, None));
    }

    #[test]
    fn data_health_diagnostics_round_trip_reuses_the_current_scan_and_rejects_stale_mounts() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut report = Report::default();
        assert!(report.apply(ReportAction::Refresh));
        report.scan.queued = false;
        report.scan.active = Some(DataRequestId(4));
        assert!(!report.apply(ReportAction::Select(Section::Diagnostics)));
        assert_eq!(report.section, Section::Diagnostics);
        assert_eq!(report.scan.active, Some(DataRequestId(4)));
        assert!(report.scan.settle(&mount, DataRequestId(4)));
        assert!(!report.apply(ReportAction::Refresh));
        assert!(!report.apply(ReportAction::Select(Section::Health)));
        assert_eq!(report.section, Section::Health);
        assert!(!report.scan.busy());
        report.scan.active = Some(DataRequestId(5));
        owner.retire();
        assert!(!report.scan.settle(&mount, DataRequestId(5)));
    }

    #[test]
    fn data_health_scan_coalesces_and_settles_once_for_exact_live_mount() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut scan = Scan::default();
        assert!(scan.queue());
        assert!(!scan.queue());
        scan.queued = false;
        scan.active = Some(DataRequestId(2));
        assert!(!scan.queue());
        assert!(!scan.settle(&mount, DataRequestId(1)));
        assert!(scan.settle(&mount, DataRequestId(2)));
        assert!(!scan.settle(&mount, DataRequestId(2)));
        scan.active = Some(DataRequestId(3));
        owner.retire();
        let _replacement = owner.attach();
        assert!(!scan.settle(&mount, DataRequestId(3)));
    }
}
