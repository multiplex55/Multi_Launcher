//! Shared editor frame. A completed hint transfers focus to the existing
//! control. All mutations continue through its normal checked listener.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
mod properties;
pub(super) use properties::{
    NotesControl, PinnedControl, PinnedResultsBindings, PinnedResultsControl,
    QueryListBindings, QueryListControl, QuickBindings, QuickControl,
    MonitorBindings, MonitorControl, PluginHomeControl, NotesDisplayControl, MediaControl, TodoFocusControl,
    ScratchpadControl, TempfilesControl, TodoBindings, TodoControl, RowBindings,
};
mod slots;
mod status;
pub(super) use slots::SlotControl;
pub(in crate::gpui_frontend) use status::Status;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Host,
    Rows,
    Columns,
    Preview,
    Snap,
    Swap,
    Remove,
    Nearest,
    Compact,
    FreeSlot,
    Add,
    Reload,
    Save,
    Expand,
    Collapse,
    SplitH,
    SplitV,
}

impl Control {
    // Leave space on either side for stock's independently ordered widget
    // settings. Timers always fit between the host and first grid input.
    const ORDER_STRIDE: u64 = 3;
    const FIRST_SLOT: usize = Self::ALL.len() + 2;

    fn order(self) -> u64 {
        if self == Self::Host {
            0
        } else {
            (self as u64 + 2) * Self::ORDER_STRIDE
        }
    }

