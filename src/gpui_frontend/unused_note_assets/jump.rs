use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::{cell::RefCell, rc::Rc};

const FOOTER: [&str; 3] = ["Delete Selected", "Close", "Presentation"];

pub(super) struct Jump {
    pub(super) core: scoped_jump::ScopedJump,
    pub(super) scroll: ScrollHandle,
    pub(super) rows: Vec<FocusHandle>,
    footer: [FocusHandle; 3],
    subscriptions: Vec<Subscription>,
    names: Vec<String>,
    selected: HashSet<String>,
    blocked: bool,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

fn clipped(row: Bounds<Pixels>, viewport: Bounds<Pixels>) -> bool {
    row.top() < viewport.top() || row.bottom() > viewport.bottom()
}

fn asset_id(name: &str) -> String {
    format!("asset/{name}")
}

impl Jump {
    pub(super) fn new(controller: JumpModeController, cx: &App) -> Self {
        Self {
            core: scoped_jump::ScopedJump::new("unused-note-assets", controller),
            scroll: ScrollHandle::new(),
            rows: Vec::new(),
            footer: std::array::from_fn(|_| cx.focus_handle()),
            subscriptions: Vec::new(),
            names: Vec::new(),
            selected: HashSet::new(),
            blocked: true,
            draft: None,
        }
    }

    pub(super) fn row(&self, row: impl IntoElement, index: usize, app: &App) -> AnyElement {
        let name = &self.names[index];
        let metrics = appearance::current(app).metrics;
        let body = div()
            .flex_shrink_0()
            .min_w(px(0.))
            .when(self.core.controller.enabled(), |body| {
                body.pr(px(jump_mode::jump_badge_width(2, metrics) + 3.))
                    .min_h(px(jump_mode::jump_badge_height(metrics)))
            })
            .child(row);
        div()
            .flex_shrink_0()
            .min_w(px(0.))
            .child(self.core.wrap(
                body,
                asset_id(name),
                name,
                TargetKind::Checkbox,
                index as u64,
                self.draft.clone(),
                app,
            ))
            .into_any_element()
    }

    pub(super) fn button(&self, button: Button, index: usize, app: &App) -> AnyElement {
        let enabled = index != 0 || !self.selected.is_empty();
        let order = (self.rows.len() + index) as u64;
        let button = self.core.reserve_button_hint(
            button.track_focus(&self.footer[index]),
            self.rows.len() + 3,
            order,
            app,
        );
        self.core.wrap(
            button,
            FOOTER[index].into(),
            FOOTER[index],
            TargetKind::Button,
            order,
            self.draft.clone().filter(|_| enabled),
            app,
        )
    }

