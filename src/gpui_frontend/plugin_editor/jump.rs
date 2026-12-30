//! Focus-only Plugin Settings targets. Each projection owns a fresh geometry
//! slot so a deferred paint from a previous filter or host cannot publish into it.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    mount: floating_workspace::MountIdentity,
    popout: bool,
    visibility: u64,
    session: u64,
    request: u64,
    catalog: u64,
    filter: SharedString,
    authoring: bool,
    reading: bool,
    membership: Option<Arc<PluginMembershipSnapshot>>,
    rows: Vec<EditorRow>,
}

struct Binding {
    label: String,
    kind: TargetKind,
    order: u64,
    focus: FocusHandle,
}

pub(super) struct Panel {
    core: scoped_jump::ScopedJump,
    draft: Rc<RefCell<JumpGeometryDraft>>,
    scope: Scope,
    bindings: HashMap<String, Binding>,
}

fn control_id(name: &str, kind: PluginEditorControlKind) -> String {
    match kind {
        PluginEditorControlKind::Enabled => format!("enabled-{name}"),
        PluginEditorControlKind::Capability(leaf) => format!("capability-{name}-{}", leaf.id()),
    }
}

fn eligible_controls(
    row: &EditorRow,
    membership_loaded: bool,
    authoring: bool,
    reading: bool,
) -> impl Iterator<Item = PluginEditorControlKind> + '_ {
    let (name, _, leaves, member) = row;
    let editable = authoring && !reading;
    (editable && membership_loaded && editable_membership(name).is_some())
        .then_some(PluginEditorControlKind::Enabled)
        .into_iter()
        .chain(
            leaves
                .iter()
                .filter(move |_| editable && capability_editable(*member, false))
                .map(|(leaf, _)| PluginEditorControlKind::Capability(*leaf)),
        )
}

