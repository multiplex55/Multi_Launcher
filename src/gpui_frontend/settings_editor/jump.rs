//! Focus-only Jump targets for the shared attached and native Settings panel.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use multi_launcher::settings_editor::catalog::MainSettingsSection as Stock;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum Role {
    Dock,
    Filter,
    ExpandAll(bool),
    Section(MainSection),
    Theme,
    UtilityPicker,
    UtilityReset,
    UtilityRetry,
    Field(MainSection, u16, TargetKind),
    Plugins,
    TogglePlugins,
    SearchSave,
    ActionsSave,
    Cancel,
    PopOut,
}

impl Role {
    fn suppresses_held_activation(self) -> bool {
        match self {
            Self::Filter => false,
            Self::Field(_, _, kind) => matches!(kind, TargetKind::Button | TargetKind::Checkbox),
            _ => true,
        }
    }

    fn spec(self) -> (String, TargetKind, u64) {
        // Reserve the low bits for controls so hiding a conditional row never
        // changes another control's identity or moves it past the next section.
        const SECTION_STRIDE: u64 = 1 << 17;
        use TargetKind::{Button, TextEntry};
        let (name, order) = match self {
            Self::Dock => ("dock", 0),
            Self::Filter => return ("filter".into(), TextEntry, SECTION_STRIDE),
            Self::ExpandAll(true) => ("expand-all", 2),
            Self::ExpandAll(false) => ("collapse-all", 3),
            Self::Section(section) => {
                let rank = if let Some(top) = section.top_level() {
                    Stock::ALL
                        .into_iter()
                        .position(|s| s == top)
                        .unwrap_or(section.index())
                } else {
                    Stock::ALL.len()
                        + 1
                        + MainSection::plugin_order()
                            .filter(|s| *s != MainSection::Notes)
                            .chain(std::iter::once(MainSection::Notes))
                            .position(|s| s == section)
                            .unwrap_or(section.index())
                };
                return (
                    format!("section-{section:?}"),
                    Button,
                    (4 + rank as u64) * SECTION_STRIDE,
                );
            }
            Self::Theme | Self::UtilityPicker | Self::UtilityReset | Self::UtilityRetry => {
                let start = Self::Section(MainSection::LauncherWindow).spec().2;
                // The launcher projection owns every u16 field slot. Its trailing
                // controls follow the scales regardless of conditional fields.
                let end = start + SECTION_STRIDE;
                return match self {
                    Self::Theme => ("open-theme".into(), Button, end - 4),
                    Self::UtilityPicker => ("utility-picker".into(), TargetKind::ComboBox, end - 3),
                    Self::UtilityReset => ("utility-reset".into(), Button, end - 2),
                    _ => ("utility-retry".into(), Button, end - 1),
                };
            }
            Self::Field(section, slot, kind) => {
                let (name, _, start) = Self::Section(section).spec();
                return (format!("{name}-{slot}"), kind, start + 2 + u64::from(slot));
            }
            Self::Plugins => ("plugins", 3 + Stock::ALL.len() as u64),
            Self::TogglePlugins => ("toggle-plugins", 4 + Stock::ALL.len() as u64),
            Self::SearchSave => ("search-save", 100),
            Self::ActionsSave => ("actions-save", 101),
            Self::Cancel => ("cancel", 102),
            Self::PopOut => ("pop-out", 103),
        };
        (name.into(), Button, order * SECTION_STRIDE)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    disclosure: u64,
    utility_revision: u64,
    visibility: u64,
    present: [bool; MainSection::ORDER.len()],
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct PanelJump {
    shell: SettingsShellReceipt,
    scope: Scope,
    core: Rc<RefCell<scoped_jump::ScopedJump>>,
    draft: Rc<RefCell<JumpGeometryDraft>>,
    buttons: Rc<[(Role, FocusHandle)]>,
    bindings: Rc<RefCell<Vec<(Role, FocusHandle)>>>,
}

impl PanelJump {
    pub(in crate::gpui_frontend) fn focus(&self, role: Role) -> FocusHandle {
        self.buttons
            .iter()
            .find(|(r, _)| *r == role)
            .expect("Settings Jump button has a persistent focus handle")
            .1
            .clone()
    }

    pub(in crate::gpui_frontend) fn wrap(
        &self,
        element: impl IntoElement,
        role: Role,
        focus: FocusHandle,
        app: &App,
    ) -> AnyElement {
        let (name, kind, order) = role.spec();
        self.bindings.borrow_mut().push((role, focus));
        self.core.borrow().wrap(
            element,
            name.clone(),
            &name,
            kind,
            order,
            Some(self.draft.clone()),
            app,
        )
    }

    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        self.shell.window == window.window_handle().window_id()
            && self.shell.is_current(&root.settings_editor)
            && root.settings_editor.host.matches(&self.shell)
            && !root.settings_editor.attached_collapsed()
            && !root.settings_editor.utility_size_picker_open
            && self.scope.utility_revision == root.settings_editor.utility_size_revision
            && self.scope.disclosure == root.settings_editor.disclosure_revision()
            && self.scope.visibility
                == root
                    .root_visibility
                    .request_revision
                    .load(Ordering::Acquire)
            && self.scope.present
                == MainSection::ORDER.map(|s| root.settings_section_visible(s, cx))
    }
}

pub(in crate::gpui_frontend) fn field(
    jump: Option<&PanelJump>,
    section: MainSection,
    order: u16,
    kind: TargetKind,
    focus: FocusHandle,
    element: impl IntoElement,
    app: &App,
) -> AnyElement {
    // A compact checkbox can be shorter than its hint. Reserve the badge
    // height even when inactive so entering Jump never shifts the viewport.
    let element = if kind == TargetKind::Checkbox {
        div()
            .min_h(px(jump_mode::jump_badge_height(
                appearance::current(app).metrics,
            )))
            .flex()
            .items_center()
            .child(element)
            .into_any_element()
    } else {
        element.into_any_element()
    };
    let Some(jump) = jump else {
        return element;
    };
    jump.wrap(element, Role::Field(section, order, kind), focus, app)
}

pub(super) fn button(
    jump: &Option<PanelJump>,
    role: Role,
    app: &App,
    button: Button,
) -> AnyElement {
    let Some(jump) = jump else {
        return button.into_any_element();
    };
    let focus = jump.focus(role);
    jump.wrap(button.track_focus(&focus), role, focus, app)
}

impl SettingsEditorState {
    pub(in crate::gpui_frontend) fn panel_jump(&self) -> Option<PanelJump> {
        self.jump.clone()
    }
}

// A hint may move focus or outlive the panel that consumed its first keydown.
fn transfer_held(panel: &mut JumpModeController, root: &mut JumpModeController) {
    root.held_owned_vkeys.extend(panel.held_owned_vkeys.drain());
}

impl RootWindow {
    pub(super) fn begin_settings_jump(
        &mut self,
        busy: bool,
        present: [bool; MainSection::ORDER.len()],
        cx: &mut Context<Self>,
    ) -> (Option<PanelJump>, Option<AnyElement>) {
        let editor = &mut self.settings_editor;
        let previous = editor.jump.take();
        let Some(shell) = editor.shell_receipt() else {
            return (None, None);
        };
        if busy
            || editor.showing_theme()
            || editor.attached_collapsed()
            || editor.utility_size_picker_open
            || !self.search_jump_mode.enabled()
        {
            return (None, None);
        }
        let scope = Scope {
            disclosure: editor.disclosure_revision(),
            utility_revision: editor.utility_size_revision,
            visibility: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            present,
        };
        let previous = previous.filter(|jump| shell.matches_exact(&jump.shell));
        let buttons = previous
            .as_ref()
            .map(|jump| jump.buttons.clone())
            .unwrap_or_else(|| {
                let mut handles: Vec<_> = [
                    Role::Dock,
                    Role::Theme,
                    Role::UtilityPicker,
                    Role::UtilityReset,
                    Role::UtilityRetry,
                    Role::ExpandAll(true),
                    Role::ExpandAll(false),
                    Role::TogglePlugins,
                    Role::SearchSave,
                    Role::ActionsSave,
                    Role::Cancel,
                    Role::PopOut,
                ]
                .into_iter()
                .map(|role| (role, cx.focus_handle()))
                .collect();
                if let Some(sections) = &editor.section_focus {
                    handles.extend(
                        MainSection::ORDER
                            .into_iter()
                            .map(|s| (Role::Section(s), sections[s.index()].clone())),
                    );
                }
                if let Some(focus) = &editor.plugins_focus {
                    handles.push((Role::Plugins, focus.clone()));
                }
                handles.into()
            });
        let core = previous
            .filter(|jump| jump.scope == scope)
            .map(|jump| jump.core)
            .unwrap_or_else(|| {
                Rc::new(RefCell::new(scoped_jump::ScopedJump::new(
                    "settings",
                    self.search_jump_mode.fresh(),
                )))
            });
        core.borrow_mut().controller.sync_configuration();
        let Some(draft) = core.borrow().begin() else {
            return (None, None);
        };
        let jump = PanelJump {
            shell,
            scope,
            core: core.clone(),
            draft: draft.clone(),
            buttons,
            bindings: Default::default(),
        };
        let slot = core.borrow().frame.clone();
        let publisher =
            core.borrow()
                .publish(draft, cx, move |root, frame, window, cx, changed| {
                    let Some(jump) = root.settings_editor.jump.as_ref() else {
                        return;
                    };
                    if !Rc::ptr_eq(&slot, &jump.core.borrow().frame) {
                        return;
                    }
                    let controller = &mut jump.core.borrow_mut().controller;
                    let repaint = if !window.is_window_active()
                        || !root
                            .settings_owner_focus_handle
                            .contains_focused(window, cx)
                        || !jump.current(root, window, cx)
                    {
                        controller.retire()
                    } else {
                        controller.reconcile_frame(Some(frame))
                            || (changed && controller.is_active() && frame.matches_active_session)
                    };
                    if repaint {
                        cx.notify();
                    }
                });
        editor.jump = Some(jump.clone());
        (Some(jump), Some(publisher))
    }

