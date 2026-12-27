//! Attached and native window ownership for the retained print preview.
use super::*;

const TITLE_HEIGHT: f32 = 36.;

fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            size(px(DEFAULT_SIZE.width), px(DEFAULT_SIZE.height)),
            cx,
        )),
        window_min_size: Some(size(px(MIN_SIZE.width), px(MIN_SIZE.height))),
        titlebar: Some(TitlebarOptions {
            title: Some("Export / Print".into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn watch_close(owner: PrintParent, window: &mut Window, app: &mut App) {
    window.on_window_should_close(app, move |window, app| {
        owner.watch_native_close(window, app);
        true
    });
}

pub(in crate::gpui_frontend) trait PreviewParent:
    PrintParentRead + Sized + 'static
{
    fn weak_print_parent(view: WeakEntity<Self>) -> PrintParent;
    fn print_slot(&mut self) -> &mut Option<PreviewHost>;
    fn set_print_error(&mut self, message: String);

    fn open_shared_print_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.print_context().current() {
            return;
        }
        let Some(draft) = self.print_draft(cx) else {
            return;
        };
        if let Some(host) = self.print_host() {
            if let Some(native) = host.native_window() {
                if native
                    .update(cx, |_, window, _| window.activate_window())
                    .is_ok()
                {
                    return;
                }
            } else {
                let target = host.presentation.window();
                let focus = host.view.read(cx).focus.clone();
                if target.window_id() == window.window_handle().window_id() {
                    focus.focus(window, cx);
                    self.mount_print_preview(host.key(), host.attached_mount(), cx);
                } else {
                    if let Some(source) = checked_native_window(window).ok().flatten() {
                        self.request_print_destination(source, cx);
                    }
                }
                return;
            }
            self.take_print_preview(cx);
        }
        let owner = Self::weak_print_parent(cx.weak_entity());
        if !self.print_context().popout {
            let view = cx.new(|cx| PrintPreview::new(owner, draft, window, cx));
            let host = PreviewHost {
                geometry: None,
                presentation: Presentation::Attached(window.window_handle()),
                generation: 1,
                dock: None,
                view,
            };
            let key = host.key();
            let mount = host.attached_mount();
            *self.print_slot() = Some(host);
            self.mount_print_preview(key, mount, cx);
        } else {
            match crate::gpui_frontend::open_ordinary_window(window_options(cx), cx, move |window, app| {
                watch_close(owner.clone(), window, app);
                app.new(|cx| {
                    let mut view = PrintPreview::new(owner, draft, window, cx);
                    view.popout = true;
                    view
                })
            }) {
                Ok((window, view)) => {
                    let geometry = geometry::PrintGeometry::attach(self.print_context().root, window, cx);
                    *self.print_slot() = Some(PreviewHost {
                        geometry,
                        presentation: Presentation::Native(window),
                        generation: 1,
                        dock: None,
                        view,
                    })
                }
                Err(error) => {
                    self.set_print_error(format!("Could not open Export / Print: {error}"))
                }
            }
        }
        cx.notify();
    }

    fn mount_print_preview(
        &self,
        key: FloatingWindowKey,
        mount: Option<MountIdentity>,
        cx: &mut Context<Self>,
    ) {
        let (FloatingWindowKey::NotePrint(id), Some(mount)) = (key, mount) else {
            return;
        };
        let root = self.print_context().root.clone();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .print_host_by_id(id, cx)
                    .and_then(PreviewHost::attached_mount)
                    == Some(mount)
                {
                    let fresh = !root.floating_workspace.window_keys().any(|entry| entry == key);
                    root.floating_workspace.mount(key, mount);
                    if fresh && let Some(tool) = docked_utility_sizes::utility_key(key) {
                        let preference = root.utility_size_store.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner).preference(tool);
                        if let Some(size) = geometry::attached_size(preference) {
                            root.floating_workspace.seed_preferred_size(key, size);
                        }
                    }
                    root.floating_workspace.raise(key);
                    cx.notify();
                }
            });
        });
    }

    fn rehost_print_preview(
        &mut self,
        id: gpui::EntityId,
        generation: u64,
        source: NativeWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.print_host() else {
            return;
        };
        if !self.print_context().current()
            || !host.accepts(id, generation, window.window_handle().window_id())
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || current_foreground_identity() != Some(source.identity)
            || checked_native_window(window).ok().flatten() != Some(source)
        {
            return;
        }
        if host.native_window().is_some() {
            self.request_print_destination(source, cx);
            return;
        }
        let next = generation.wrapping_add(1).max(1);
        let view = host.view.clone();
        let key = host.key();
        let options = window_options(cx);
        let owner = Self::weak_print_parent(cx.weak_entity());
        let candidate = view.clone();
        match crate::gpui_frontend::open_ordinary_window(options, cx, move |destination, app| {
            watch_close(owner, destination, app);
            candidate
        }) {
            Ok((target, _)) => {
                let moved = target
                    .update(cx, |_, destination, app| {
                        if checked_native_window(destination).ok().flatten().is_none() {
                            return false;
                        }
                        view.update(app, |preview, cx| {
                            preview.rebind(next, true, destination, cx)
                        });
                        true
                    })
                    .unwrap_or(false);
                if !moved {
                    let _ = target.update(cx, |_, window, _| window.remove_window());
                    return;
                }
                let geometry = geometry::PrintGeometry::attach(self.print_context().root, target, cx);
                *self.print_slot() = Some(PreviewHost {
                    geometry,
                    presentation: Presentation::Native(target),
                    generation: next,
                    dock: None,
                    view,
                });
                self.remove_print_workspace(key, true, cx);
            }
            Err(error) => view.update(cx, |preview, cx| {
                preview.host_error = Some(format!("Could not pop out Export / Print: {error}"));
                cx.notify();
            }),
        }
        cx.notify();
    }

    fn request_print_destination(&mut self, source: NativeWindow, cx: &mut Context<Self>) {
        let Some(permit) = self.print_context().admission.admit() else {
            return;
        };
        let Some(root) = self.print_context().root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(target) = root.root_window else {
            return;
        };
        let Some(host) = self.print_slot().as_mut() else {
            return;
        };
        let popup = host.native_window();
        if host.dock.is_some() || (popup.is_none() && host.presentation.window() != target) {
            return;
        }
        let owner = utility_mount::MountOwner::default();
        let receipt = owner.attach();
        let gesture = hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let Some((ack, accepted)) = root.root_visibility.request_utility_visible(
            utility_mount::UtilityKind::NotePrint,
            gesture,
            receipt.clone(),
        ) else {
            host.view.update(cx, |preview, cx| {
                preview.host_error = Some("Could not show the launcher for Export / Print.".into());
                cx.notify();
            });
            return;
        };
        host.dock = Some(PendingDock {
            owner,
            receipt: receipt.clone(),
            target,
        });
        host.view.update(cx, |preview, cx| {
            preview.docking = true;
            if popup.is_some() {
                preview.invalidate_output();
            }
            preview.host_error = None;
            cx.notify();
        });
        let generation = host.generation;
        let root = self.print_context().root.clone();
        cx.spawn(async move |note, cx| {
            let _permit = permit;
            ack.wait().await;
            let revision = accepted.load(Ordering::Acquire);
            let Some(popup) = popup else {
                let _ = note.update(cx, |note, cx| {
                    note.finish_print_raise(generation, target, &receipt, revision, cx);
                });
                return;
            };
            let docked = note
                .update(cx, |note, cx| {
                    note.finish_print_dock(generation, popup, source, &receipt, revision, cx)
                })
                .unwrap_or(false);
            if docked {
                let _ = root.update(cx, |root, _| {
                    root.note_print_retiring.push(RetiringHashWindow {
                        window: popup,
                        native_window: Some(source),
                    });
                });
                let _ = popup.update(cx, |_, window, _| {
                    if checked_native_window(window).ok().flatten() == Some(source) {
                        window.remove_window();
                    }
                });
                if wait_for_hash_window_retirement(cx, Some(source)).await {
                    let _ = root.update(cx, |root, cx| {
                        root.note_print_retiring.retain(|item| item.window != popup);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn finish_print_raise(
        &mut self,
        generation: u64,
        target: AnyWindowHandle,
        receipt: &utility_mount::MountReceipt,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.print_slot().as_mut() else {
            return;
        };
        if host.generation != generation
            || host.attached_mount().is_none()
            || host.presentation.window() != target
            || !host.dock_matches(receipt, target.window_id())
        {
            return;
        }
        host.dock.take();
        host.view.update(cx, |preview, cx| {
            preview.docking = false;
            preview.host_error =
                (revision == 0).then(|| "Could not reveal the attached print preview.".into());
            cx.notify();
        });
        if revision != 0 {
            let key = host.key();
            let mount = host.attached_mount();
            self.mount_print_preview(key, mount, cx);
        }
        cx.notify();
    }

    fn finish_print_dock(
        &mut self,
        generation: u64,
        popup: AnyWindowHandle,
        source: NativeWindow,
        receipt: &utility_mount::MountReceipt,
        revision: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let parent_current = self.print_context().current();
        let root = self.print_context().root.clone();
        let Some(host) = self.print_slot().as_mut() else {
            return false;
        };
        let Some(target) = host.dock.as_ref().map(|dock| dock.target) else {
            return false;
        };
        if host.native_window() != Some(popup)
            || host.generation != generation
            || !host.dock_matches(receipt, target.window_id())
        {
            return false;
        }
        host.dock.take();
        let view = host.view.clone();
        let native = root.upgrade().and_then(|root| {
            let root = root.read(cx);
            let native = root.native_window?;
            (root.root_window == Some(target)
                && revision != 0
                && root
                    .root_visibility
                    .is_current_visible_revision(revision, native))
            .then_some(native)
        });
        let next = generation.wrapping_add(1).max(1);
        let docked = parent_current
            && native_window_is_valid(source)
            && native.is_some_and(|native| {
                target
                    .update(cx, |_, destination, app| {
                        if checked_native_window(destination).ok().flatten() != Some(native)
                            || current_foreground_identity() != Some(native.identity)
                            || destination.has_active_dialog(app)
                        {
                            return false;
                        }
                        view.update(app, |preview, cx| {
                            preview.rebind(next, false, destination, cx)
                        });
                        true
                    })
                    .unwrap_or(false)
            });
        if docked {
            geometry::retire(host.geometry.take(), root, cx);
            host.presentation = Presentation::Attached(target);
            host.generation = next;
            let key = host.key();
            let mount = host.attached_mount();
            self.mount_print_preview(key, mount, cx);
        } else {
            view.update(cx, |preview, cx| {
                preview.docking = false;
                preview.host_error = Some(
                    "The launcher could not accept this print preview. It is still open here."
                        .into(),
                );
                cx.notify();
            });
        }
        cx.notify();
        docked
    }

    fn remove_print_workspace(
        &self,
        key: FloatingWindowKey,
        preserve_geometry: bool,
        cx: &mut Context<Self>,
    ) {
        let root = self.print_context().root.clone();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if preserve_geometry {
                    root.floating_workspace.unmount(key);
                } else {
                    root.floating_workspace.retire(key);
                }
                cx.notify();
            });
        });
    }

    fn close_print_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.take_print_preview(cx) {
            let _ = host.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn take_print_preview(&mut self, cx: &mut Context<Self>) -> Option<AnyWindowHandle> {
        let mut host = self.print_slot().take()?;
        geometry::retire(host.geometry.take(), self.print_context().root.clone(), cx);
        host.view.update(cx, |preview, _| {
            preview.request.fetch_add(1, Ordering::AcqRel);
            preview.invalidate_output();
        });
        self.remove_print_workspace(host.key(), false, cx);
        host.native_window()
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn print_host_by_id<'a>(
        &self,
        id: gpui::EntityId,
        cx: &'a App,
    ) -> Option<&'a PreviewHost> {
        self.markdown_studio
            .as_ref()
            .and_then(|studio| studio.read(cx).print_host())
            .filter(|host| host.view.entity_id() == id)
            .or_else(|| {
                self.note_editors
                    .print_preview_owner(id, cx)?
                    .read(cx)
                    .print_host()
            })
    }

    pub(super) fn print_parent_by_id(&self, id: gpui::EntityId, cx: &App) -> Option<PrintParent> {
        if let Some(studio) = &self.markdown_studio
            && studio
                .read(cx)
                .print_host()
                .is_some_and(|host| host.view.entity_id() == id)
        {
            return Some(PrintParent::Studio(studio.downgrade()));
        }
        Some(PrintParent::Note(
            self.note_editors.print_preview_owner(id, cx)?.downgrade(),
        ))
    }

    pub(in crate::gpui_frontend) fn studio_print_window(
        &self,
        cx: &App,
    ) -> Option<AnyWindowHandle> {
        self.markdown_studio
            .as_ref()?
            .read(cx)
            .print_host()?
            .native_window()
    }
    pub(in crate::gpui_frontend) fn note_print_dock_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> Option<Entity<PrintPreview>> {
        if self
            .root_window
            .is_none_or(|root| root.window_id() != window)
        {
            return None;
        }
        self.markdown_studio
            .as_ref()
            .and_then(|studio| {
                let studio = studio.read(cx);
                let host = studio.print_host()?;
                (studio.print_context().current() && host.dock_matches(receipt, window))
                    .then(|| host.view.clone())
            })
            .or_else(|| {
                self.note_editors
                    .print_dock_destination(receipt, window, cx)
            })
    }

    pub(in crate::gpui_frontend) fn focus_note_print_dock_destination(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(view) =
            self.note_print_dock_destination(receipt, window.window_handle().window_id(), cx)
        else {
            return false;
        };
        let focus = view.read(cx).focus.clone();
        focus.focus(window, cx);
        focus.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn note_print_owns_focus(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.print_host_by_id(id, cx).is_some_and(|host| {
            let view = host.view.read(cx);
            host.attached_mount().is_some()
                && (view.focus.contains_focused(window, cx) || view.resize_focus.is_focused(window))
        })
    }
    pub(in crate::gpui_frontend) fn focus_note_print(
        &mut self,
        id: gpui::EntityId,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(host) = self.print_host_by_id(id, cx)
            && host.attached_mount().is_some()
        {
            let view = host.view.read(cx);
            let focus = if resize {
                view.resize_focus.clone()
            } else {
                view.focus.clone()
            };
            if resize || !focus.contains_focused(window, cx) {
                focus.focus(window, cx);
            }
        }
    }

    pub(in crate::gpui_frontend) fn note_print_resize_focused(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.print_host_by_id(id, cx).is_some_and(|host| {
            host.attached_mount().is_some() && host.view.read(cx).resize_focus.is_focused(window)
        })
    }
    pub(in crate::gpui_frontend) fn render_note_print(
        &mut self,
        id: gpui::EntityId,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let host = self.print_host_by_id(id, cx)?;
        let mount = host.attached_mount()?;
        let key = host.key();
        let view = host.view.clone();
        let state = view.read(cx);
        let resize_focus = state.resize_focus.clone();
        let focused = state.focus.contains_focused(window, cx) || resize_focus.is_focused(window);
        let viewport = self
            .root_body_viewport
            .unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
        let preferred = self.floating_workspace.preferred_size(key, DEFAULT_SIZE);
        let fitted = self
            .floating_workspace
            .fitted_rect(key, preferred, viewport)?;
        let extent = PreferredWindowSize {
            width: fitted.fitted.width,
            height: (fitted.fitted.height - TITLE_HEIGHT).max(0.),
        };
        if state.attached_extent != Some(extent) {
            view.update(cx, |view, cx| {
                view.attached_extent = Some(extent);
                cx.notify();
            });
        }
        let movement = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Move)?;
        let resizing = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Resize)?;
        let title = div()
            .id(("note-print-title", id))
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .child(Label::new("Export / Print").text_size(px(metrics.heading_text_size)));
        let title = div()
            .flex()
            .flex_shrink_0()
            .h(px(TITLE_HEIGHT))
            .items_center()
            .px_2()
            .child(floating_workspace::pointer_region(
                title, movement, fitted, cx,
            ))
            .child(
                Button::new(("note-print-close-title", id))
                    .label("×")
                    .accessibility_label("Close Export / Print")
                    .tab_stop(false)
                    .on_click(cx.listener(move |root, _, _, cx| {
                        if root
                            .print_host_by_id(id, cx)
                            .and_then(PreviewHost::attached_mount)
                            == Some(mount)
                            && let Some(parent) = root.print_parent_by_id(id, cx)
                        {
                            parent.close_registered_preview(cx);
                            root.floating_workspace.retire(key);
                            cx.notify();
                        }
                    })),
            );
        let grip = div()
            .id(("note-print-resize", id))
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .track_focus(&resize_focus)
            .tab_index(0)
            .role(Role::Button)
            .aria_label("Resize Export / Print")
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        key,
                        mount,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .child(Label::new("↘"));
        Some(
            floating_workspace::floating_frame(
                SharedString::from(format!("note-print-viewer-{id}")),
                "Export / Print",
                fitted,
                appearance::to_hsla(palette.panel_surface),
                appearance::to_hsla(if focused {
                    palette.focus
                } else {
                    palette.control_border
                }),
                metrics.corner_radius,
                title,
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .child(view)
                    .child(floating_workspace::pointer_region(
                        grip, resizing, fitted, cx,
                    )),
            )
            .capture_any_mouse_down(
                cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, _, window, cx| {
                    root.raise_floating_workspace_window(key, mount, window, cx);
                }),
            )
            .on_drag_move(cx.listener(
                move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                    let payload = event.drag(cx).clone();
                    root.update_floating_workspace_pointer_drag(
                        key,
                        &payload,
                        event.event.position,
                        cx,
                    );
                },
            ))
            .into_any_element(),
        )
    }
}