    fn focus_target(&self, frame: &JumpGeometryFrame, id: &TargetId) -> Option<FocusHandle> {
        if frame.generation != self.core.generation || self.blocked {
            return None;
        }
        let geometry = frame.target_geometry(id)?;
        let index = geometry.metadata.visual_order() as usize;
        if let Some(name) = self.names.get(index) {
            // A wheel event can change the offset before the next measured frame.
            let row = self.scroll.bounds_for_item(index)? + self.scroll.offset();
            if !row.intersects(&self.scroll.bounds()) || !row.intersects(&geometry.bounds) {
                return None;
            }
            return (self.core.id(asset_id(name)) == *id).then(|| self.rows[index].clone());
        }
        let index = index.checked_sub(self.names.len())?;
        if index == 0 && self.selected.is_empty() {
            return None;
        }
        (self.core.id(*FOOTER.get(index)?) == *id).then(|| self.footer[index].clone())
    }
}

impl UnusedAssets {
    pub(super) fn prepare_jump(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let blocked = self.close_blocked(cx);
        let state = self.attached.as_mut()?;
        let jump = &mut state.jump;
        let changed = jump.names != self.names;
        if changed || jump.selected != self.selected || jump.blocked != blocked {
            jump.core.controller.retire();
            jump.core.frame = Default::default();
            jump.selected.clone_from(&self.selected);
            jump.blocked = blocked;
        }
        if changed || jump.subscriptions.is_empty() {
            jump.names.clone_from(&self.names);
            jump.subscriptions.clear();
            jump.rows.clear();
            jump.subscriptions
                .push(cx.on_focus_out(&state.focus, window, |view, _, _, cx| {
                    if let Some(state) = &mut view.attached
                        && state.jump.core.controller.retire()
                    {
                        cx.notify();
                    }
                }));
            for index in 0..self.names.len() {
                let focus = cx.focus_handle();
                jump.subscriptions
                    .push(cx.on_focus(&focus, window, move |view, window, cx| {
                        let Some(state) = &mut view.attached else {
                            return;
                        };
                        let jump = &mut state.jump;
                        if !state.receipt.is_current()
                            || state.host != window.window_handle()
                            || jump.names != view.names
                        {
                            return;
                        }
                        let scroll = &jump.scroll;
                        if let Some(row) = scroll.bounds_for_item(index)
                            && clipped(row + scroll.offset(), scroll.bounds())
                        {
                            scroll.scroll_to_item(index);
                            jump.core.controller.retire();
                            jump.core.frame.borrow_mut().take();
                            window.refresh();
                            cx.notify();
                        }
                    }));
                jump.rows.push(focus);
            }
        }
        jump.draft = if blocked { None } else { jump.core.begin() };
        let slot = jump.core.frame.clone();
        Some(jump.core.publish(
            jump.draft.clone()?,
            cx,
            move |view, frame, window, cx, changed| {
                let Some(state) = &mut view.attached else {
                    return;
                };
                let jump = &mut state.jump;
                if !Rc::ptr_eq(&slot, &jump.core.frame) {
                    return;
                }
                let controller = &mut jump.core.controller;
                let changed =
                    if !state.focus.contains_focused(window, cx) || !window.is_window_active() {
                        controller.retire()
                    } else {
                        controller.reconcile_frame(Some(frame))
                            || (changed && controller.is_active() && frame.matches_active_session)
                    };
                if changed {
                    cx.notify();
                }
            },
        ))
    }

