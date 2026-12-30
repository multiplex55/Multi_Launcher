//! Jump only transfers focus. Activation still goes through the original controls.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::collections::BTreeMap;

pub(super) const SEARCH_ORDER: u64 = 4;
const FIRST_ROW_ORDER: u64 = SEARCH_ORDER + 1;

#[cfg(test)]
mod tests {
    use super::{Control, Scope, TargetKind, scoped_jump};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, PhysicalKeydown, clipped_jump_geometry,
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[::core::prelude::v1::test]
    fn quick_notes_jump_separates_browse_edit_and_optional_controls() {
        let names = |edit, templates| {
            Control::ALL
                .into_iter()
                .filter_map(|role| role.spec(edit, templates).map(|spec| spec.0))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(false, true),
            ["add-note", "unused-assets", "templates", "close"]
        );
        assert_eq!(names(false, false), ["add-note", "unused-assets", "close"]);
        assert_eq!(names(true, true), ["edit/save", "edit/cancel"]);
    }

    #[::core::prelude::v1::test]
    fn quick_notes_jump_rejects_replaced_projections_filters_and_scroll_positions() {
        let issued = Scope {
            projection: 2,
            version: 4,
            filter: "alpha".into(),
            edit: false,
            templates: true,
            popout: false,
            scroll: (1, px(3.)),
        };
        assert!(
            issued
                != Scope {
                    projection: 3,
                    ..issued.clone()
                }
        );
        assert!(
            issued
                != Scope {
                    version: 5,
                    ..issued.clone()
                }
        );
        assert!(
            issued
                != Scope {
                    filter: "beta".into(),
                    ..issued.clone()
                }
        );
        assert!(
            issued
                != Scope {
                    scroll: (1, px(4.)),
                    ..issued.clone()
                }
        );
        assert!(
            issued
                != Scope {
                    edit: true,
                    ..issued.clone()
                }
        );
        assert!(
            issued
                != Scope {
                    popout: true,
                    ..issued.clone()
                }
        );
    }

    #[::core::prelude::v1::test]
    fn quick_notes_jump_stock_toolbar_leaves_e_for_search_and_f_for_first_visible_note() {
        let mut core = scoped_jump::ScopedJump::new(
            "quick-notes",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(360.), px(280.)));
        let controls = Control::ALL.into_iter().filter_map(|control| {
            control
                .spec(false, true)
                .map(|(name, label, order)| (name, label, TargetKind::Button, order))
        });
        for (index, (name, label, kind, order)) in controls
            .chain([
                (
                    "search",
                    "Search notes",
                    TargetKind::TextEntry,
                    super::SEARCH_ORDER,
                ),
                (
                    "row/12",
                    "Note",
                    TargetKind::Selectable,
                    super::FIRST_ROW_ORDER + 12,
                ),
            ])
            .enumerate()
        {
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 36.)),
                size(px(180.), px(32.)),
            );
            let metadata = TargetMetadata::new(core.id(name), label, kind, order);
            draft
                .targets
                .push(clipped_jump_geometry(metadata, bounds, viewport).unwrap());
        }
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert!(core.controller.start(&frame));
        for (name, hint) in [
            ("add-note", "A"),
            ("unused-assets", "B"),
            ("templates", "C"),
            ("close", "D"),
            ("search", "E"),
            ("row/12", "F"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                hint
            );
        }
    }

    #[::core::prelude::v1::test]
    fn quick_notes_jump_measures_visible_headers_and_selects_only_current_row() {
        let mut core = scoped_jump::ScopedJump::new(
            "quick-notes",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(32.)), size(px(250.), px(64.)));
        for index in 0..4 {
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 32.)),
                size(px(250.), px(28.)),
            );
            let metadata = TargetMetadata::new(
                core.id(format!("row/{index}")),
                "Note",
                TargetKind::Selectable,
                super::FIRST_ROW_ORDER + index,
            );
            if let Some(target) = clipped_jump_geometry(metadata, bounds, viewport) {
                draft.targets.push(target);
            }
        }
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert_eq!(frame.target_ids(), &[core.id("row/1"), core.id("row/2")]);
        assert!(core.controller.start(&frame));
        let key = PhysicalKeydown {
            hwnd: 42,
            virtual_key: b'B'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let result = core
            .controller
            .process_key_down(key, Some(&frame), core.generation);
        assert!(result.consumed && !core.controller.is_active());
        assert_eq!(result.selected_target, Some(core.id("row/2")));
        assert!(!frame.has_target(&scoped_jump::target_id(
            "quick-notes",
            core.generation + 1,
            "row/2"
        )));
    }
}

