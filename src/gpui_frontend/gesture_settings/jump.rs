//! A measured, focus-only Jump surface for the settings form or its open choice menu.
use super::*;
use std::{cell::RefCell, collections::HashMap};

#[derive(Clone, PartialEq)]
struct Scope {
    mount: u64,
    settings: Option<MouseGestureSettings>,
    save: bool,
    color: bool,
    popup: Option<GestureTarget>,
}

struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
    offset: Option<Point<Pixels>>,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    gutter: Pixels,
}

// The form has fourteen fields, Add, Select window and three footer actions.
// Reserve before measuring so starting Jump cannot move an existing target.
fn hint_gutter(
    enabled: bool,
    alphabet: usize,
    ignored_titles: usize,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
) -> Pixels {
    if !enabled {
        return px(0.);
    }
    let maximum = 19usize.saturating_add(ignored_titles);
    let symbols = ((maximum - 1).ilog(alphabet.max(2)) + 1) as usize;
    px((jump_mode::jump_badge_width(symbols, metrics) + 4.).ceil())
}

fn field_info(target: GestureTarget) -> (&'static str, TargetKind, u64) {
    use GestureTarget::*;
    use TargetKind::*;
    match target {
        Enabled => ("Enable mouse gestures", Checkbox, 0),
        DebugLogging => ("Enable debug logging", Checkbox, 1),
        ShowTrail => ("Show trail overlay", Checkbox, 2),
        TrailColor => ("Trail overlay color", Button, 3),
        TrailWidth => ("Trail width", TextEntry, 4),
        TrailInterval => ("Trail refresh interval", TextEntry, 5),
        RecognitionInterval => ("Recognition interval", TextEntry, 6),
        ShowHint => ("Show hint overlay", Checkbox, 7),
        HintOffsetX => ("Hint overlay horizontal offset", TextEntry, 8),
        HintOffsetY => ("Hint overlay vertical offset", TextEntry, 9),
        WheelCycleGate => ("Wheel cycling", ComboBox, 10),
        CancelBehavior => ("Cancel behavior", ComboBox, 11),
        NoMatchBehavior => ("No-match behavior", ComboBox, 12),
        IgnoreWindowTitles => ("Ignored window title", TextEntry, u64::MAX - 5),
    }
}

impl Paint {
    pub(super) fn field(
        &self,
        target: GestureTarget,
        control: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let control = if self.gutter > px(0.)
            && matches!(
                target,
                GestureTarget::TrailWidth
                    | GestureTarget::TrailInterval
                    | GestureTarget::RecognitionInterval
                    | GestureTarget::HintOffsetX
                    | GestureTarget::HintOffsetY
            ) {
            // Keep padding outside the centered input and its drag capture.
            div().pr(self.gutter).child(control).into_any_element()
        } else {
            control.into_any_element()
        };
        let Some(panel) = &self.panel else {
            return control;
        };
        let panel = panel.borrow();
        let (label, kind, order) = field_info(target);
        let name = format!("field/{order}");
        if panel.scope.popup.is_some() || !panel.focus.contains_key(&name) {
            return control;
        }
        panel
            .core
            .wrap(control, name, label, kind, order, self.draft.clone(), cx)
    }

    pub(super) fn button(
        &self,
        button: Button,
        label: &'static str,
        order: u64,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let button = if order >= u64::MAX - 2 && self.gutter > px(0.) {
            button.pr(self.gutter)
        } else {
            button
        };
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        if panel.scope.popup.is_some() {
            return button.into_any_element();
        }
        let name = format!("button/{order}");
        let handle = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        panel.core.wrap(
            button.track_focus(&handle),
            name,
            label,
            TargetKind::Button,
            order,
            self.draft.clone(),
            cx,
        )
    }

    pub(super) fn option(
        &self,
        row: impl IntoElement,
        label: &'static str,
        index: usize,
        cx: &App,
    ) -> AnyElement {
        let Some(panel) = &self.panel else {
            return row.into_any_element();
        };
        panel.borrow().core.wrap(
            row,
            format!("option/{index}"),
            label,
            TargetKind::Selectable,
            index as u64,
            self.draft.clone(),
            cx,
        )
    }
}

