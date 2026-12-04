//! Unused Note Assets inventory shared by Launcher Search and Quick Notes.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::UnusedNoteAssets;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 300.0,
    height: 200.0,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 160.0,
    height: 120.0,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.0,
    height: 1600.0,
};
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::plugins::note;

pub(super) fn action(query: &str) -> Option<Action> {
    let mut words = query.split_whitespace();
    let prefix = words.next()?;
    let verb = words.next()?;
    if !(prefix.eq_ignore_ascii_case("note") || prefix.eq_ignore_ascii_case("notes"))
        || !verb.eq_ignore_ascii_case("unused")
        || words.next().is_some()
    {
        return None;
    }
    Some(Action {
        label: "notes unused".into(),
        desc: "Note".into(),
        action: "note:unused_assets".into(),
        args: None,
    })
}

pub(super) fn current_provider(
    query: &str,
    row: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    enabled.is_none_or(|set| set.contains("notes"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "notes")
        && action(&effective).as_ref() == Some(row)
}

#[derive(Clone)]
pub(super) struct Host {
    native: NativeWindow,
    window: WindowId,
    visibility: RootVisibility,
    revision: u64,
    admission: Arc<RestartAdmission>,
    parent: Option<utility_mount::MountReceipt>,
    popout: bool,
}

impl Host {
    pub(super) fn new(
        native: NativeWindow,
        window: &Window,
        visibility: RootVisibility,
        admission: Arc<RestartAdmission>,
        parent: Option<utility_mount::MountReceipt>,
        popout: bool,
    ) -> Self {
        let revision = visibility.request_revision.load(Ordering::Acquire);
        Self {
            native,
            window: window.window_handle().window_id(),
            visibility,
            revision,
            admission,
            parent,
            popout,
        }
    }

    fn authority_current(&self) -> bool {
        self.parent
            .as_ref()
            .is_none_or(utility_mount::MountReceipt::is_current)
            && !self.admission.is_fenced()
            && json_utility::native_host_current(
                &self.visibility,
                self.revision,
                Some(self.native),
                self.popout,
            )
            && current_foreground_identity() == Some(self.native.identity)
    }

    fn current(&self, window: &mut Window, cx: &mut App) -> bool {
        window.window_handle().window_id() == self.window
            && window.is_window_active()
            && window.has_active_dialog(cx)
            && self.authority_current()
    }
}

#[derive(Default)]
pub(super) struct UnusedAssets {
    attached: Option<Attached>,
    names: Vec<String>,
    selected: HashSet<String>,
    pending: bool,
    message: Option<String>,
}

pub(super) fn open<T: 'static>(
    host: Host,
    return_focus: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    if window.has_active_dialog(cx) || !host.authority_current() {
        return;
    }
    let assets = cx.new(|_| UnusedAssets {
        pending: true,
        ..Default::default()
    });
    load_inventory(&assets, cx);
    if let Some(focus) = return_focus {
        focus.focus(window, cx);
    }
    window.open_dialog(cx, move |dialog, _, app| {
        let pending = assets.read(app).pending;
        dialog
            .title("Unused Note Assets")
            .close_button(false)
            .overlay_closable(false)
            .keyboard(!pending)
            .child(render_inventory(
                &assets,
                &host,
                |_, window, app| window.close_dialog(app),
                app,
            ))
    });
}

fn load_inventory<T: 'static>(assets: &Entity<UnusedAssets>, cx: &mut Context<T>) {
    let result = cx
        .background_executor()
        .spawn(async { note::checked_unused_assets() });
    let load_target = assets.downgrade();
    cx.spawn(async move |_, cx| {
        let result = result.await;
        let _ = load_target.update(cx, |view, cx| {
            view.pending = false;
            match result {
                Ok(names) => view.names = names,
                Err(error) => view.message = Some(format!("Could not scan note assets: {error:#}")),
            }
            cx.notify();
        });
    })
    .detach();
}

