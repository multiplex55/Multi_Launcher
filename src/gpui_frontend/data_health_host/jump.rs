//! Mounted Data & Recovery Jump targets. Selection only moves keyboard focus.

use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
struct Scope {
    mount: MountIdentity,
    section: Section,
    health_id: Option<DataRequestId>,
    list_id: Option<DataRequestId>,
    health: Rc<[StoreHealthReport]>,
    snapshots: Rc<[SnapshotRecord]>,
    selected: Option<String>,
    busy: bool,
    health_error: bool,
    list_error: bool,
    copy_pending: bool,
    staging: bool,
    scroll: Point<Pixels>,
}

impl Scope {
    fn current(&self, view: &PanelView, staging: bool) -> bool {
        self.matches(
            view.mount(),
            &view.report,
            staging,
            view.jump.scroll(self.section).offset(),
        )
    }

    fn matches(
        &self,
        mount: Option<MountIdentity>,
        report: &Report,
        staging: bool,
        scroll: Point<Pixels>,
    ) -> bool {
        mount == Some(self.mount)
            && report.section == self.section
            && report.health_published == self.health_id
            && report.snapshots.published == self.list_id
            && Rc::ptr_eq(&report.rows, &self.health)
            && Rc::ptr_eq(&report.snapshots.rows, &self.snapshots)
            && report.snapshots.selected == self.selected
            && report.busy() == self.busy
            && report.error.is_some() == self.health_error
            && report.snapshots.error.is_some() == self.list_error
            && report.copy.pending() == self.copy_pending
            && staging == self.staging
            && scroll == self.scroll
    }

    fn new(mount: MountIdentity, report: &Report, staging: bool, scroll: Point<Pixels>) -> Self {
        Self {
            mount,
            section: report.section,
            health_id: report.health_published,
            list_id: report.snapshots.published,
            health: report.rows.clone(),
            snapshots: report.snapshots.rows.clone(),
            selected: report.snapshots.selected.clone(),
            busy: report.busy(),
            health_error: report.error.is_some(),
            list_error: report.snapshots.error.is_some(),
            copy_pending: report.copy.pending(),
            staging,
            scroll,
        }
    }
}

pub(in crate::gpui_frontend) enum Control {
    Section(Section),
    HealthRefresh,
    StoreFile(PersistentStoreId),
    StoreFolder(PersistentStoreId),
    BackupCreate,
    BackupRefresh,
    Snapshot(String),
    Restore(PersistentStoreId),
    Reset(PersistentStoreId),
    DiagnosticsOpen,
    DiagnosticsCopy,
}

impl Control {
    fn name(&self) -> String {
        match self {
            Self::Section(section) => format!("section/{section:?}"),
            Self::HealthRefresh => "health/refresh".into(),
            Self::StoreFile(id) => format!("store/{id:?}/file"),
            Self::StoreFolder(id) => format!("store/{id:?}/folder"),
            Self::BackupCreate => "backup/create".into(),
            Self::BackupRefresh => "backup/refresh".into(),
            Self::Snapshot(id) => format!("snapshot/{id}"),
            Self::Restore(id) => format!("restore/{id:?}"),
            Self::Reset(id) => format!("reset/{id:?}"),
            Self::DiagnosticsOpen => "diagnostics/open".into(),
            Self::DiagnosticsCopy => "diagnostics/copy".into(),
        }
    }
}

struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

pub(super) struct State {
    panel: Option<Rc<RefCell<Panel>>>,
    scrolls: [ScrollHandle; 4],
}

impl Default for State {
    fn default() -> Self {
        Self {
            panel: None,
            scrolls: std::array::from_fn(|_| ScrollHandle::new()),
        }
    }
}