    const ALL: [Self; 17] = [
        Self::Host,
        Self::Rows,
        Self::Columns,
        Self::Preview,
        Self::Snap,
        Self::Swap,
        Self::Remove,
        Self::Nearest,
        Self::Compact,
        Self::FreeSlot,
        Self::Add,
        Self::Reload,
        Self::Save,
        Self::Expand,
        Self::Collapse,
        Self::SplitH,
        Self::SplitV,
    ];

    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{Button, Checkbox, Slider};
        match self {
            Self::Host => ("host/presentation", "Move Dashboard Editor", Button),
            Self::Rows => ("grid/rows", "Grid rows", Slider),
            Self::Columns => ("grid/columns", "Grid columns", Slider),
            Self::Preview => ("show-preview", "Show preview", Checkbox),
            Self::Snap => ("snap-on-edit", "Snap to free space on edit", Checkbox),
            Self::Swap => ("show-swap", "Show swap", Checkbox),
            Self::Remove => ("show-remove", "Show remove", Checkbox),
            Self::Nearest => ("auto-place-nearest", "Auto-place nearest", Button),
            Self::Compact => ("compact-layout", "Compact layout", Button),
            Self::FreeSlot => ("auto-place-free-slot", "Auto-place free slot", Button),
            Self::Add => ("slot/add", "Add slot", Button),
            Self::Reload => ("reload", "Reload dashboard", Button),
            Self::Save => ("save", "Save dashboard", Button),
            Self::Expand => ("slots/expand-all", "Expand all slots", Button),
            Self::Collapse => ("slots/collapse-all", "Collapse all slots", Button),
            Self::SplitH => ("slot/split-horizontal", "Split slot horizontally", Button),
            Self::SplitV => ("slot/split-vertical", "Split slot vertically", Button),
        }
    }

    fn allowed(self, scope: Scope) -> bool {
        if scope.blocked {
            return false;
        }
        if self == Self::Host {
            return true;
        }
        scope.loaded
            && match self {
                Self::Preview | Self::Snap | Self::Swap | Self::Remove | Self::Reload => true,
                Self::Rows | Self::Columns => !scope.unverified && scope.grid.is_some(),
                Self::Save => !scope.unverified && !scope.save_blocked,
                Self::FreeSlot => {
                    !scope.unverified && scope.layout_warning && scope.selected.is_some()
                }
                _ => !scope.unverified,
            }
    }

    fn selected(
        core: &scoped_jump::ScopedJump,
        scope: Scope,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<Self> {
        if frame.generation != core.generation || !frame.has_target(id) {
            return None;
        }
        Self::ALL
            .into_iter()
            .find(|control| control.allowed(scope) && core.id(control.spec().0) == *id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Scope {
    popout: bool,
    revision: u64,
    selected: Option<SlotToken>,
    grid: Option<[EntityId; 2]>,
    preview: bool,
    show_swap: bool,
    show_remove: bool,
    swap: Option<SlotToken>,
    loaded: bool,
    unverified: bool,
    save_blocked: bool,
    layout_warning: bool,
    blocked: bool,
}

impl Scope {
    fn accepts(self, painted: Option<Self>) -> bool {
        !self.blocked && painted == Some(self)
    }

    fn new(editor: &Editor, window: &Window, cx: &App) -> Self {
        let loaded = editor.draft.is_some() && editor.painted.is_some();
        let conflict = editor
            .painted
            .as_ref()
            .is_some_and(|draft| !draft.problems.is_empty());
        let current = editor.draft.as_ref().is_none_or(|draft| {
            draft.try_lock().is_ok_and(|draft| {
                editor.painted.as_ref().is_some_and(|painted| {
                    draft
                        .slots()
                        .iter()
                        .map(|s| s.token)
                        .eq(painted.slots.iter().map(|s| s.token))
                }) && editor
                    .selected
                    .is_none_or(|token| draft.slots().iter().any(|slot| slot.token == token))
            })
        });
        Self {
            popout: editor.popout,
            revision: editor.revision,
            selected: editor.selected,
            grid: editor
                .current_grid_fields()
                .map(|fields| fields.inputs.each_ref().map(|input| input.entity_id())),
            preview: editor.show_preview,
            show_swap: editor.show_swap,
            show_remove: editor.show_remove,
            swap: editor.swap,
            loaded,
            unverified: editor.unverified,
            save_blocked: editor.save_conflict_blocks(conflict, cx),
            layout_warning: editor.has_layout_warning(),
            blocked: !editor.mounted(window.window_handle().window_id(), editor.popout)
                || editor.rehosting
                || editor.busy
                || (!editor.popout && editor.collapsed)
                || editor.presentation.exit_draining()
                || editor.preview_pointer.is_some()
                || editor.placement_drag_active()
                || editor.todo_drag_active()
                || editor.todo_has_composition(cx)
                || editor.timers_drag_active()
                || editor.timers_count_composing(cx)
                || editor.recent_notes_drag_active()
                || editor.recent_notes_composing(cx)
                || editor.weather_composing(cx)
                || editor.tempfiles_composing(cx)
                || editor.plugin_home_composing(cx)
                || editor.scratchpad_composing(cx)
                || editor.pinned_results_composing(cx)
                || editor.query_list_composing(cx)
                || editor.calendar_composing(cx)
                || editor.tempfiles_drag_active()
                || editor.refresh_fields_dragging()
                || editor.refresh_fields_composing(cx)
                || editor.scratchpad_drag_active()
                || editor.pinned_results_drag_active()
                || editor.query_list_drag_active()
                || editor.quick_tools_drag_active()
                || editor.quick_tools_composing(cx)
                || editor.command_count_drag_active()
                || editor.recent_commands_count_composing(cx)
                || editor.clipboard_snippets_drag_active()
                || editor.clipboard_snippets_composing(cx)
                || !current,
        }
    }
}

pub(super) struct ToolbarJump {
    core: scoped_jump::ScopedJump,
    status: status::Status,
    mount: utility_mount::MountReceipt,
    handles: [FocusHandle; Control::ALL.len()],
    scope: Option<Scope>,
    slots: slots::SlotRows,
    properties: Option<properties::PropertyTargets>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    blur: Option<Subscription>,
    activation: Option<Subscription>,
}

impl ToolbarJump {
    pub(super) fn new(
        controller: JumpModeController,
        mount: utility_mount::MountReceipt,
        cx: &mut Context<Editor>,
    ) -> Self {
        Self {
            core: scoped_jump::ScopedJump::new("dashboard-editor", controller),
            status: Default::default(),
            mount,
            handles: std::array::from_fn(|_| cx.focus_handle()),
            scope: None,
            slots: Default::default(),
            properties: None,
            draft: None,
            blur: None,
            activation: None,
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.core.controller.enabled()
    }

    pub(super) fn fresh_controller(&self) -> JumpModeController {
        self.core.controller.fresh()
    }

    pub(super) fn retire(&mut self) -> bool {
        self.blur = None;
        self.activation = None;
        let retired = self.core.controller.retire();
        self.status.clear() || retired
    }

    pub(super) fn handle(&self, control: Control) -> &FocusHandle {
        &self.handles[control as usize]
    }

    pub(super) fn wrap(
        &self,
        element: impl IntoElement,
        control: Control,
        app: &App,
    ) -> AnyElement {
        let (name, label, kind) = control.spec();
        self.core.wrap(
            element,
            name.into(),
            label,
            kind,
            control.order(),
            self.draft
                .clone()
                .filter(|_| self.scope.is_some_and(|scope| control.allowed(scope))),
            app,
        )
    }

    pub(super) fn button(&self, button: Button, control: Control, app: &App) -> AnyElement {
        self.wrap(
            button.track_focus(self.handle(control)).tab_stop(true),
            control,
            app,
        )
    }

    pub(super) fn publish(&mut self, cx: &mut Context<Editor>) -> Option<AnyElement> {
        // Properties are RenderOnce children. They register during layout,
        // after this publisher has taken ownership of the draft.
        if let Some(properties) = &mut self.properties {
            properties.bind(self.draft.as_ref());
        }
        let draft = self.draft.take()?;
        let slot = self.core.frame.clone();
        let mount = self.mount.clone();
        let scope = self.scope?;
        Some(
            self.core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    if !view.mount_is_current(&mount) || !Rc::ptr_eq(&slot, &view.jump.core.frame) {
                        return;
                    }
                    if !view.owns_focus(window, cx)
                        || !window.is_window_active()
                        || Scope::new(view, window, cx) != scope
                        || !view.jump.slots.matches(view)
                        || !view.property_frame_current(cx)
                    {
                        if view.jump.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    if view.jump.core.controller.reconcile_frame(Some(frame))
                        || view.jump.status.terminal()
                    {
                        // A terminal warning only describes the frame that produced it.
                        view.jump.retire();
                        cx.notify();
                    } else if changed
                        && view.jump.core.controller.is_active()
                        && frame.matches_active_session
                    {
                        cx.notify();
                    }
                }),
        )
    }
}

fn toolbar_context_allows_jump(contexts: &[KeyContext], mode_open: bool) -> bool {
    !mode_open && !["Dialog", "AlertDialog", "PopupMenu", "List"]
        .iter()
        .any(|name| context_stack_has_primary(contexts, name))
}

impl Editor {
    pub(super) fn save_conflict_blocks(&self, conflict: bool, cx: &App) -> bool {
        conflict && !self.placement_fields_pending(cx)
    }

    pub(super) fn begin_toolbar_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.jump.mount.matches(&self.mount) {
            self.jump = ToolbarJump::new(self.jump.core.controller.fresh(), self.mount.clone(), cx);
        }
        if self.jump.core.controller.sync_configuration() {
            self.jump.retire();
            self.jump.scope = None;
            self.jump.draft = None;
            let enabled = self.jump.enabled();
            for field in self.slot_labels.values_mut() {
                field.sync_jump_focus(enabled, cx);
            }
        }
        if !self.jump.enabled() {
            return;
        }
        if (self.jump.core.controller.is_active() || self.jump.status.terminal())
            && (!self.toolbar_jump_owner(window, cx) || window.has_active_dialog(cx))
        {
            self.jump.retire();
        }
        self.prepare_plugin_home_fields(window, cx);
        let scope = Scope::new(self, window, cx);
        let properties_changed = !self.property_frame_current(cx);
        if self.jump.scope != Some(scope) || !self.jump.slots.matches(self) || properties_changed {
            self.jump.retire();
            self.jump.core.frame = Default::default();
            self.jump.scope = Some(scope);
            self.jump.slots = slots::SlotRows::new(self);
            if properties_changed
                || self
                    .jump
                    .properties
                    .as_ref()
                    .is_some_and(|p| p.has_row_controls())
            {
                self.jump.properties = properties::PropertyTargets::new(self, cx);
            }
            if let Some(fields) = self.current_grid_fields() {
                let inputs = fields.inputs.each_ref().map(|input| input.focus_handle(cx));
                [
                    self.jump.handles[Control::Rows as usize],
                    self.jump.handles[Control::Columns as usize],
                ] = inputs;
            }
        }
        self.jump.draft = if scope.blocked {
            None
        } else {
            self.jump.core.begin()
        };
    }

    fn toolbar_jump_owner(&self, window: &Window, cx: &App) -> bool {
        let contexts = window.context_stack();
        self.slot_chooser.is_none()
            && self.pinned_chooser.is_none()
            && self.todo_chooser.is_none()
            && self.results_chooser.is_none()
            && self.review_jump.is_none()
            && self.mount_is_current(&self.jump.mount)
            && self.owns_focus(window, cx)
            && self.current(window, cx)
            && toolbar_context_allows_jump(&contexts, self.mode_chooser.is_some())
            && (self.popout
                || self.root.upgrade().is_some_and(|root| {
                    let workspace = &root.read(cx).floating_workspace;
                    workspace.is_mounted(FLOATING_KEY, self.floating_mount_identity())
                        && workspace.active_capture().is_none()
                }))
    }

    pub(in crate::gpui_frontend) fn handle_toolbar_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.slot_chooser.is_some()
            || self.pinned_chooser.is_some()
            || self.todo_chooser.is_some()
            || self.mode_chooser.is_some()
            || self.results_chooser.is_some()
        {
            return false;
        }
        if !self.jump.enabled() {
            return self.toolbar_jump_owner(window, cx)
                && !window.has_active_dialog(cx)
                && scoped_jump::consume_owned_held(&mut self.jump.core.controller, receipt);
        }
        let held_activation = receipt.held
            && receipt.modifiers == Modifiers::default()
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && (Control::ALL.iter().any(|&control| {
                !matches!(control, Control::Rows | Control::Columns)
                    && self.jump.handle(control).is_focused(window)
            }) || self
                .slot_labels
                .values()
                .any(|field| field.action_focused(window))
                || self
                    .jump
                    .properties
                    .as_ref()
                    .is_some_and(|p| p.action_focused(window)));
        let dismiss_status = self.jump.status.dismisses(receipt);
        if !held_activation
            && !dismiss_status
            && !self.jump.core.controller.should_process_key_down(receipt)
        {
            return false;
        }
        let owned = self.toolbar_jump_owner(window, cx) && !window.has_active_dialog(cx);
        if !owned {
            if self.jump.retire() {
                cx.notify();
            }
            return scoped_jump::consume_owned_held(&mut self.jump.core.controller, receipt);
        }
        if held_activation {
            return true;
        }
        let scope = Scope::new(self, window, cx);
        if !scope.accepts(self.jump.scope)
            || !self.jump.slots.matches(self)
            || !self.property_frame_current(cx)
        {
            self.jump.retire();
            self.jump.core.frame = Default::default();
            cx.notify();
        }
        if dismiss_status && self.jump.status.terminal() {
            self.jump.retire();
            self.jump
                .core
                .controller
                .held_owned_vkeys
                .insert(receipt.virtual_key);
            cx.notify();
            return true;
        }
        let core = &mut self.jump.core;
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        if retired {
            self.jump.status.clear();
        }
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let core = &self.jump.core;
        let selected = result.selected_target.as_ref().and_then(|id| {
            let frame = frame.as_ref()?;
            if let Some(control) = Control::selected(core, scope, frame, id) {
                return Some(self.jump.handle(control).clone());
            }
            if let Some(focus) = self
                .jump
                .properties
                .as_ref()
                .and_then(|properties| properties.resolve(core, scope, frame, id))
            {
                return Some(focus);
            }
            let (token, control) = self.jump.slots.selected(core, scope, frame, id)?;
            self.slot_jump_focus(token, control, cx)
        });
        drop(frame);
        let status_changed = self.jump.status.record(&result, selected.is_some());
        let showing = core.controller.is_active() || self.jump.status.terminal();
        if showing && self.jump.blur.is_none() {
            let generation = core.generation;
            if let Some(focus) = window.focused(cx) {
                self.jump.blur = Some(cx.on_blur(&focus, window, move |view, _, cx| {
                    if view.jump.core.generation == generation && view.jump.retire() {
                        cx.notify();
                    }
                }));
                self.jump.activation = Some(cx.observe_window_activation(
                    window,
                    move |view, window, cx| {
                        if !window.is_window_active()
                            && view.jump.core.generation == generation
                            && view.jump.retire()
                        {
                            cx.notify();
                        }
                    },
                ));
            }
        } else if !showing {
            self.jump.blur = None;
            self.jump.activation = None;
        }
        if let Some(focus) = selected {
            focus.focus(window, cx);
        }
        if retired || result.repaint || status_changed {
            cx.notify();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::{Control, Scope};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, JumpModeController, PhysicalKeydown,
        clipped_jump_geometry, scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, Modifiers, point, px, size};
    use multi_launcher::dashboard::checked_editor::DashboardDraft;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    pub(super) fn ready() -> Scope {
        Scope {
            popout: false,
            revision: 7,
            selected: None,
            grid: Some([EntityId::from(2), EntityId::from(3)]),
            preview: false,
            show_swap: true,
            show_remove: true,
            swap: None,
            loaded: true,
            unverified: false,
            save_blocked: false,
            layout_warning: false,
            blocked: false,
        }
    }

    pub(super) fn mounted() -> ScopedJump {
        ScopedJump::new(
            "dashboard-editor",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    pub(super) fn measured(core: &ScopedJump, scope: Scope, height: f32) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(height)));
        for (index, control) in Control::ALL
            .into_iter()
            .filter(|control| control.allowed(scope))
            .enumerate()
        {
            let (name, label, kind) = control.spec();
            let meta = TargetMetadata::new(core.id(name), label, kind, control.order());
            let row = Bounds::new(
                point(px(0.), px(index as f32 * 32.)),
                size(px(100.), px(28.)),
            );
            if let Some(geometry) = clipped_jump_geometry(meta, row, viewport) {
                draft.targets.push(geometry);
            }
        }
        draft.targets.reverse();
        draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[test]
    fn query_list_mode_owns_input_even_before_popup_context_is_published() {
        use super::{KeyContext, toolbar_context_allows_jump};
        let trigger = KeyContext::parse("Button").unwrap();
        let list = KeyContext::parse("PopupMenu").unwrap();
        assert!(toolbar_context_allows_jump(std::slice::from_ref(&trigger), false));
        assert!(!toolbar_context_allows_jump(std::slice::from_ref(&trigger), true));
        assert!(!toolbar_context_allows_jump(&[trigger, list], false));
    }

    #[test]
    fn dashboard_toolbar_matches_stock_order_without_a_selected_slot() {
        for popout in [false, true] {
            let mut core = mounted();
            let scope = Scope { popout, ..ready() };
            let frame = measured(&core, scope, 512.);
            assert!(core.controller.start(&frame));
            let names = [
                "host/presentation",
                "grid/rows",
                "grid/columns",
                "show-preview",
                "snap-on-edit",
                "show-swap",
                "show-remove",
                "auto-place-nearest",
                "compact-layout",
                "slot/add",
                "reload",
                "save",
                "slots/expand-all",
                "slots/collapse-all",
                "slot/split-horizontal",
                "slot/split-vertical",
            ];
            assert_eq!(frame.targets.len(), names.len());
            for (letter, name) in (b'A'..).zip(names) {
                let id = core.id(name);
                assert_eq!(
                    core.controller.hint_for(&id).unwrap().as_str().as_bytes(),
                    &[letter]
                );
                assert!(Control::selected(&core, scope, &frame, &id).is_some());
            }
        }
    }

    #[test]
    fn dashboard_warning_repair_is_between_compact_and_add_only_for_live_selected_slot() {
        let mut core = mounted();
        let (selected, other, _) = super::slots::tests::selected_pair(&core);
        let scope = Scope {
            layout_warning: true,
            save_blocked: true,
            preview: false,
            ..selected
        };
        let frame = measured(&core, scope, 544.);
        assert!(core.controller.start(&frame));
        for (name, hint) in [
            ("compact-layout", "I"),
            ("auto-place-free-slot", "J"),
            ("slot/add", "K"),
            ("reload", "L"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                hint
            );
        }
        assert!(!frame.has_target(&core.id("save")));
        let repair = core.id("auto-place-free-slot");
        assert_eq!(
            Control::selected(&core, scope, &frame, &repair),
            Some(Control::FreeSlot)
        );
        for invalid in [
            Scope {
                layout_warning: false,
                ..scope
            },
            Scope {
                selected: None,
                ..scope
            },
            Scope {
                unverified: true,
                ..scope
            },
            Scope {
                blocked: true,
                ..scope
            },
        ] {
            assert!(!invalid.accepts(Some(scope)));
            assert!(Control::selected(&core, invalid, &frame, &repair).is_none());
        }
        assert!(
            !Scope {
                selected: Some(other),
                ..scope
            }
            .accepts(Some(scope))
        );
        assert!(
            !Scope {
                revision: scope.revision + 1,
                ..scope
            }
            .accepts(Some(scope))
        );
        assert!(Control::FreeSlot.allowed(Scope {
            save_blocked: false,
            preview: true,
            ..scope
        }));
    }

    #[test]
    fn dashboard_toolbar_omits_clipped_conflicting_unmounted_and_read_only_controls() {
        let core = mounted();
        let scope = ready();
        let clipped = measured(&core, scope, 354.);
        assert!(clipped.has_target(&core.id("reload")));
        assert!(!clipped.has_target(&core.id("save")));
        let conflict = Scope {
            save_blocked: true,
            ..scope
        };
        assert!(!Control::Save.allowed(conflict));
        assert!(Control::Add.allowed(conflict));
        let missing = Scope {
            grid: None,
            ..scope
        };
        assert!(!Control::Rows.allowed(missing) && !Control::Columns.allowed(missing));
        let read_only = Scope {
            unverified: true,
            ..scope
        };
        assert!(Control::Reload.allowed(read_only) && Control::Preview.allowed(read_only));
        assert!(!Control::Rows.allowed(read_only) && !Control::SplitH.allowed(read_only));
        assert!(
            measured(
                &core,
                Scope {
                    blocked: true,
                    ..scope
                },
                512.
            )
            .targets
            .is_empty()
        );
        assert_eq!(
            measured(
                &core,
                Scope {
                    loaded: false,
                    ..scope
                },
                512.
            )
            .targets
            .len(),
            1
        );
    }

    #[test]
    fn dashboard_toolbar_rejects_replaced_host_selection_revision_and_grid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(
            &path,
            br#"{"grid":{"rows":2,"cols":2},"slots":[{"widget":"active_timers","row":0,"col":0}]}"#,
        )
        .unwrap();
        let draft = DashboardDraft::load(&path).unwrap();
        let scope = ready();
        assert!(scope.accepts(Some(scope)));
        for stale in [
            Scope {
                selected: Some(draft.slots()[0].token),
                ..scope
            },
            Scope {
                revision: 8,
                ..scope
            },
            Scope {
                popout: true,
                ..scope
            },
            Scope {
                grid: Some([EntityId::from(4), EntityId::from(3)]),
                ..scope
            },
            Scope {
                blocked: true,
                ..scope
            },
            Scope {
                preview: true,
                ..scope
            },
        ] {
            assert!(!stale.accepts(Some(scope)));
        }
        let core = mounted();
        let frame = measured(&core, scope, 512.);
        assert!(Control::selected(&mounted(), scope, &frame, &core.id("slot/add")).is_none());
    }

    #[test]
    fn dashboard_toolbar_hints_only_resolve_focus_and_own_repeats_until_fresh_activation() {
        for (key, control) in [
            (b'A', Control::Host),
            (b'B', Control::Rows),
            (b'D', Control::Preview),
            (b'J', Control::Add),
            (b'L', Control::Save),
        ] {
            let mut core = mounted();
            let scope = ready();
            let frame = measured(&core, scope, 512.);
            assert!(core.controller.start(&frame));
            let event = PhysicalKeydown {
                hwnd: 42,
                virtual_key: key.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held: false,
            };
            let outcome = core
                .controller
                .process_key_down(event, Some(&frame), core.generation);
            assert!(outcome.consumed && !core.controller.is_active());
            assert_eq!(
                Control::selected(&core, scope, &frame, &outcome.selected_target.unwrap()),
                Some(control)
            );
            let held = core.controller.process_key_down(
                PhysicalKeydown {
                    held: true,
                    ..event
                },
                Some(&frame),
                core.generation,
            );
            assert!(held.consumed && held.selected_target.is_none());
            let fresh = core.controller.process_key_down(
                PhysicalKeydown {
                    virtual_key: 0x20,
                    ..event
                },
                Some(&frame),
                core.generation,
            );
            assert!(!fresh.consumed && fresh.selected_target.is_none());
        }
    }
}
