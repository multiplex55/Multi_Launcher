//! Jump owns focus only. Results additionally adopt the checked selection used by Enter.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use scoped_jump::ScopedJump;
use std::{cell::{Cell, RefCell}, rc::Rc};

#[derive(PartialEq)]
struct Scope {
    mount: u64,
    popout: bool,
    page: (u64, u64, usize),
    selection: u64,
    search: Option<SearchId>,
    kind: SearchKind,
    count: usize,
    running: bool,
    validating: bool,
    ready: bool,
    disclosures: (bool, bool, bool, bool),
    matching: matching_modes::MatchingModes,
    criteria: request_filters::Criteria,
    diagnostics: (u64, u64, bool),
    roots: RootScope,
    query: String,
    filter: String,
    outer: Point<Pixels>,
    form: Point<Pixels>,
    results: Point<Pixels>,
}

#[derive(Clone)]
struct Target {
    id: TargetId,
    focus: FocusHandle,
    text: bool,
    row: Option<(usize, SelectionReceipt)>,
}

pub(super) struct Jump {
    core: ScopedJump,
    scope: Option<Scope>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    controls: RefCell<HashMap<String, FocusHandle>>,
    targets: RefCell<Vec<Target>>,
    radio_hint_symbols: Cell<usize>,
    _subscriptions: [Subscription; 2],
}

impl Jump {
    fn new(
        controller: JumpModeController,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<FileSearchView>,
    ) -> Self {
        let core = ScopedJump::new("file-search", controller);
        let generation = core.generation;
        let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
            if let Some(jump) = view.jump.as_mut()
                && jump.core.generation == generation
                && jump.core.controller.retire()
            {
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active()
                && let Some(jump) = view.jump.as_mut()
                && jump.core.generation == generation
                && jump.core.controller.retire()
            {
                cx.notify();
            }
        });
        Self {
            core,
            scope: None,
            draft: None,
            controls: Default::default(),
            targets: Default::default(),
            radio_hint_symbols: Cell::new(1),
            _subscriptions: [blur, activation],
        }
    }

    fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.draft = None;
        self.targets.get_mut().clear();
    }
}

fn checked_result(
    rendered: &SelectionReceipt,
    live: Option<&SelectionReceipt>,
    original_index: Option<usize>,
) -> bool {
    original_index == Some(rendered.index)
        && live.is_some_and(|live| {
            rendered == live && rendered.path.as_os_str() == live.path.as_os_str()
        })
}

fn measured(frame: &JumpGeometryFrame, core: &ScopedJump, id: &TargetId) -> bool {
    frame.generation == core.generation && frame.has_target(id)
}

fn hint_symbols_for(count: usize, alphabet: usize) -> usize {
    let alphabet = alphabet.max(2);
    let mut symbols = 1;
    let mut capacity = alphabet;
    while capacity < count {
        capacity = capacity.saturating_mul(alphabet);
        symbols += 1;
    }
    symbols
}

impl FileSearchView {
    fn jump_scope(&self, window: &Window, cx: &App) -> Option<Scope> {
        if !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || self.rehosting
            || self.collapsed
            || self.form.picker_pending
            || self.admission.is_fenced()
            || self.row_menu.is_open()
            || self.preview_host_pending
            || self.pending_launch.is_some()
            || self.export_state.pending
            || self.diagnostics.recovery_pending
            || self.filename_columns.resizing()
            || self.gesture_cold.is_some()
        {
            return None;
        }
        Some(Scope {
            mount: self.mount_receipt.generation(),
            popout: self.popout,
            page: self.page_revision(),
            selection: self.selection_revision,
            search: self.active,
            kind: self.kind,
            count: self.row_count(),
            running: self.running(),
            validating: self.validating,
            ready: self.search_enabled(cx),
            disclosures: (
                self.mode_preferences.filters_expanded(),
                self.request_filters.loaded,
                self.request_filters.date_open,
                self.request_filters.size_open,
            ),
            matching: self.mode_preferences.draft,
            criteria: self.request_filters.draft.clone(),
            diagnostics: (
                self.diagnostics.epoch.load(Ordering::Acquire),
                self.diagnostics.recovery_revision,
                self.diagnostics.recovery_visible,
            ),
            roots: self.form.scope,
            query: self.term.read(cx).value().to_string(),
            filter: self.filter.read(cx).value().to_string(),
            outer: self.outer_scroll.offset(),
            form: self.form_scroll.offset(),
            results: self.results_scroll.offset(),
        })
    }

    pub(super) fn search_enabled(&self, cx: &App) -> bool {
        !self.running()
            && !self.form.picker_pending
            && self
                .form
                .search_available(self.term.read(cx).value().as_str())
            && self.metadata_error_for(self.kind).is_none()
    }