impl State {
    fn scroll(&self, section: Section) -> &ScrollHandle {
        &self.scrolls[match section {
            Section::Health => 0,
            Section::Backups => 1,
            Section::Recovery => 2,
            Section::Diagnostics => 3,
        }]
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    pub scroll: ScrollHandle,
}

impl Paint {
    pub(in crate::gpui_frontend) fn button(
        &self,
        button: Button,
        control: Control,
        label: &str,
        order: u64,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        self.button_with_focus(button, control, label, order, enabled, None, app)
    }

    pub(in crate::gpui_frontend) fn button_with_focus(
        &self,
        button: Button,
        control: Control,
        label: &str,
        order: u64,
        enabled: bool,
        existing_focus: Option<FocusHandle>,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = self
            .panel
            .as_ref()
            .filter(|_| enabled && self.draft.is_some())
        else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let name = control.name();
        let focus = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| existing_focus.unwrap_or_else(|| app.focus_handle().tab_stop(true)))
            .clone();
        let button = panel
            .core
            .reserve_button_hint(button.track_focus(&focus), 256, order, app);
        panel.core.wrap(
            button,
            name,
            label,
            TargetKind::Button,
            order,
            self.draft.clone(),
            app,
        )
    }

    pub(in crate::gpui_frontend) fn radio(
        &self,
        radio: gpui_kit::base::Radio,
        control: Control,
        label: &str,
        order: u64,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = self
            .panel
            .as_ref()
            .filter(|_| enabled && self.draft.is_some())
        else {
            return radio.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let name = control.name();
        let focus = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| app.focus_handle().tab_stop(true))
            .clone();
        panel.core.wrap(
            radio.track_focus(&focus),
            name,
            label,
            TargetKind::Selectable,
            order,
            self.draft.clone(),
            app,
        )
    }
}