fn render_inventory(
    assets: &Entity<UnusedAssets>,
    host: &Host,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    app: &App,
) -> impl IntoElement {
    let view = assets.read(app);
    let theme = app.theme();
    let ring = theme.ring;
    let pending = view.pending;
    let mut list = div()
        .id("unused-note-assets-list")
        .flex()
        .flex_col()
        .gap_1()
        .when(view.attached.is_some(), |list| list.flex_1().min_h(px(0.0)))
        .when(view.attached.is_none(), |list| list.max_h(px(250.0)))
        .overflow_y_scroll();
    if pending && view.names.is_empty() {
        list = list.child(Label::new("Scanning note assets…"));
    } else if view.names.is_empty() && view.message.is_none() {
        list = list.child(Label::new("No unused assets found"));
    }
    for name in &view.names {
        let target = assets.downgrade();
        let name = name.clone();
        let checked = view.selected.contains(&name);
        list = list.child(
            Checkbox::new(SharedString::from(format!("unused-note-asset-{name}")))
                .accessibility_label(format!("Select {name}"))
                .checked(checked)
                .rounded(px(3.0))
                .border_1()
                .border_color(gpui::transparent_black())
                .focus_visible(move |style| style.border_color(ring))
                .disabled(pending)
                .tab_stop(true)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            CheckboxIndicator::new()
                                .checked(checked)
                                .size(px(16.0))
                                .flex_shrink_0()
                                .rounded(px(3.0))
                                .border_1()
                                .border_color(theme.input)
                                .when(checked, |indicator| {
                                    indicator
                                        .bg(theme.accent)
                                        .text_color(theme.accent_foreground)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if checked { "✓" } else { "" }),
                        )
                        .child(Label::new(name.clone())),
                )
                .on_change(move |state, _, _, app| {
                    let _ = target.update(app, |view, cx| {
                        if view.pending || !view.names.contains(&name) {
                            return;
                        }
                        if state == CheckboxState::Checked {
                            view.selected.insert(name.clone());
                        } else {
                            view.selected.remove(&name);
                        }
                        cx.notify();
                    });
                }),
        );
    }
    let delete_target = assets.clone();
    let host = host.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .when(view.attached.is_some(), |body| body.size_full().p_2())
        .child(list)
        .children(
            view.message
                .as_ref()
                .map(|message| Label::new(message.clone())),
        )
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("unused-note-assets-delete")
                        .label("Delete Selected")
                        .danger()
                        .disabled(pending || view.selected.is_empty())
                        .on_click(move |_, window, app| {
                            let _ = delete_target.update(app, |view, cx| {
                                view.delete_selected(&host, window, cx);
                            });
                        }),
                )
                .child(
                    Button::new("unused-note-assets-close")
                        .label("Close")
                        .disabled(pending)
                        .on_click(close),
                ),
        )
}

impl UnusedAssets {
    fn delete_selected(&mut self, host: &Host, window: &mut Window, cx: &mut Context<Self>) {
        let host_current = if self.attached.is_some() {
            !window.has_active_dialog(cx)
                && window.window_handle().window_id() == host.window
                && window.is_window_active()
                && host.authority_current()
        } else {
            host.current(window, cx)
        };
        if self.pending || self.selected.is_empty() || !host_current {
            return;
        }
        let Some(permit) = host.admission.admit() else {
            return;
        };
        self.pending = true;
        self.message = None;
        let names = self
            .names
            .iter()
            .filter(|name| self.selected.contains(*name))
            .cloned()
            .collect::<Vec<_>>();
        cx.notify();
        let host = host.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let current = || host.authority_current();
            names
                .into_iter()
                .map(|name| {
                    let result = note::remove_unused_asset_if(&name, current);
                    (name, result)
                })
                .collect::<Vec<_>>()
        });
        let target = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let results = task.await;
            let _ = target.update(cx, |view, cx| {
                view.pending = false;
                let mut errors = Vec::new();
                for (name, result) in results {
                    match result {
                        Ok(()) => {
                            view.names.retain(|listed| listed != &name);
                            view.selected.remove(&name);
                        }
                        Err(error) => errors.push(format!("{name}: {error:#}")),
                    }
                }
                view.message = (!errors.is_empty()).then(|| errors.join("\n"));
                cx.notify();
            });
        })
        .detach();
    }
}

struct Attached {
    owner: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    return_focus: FocusHandle,
    return_mount: Option<utility_mount::MountReceipt>,
}