    pub(in crate::gpui_frontend) fn retire_settings_jump(&mut self) -> bool {
        self.settings_editor
            .jump
            .as_ref()
            .is_some_and(|jump| jump.core.borrow_mut().controller.retire())
    }

    pub(in crate::gpui_frontend) fn handle_settings_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(jump) = self.settings_editor.panel_jump() else {
            return false;
        };
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && jump
                .bindings
                .borrow()
                .iter()
                .any(|(role, focus)| role.suppresses_held_activation() && focus.is_focused(window))
        {
            return true;
        }
        if !jump
            .core
            .borrow()
            .controller
            .should_process_key_down(receipt)
        {
            return false;
        }
        if !jump.current(self, window, cx)
            || self.settings_transition_busy(cx)
            || self.settings_transfer_controls(cx).is_none_or(|controls| {
                controls
                    .iter()
                    .any(|control| control.input.read(cx).has_active_composition())
            })
        {
            if self.retire_settings_jump() {
                window.refresh();
                cx.notify();
            }
            return false;
        }
        let mut core = jump.core.borrow_mut();
        let generation = core.generation;
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), generation);
        transfer_held(&mut core.controller, &mut self.search_jump_mode);
        let selected = outcome.selected_target.as_ref().and_then(|id| {
            let frame = frame.as_ref()?;
            if frame.generation != generation || !frame.has_target(id) {
                return None;
            }
            jump.bindings
                .borrow()
                .iter()
                .find(|(role, focus)| {
                    core.id(role.spec().0) == *id
                        && self.settings_owner_focus_handle.contains(focus, window)
                })
                .map(|(_, focus)| focus.clone())
        });
        drop(frame);
        drop(core);
        if let Some(focus) = selected {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            window.refresh();
            cx.notify();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[::core::prelude::v1::test]
    fn held_hint_stays_owned_after_panel_retirement() {
        let mut root = JumpModeController::new(true, Default::default(), Default::default());
        let mut panel = root.fresh();
        let held = PhysicalKeydown {
            hwnd: 1,
            virtual_key: u16::from(b'A'),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: true,
        };
        panel.held_owned_vkeys.insert(held.virtual_key);
        transfer_held(&mut panel, &mut root);
        assert!(panel.held_owned_vkeys.is_empty());
        drop(panel);
        assert!(scoped_jump::consume_owned_held(&mut root, held));
        assert!(!scoped_jump::consume_owned_held(
            &mut root,
            PhysicalKeydown {
                held: false,
                ..held
            }
        ));
        assert!(!scoped_jump::consume_owned_held(&mut root, held));
    }

    #[::core::prelude::v1::test]
    fn settings_jump_order_tracks_panel_and_pins_notes_last() {
        let mut roles = vec![
            Role::Dock,
            Role::Filter,
            Role::ExpandAll(true),
            Role::ExpandAll(false),
        ];
        for top in Stock::ALL {
            if top == Stock::Plugins {
                roles.extend([Role::Plugins, Role::TogglePlugins]);
                roles.extend(
                    MainSection::plugin_order()
                        .filter(|s| *s != MainSection::Notes)
                        .map(Role::Section),
                );
                roles.push(Role::Section(MainSection::Notes));
            } else {
                roles.push(Role::Section(
                    MainSection::ORDER
                        .into_iter()
                        .find(|s| s.top_level() == Some(top))
                        .unwrap(),
                ));
            }
        }
        roles.extend([
            Role::SearchSave,
            Role::ActionsSave,
            Role::Cancel,
            Role::PopOut,
        ]);
        assert!(
            roles
                .windows(2)
                .all(|pair| pair[0].spec().2 < pair[1].spec().2)
        );
        let names = roles
            .iter()
            .map(|r| r.spec().0)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(names.len(), roles.len());
        assert_eq!(Role::Filter.spec().1, TargetKind::TextEntry);
    }

    #[::core::prelude::v1::test]
    fn field_hints_remain_between_their_section_and_the_next_header() {
        use MainSection::{ActionsFeedback, LauncherWindow, SearchResults};
        let roles = [
            Role::Section(LauncherWindow),
            Role::Field(LauncherWindow, 1, TargetKind::Checkbox),
            Role::Section(SearchResults),
            Role::Field(SearchResults, 1, TargetKind::Checkbox),
            Role::Field(SearchResults, 2, TargetKind::Slider),
            Role::Field(SearchResults, 3, TargetKind::TextEntry),
            Role::Section(ActionsFeedback),
            Role::Field(ActionsFeedback, 1, TargetKind::ComboBox),
            Role::SearchSave,
        ];
        assert!(
            roles
                .windows(2)
                .all(|pair| pair[0].spec().2 < pair[1].spec().2)
        );
        assert_ne!(roles[1].spec().0, roles[3].spec().0);
        assert!(roles[1].spec().2 < Role::Theme.spec().2);
        assert!(Role::Theme.spec().2 < roles[2].spec().2);
        assert_eq!(roles[4].spec().1, TargetKind::Slider);
        assert_eq!(roles[5].spec().1, TargetKind::TextEntry);
        assert!(roles[3].suppresses_held_activation());
        assert!(!roles[5].suppresses_held_activation());
        assert!(!Role::Filter.suppresses_held_activation());
    }

    #[::core::prelude::v1::test]
    fn utility_size_jump_follows_scales_and_theme_and_suppresses_held_activation() {
        let roles = [
            Role::Field(MainSection::LauncherWindow, u16::MAX, TargetKind::TextEntry),
            Role::Theme,
            Role::UtilityPicker,
            Role::UtilityReset,
            Role::UtilityRetry,
            Role::Section(MainSection::SearchResults),
        ];
        assert!(roles.windows(2).all(|pair| pair[0].spec().2 < pair[1].spec().2));
        assert_eq!(Role::UtilityPicker.spec().1, TargetKind::ComboBox);
        for (index, role) in roles.iter().enumerate().skip(1) {
            assert!(role.suppresses_held_activation());
            assert!(roles[..index].iter().all(|previous| previous.spec().0 != role.spec().0));
        }
    }

    #[::core::prelude::v1::test]
    fn settings_jump_clipping_and_rehosting_cannot_retarget_a_live_hint() {
        let mut core = scoped_jump::ScopedJump::new(
            "settings",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let measured = |generation, height| {
            let mut draft = JumpGeometryDraft::new(generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(height)));
            for (index, role) in [Role::Filter, Role::SearchSave].into_iter().enumerate() {
                let (name, kind, order) = role.spec();
                let id = scoped_jump::target_id("settings", generation, name.clone());
                let meta = TargetMetadata::new(id, &name, kind, order);
                let bounds = Bounds::new(
                    point(px(0.), px(index as f32 * 40.)),
                    size(px(180.), px(36.)),
                );
                if let Some(target) = clipped_jump_geometry(meta, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            draft.finish(None, &[], &Default::default(), metrics)
        };
        let full = measured(core.generation, 80.);
        let clipped = measured(core.generation, 40.);
        assert!(full.has_target(&core.id("search-save")));
        assert!(!clipped.has_target(&core.id("search-save")));
        assert!(core.controller.start(&full));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
        assert!(core.controller.start(&full));
        assert!(
            core.controller
                .reconcile_frame(Some(&measured(core.generation + 1, 80.)))
        );
    }
}