type Geometry = Rc<RefCell<JumpGeometryDraft>>;
type Headers = Rc<RefCell<BTreeMap<usize, (FocusHandle, Pixels)>>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Control {
    Add,
    Assets,
    Templates,
    Close,
    Save,
    Cancel,
}

impl Control {
    const ALL: [Self; 6] = [
        Self::Add,
        Self::Assets,
        Self::Templates,
        Self::Close,
        Self::Save,
        Self::Cancel,
    ];

    fn spec(self, edit: bool, templates: bool) -> Option<(&'static str, &'static str, u64)> {
        Some(match self {
            Self::Add if !edit => ("add-note", "Add Note", 0),
            Self::Assets if !edit => ("unused-assets", "Unused Assets", 1),
            Self::Templates if !edit && templates => ("templates", "Templates", 2),
            Self::Close if !edit => ("close", "Close", 3),
            Self::Save if edit => ("edit/save", "Save", 1),
            Self::Cancel if edit => ("edit/cancel", "Cancel", 2),
            _ => return None,
        })
    }
}

#[derive(Clone, PartialEq)]
struct Scope {
    projection: u64,
    version: u64,
    filter: String,
    edit: bool,
    templates: bool,
    popout: bool,
    scroll: (usize, Pixels),
}

pub(super) struct NotesJump {
    pub(super) core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    pub(super) popup_scope: Option<(EntityId, bool)>,
    handles: [FocusHandle; 6],
    pub(super) headers: Headers,
    _blur: Subscription,
    _activation: Subscription,
    _popup_keys: Subscription,
}

impl NotesJump {
    pub(super) fn new(
        controller: JumpModeController,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<QuickNotesView>,
    ) -> Self {
        let core = scoped_jump::ScopedJump::new("quick-notes", controller);
        let generation = core.generation;
        let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
            if view.jump.core.generation == generation && view.jump.core.controller.retire() {
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() && view.jump.core.generation == generation {
                view.retire_popup(cx);
                if view.jump.core.controller.retire() { cx.notify(); }
            }
        });
        let owner = cx.weak_entity();
        let popup_keys = cx.intercept_keystrokes(move |event, window, app| {
            let modifiers = event.keystroke.modifiers;
            if window.default_prevented() || event.keystroke.key != "tab"
                || modifiers.control || modifiers.alt || modifiers.platform || modifiers.function
            {
                return;
            }
            let handled = owner.update(app, |view, cx| view.handle_popup_tab(window, cx)).unwrap_or(false);
            if handled {
                window.prevent_default();
                app.stop_propagation();
            }
        });
        Self {
            core,
            scope: None,
            popup_scope: None,
            handles: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            headers: Default::default(),
            _blur: blur,
            _activation: activation,
            _popup_keys: popup_keys,
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.popup_scope = None;
        self.headers = Default::default();
    }

    pub(super) fn button(
        &self,
        button: Button,
        control: Control,
        draft: &Option<Geometry>,
        app: &App,
    ) -> AnyElement {
        let button = button.track_focus(&self.handles[control as usize]);
        let Some((name, label, order)) = self
            .scope
            .as_ref()
            .and_then(|s| control.spec(s.edit, s.templates))
        else {
            return button.into_any_element();
        };
        self.core.wrap(
            button,
            name.into(),
            label,
            TargetKind::Button,
            order,
            draft.clone(),
            app,
        )
    }

    pub(super) fn row(
        &self,
        header: impl IntoElement,
        index: usize,
        draft: Option<Geometry>,
        app: &App,
    ) -> AnyElement {
        self.core.wrap(
            header,
            format!("row/{index}"),
            "Note",
            TargetKind::Selectable,
            FIRST_ROW_ORDER + index as u64,
            draft,
            app,
        )
    }
}

impl QuickNotesView {
    fn jump_scope(&self, app: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.loading
            || self.pending
            || self.rehosting
            || self.transition_pending
            || self.lost_recovery_pending
            || self.context_menu.is_some()
            || self.admission.is_fenced()
        {
            return None;
        }
        let scroll = self.scroll.logical_scroll_top();
        Some(Scope {
            projection: self.projection_generation.load(Ordering::Acquire),
            version: self.version,
            filter: self.filter.read(app).value().to_string(),
            edit: self.draft.is_some(),
            templates: self.note_settings.templates_enabled,
            popout: self.popout,
            scroll: (scroll.item_ix, scroll.offset_in_item),
        })
    }