    pub(in crate::gpui_frontend) fn handle_unused_assets_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = &self.attached else {
            return false;
        };
        if !state.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        // The shared dispatcher verifies the host HWND, context stack and foreground.
        let current = self.mounted(window.window_handle().window_id(), state.popout)
            && !self.close_blocked(cx)
            && !state.admission.is_fenced()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && state.focus.contains_focused(window, cx)
            && state.jump.names == self.names
            && state.jump.selected == self.selected
            && !state.jump.blocked
            && state.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.unused_note_assets
                    .as_ref()
                    .is_some_and(|v| v.entity_id() == cx.entity_id())
                    && (state.popout
                        || (root.floating_workspace.active_capture().is_none()
                            && self.mount().is_some_and(|mount| {
                                root.floating_workspace.is_mounted(KEY, mount)
                            })))
            });
        let Some(state) = &mut self.attached else {
            return false;
        };
        let jump = &mut state.jump;
        if !current {
            if jump.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        let slot = jump.core.frame.clone();
        let frame = slot.borrow();
        let retired = jump.core.controller.reconcile_frame(frame.as_ref());
        let result =
            jump.core
                .controller
                .process_key_down(receipt, frame.as_ref(), jump.core.generation);
        let _ = state.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut jump.core.controller, &mut root.search_jump_mode);
        });
        let focus = result
            .selected_target
            .as_ref()
            .and_then(|id| jump.focus_target(frame.as_ref()?, id));
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || result.repaint || result.selected_target.is_some() {
            cx.notify();
            window.refresh();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn unused_note_assets_tab_reveals_last_unicode_row_and_jump_only_focuses_delete() {
        struct Compact(Entity<UnusedAssets>);
        impl Render for Compact {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(300.)).h(px(190.)).child(self.0.clone())
            }
        }
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, host) = app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let inventory = cx.new(|cx| {
                    let owner = utility_mount::MountOwner::default();
                    let names = (0..40)
                        .map(|i| format!("{}-{i}.png", "Mémo-記録-📒".repeat(12)))
                        .collect::<Vec<_>>();
                    UnusedAssets {
                        selected: HashSet::from([names[0].clone()]),
                        names,
                        attached: Some(Attached {
                            jump: Jump::new(
                                JumpModeController::new(
                                    true,
                                    Default::default(),
                                    Default::default(),
                                ),
                                cx,
                            ),
                            native_browse_origin: None,
                            root: WeakEntity::new_invalid(),
                            host: window.window_handle(),
                            native: Some(NativeWindow {
                                identity: ForegroundIdentity {
                                    hwnd: 1,
                                    process_id: 1,
                                    thread_id: 1,
                                },
                            }),
                            visibility: RootVisibility::new(),
                            admission: Arc::new(RestartAdmission::default()),
                            popout: true,
                            rehosting: false,
                            receipt: owner.attach(),
                            owner,
                            focus: cx.focus_handle(),
                            resize_focus: cx.focus_handle(),
                            return_focus: cx.focus_handle(),
                            return_mount: None,
                        }),
                        ..Default::default()
                    }
                });
                cx.new(|_| Compact(inventory))
            })
            .unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        // TestWindow delivers activation asynchronously. An inactive window can
        // change its focus ID, but GPUI omits its focus path from on_focus events.
        visual.update(|window, _| window.activate_window());
        visual.run_until_parked();
        let view = app.update(|cx| host.read(cx).0.clone());
        let (before, last, penultimate) = visual.update(|window, cx| {
            assert!(window.is_window_active());
            window.draw(cx).clear(cx);
            let jump = &view.read(cx).attached.as_ref().unwrap().jump;
            let before = jump.core.frame.borrow().clone().unwrap();
            assert!(before.has_target(&jump.core.id(asset_id(&jump.names[0]))));
            assert!(!before.has_target(&jump.core.id(asset_id(&jump.names[39]))));
            (before, jump.rows[39].clone(), jump.rows[38].clone())
        });
        visual.update(|window, cx| penultimate.focus(window, cx));
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.focus_next(cx);
        });
        // The focus listener schedules the reveal for the next prepaint.
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(last.is_focused(window));
            let view = view.read(cx);
            let jump = &view.attached.as_ref().unwrap().jump;
            let scroll = &jump.scroll;
            let row = scroll.bounds_for_item(39).unwrap() + scroll.offset();
            let viewport = scroll.bounds();
            assert!(
                !clipped(row, viewport),
                "row {row:?}, viewport {viewport:?}, offset {:?}",
                scroll.offset()
            );
            let after = jump.core.frame.borrow().clone().unwrap();
            assert!(after.has_target(&jump.core.id(asset_id(&jump.names[39]))));
            assert!(
                jump.focus_target(&after, &jump.core.id(asset_id(&jump.names[0])))
                    .is_none()
            );
            let delete = jump.focus_target(&after, &jump.core.id(FOOTER[0])).unwrap();
            assert!(delete == jump.footer[0]);
            delete.focus(window, cx);
            assert!(delete.is_focused(window));
        });
        app.update(|cx| {
            view.update(cx, |view, _| {
                assert!(!view.pending);
                assert_eq!(view.names.len(), 40);
                assert_eq!(view.selected, HashSet::from([view.names[0].clone()]));
                let jump = &mut view.attached.as_mut().unwrap().jump;
                let after = jump.core.frame.borrow().clone().unwrap();
                assert!(jump.core.controller.start(&before));
                assert!(jump.core.controller.reconcile_frame(Some(&after)));
                assert!(!jump.core.controller.is_active());
                jump.selected.clear();
                assert!(
                    jump.focus_target(&after, &jump.core.id(FOOTER[0]))
                        .is_none()
                );
            })
        });
    }
}
