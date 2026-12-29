//! Jump transfers focus only. QR effects remain owned by ordinary activation.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Scope {
    render: QrRenderReceipt,
    visibility: u64,
    popout: bool,
    advanced: bool,
    has_text: bool,
    clipboard_busy: bool,
    saving: bool,
    movable: bool,
}

impl Scope {
    fn controls(self) -> Vec<&'static str> {
        let mut names = Vec::with_capacity(12);
        if self.movable {
            names.push("presentation");
        }
        names.push("source");
        if !self.clipboard_busy {
            names.push("paste");
            if self.has_text {
                names.push("copy-text");
            }
        }
        names.push("advanced");
        if self.advanced {
            names.extend([
                "correction/Low",
                "correction/Medium",
                "correction/Quartile",
                "correction/High",
            ]);
        }
        if self.render.status == QrPreviewStatus::Ready {
            if !self.clipboard_busy {
                names.push("copy-qr");
            }
            if !self.saving {
                names.push("save-png");
            }
        }
        names.push("close");
        names
    }
}

pub(super) struct Panel {
    _guards: [Subscription; 2],
    scope: Scope,
    core: scoped_jump::ScopedJump,
    draft: Rc<RefCell<JumpGeometryDraft>>,
    bindings: HashMap<&'static str, (u64, FocusHandle)>,
}

pub(super) fn button(
    panel: Option<&Panel>,
    element: Button,
    name: &str,
    label: &str,
    cx: &App,
) -> AnyElement {
    let Some(panel) = panel else {
        return element.into_any_element();
    };
    let Some((order, focus)) = panel.bindings.get(name) else {
        return element.into_any_element();
    };
    let kind = if name.starts_with("correction/") {
        TargetKind::Selectable
    } else {
        TargetKind::Button
    };
    let element = panel.core.reserve_button_hint(
        element.track_focus(focus),
        panel.bindings.len(),
        *order,
        cx,
    );
    panel.core.wrap(
        element,
        name.into(),
        label,
        kind,
        *order,
        Some(panel.draft.clone()),
        cx,
    )
}

pub(super) fn source(panel: Option<&Panel>, element: impl IntoElement, cx: &App) -> AnyElement {
    let Some(panel) = panel else {
        return element.into_any_element();
    };
    let Some((order, _)) = panel.bindings.get("source") else {
        return element.into_any_element();
    };
    panel.core.wrap(
        element,
        "source".into(),
        "Text or URL",
        TargetKind::TextEntry,
        *order,
        Some(panel.draft.clone()),
        cx,
    )
}