impl GestureSettingsEditor {
    fn scope(&self, cx: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.rehosting
            || self.busy()
            || self.sync_fields
            || self.navigation.is_some()
            || self.picker.is_some()
            || self.trail_channels.is_some()
            || (!self.popout && self.collapsed)
            || self
                .fields
                .inputs()
                .iter()
                .any(|field| field.read(cx).has_active_composition())
        {
            return None;
        }
        Some(Scope {
            mount: self.mount.generation(),
            settings: self.session.as_ref().map(|session| session.shown().clone()),
            save: self.session.as_ref().is_some_and(|session| {
                session.pending_save().is_some()
                    && !self.fields.has_unapplied_draft(session.shown(), cx)
            }),
            color: self.picker_enabled(cx),
            popup: self.choice.as_ref().map(|choice| choice.target),
        })
    }

    fn jump_scroll(&self) -> &ScrollHandle {
        self.choice
            .as_ref()
            .map_or(&self.scroll, |choice| &choice.scroll)
    }

    pub(super) fn prepare_jump(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let old = std::mem::take(&mut self.jump).panel;
        let root = self.root.upgrade()?;
        let controller = &root.read(cx).search_jump_mode;
        self.jump.gutter = hint_gutter(
            controller.enabled(),
            controller.alphabet().symbols().len(),
            self.session
                .as_ref()
                .map_or(0, |session| session.shown().ignore_window_titles.len()),
            appearance::current(cx).metrics,
        );
        let scope = self.scope(cx)?;
        let panel = if let Some(old) = old.filter(|panel| panel.borrow().scope == scope) {
            old
        } else {
            let mut focus = HashMap::new();
            if let Some(choice) = &self.choice {
                for (i, handle) in choice.handles.iter().enumerate() {
                    focus.insert(format!("option/{i}"), handle.clone());
                }
            } else if scope.settings.is_some() {
                use GestureTarget::*;
                for field in [
                    Enabled,
                    DebugLogging,
                    ShowTrail,
                    TrailColor,
                    TrailWidth,
                    TrailInterval,
                    RecognitionInterval,
                    ShowHint,
                    HintOffsetX,
                    HintOffsetY,
                    WheelCycleGate,
                    CancelBehavior,
                    NoMatchBehavior,
                    IgnoreWindowTitles,
                ] {
                    if field == TrailColor && !scope.color {
                        continue;
                    }
                    focus.insert(
                        format!("field/{}", field_info(field).2),
                        self.fields
                            .target_focus(field, &self.trail_picker.focus, cx),
                    );
                }
            }
            Rc::new(RefCell::new(Panel {
                scope,
                focus,
                offset: None,
                core: scoped_jump::ScopedJump::new("mouse-gesture-settings", controller.fresh()),
            }))
        };
        panel.borrow_mut().core.controller.sync_configuration();
        let draft = panel.borrow().core.begin()?;
        self.jump = Paint {
            panel: Some(panel.clone()),
            draft: Some(draft.clone()),
            gutter: self.jump.gutter,
        };
        let panel = panel.borrow();
        let generation = panel.core.generation;
        Some(
            panel
                .core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let Some(panel) = &view.jump.panel else {
                        return;
                    };
                    let mut panel = panel.borrow_mut();
                    if generation != panel.core.generation {
                        return;
                    }
                    panel.offset = Some(view.jump_scroll().offset());
                    let controller = &mut panel.core.controller;
                    let repaint = if window.is_window_active() && view.jump_focused(window, cx) {
                        controller.reconcile_frame(Some(frame))
                            || (changed && controller.is_active() && frame.matches_active_session)
                    } else {
                        controller.retire()
                    };
                    if repaint {
                        cx.notify();
                    }
                }),
        )
    }

    fn jump_focused(&self, window: &Window, cx: &App) -> bool {
        self.choice.as_ref().map_or_else(
            || self.focus.contains_focused(window, cx),
            |choice| choice.focus.contains_focused(window, cx),
        )
    }

    pub(super) fn settings_host_current(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.current_window(window)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self.picker.is_some()
            || self.trail_picker.focused_popup(window, cx)
            || self.busy()
            || self.rehosting
            || self.navigation.is_some()
            || (!self.popout && self.collapsed)
        {
            return false;
        }
        let (Some(native), Some(root)) = (self.native, self.root.upgrade()) else {
            return false;
        };
        let root = root.read(cx);
        !root.restart_admission.is_fenced()
            && root
                .gesture_settings
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
            && self.tracked_host(root, self.host.window_id(), native, self.popout)
            && current_foreground_identity() == Some(native.identity)
            && if self.popout {
                checked_hash_popup_visible(native)
            } else {
                root.root_visibility.visible.load(Ordering::Acquire)
                    && !root.root_menu_or_dialog_open(&window.context_stack())
                    && root.floating_workspace.active_capture().is_none()
                    && root.floating_workspace.focused_window() == Some(FLOATING_KEY)
                    && root
                        .floating_workspace
                        .mounted_identity(FLOATING_KEY)
                        .is_some_and(|mount| self.floating_mount_is_current(mount))
            }
    }

    fn handle_jump(
        &mut self,
        contexts: &[KeyContext],
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.jump.panel else {
            return false;
        };
        let mut panel = panel.borrow_mut();
        let valid = self.settings_host_current(window, cx)
            && !self.fields.dragging_number()
            && self.jump_focused(window, cx)
            && !context_stack_has_primary(contexts, "Dialog")
            && !context_stack_has_primary(contexts, "AlertDialog")
            && popup_context_matches(contexts, self.choice.is_some())
            && self.scope(cx).as_ref() == Some(&panel.scope)
            && panel.offset == Some(self.jump_scroll().offset())
            && scoped_jump::host_matches(
                self.native,
                self.host.window_id() == window.window_handle().window_id(),
                true,
                window.is_window_active(),
                receipt,
            );
        if !valid {
            if panel.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if receipt.held
            && receipt.modifiers == Modifiers::default()
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && !self
                .fields
                .inputs()
                .iter()
                .any(|input| input.focus_handle(cx).is_focused(window))
        {
            return true;
        }
        let Panel { core, focus, .. } = &mut *panel;
        if !core.controller.should_process_key_down(receipt) {
            return false;
        }
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut core.controller, &mut root.search_jump_mode)
        });
        if let Some(id) = result.selected_target
            && frame
                .as_ref()
                .is_some_and(|frame| frame.generation == core.generation && frame.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some(handle) = focus.get(name)
        {
            handle.focus(window, cx);
        }
        if retired || result.repaint {
            cx.notify();
            window.refresh();
        }
        result.consumed
    }
}