impl UnusedAssets {
    pub(super) fn mount(&self) -> Option<MountIdentity> {
        let receipt = &self.attached.as_ref()?.receipt;
        Some(MountIdentity {
            generation: receipt.generation(),
            session_epoch: receipt.owner_identity(),
        })
    }

    pub(super) fn resize_focused(&self, window: &Window) -> bool {
        self.attached
            .as_ref()
            .is_some_and(|host| host.resize_focus.is_focused(window))
    }

    pub(super) fn owns_focus(&self, window: &Window, app: &App) -> bool {
        self.attached.as_ref().is_some_and(|host| {
            host.focus.contains_focused(window, app) || host.resize_focus.is_focused(window)
        })
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(host) = &self.attached
            && !host.focus.contains_focused(window, cx)
        {
            host.focus.focus(window, cx);
        }
    }

    pub(super) fn focus_pointer(
        &mut self,
        kind: PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            PointerKind::Move => self.focus(window, cx),
            PointerKind::Resize => {
                if let Some(host) = &self.attached {
                    host.resize_focus.focus(window, cx);
                }
            }
        }
    }
}

impl RootWindow {
    pub(super) fn open_attached_unused_note_assets(
        &mut self,
        native: NativeWindow,
        return_focus: FocusHandle,
        return_mount: Option<utility_mount::MountReceipt>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = Host::new(
            native,
            window,
            self.root_visibility.clone(),
            self.restart_admission.clone(),
            return_mount.clone(),
            false,
        );
        if window.has_active_dialog(cx) || !host.authority_current() {
            return;
        }
        if let Some(view) = &self.unused_note_assets {
            if let Some(mount) = view.read(cx).mount() {
                self.raise_floating_workspace_window(KEY, mount, window, cx);
            }
            return;
        }
        let view = cx.new(|cx| {
            let owner = utility_mount::MountOwner::default();
            UnusedAssets {
                attached: Some(Attached {
                    receipt: owner.attach(),
                    owner,
                    focus: cx.focus_handle(),
                    resize_focus: cx.focus_handle(),
                    return_focus,
                    return_mount,
                }),
                pending: true,
                ..Default::default()
            }
        });
        let Some(mount) = view.read(cx).mount() else {
            return;
        };
        self.unused_note_assets = Some(view.clone());
        self.floating_workspace.mount(KEY, mount);
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        load_inventory(&view, cx);
        cx.notify();
    }

    fn close_unused_note_assets(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx) {
            return;
        }
        let Some(view) = self.unused_note_assets.take() else {
            return;
        };
        if let Some(host) = &view.read(cx).attached {
            host.owner.retire();
            if host
                .return_mount
                .as_ref()
                .is_none_or(utility_mount::MountReceipt::is_current)
            {
                host.return_focus.clone().focus(window, cx);
            } else {
                self.query.focus_handle(cx).focus(window, cx);
            }
        }
        self.floating_workspace.unmount(KEY);
        cx.notify();
    }
}

pub(super) fn render_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let mount = root.unused_note_assets.as_ref()?.read(cx).mount()?;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                    build_frame(root, self.mount, window, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    mount: MountIdentity,
    window: &Window,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.unused_note_assets.clone()?;
    let attached = view.read(cx).attached.as_ref()?;
    let focus = attached.focus.clone();
    let resize_focus = attached.resize_focus.clone();
    let host = Host::new(
        root.native_window?,
        window,
        root.root_visibility.clone(),
        root.restart_admission.clone(),
        Some(attached.receipt.clone()),
        false,
    );
    let close = cx.weak_entity();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("unused-assets-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("Unused Note Assets").text_size(px(metrics.heading_text_size)));
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("unused-assets-close")
                .label("×")
                .accessibility_label("Close Unused Note Assets")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_unused_note_assets(mount, window, cx)
                })),
        );
    let grip = div()
        .id("unused-assets-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Unused Note Assets")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("UnusedNoteAssetsPane")
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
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
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .track_focus(&focus)
        .child(render_inventory(
            &view,
            &host,
            move |_, window, app| {
                let _ = close.update(app, |root, cx| {
                    root.close_unused_note_assets(mount, window, cx)
                });
            },
            cx,
        ))
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "unused-assets-floating-frame".into(),
            "Unused Note Assets",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}