impl QrGeneratorView {
    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.is_current(self.mount)
            || self.rehosting
            || self.admission.is_fenced()
            || self.preview.dirty
        {
            return None;
        }
        let preview = self.preview.current_for(self.current_key())?;
        if self.editor.read(cx).value().as_str() != preview.source.as_str() {
            return None;
        }
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        Some(Scope {
            render: QrRenderReceipt {
                mount: self.mount,
                invocation: self.invocation,
                revision: self.revision,
                status: preview.status(),
            },
            visibility: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            popout: self.popout,
            advanced: self.advanced_open,
            has_text: preview.metadata.character_count != 0,
            clipboard_busy: self.clipboard_operation.is_some(),
            saving: self.pending_save.is_some(),
            movable: self.ready_to_move(cx),
        })
    }

    pub(super) fn prepare_jump(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let previous = self.jump.take();
        let scope = self.jump_scope(cx)?;
        let (mut core, mut old, guards) = match previous {
            Some(panel) if panel.scope == scope => (panel.core, panel.bindings, panel._guards),
            other => {
                let root = self.root.upgrade()?;
                let core = scoped_jump::ScopedJump::new(
                    "qr-generator",
                    root.read(cx).search_jump_mode.fresh(),
                );
                let old = other
                    .filter(|panel| {
                        panel.scope.render.mount == scope.render.mount
                            && panel.scope.popout == scope.popout
                    })
                    .map(|panel| panel.bindings)
                    .unwrap_or_default();
                let generation = core.generation;
                let guards = [
                    cx.on_focus_out(&self.focus, window, move |view, _, _, cx| {
                        view.retire_jump(generation, cx);
                    }),
                    cx.observe_window_activation(window, move |view, window, cx| {
                        if !window.is_window_active() {
                            view.retire_jump(generation, cx);
                        }
                    }),
                ];
                (core, old, guards)
            }
        };
        core.controller.sync_configuration();
        let draft = core.begin()?;
        let bindings = scope
            .controls()
            .into_iter()
            .enumerate()
            .map(|(order, name)| {
                let focus = if name == "source" {
                    self.editor.read(cx).focus_handle(cx)
                } else {
                    old.remove(name)
                        .map(|(_, focus)| focus)
                        .unwrap_or_else(|| cx.focus_handle())
                };
                (name, (order as u64, focus))
            })
            .collect();
        let generation = core.generation;
        let publisher = core.publish(
            draft.clone(),
            cx,
            move |view, frame, window, cx, changed| {
                let current = view.jump_scope(cx) == Some(scope)
                    && view.host == window.window_handle().window_id()
                    && window.is_window_active()
                    && view.owns_focus(window, cx);
                let Some(panel) = view
                    .jump
                    .as_mut()
                    .filter(|panel| panel.core.generation == generation)
                else {
                    return;
                };
                let controller = &mut panel.core.controller;
                let repaint = if current {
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
        self.jump = Some(Panel {
            _guards: guards,
            scope,
            core,
            draft,
            bindings,
        });
        Some(publisher)
    }

    fn retire_jump(&mut self, generation: u64, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.jump
            && panel.core.generation == generation
            && panel.core.controller.retire()
        {
            cx.notify();
        }
    }

    pub(in crate::gpui_frontend) fn handle_qr_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.jump else {
            return false;
        };
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel
                .bindings
                .iter()
                .any(|(name, (_, focus))| *name != "source" && focus.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let current = self.jump_scope(cx) == Some(panel.scope)
            && !self.editor.read(cx).has_active_composition()
            && self.interaction_host_current(self.mount, window, cx)
            && scoped_jump::host_matches(
                self.native,
                self.host == window.window_handle().window_id(),
                true,
                window.is_window_active(),
                receipt,
            )
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.qr_generator_view
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == cx.entity_id())
                    && !root.root_menu_or_dialog_open(&window.context_stack())
                    && (self.popout || root.floating_workspace.active_capture().is_none())
            });
        let Some(Panel { core, bindings, .. }) = &mut self.jump else {
            return false;
        };
        if !current {
            if core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if held {
            return true;
        }
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            root.search_jump_mode
                .held_owned_vkeys
                .extend(core.controller.held_owned_vkeys.drain());
        });
        if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|f| f.generation == core.generation && f.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some((_, focus)) = bindings.get(name.as_str())
        {
            focus.focus(window, cx);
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

    fn ready() -> Scope {
        Scope {
            render: QrRenderReceipt {
                mount: MountIdentity {
                    generation: 1,
                    session_epoch: 2,
                },
                invocation: 3,
                revision: 4,
                status: QrPreviewStatus::Ready,
            },
            visibility: 5,
            popout: false,
            advanced: false,
            has_text: true,
            clipboard_busy: false,
            saving: false,
            movable: true,
        }
    }

    #[::core::prelude::v1::test]
    fn qr_jump_only_exposes_enabled_actions_and_expanded_correction_choices() {
        let scope = ready();
        assert_eq!(
            scope.controls(),
            [
                "presentation",
                "source",
                "paste",
                "copy-text",
                "advanced",
                "copy-qr",
                "save-png",
                "close"
            ]
        );
        let empty = Scope {
            has_text: false,
            render: QrRenderReceipt {
                status: QrPreviewStatus::Empty,
                ..scope.render
            },
            ..scope
        };
        assert_eq!(
            empty.controls(),
            ["presentation", "source", "paste", "advanced", "close"]
        );
        let busy = Scope {
            advanced: true,
            clipboard_busy: true,
            saving: true,
            movable: false,
            ..scope
        };
        assert_eq!(
            busy.controls(),
            [
                "source",
                "advanced",
                "correction/Low",
                "correction/Medium",
                "correction/Quartile",
                "correction/High",
                "close"
            ]
        );
        assert_ne!(
            scope,
            Scope {
                popout: true,
                ..scope
            }
        );
        assert_ne!(
            scope,
            Scope {
                visibility: 6,
                ..scope
            }
        );
        assert_ne!(
            scope,
            Scope {
                render: QrRenderReceipt {
                    invocation: 8,
                    ..scope.render
                },
                ..scope
            }
        );
        assert_ne!(
            scope,
            Scope {
                render: QrRenderReceipt {
                    revision: 9,
                    ..scope.render
                },
                ..scope
            }
        );
    }

    #[::core::prelude::v1::test]
    fn qr_jump_retires_hints_when_save_scrolls_out_or_host_changes() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let mut core = scoped_jump::ScopedJump::new(
            "qr-generator",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let measure = |generation, height| {
            let mut draft = JumpGeometryDraft::new(generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(320.), px(height)));
            for (order, name) in ["copy-qr", "save-png"].into_iter().enumerate() {
                let bounds = Bounds::new(
                    point(px(0.), px(order as f32 * 40.)),
                    size(px(110.), px(30.)),
                );
                let target = scoped_jump::target_id("qr-generator", generation, name);
                let metadata = TargetMetadata::new(target, name, TargetKind::Button, order as u64);
                if let Some(target) = jump_mode::clipped_jump_geometry(metadata, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            draft.finish(None, &[], &Default::default(), metrics)
        };
        let full = measure(core.generation, 80.);
        let clipped = measure(core.generation, 40.);
        assert!(full.has_target(&core.id("save-png")));
        assert!(!clipped.has_target(&core.id("save-png")));
        assert!(core.controller.start(&full));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
        assert!(core.controller.start(&full));
        assert!(
            core.controller
                .reconcile_frame(Some(&measure(core.generation + 1, 80.)))
        );
    }
}