pub(super) fn prepare(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
) -> Option<(Paint, Option<AnyElement>)> {
    let staging = root.data_health.staging();
    let view = root.data_health.view.as_mut()?;
    let scope = Scope::new(
        view.mount()?,
        &view.report,
        staging,
        view.jump.scroll(view.report.section).offset(),
    );
    let scroll = view.jump.scroll(view.report.section).clone();
    let old = view.jump.panel.take();
    let panel = if let Some(old) = old
        .as_ref()
        .filter(|old| old.borrow().scope.current(view, staging))
    {
        old.clone()
    } else {
        let mut focus = HashMap::new();
        if let Some(old) = old {
            let mut old = old.borrow_mut();
            old.core.controller.retire();
            scoped_jump::transfer_held(&mut old.core.controller, &mut root.search_jump_mode);
            if old.scope.mount == scope.mount {
                focus = std::mem::take(&mut old.focus);
            }
        }
        Rc::new(RefCell::new(Panel {
            scope,
            core: scoped_jump::ScopedJump::new("data-health", root.search_jump_mode.fresh()),
            focus,
        }))
    };
    panel.borrow_mut().core.controller.sync_configuration();
    let draft = panel.borrow().core.begin();
    let publisher = draft.as_ref().map(|draft| {
        let generation = panel.borrow().core.generation;
        panel.borrow().core.publish(
            draft.clone(),
            cx,
            move |root, frame, window, cx, changed| {
                let staging = root.data_health.staging();
                let Some(view) = root.data_health.view.as_ref() else {
                    return;
                };
                let Some(panel) = view.jump.panel.as_ref() else {
                    return;
                };
                let mut panel = panel.borrow_mut();
                if panel.core.generation != generation || !panel.scope.current(view, staging) {
                    return;
                }
                let repaint = if window.is_window_active()
                    && view.owns_focus(window, cx)
                    && root.floating_workspace.focused_window() == Some(KEY)
                {
                    panel.core.controller.reconcile_frame(Some(frame))
                        || (changed
                            && panel.core.controller.is_active()
                            && frame.matches_active_session)
                } else {
                    panel.core.controller.retire()
                };
                if repaint {
                    cx.notify();
                }
            },
        )
    });
    view.jump.panel = Some(panel.clone());
    Some((
        Paint {
            panel: Some(panel),
            draft,
            scroll,
        },
        publisher,
    ))
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn handle_data_health_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let host_current = self.data_health_allowed()
            && self.data_health_host_current(window, cx)
            && !self.restart_admission.is_fenced()
            && !self.data_health.staging()
            && !self.root_menu_or_dialog_open(&window.context_stack())
            && self.floating_workspace.active_capture().is_none()
            && self.floating_workspace.focused_window() == Some(KEY)
            && self.native_window.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && checked_active_dialog_owner(window).ok().flatten() == Some(native)
            });
        let staging = self.data_health.staging();
        let Some(view) = self.data_health.view.as_ref() else {
            return false;
        };
        let Some(panel) = view.jump.panel.as_ref() else {
            return false;
        };
        let mut panel = panel.borrow_mut();
        if !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !host_current || !view.owns_focus(window, cx) || !panel.scope.current(view, staging) {
            panel.core.controller.retire();
            *panel.core.frame.borrow_mut() = None;
            cx.notify();
            let consumed = scoped_jump::consume_owned_held(&mut panel.core.controller, receipt);
            scoped_jump::transfer_held(&mut panel.core.controller, &mut self.search_jump_mode);
            return consumed;
        }
        let Panel { core, focus, .. } = &mut *panel;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        scoped_jump::transfer_held(&mut core.controller, &mut self.search_jump_mode);
        let target = if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|frame| frame.generation == core.generation && frame.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some(handle) = focus.get(name)
        {
            Some(handle.clone())
        } else {
            None
        };
        drop(frame);
        drop(panel);
        if let Some(handle) = target {
            handle.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn targets_distinguish_sections_stores_and_snapshot_ids() {
        let mut names = HashSet::new();
        for section in [
            Section::Health,
            Section::Backups,
            Section::Recovery,
            Section::Diagnostics,
        ] {
            assert!(names.insert(Control::Section(section).name()));
        }
        for control in [
            Control::HealthRefresh,
            Control::BackupCreate,
            Control::BackupRefresh,
            Control::DiagnosticsOpen,
            Control::DiagnosticsCopy,
            Control::Snapshot("a".into()),
            Control::Snapshot("b".into()),
        ] {
            assert!(names.insert(control.name()));
        }
        for id in PersistentStoreId::ALL {
            for control in [
                Control::StoreFile(id),
                Control::StoreFolder(id),
                Control::Restore(id),
                Control::Reset(id),
            ] {
                assert!(names.insert(control.name()));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn scope_rejects_replaced_mount_section_rows_selection_and_scroll() {
        let mount = MountIdentity {
            generation: 1,
            session_epoch: 2,
        };
        let scroll = Point {
            x: px(0.),
            y: px(0.),
        };
        let mut report = Report::default();
        let scope = Scope::new(mount, &report, false, scroll);
        assert!(scope.matches(Some(mount), &report, false, scroll));
        assert!(!scope.matches(None, &report, false, scroll));
        assert!(!scope.matches(
            Some(MountIdentity {
                generation: 2,
                ..mount
            }),
            &report,
            false,
            scroll
        ));
        assert!(!scope.matches(Some(mount), &report, true, scroll));
        assert!(!scope.matches(
            Some(mount),
            &report,
            false,
            Point {
                y: px(1.),
                ..scroll
            }
        ));
        report.section = Section::Backups;
        assert!(!scope.matches(Some(mount), &report, false, scroll));
        report.section = Section::Health;
        report.snapshots.selected = Some("new selection".into());
        assert!(!scope.matches(Some(mount), &report, false, scroll));
        report.snapshots.selected = None;
        report.health_published = Some(DataRequestId(9));
        assert!(!scope.matches(Some(mount), &report, false, scroll));
        report.health_published = None;
        assert!(report.scan.queue());
        assert!(!scope.matches(Some(mount), &report, false, scroll));
        report.scan = Scan::default();
        report.rows = Vec::new().into();
        assert!(!scope.matches(Some(mount), &report, false, scroll));
    }
}