impl PluginEditorView {
    pub(super) fn filter_changed(
        &mut self,
        _: Entity<InputState>,
        event: &InputEvent,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::Change) {
            self.jump = None;
        }
        cx.notify();
    }

    pub(super) fn retire_jump(&mut self, cx: &mut Context<Self>) {
        if self
            .jump
            .as_mut()
            .is_some_and(|jump| jump.core.controller.retire())
        {
            cx.notify();
        }
    }

    fn jump_scope(&self, root: &RootWindow, rows: Vec<EditorRow>, cx: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.rehosting
            || self.membership_review.is_some()
            || (self.pending && !matches!(self.pending_kind, Some(PendingKind::MembershipRead)))
            || (!self.popout && self.attached_collapsed)
            || !root.search_jump_mode.enabled()
        {
            return None;
        }
        Some(Scope {
            mount: self.floating_mount(),
            popout: self.popout,
            visibility: if self.popout {
                0
            } else {
                root.root_visibility
                    .request_revision
                    .load(Ordering::Acquire)
            },
            session: self.session,
            request: self.request,
            catalog: root.search_catalog.canonical_revision,
            filter: self.filter.read(cx).value(),
            authoring: builtin_authoring_current(root),
            reading: self.pending,
            membership: self.membership.clone(),
            rows,
        })
    }

    fn reveal_focus(&self, name: &str, kind: PluginEditorControlKind) -> Option<&FocusHandle> {
        self.exact_reveal
            .as_ref()
            .filter(|request| request.target.name == name && request.target.kind == kind)
            .map(|request| &request.focus)
    }

    pub(super) fn prepare_jump(
        &mut self,
        rows: &[EditorRow],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let previous = self.jump.take();
        // A membership write leases the focused checkbox through a deferred
        // admission check. Keep its handle mounted even while hints are disabled.
        for (name, _, leaves, _) in rows {
            for kind in std::iter::once(PluginEditorControlKind::Enabled).chain(
                leaves
                    .iter()
                    .map(|(leaf, _)| PluginEditorControlKind::Capability(*leaf)),
            ) {
                let id = control_id(name, kind);
                if let Some(focus) = self.reveal_focus(name, kind).cloned() {
                    self.control_focus.insert(id, focus);
                } else {
                    self.control_focus
                        .entry(id)
                        .or_insert_with(|| cx.focus_handle());
                }
            }
        }
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        let scope = self.jump_scope(root, rows.to_vec(), cx)?;
        let panel = if let Some(mut panel) = previous.filter(|panel| panel.scope == scope) {
            panel.core.controller.sync_configuration();
            panel.draft = panel.core.begin()?;
            panel
        } else {
            let core = scoped_jump::ScopedJump::new("plugin-editor", root.search_jump_mode.fresh());
            let mut bindings = HashMap::new();
            let mut bind = |id: String, label: String, kind, focus| {
                let order = bindings.len() as u64;
                bindings.insert(
                    id,
                    Binding {
                        label,
                        kind,
                        order,
                        focus,
                    },
                );
            };
            if !scope.reading {
                bind(
                    "presentation".into(),
                    if self.popout { "Dock" } else { "Pop Out" }.into(),
                    TargetKind::Button,
                    cx.focus_handle(),
                );
            }
            bind(
                "filter".into(),
                "Filter plugins".into(),
                TargetKind::TextEntry,
                self.filter.focus_handle(cx),
            );
            for row in rows {
                let name = &row.0;
                for kind in eligible_controls(row, self.membership.is_some(), scope.authoring, scope.reading) {
                    let id = control_id(name, kind);
                    let Some(focus) = self.control_focus.get(&id).cloned() else {
                        continue;
                    };
                    let label = match kind {
                        PluginEditorControlKind::Enabled => format!("{name} Enabled"),
                        PluginEditorControlKind::Capability(leaf) => {
                            format!("{name}: {}", leaf.label())
                        }
                    };
                    bind(id, label, TargetKind::Checkbox, focus);
                }
            }
            if !scope.reading {
                bind(
                    "reload-membership".into(),
                    "Reload membership".into(),
                    TargetKind::Button,
                    self.reload_focus.clone(),
                );
            }
            Panel {
                draft: core.begin()?,
                scope,
                core,
                bindings,
            }
        };
        let generation = panel.core.generation;
        let publisher = panel.core.publish(
            panel.draft.clone(),
            cx,
            move |view, frame, window, cx, changed| {
                let focused = view.owns_focus(window, cx) && window.is_window_active();
                let Some(panel) = view
                    .jump
                    .as_mut()
                    .filter(|panel| panel.core.generation == generation)
                else {
                    return;
                };
                let controller = &mut panel.core.controller;
                let repaint = if focused {
                    controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                } else {
                    controller.retire()
                };
                if repaint {
                    cx.notify();
                }
            },
        );
        self.jump = Some(panel);
        Some(publisher)
    }

    pub(super) fn jump_wrap(&self, element: impl IntoElement, id: &str, cx: &App) -> AnyElement {
        if let Some(panel) = &self.jump
            && let Some(binding) = panel.bindings.get(id)
        {
            panel.core.wrap(
                element,
                id.to_owned(),
                &binding.label,
                binding.kind,
                binding.order,
                Some(panel.draft.clone()),
                cx,
            )
        } else {
            element.into_any_element()
        }
    }

    pub(super) fn jump_presentation(&self, button: Button, cx: &App) -> AnyElement {
        let Some(panel) = &self.jump else {
            return button.into_any_element();
        };
        let Some(binding) = panel.bindings.get("presentation") else {
            return button.into_any_element();
        };
        let button = panel
            .core
            .reserve_button_hint(button, panel.bindings.len(), 0, cx);
        self.jump_wrap(button.track_focus(&binding.focus), "presentation", cx)
    }

    pub(super) fn jump_reload(&self, button: Button, cx: &App) -> AnyElement {
        let button = button.track_focus(&self.reload_focus);
        let Some(panel) = &self.jump else {
            return button.into_any_element();
        };
        let Some(binding) = panel.bindings.get("reload-membership") else {
            return button.into_any_element();
        };
        let button = panel.core.reserve_button_hint(button, panel.bindings.len(), binding.order, cx);
        self.jump_wrap(button, "reload-membership", cx)
    }

    pub(super) fn jump_checkbox(
        &self,
        control: Checkbox,
        name: &str,
        kind: PluginEditorControlKind,
        cx: &App,
    ) -> AnyElement {
        let id = control_id(name, kind);
        let binding = self.jump.as_ref().and_then(|panel| panel.bindings.get(&id));
        let focus = self.control_focus.get(&id);
        let control = control.when_some(focus, |control, focus| control.track_focus(focus));
        let control = if binding.is_some() {
            self.jump_wrap(
                div()
                    .min_h(px(jump_mode::jump_badge_height(
                        appearance::current(cx).metrics,
                    )))
                    .flex()
                    .items_center()
                    .child(control),
                &id,
                cx,
            )
        } else {
            control.into_any_element()
        };
        if let Some(focus) = self.reveal_focus(name, kind) {
            self.reveal_rows.track(focus.clone(), control)
        } else {
            control
        }
    }

    pub(in crate::gpui_frontend) fn handle_plugin_jump(
        &mut self,
        root: &mut RootWindow,
        allowed: bool,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = self.jump.as_ref() else {
            return false;
        };
        if !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let owner = cx.entity_id();
        if !allowed
            || !self.owns_focus(window, cx)
            || window.has_active_prompt()
            || (!self.popout && root.floating_workspace.active_capture().is_some())
            || self.filter.read(cx).has_active_composition()
            || self.effect_host(root, window, cx, owner, false).is_none()
            || self
                .jump_scope(
                    root,
                    editor_rows(root, &self.filter.read(cx).value().to_lowercase()),
                    cx,
                )
                .as_ref()
                != Some(&panel.scope)
        {
            self.retire_jump(cx);
            return false;
        }
        let Some(panel) = self.jump.as_mut() else {
            return false;
        };
        let core = &mut panel.core;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        root.search_jump_mode
            .held_owned_vkeys
            .extend(core.controller.held_owned_vkeys.drain());
        if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|frame| frame.generation == core.generation && frame.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some(binding) = panel.bindings.get(name)
        {
            binding.focus.focus(window, cx);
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
    use gpui_kit::{point, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn row(member: bool) -> EditorRow {
        (
            "calculator".into(),
            "Calculator".into(),
            vec![(PluginCapabilityLeaf::Search, true)],
            member,
        )
    }

    #[::core::prelude::v1::test]
    fn plugin_editor_jump_disabled_membership_and_capabilities_are_excluded() {
        use PluginEditorControlKind::{Capability, Enabled};
        let search = Capability(PluginCapabilityLeaf::Search);
        let controls = |member, loaded| eligible_controls(&row(member), loaded, true, false).collect::<Vec<_>>();
        assert_eq!(controls(true, true), [Enabled, search]);
        assert_eq!(controls(false, true), [Enabled]);
        assert_eq!(controls(true, false), [search]);
        assert!(controls(false, false).is_empty());
        assert!(eligible_controls(&row(true), true, false, false).next().is_none());
        assert!(eligible_controls(&row(true), true, true, true).next().is_none());
        assert_ne!(
            control_id("calculator", Enabled),
            control_id("calculator", search)
        );
    }

    #[::core::prelude::v1::test]
    fn plugin_editor_jump_stale_filter_catalog_membership_or_request_changes_scope() {
        let owner = utility_mount::MountOwner::default();
        let scope = Scope {
            mount: plugin_mount_identity(&owner.attach()),
            popout: false,
            visibility: 10,
            session: 3,
            request: 8,
            catalog: 14,
            filter: "calc".into(),
            authoring: true,
            reading: false,
            membership: None,
            rows: vec![row(true)],
        };
        for changed in [
            Scope {
                filter: "Calc".into(),
                ..scope.clone()
            },
            Scope {
                catalog: 15,
                ..scope.clone()
            },
            Scope {
                authoring: false,
                ..scope.clone()
            },
            Scope {
                reading: true,
                ..scope.clone()
            },
            Scope {
                request: 9,
                ..scope.clone()
            },
            Scope {
                visibility: 11,
                ..scope.clone()
            },
            Scope {
                rows: vec![row(false)],
                ..scope.clone()
            },
            Scope {
                rows: vec![],
                ..scope.clone()
            },
            Scope {
                popout: true,
                ..scope.clone()
            },
            Scope {
                mount: plugin_mount_identity(&owner.attach()),
                ..scope.clone()
            },
        ] {
            assert!(scope != changed);
        }
    }

    #[::core::prelude::v1::test]
    fn plugin_editor_jump_clipped_row_and_host_transfer_retire_hints() {
        let mut core = scoped_jump::ScopedJump::new(
            "plugin-editor",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let name = control_id("calculator", PluginEditorControlKind::Enabled);
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let measure = |generation, height| {
            let mut draft = JumpGeometryDraft::new(generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(height)));
            for (i, (id, kind)) in [
                ("filter", TargetKind::TextEntry),
                (name.as_str(), TargetKind::Checkbox),
            ]
            .into_iter()
            .enumerate()
            {
                let meta = TargetMetadata::new(
                    scoped_jump::target_id("plugin-editor", generation, id),
                    id,
                    kind,
                    i as u64,
                );
                let bounds =
                    Bounds::new(point(px(0.), px(i as f32 * 40.)), size(px(180.), px(34.)));
                if let Some(target) = clipped_jump_geometry(meta, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            draft.finish(None, &[], &Default::default(), metrics)
        };
        let full = measure(core.generation, 80.);
        let clipped = measure(core.generation, 42.);
        assert!(full.has_target(&core.id(name.clone())));
        assert!(!clipped.has_target(&core.id(name.clone())));
        assert!(core.controller.start(&full));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
        assert!(core.controller.start(&full));
        assert!(
            core.controller
                .reconcile_frame(Some(&measure(core.generation + 1, 80.)))
        );
    }
}
