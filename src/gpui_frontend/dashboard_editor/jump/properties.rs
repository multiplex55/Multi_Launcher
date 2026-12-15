//! Property renderers run during layout. Their weak draft lease registers only
//! mounted controls in the same frame as the toolbar and token-ordered slots.
use super::*;
mod quick_tools;
pub(in crate::gpui_frontend::dashboard_editor) use quick_tools::{QuickBindings, QuickControl};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Property {
    Count,
    Recent,
    Reset,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Owner {
    token: SlotToken,
    widget: String,
    count: Option<EntityId>,
    quick: Option<quick_tools_properties::JumpIdentity>,
}

impl Owner {
    fn current(editor: &Editor) -> Option<Self> {
        let token = editor.selected?;
        let widget = {
            let draft = editor.draft.as_ref()?.try_lock().ok()?;
            draft
                .slots()
                .iter()
                .find(|slot| slot.token == token)?
                .slot
                .widget
                .clone()
        };
        let count = if widget == "timers"
            && editor
                .timers_config(token)
                .is_some_and(|config| config.is_ok())
        {
            editor
                .current_timers_fields()
                .map(|fields| fields.input.entity_id())
        } else {
            None
        };
        let quick = (widget == "quick_tools")
            .then(|| editor.quick_tools_jump_identity())
            .flatten();
        Some(Self {
            token,
            widget,
            count,
            quick,
        })
    }

    fn allows(&self, scope: Scope, property: Property) -> bool {
        scope.loaded
            && !scope.blocked
            && !scope.unverified
            && scope.selected == Some(self.token)
            && (property == Property::Reset || (self.widget == "timers" && self.count.is_some()))
    }

    fn spec(&self, property: Property) -> (String, &'static str, TargetKind, u64) {
        let token = self.token;
        match property {
            Property::Count => (
                format!("slot/{token:?}/widget/timers/count"),
                "Timer count",
                TargetKind::Slider,
                1,
            ),
            Property::Recent => (
                format!("slot/{token:?}/widget/timers/show-completed-recently"),
                "Show recent completions",
                TargetKind::Checkbox,
                2,
            ),
            Property::Reset => (
                format!("slot/{token:?}/reset-settings"),
                "Reset widget settings",
                TargetKind::Button,
                u64::MAX,
            ),
        }
    }

    fn selected(
        &self,
        core: &scoped_jump::ScopedJump,
        scope: Scope,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<Property> {
        if frame.generation != core.generation || !frame.has_target(id) {
            return None;
        }
        [Property::Count, Property::Recent, Property::Reset]
            .into_iter()
            .find(|&property| self.allows(scope, property) && core.id(self.spec(property).0) == *id)
    }
}

pub(super) struct PropertyTargets {
    owner: Owner,
    count: Option<FocusHandle>,
    recent: FocusHandle,
    quick: Option<quick_tools::Targets>,
    reset: FocusHandle,
    draft: std::rc::Weak<RefCell<JumpGeometryDraft>>,
}

impl PropertyTargets {
    pub(super) fn new(editor: &Editor, cx: &mut Context<Editor>) -> Option<Self> {
        let owner = Owner::current(editor)?;
        let count = owner.count.and_then(|_| {
            editor
                .current_timers_fields()
                .map(|fields| fields.input.focus_handle(cx))
        });
        let quick = owner
            .quick
            .as_ref()
            .and_then(|identity| quick_tools::Targets::new(editor, identity, cx));
        let retained = editor.jump.properties.as_ref().filter(|previous| {
            previous.owner.token == owner.token && previous.owner.widget == owner.widget
        });
        Some(Self {
            owner,
            count,
            quick,
            recent: cx.focus_handle(),
            reset: retained
                .map(|p| p.reset.clone())
                .unwrap_or_else(|| cx.focus_handle()),
            draft: Default::default(),
        })
    }

    pub(super) fn has_quick_tools(&self) -> bool {
        self.owner.quick.is_some()
    }

    pub(super) fn bind(&mut self, draft: Option<&Rc<RefCell<JumpGeometryDraft>>>) {
        self.draft = draft.map(Rc::downgrade).unwrap_or_default();
    }

    pub(super) fn resolve(
        &self,
        core: &scoped_jump::ScopedJump,
        scope: Scope,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<FocusHandle> {
        if self.owner.allows(scope, Property::Reset)
            && let Some(focus) = self
                .quick
                .as_ref()
                .and_then(|quick| quick.resolve(core, frame, id))
        {
            return Some(focus);
        }
        match self.owner.selected(core, scope, frame, id)? {
            Property::Count => self.count.clone(),
            Property::Recent => Some(self.recent.clone()),
            Property::Reset => Some(self.reset.clone()),
        }
    }

    pub(super) fn action_focused(&self, window: &Window) -> bool {
        self.reset.is_focused(window)
            || self.recent.is_focused(window)
            || self
                .quick
                .as_ref()
                .is_some_and(|quick| quick.action_focused(window))
    }
}

impl Editor {
    pub(super) fn property_targets_current(&self) -> bool {
        self.jump.properties.as_ref().map(|p| &p.owner) == Owner::current(self).as_ref()
    }

    fn property_target(
        &self,
        token: SlotToken,
        widget: &str,
        property: Property,
        disabled: bool,
    ) -> Option<&PropertyTargets> {
        let targets = self.jump.properties.as_ref()?;
        let scope = self.jump.scope?;
        (!disabled
            && self.mount_is_current(&self.jump.mount)
            && scope.revision == self.revision
            && self.selected == Some(token)
            && targets.owner.token == token
            && targets.owner.widget == widget
            && targets.owner.allows(scope, property)
            && self.property_targets_current())
        .then_some(targets)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_reset(
        &self,
        token: SlotToken,
        widget: &str,
        disabled: bool,
        button: Button,
        cx: &App,
    ) -> AnyElement {
        let Some(targets) = self.property_target(token, widget, Property::Reset, disabled) else {
            return button.into_any_element();
        };
        self.jump.wrap_property(
            targets,
            Property::Reset,
            button.track_focus(&targets.reset).tab_stop(true),
            cx,
        )
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_timer_count(
        &self,
        token: SlotToken,
        disabled: bool,
        input: AnyElement,
        cx: &App,
    ) -> AnyElement {
        let Some(targets) = self.property_target(token, "timers", Property::Count, disabled) else {
            return input;
        };
        self.jump.wrap_property(targets, Property::Count, input, cx)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_timer_recent(
        &self,
        token: SlotToken,
        disabled: bool,
        checkbox: Checkbox,
        cx: &App,
    ) -> AnyElement {
        let Some(targets) = self.property_target(token, "timers", Property::Recent, disabled)
        else {
            return checkbox.into_any_element();
        };
        let checkbox = checkbox
            .track_focus(&targets.recent)
            .tab_stop(true)
            .min_h(px(26.));
        div()
            .flex()
            .child(
                self.jump
                    .wrap_property(targets, Property::Recent, checkbox, cx),
            )
            .into_any_element()
    }
}

impl ToolbarJump {
    fn wrap_property(
        &self,
        targets: &PropertyTargets,
        property: Property,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let (name, label, kind, mut order) = targets.owner.spec(property);
        if property == Property::Reset
            && let Some(quick) = &targets.quick
        {
            order = quick.reset_order;
        }
        self.core.wrap(
            element,
            name,
            label,
            kind,
            order,
            targets.draft.upgrade(),
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Scope, slots::tests::selected_pair, tests::mounted};
    use super::{Owner, Property};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, clipped_jump_geometry, scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn with_properties(
        core: &ScopedJump,
        scope: Scope,
        owner: &Owner,
        frame: JumpGeometryFrame,
        height: f32,
    ) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = frame.targets;
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(160.), px(height)));
        for (index, role) in [Property::Reset, Property::Count, Property::Recent]
            .into_iter()
            .enumerate()
        {
            if !owner.allows(scope, role) {
                continue;
            }
            let (name, label, kind, order) = owner.spec(role);
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 32.)),
                size(px(100.), px(28.)),
            );
            let meta = TargetMetadata::new(core.id(name), label, kind, order);
            if let Some(geometry) = clipped_jump_geometry(meta, bounds, viewport) {
                draft.targets.push(geometry);
            }
        }
        draft.finish(
            None,
            &[],
            &core.controller.alphabet,
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[test]
    fn dashboard_timers_properties_interleave_after_host_with_one_reset_after_both_slots() {
        let mut core = mounted();
        let (scope, sibling, slots) = selected_pair(&core);
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "timers".into(),
            count: Some(EntityId::from(21)),
            quick: None,
        };
        let frame = with_properties(&core, scope, &owner, slots, 96.);
        assert_eq!(frame.targets.len(), 42);
        assert!(core.controller.start(&frame));
        for (name, hint) in [
            ("host/presentation".to_owned(), "A"),
            (owner.spec(Property::Count).0, "B"),
            (owner.spec(Property::Recent).0, "C"),
            ("grid/rows".to_owned(), "D"),
            (format!("slot/{:?}/id", owner.token), "S"),
            (format!("slot/{sibling:?}/overflow"), "ZP"),
            (owner.spec(Property::Reset).0, "ZQ"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                hint
            );
        }
        assert!(!frame.has_target(&core.id(format!("slot/{sibling:?}/reset-settings"))));
        for role in [Property::Count, Property::Recent, Property::Reset] {
            let id = core.id(owner.spec(role).0);
            assert_eq!(owner.selected(&core, scope, &frame, &id), Some(role));
            assert_eq!(owner.selected(&mounted(), scope, &frame, &id), None);
            assert_eq!(
                owner.selected(
                    &core,
                    Scope {
                        selected: Some(sibling),
                        ..scope
                    },
                    &frame,
                    &id
                ),
                None
            );
        }
    }

    #[test]
    fn dashboard_widget_reset_survives_missing_fields_and_clipping_without_authorizing_stale_owners()
     {
        let core = mounted();
        let (scope, _, slots) = selected_pair(&core);
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "timers".into(),
            count: None,
            quick: None,
        };
        let reset = core.id(owner.spec(Property::Reset).0);
        for widget in [
            "timers",
            "recent_notes",
            "todo",
            "quick_tools",
            "recent_commands",
            "frequent_commands",
            "clipboard_snippets",
            "pinned_commands",
        ] {
            let malformed = Owner {
                widget: widget.into(),
                ..owner.clone()
            };
            let frame = with_properties(&core, scope, &malformed, slots.clone(), 96.);
            assert_eq!(frame.targets.len(), slots.targets.len() + 1);
            assert_eq!(
                malformed.selected(&core, scope, &frame, &reset),
                Some(Property::Reset)
            );
            assert!(!malformed.allows(
                Scope {
                    unverified: true,
                    ..scope
                },
                Property::Reset
            ));
        }
        let installed = Owner {
            count: Some(EntityId::from(42)),
            ..owner.clone()
        };
        let frame = with_properties(&core, scope, &installed, slots, 35.);
        assert!(frame.has_target(&reset));
        assert!(!frame.has_target(&core.id(owner.spec(Property::Count).0)));
        assert!(!frame.has_target(&core.id(owner.spec(Property::Recent).0)));
        assert_ne!(owner, installed);
        assert_ne!(
            owner,
            Owner {
                widget: "todo".into(),
                ..owner.clone()
            }
        );
        assert!(!scope.accepts(Some(Scope {
            revision: scope.revision + 1,
            ..scope
        })));
    }
}