    pub(super) fn begin_jump(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (Option<Geometry>, Option<AnyElement>) {
        let scope = self.jump_scope(cx);
        if self.jump.scope != scope {
            self.jump.invalidate();
            self.jump.scope = scope.clone();
        }
        self.jump.headers = Default::default();
        let Some(draft) = scope.as_ref().and_then(|_| self.jump.core.begin()) else {
            return (None, None);
        };
        let slot = self.jump.core.frame.clone();
        let mount = self.mount.clone();
        let publisher = self.jump.core.publish(
            draft.clone(),
            cx,
            move |view, frame, window, cx, changed| {
                if !mount.is_current()
                    || !mount.matches(&view.mount)
                    || !Rc::ptr_eq(&slot, &view.jump.core.frame)
                    || view.host.window_id() != window.window_handle().window_id()
                {
                    return;
                }
                if view.jump_scope(cx) != scope {
                    // Variable-height lists can settle their scroll offset during prepaint.
                    view.jump.invalidate();
                    cx.notify();
                    return;
                }
                if !window.is_window_active() || !view.contains_focus(window, cx) {
                    if view.jump.core.controller.retire() {
                        cx.notify();
                    }
                    return;
                }
                let controller = &mut view.jump.core.controller;
                if controller.reconcile_frame(Some(frame))
                    || (changed && controller.is_active() && frame.matches_active_session)
                {
                    cx.notify();
                }
            },
        );
        (Some(draft), Some(publisher))
    }

    fn jump_target(
        &self,
        id: &TargetId,
        frame: &JumpGeometryFrame,
        cx: &App,
    ) -> Option<FocusHandle> {
        let core = &self.jump.core;
        let s = self.jump.scope.as_ref()?;
        if frame.generation != core.generation || !frame.has_target(id) {
            return None;
        }
        for control in Control::ALL {
            if let Some((name, _, _)) = control.spec(s.edit, s.templates)
                && core.id(name) == *id
            {
                return Some(self.jump.handles[control as usize].clone());
            }
        }
        if s.edit {
            return (core.id("edit/body") == *id).then(|| self.body.focus_handle(cx));
        }
        if core.id("search") == *id {
            return Some(self.filter.focus_handle(cx));
        }
        self.jump
            .headers
            .borrow()
            .iter()
            .find_map(|(&index, (focus, height))| {
                if core.id(format!("row/{index}")) != *id {
                    return None;
                }
                self.rows.get(*self.filtered.get(index)?)?;
                let row = self.scroll.bounds_for_item(index)?;
                let viewport = self.scroll.viewport_bounds();
                (row.top() < viewport.bottom() && row.top() + *height > viewport.top())
                    .then(|| focus.clone())
            })
    }

    pub(in crate::gpui_frontend) fn handle_quick_notes_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let window_id = window.window_handle().window_id();
        let owned = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.quick_notes_view
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
                && if self.popout {
                    self.host_receipt.as_ref().is_some_and(|host| {
                        host.mount.matches(&self.mount)
                            && root.quick_notes_native_host_is_current(host, window_id, self.native)
                    })
                } else {
                    root.native_window == self.native
                        && root
                            .root_window
                            .is_some_and(|host| host.window_id() == window_id)
                        && root.floating_workspace.is_mounted(
                            self.floating_workspace_key(),
                            self.floating_mount_identity(),
                        )
                }
        });
        if self.context_menu.is_some() {
            if !owned {
                if self.jump.core.controller.retire() {
                    cx.notify();
                }
                return false;
            }
            return self.handle_popup_jump(receipt, window, cx);
        }
        if !owned
            || !self.contains_focus(window, cx)
            || !self.current(window, cx)
            || window.has_active_prompt()
            || !scoped_jump::host_matches(
                self.native,
                self.host.window_id() == window.window_handle().window_id(),
                self.popout || self.visibility.visible.load(Ordering::Acquire),
                window.is_window_active(),
                receipt,
            )
            || self.context_menu.is_some()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || context_stack_has_primary(&window.context_stack(), "Dialog")
            || context_stack_has_primary(&window.context_stack(), "AlertDialog")
            || (self.filter.focus_handle(cx).is_focused(window)
                && self.filter.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                }))
            || (self.body.focus_handle(cx).is_focused(window)
                && self.body.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                }))
        {
            if self.jump.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if self.jump.scope.is_none() || self.jump.scope != self.jump_scope(cx) {
            self.jump.invalidate();
            cx.notify();
            return false;
        }
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && self
                .jump
                .handles
                .iter()
                .any(|handle| handle.is_focused(window))
        {
            return true;
        }
        if !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let core = &mut self.jump.core;
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let focus = outcome
            .selected_target
            .as_ref()
            .and_then(|id| self.jump_target(id, frame.as_ref()?, cx));
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }
}