    pub(super) fn begin_jump(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.jump.is_none() {
            let controller = self.root.upgrade()?.read(cx).search_jump_mode.fresh();
            self.jump = Some(Jump::new(controller, &self.focus, window, cx));
        }
        let scope = self.jump_scope(window, cx);
        let jump = self.jump.as_mut()?;
        if jump.scope != scope {
            jump.invalidate();
            jump.scope = scope;
        }
        jump.targets.get_mut().clear();
        jump.draft = jump.scope.as_ref().and_then(|_| jump.core.begin());
        let draft = jump.draft.clone()?;
        let slot = jump.core.frame.clone();
        Some(
            jump.core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    if !view
                        .jump
                        .as_ref()
                        .is_some_and(|jump| Rc::ptr_eq(&slot, &jump.core.frame))
                    {
                        return;
                    }
                    let scope = view.jump_scope(window, cx);
                    let Some(jump) = view.jump.as_mut() else {
                        return;
                    };
                    if scope != jump.scope {
                        jump.invalidate();
                        cx.notify();
                        return;
                    }
                    let symbols = hint_symbols_for(frame.targets.len(), jump.core.controller.alphabet().symbols().len());
                    if symbols > jump.radio_hint_symbols.get() {
                        // Reserve space before Jump starts, and never shrink it
                        // while a prefix or a changing viewport is being measured.
                        jump.radio_hint_symbols.set(symbols);
                        cx.notify();
                        return;
                    }
                    let controller = &mut jump.core.controller;
                    if !window.is_window_active() || !view.focus.contains_focused(window, cx) {
                        if controller.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                }),
        )
    }

    pub(super) fn jump_handle(&self, name: &str, cx: &App) -> Option<FocusHandle> {
        let jump = self.jump.as_ref()?;
        if !jump.core.controller.enabled() {
            return None;
        }
        Some(
            jump.controls
                .borrow_mut()
                .entry(name.to_owned())
                .or_insert_with(|| cx.focus_handle().tab_stop(true))
                .clone(),
        )
    }

    /// Leave the badge area clear of the radio label while Jump is active.
    pub(super) fn radio_hint_space(&self, cx: &App) -> Option<(f32, f32)> {
        let jump = self.jump.as_ref().filter(|jump| jump.draft.is_some())?;
        let metrics = appearance::current(cx).metrics;
        Some((
            jump_mode::jump_badge_width(jump.radio_hint_symbols.get(), metrics),
            jump_mode::jump_badge_height(metrics),
        ))
    }

    pub(super) fn jump_button(
        &self,
        button: Button,
        name: &str,
        label: &str,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let Some(focus) = self.jump_handle(name, cx) else {
            return button.into_any_element();
        };
        self.jump_existing(button.track_focus(&focus), name, label, &focus, enabled, cx)
    }

    pub(super) fn jump_existing(
        &self,
        element: impl IntoElement,
        name: &str,
        label: &str,
        focus: &FocusHandle,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        if !enabled {
            return element.into_any_element();
        }
        self.jump_wrap(element, name, label, TargetKind::Button, focus, None, cx)
    }

    pub(super) fn jump_input(
        &self,
        element: impl IntoElement,
        name: &str,
        label: &str,
        input: &Entity<InputState>,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        if !enabled {
            return element.into_any_element();
        }
        self.jump_wrap(
            element,
            name,
            label,
            TargetKind::TextEntry,
            &input.focus_handle(cx),
            None,
            cx,
        )
    }

    pub(super) fn jump_row(
        &self,
        element: impl IntoElement,
        position: usize,
        row: &SelectionReceipt,
        cx: &App,
    ) -> AnyElement {
        let Some(focus) = self.result_row_focus(row.index) else {
            return element.into_any_element();
        };
        self.jump_wrap(
            element,
            &format!("result/{position}/{}", row.index),
            "Search result",
            TargetKind::Action,
            focus,
            Some((position, row.clone())),
            cx,
        )
    }

    pub(super) fn jump_wrap(
        &self,
        element: impl IntoElement,
        name: &str,
        label: &str,
        kind: TargetKind,
        focus: &FocusHandle,
        row: Option<(usize, SelectionReceipt)>,
        cx: &App,
    ) -> AnyElement {
        let Some(jump) = self.jump.as_ref().filter(|jump| jump.draft.is_some()) else {
            return element.into_any_element();
        };
        let mut targets = jump.targets.borrow_mut();
        let order = targets.len() as u64;
        targets.push(Target {
            id: jump.core.id(name),
            focus: focus.clone(),
            text: kind == TargetKind::TextEntry,
            row,
        });
        jump.core.wrap(
            element,
            name.to_owned(),
            label,
            kind,
            order,
            jump.draft.clone(),
            cx,
        )
    }

    pub(in crate::gpui_frontend) fn handle_file_search_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(jump) = self.jump.as_ref() else {
            return false;
        };
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && jump
                .targets
                .borrow()
                .iter()
                .any(|target| !target.text && target.focus.is_focused(window));
        if !held && !jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let host = window.window_handle().window_id();
        let allowed = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.file_search_membership_enabled()
                && root.file_search_host_current(self, host)
                && (self.popout
                    || (root.floating_workspace.focused_window() == Some(FLOATING_KEY)
                        && root.floating_workspace.active_capture().is_none()
                        && !root.root_menu_or_dialog_open(&window.context_stack())))
                && scoped_jump::host_matches(
                    self.native,
                    self.host.window_id() == host,
                    self.popout || root.root_visibility.visible.load(Ordering::Acquire),
                    window.is_window_active(),
                    receipt,
                )
        }) && self.focus.contains_focused(window, cx)
            && self.form_host_current(&self.mount_receipt, window, cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && !self.directory_input_state(window, cx).1
            && !self.request_filter_input_state(window, cx).1
            && !self.term.read(cx).has_active_composition()
            && !self.filter.read(cx).has_active_composition();
        let scope = self.jump_scope(window, cx);
        let Some(jump) = self.jump.as_mut() else {
            return false;
        };
        if !allowed || scope.is_none() || scope != jump.scope {
            jump.invalidate();
            cx.notify();
            return false;
        }
        if held {
            return true;
        }
        let core = &mut jump.core;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let target = result.selected_target.as_ref().and_then(|id| {
            let frame = frame.as_ref()?;
            if !measured(frame, core, id) {
                return None;
            }
            jump.targets
                .borrow()
                .iter()
                .find(|target| target.id == *id)
                .cloned()
        });
        drop(frame);
        if retired || result.repaint {
            cx.notify();
        }
        if let Some(target) = target {
            if let Some((position, row)) = target.row {
                let original = self
                    .visible_rows()
                    .contains(&position)
                    .then(|| self.refinement.original_index(position));
                if !checked_result(
                    &row,
                    self.raw_row_receipt(cx.entity_id(), row.index).as_ref(),
                    original,
                ) || self.result_row_focus(row.index) != Some(&target.focus)
                {
                    return result.consumed;
                }
                target.focus.focus(window, cx);
                if target.focus.is_focused(window) {
                    self.select_row(row.index, cx);
                }
            } else {
                target.focus.focus(window, cx);
            }
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, point, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[::core::prelude::v1::test]
    fn radio_hint_space_covers_the_longest_allocated_code() {
        assert_eq!(hint_symbols_for(0, 26), 1);
        assert_eq!(hint_symbols_for(26, 26), 1);
        assert_eq!(hint_symbols_for(27, 26), 2);
        assert_eq!(hint_symbols_for(676, 26), 2);
        assert_eq!(hint_symbols_for(677, 26), 3);
        assert_eq!(hint_symbols_for(5, 2), 3);
    }

    #[::core::prelude::v1::test]
    fn file_search_jump_checks_projection_exact_path_search_and_content_occurrence() {
        let path = PathBuf::from("dir/item.txt");
        let key = |occurrence| FileSearchResultKey::Content {
            path: PathIdentity::from_path(&path),
            line_number: 5,
            byte_start: 1,
            byte_end: 3,
            occurrence,
        };
        let row = SelectionReceipt {
            file_group: false,
            owner: EntityId::from(3),
            search: SearchId(7),
            generation: 8,
            selection_revision: 9,
            index: 1,
            path: path.clone(),
            kind: FileKind::File,
            content_key: Some(key(1)),
        };
        assert!(checked_result(&row, Some(&row), Some(1)));
        assert!(!checked_result(&row, Some(&row), None));
        assert!(!checked_result(&row, Some(&row), Some(2)));
        for other in [
            SelectionReceipt {
                content_key: Some(key(0)),
                ..row.clone()
            },
            SelectionReceipt {
                search: SearchId(8),
                ..row.clone()
            },
            SelectionReceipt {
                generation: 9,
                ..row.clone()
            },
            SelectionReceipt {
                selection_revision: 10,
                ..row.clone()
            },
            SelectionReceipt {
                path: "dir/./item.txt".into(),
                ..row.clone()
            },
        ] {
            assert!(!checked_result(&row, Some(&other), Some(1)));
        }
    }

    #[::core::prelude::v1::test]
    fn file_search_jump_rejects_clipped_rows_and_retired_popup_frames() {
        let core = ScopedJump::new(
            "file-search",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(98.)));
        for (order, name) in ["start", "export", "result/0/0", "result/1/1", "result/2/2"]
            .into_iter()
            .enumerate()
        {
            let kind = if order < 2 {
                TargetKind::Button
            } else {
                TargetKind::Action
            };
            let meta = TargetMetadata::new(core.id(name), name, kind, order as u64);
            let bounds = Bounds::new(
                point(px(-40.), px(order as f32 * 32.)),
                size(px(360.), px(30.)),
            );
            if let Some(target) = clipped_jump_geometry(meta, bounds, viewport) {
                draft.targets.push(target);
            }
        }
        let frame = draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        for name in ["start", "export", "result/0/0"] {
            assert!(measured(&frame, &core, &core.id(name)));
        }
        for name in ["cancel", "result/1/1", "result/2/2"] {
            assert!(!measured(&frame, &core, &core.id(name)));
        }
        let next = ScopedJump::new("file-search", core.controller.fresh());
        assert!(!measured(&frame, &next, &core.id("export")));
    }
}