fn popup_context_matches(contexts: &[KeyContext], choice: bool) -> bool {
    match contexts
        .iter()
        .rposition(|item| context_stack_has_primary(std::slice::from_ref(item), "PopupMenu"))
    {
        None => !choice,
        Some(index) => {
            choice && context_stack_has_primary(&contexts[index + 1..], "GestureSettingsChoice")
        }
    }
}

pub(in crate::gpui_frontend) fn dispatch_settings_jump(
    root: &WeakEntity<RootWindow>,
    contexts: &[KeyContext],
    receipt: PhysicalKeydown,
    window: &mut Window,
    app: &mut App,
) -> bool {
    let Some(view) = root
        .upgrade()
        .and_then(|root| root.read(app).gesture_settings.clone())
    else {
        return false;
    };
    view.update(app, |view, cx| {
        view.handle_jump(contexts, receipt, window, cx)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};

    #[::core::prelude::v1::test]
    fn gesture_settings_jump_gutter_fits_compact_values_and_expanded_codes() {
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        assert_eq!(hint_gutter(false, 19, 0, metrics), px(0.));
        for (alphabet, ignored, symbols) in [(19, 0, 1), (19, 1, 2), (4, 0, 3), (4, 46, 4)] {
            let gutter = hint_gutter(true, alphabet, ignored, metrics);
            assert!(gutter >= px(jump_mode::jump_badge_width(symbols, metrics) + 4.));
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_settings_jump_stock_field_order_separates_offsets_and_menus() {
        use GestureTarget::*;
        let fields = [
            Enabled,
            DebugLogging,
            ShowTrail,
            TrailColor,
            TrailWidth,
            TrailInterval,
            RecognitionInterval,
            ShowHint,
            HintOffsetX,
            HintOffsetY,
            WheelCycleGate,
            CancelBehavior,
            NoMatchBehavior,
            IgnoreWindowTitles,
        ];
        let targets = fields.map(field_info);
        assert!(targets.windows(2).all(|pair| pair[0].2 < pair[1].2));
        assert_eq!(targets[3].1, TargetKind::Button);
        assert_eq!(targets[8].1, TargetKind::TextEntry);
        assert_eq!(targets[9].1, TargetKind::TextEntry);
        assert!(
            targets[10..13]
                .iter()
                .all(|row| row.1 == TargetKind::ComboBox)
        );
        assert!(targets[13].2 > 13 + 500);
    }

    #[::core::prelude::v1::test]
    fn gesture_settings_jump_isolates_choice_and_rejects_nested_popups() {
        let matches = |names: &[&str], choice| {
            let contexts: Vec<_> = names
                .iter()
                .map(|name| KeyContext::parse(name).unwrap())
                .collect();
            popup_context_matches(&contexts, choice)
        };
        assert!(matches(&["MouseGestureSettings", "Input"], false));
        assert!(!matches(&["MouseGestureSettings", "PopupMenu"], false));
        assert!(matches(
            &["MouseGestureSettings", "PopupMenu", "GestureSettingsChoice"],
            true
        ));
        assert!(!matches(
            &["PopupMenu", "GestureSettingsChoice", "PopupMenu"],
            true
        ));
        assert!(!matches(&["MouseGestureSettings"], true));
    }

    #[::core::prelude::v1::test]
    fn gesture_settings_jump_retires_rows_on_removal_remount_or_scope_change() {
        let mut settings = MouseGestureSettings::default();
        settings.ignore_window_titles = vec!["first".into(), "second".into()];
        let scope = Scope {
            mount: 1,
            settings: Some(settings),
            save: true,
            color: true,
            popup: None,
        };
        let mut removed = scope.clone();
        removed
            .settings
            .as_mut()
            .unwrap()
            .ignore_window_titles
            .remove(0);
        assert!(scope != removed);
        assert!(
            scope
                != Scope {
                    mount: 2,
                    ..scope.clone()
                }
        );
        assert!(
            scope
                != Scope {
                    save: false,
                    ..scope.clone()
                }
        );
        assert!(
            scope
                != Scope {
                    popup: Some(GestureTarget::WheelCycleGate),
                    ..scope.clone()
                }
        );
    }

    #[::core::prelude::v1::test]
    fn gesture_settings_jump_only_selects_visible_measured_choices() {
        let mut jump = scoped_jump::ScopedJump::new(
            "mouse-gesture-settings",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(jump.generation);
        let clip = Bounds::new(point(px(0.), px(0.)), size(px(220.), px(64.)));
        for (index, label) in [
            "Do nothing",
            "Pass through right-click",
            "Show no-match hint",
        ]
        .into_iter()
        .enumerate()
        {
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 32.)),
                size(px(200.), px(30.)),
            );
            let metadata = TargetMetadata::new(
                jump.id(format!("option/{index}")),
                label,
                TargetKind::Selectable,
                index as u64,
            );
            if let Some(target) = jump_mode::clipped_jump_geometry(metadata, bounds, clip) {
                draft.targets.push(target);
            }
        }
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let frame = draft.finish(None, &[], &jump.controller.alphabet(), metrics);
        assert_eq!(frame.target_ids().len(), 2);
        assert!(!frame.has_target(&jump.id("option/2")));
        assert!(jump.controller.start(&frame));
        let key = PhysicalKeydown {
            hwnd: 42,
            virtual_key: b'A'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let result = jump
            .controller
            .process_key_down(key, Some(&frame), jump.generation);
        assert_eq!(result.selected_target, Some(jump.id("option/0")));
        assert!(!jump.controller.is_active());
    }
}
