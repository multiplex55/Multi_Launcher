//! Unused Note Assets inventory shared by Launcher Search and Quick Notes.
mod jump;
use super::utility_host::HostedUtility;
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
    Some(unused_assets_action())
}

fn unused_assets_action() -> Action {
    Action {
        label: "notes unused".into(),
        desc: "Note".into(),
        action: "note:unused_assets".into(),
        args: None,
    }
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
        && if super::search_providers::bare_notes_query(&effective) {
            *row == unused_assets_action()
        } else {
            action(&effective).as_ref() == Some(row)
        }
}

#[derive(Clone)]
struct Host {
    native: NativeWindow,
    window: WindowId,
    visibility: RootVisibility,
    revision: u64,
    admission: Arc<RestartAdmission>,
    parent: Option<utility_mount::MountReceipt>,
    popout: bool,
}

impl Host {
    fn new(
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
}

#[derive(Default)]
pub(super) struct UnusedAssets {
    attached: Option<Attached>,
    names: Vec<String>,
    selected: HashSet<String>,
    pending: bool,
    message: Option<String>,
    presentation_error: Option<String>,
    geometry_error: Option<String>,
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

#[inline(never)]
fn render_inventory(
    assets: &Entity<UnusedAssets>,
    view: &UnusedAssets,
    host: &Host,
    rehost: Option<Button>,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    app: &App,
) -> AnyElement {
    let pending = view.close_blocked(app);
    let list = render_inventory_list(assets, view, pending, app);
    let footer = render_inventory_footer(
        assets,
        host,
        pending,
        !view.selected.is_empty(),
        rehost,
        close,
        view.attached.as_ref().map(|state| &state.jump),
        app,
    );
    div()
        .flex()
        .flex_col()
        .gap_2()
        .when(view.attached.is_some(), |body| body.size_full().p_2())
        .child(list)
        .children(
            [
                view.presentation_error.as_ref(),
                view.geometry_error.as_ref(),
            ]
            .into_iter()
            .flatten()
            .map(|message| Label::new(message.clone())),
        )
        .children(
            view.message
                .as_ref()
                .map(|message| Label::new(message.clone())),
        )
        .child(footer)
        .into_any_element()
}

#[inline(never)]
fn render_inventory_list(
    assets: &Entity<UnusedAssets>,
    view: &UnusedAssets,
    pending: bool,
    app: &App,
) -> AnyElement {
    let jump = view.attached.as_ref().map(|state| &state.jump);
    let theme = app.theme();
    let ring = theme.ring;
    let mut list = div()
        .id("unused-note-assets-list")
        .flex()
        .flex_col()
        .gap_1()
        .when(view.attached.is_some(), |list| list.flex_1().min_h(px(0.0)))
        .when(view.attached.is_none(), |list| list.max_h(px(250.0)))
        .when_some(jump, |list, jump| list.track_scroll(&jump.scroll))
        .overflow_y_scroll();
    if pending && view.names.is_empty() {
        list = list.child(Label::new("Scanning note assets…"));
    } else if view.names.is_empty() && view.message.is_none() {
        list = list.child(Label::new("No unused assets found"));
    }
    for (index, name) in view.names.iter().enumerate() {
        let target = assets.downgrade();
        let name = name.clone();
        let checked = view.selected.contains(&name);
        let row = Checkbox::new(SharedString::from(format!("unused-note-asset-{name}")))
            .when_some(jump, |row, jump| row.track_focus(&jump.rows[index]))
            .accessibility_label(format!("Select {name}"))
            .flex_shrink_0()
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
                    .min_w(px(0.))
                    .child(Label::new(name.clone()).min_w(px(0.)).truncate()),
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
            });
        list = list.child(match jump {
            Some(jump) => jump.row(row, index, app),
            None => row.into_any_element(),
        });
    }
    list.into_any_element()
}

#[inline(never)]
fn render_inventory_footer(
    assets: &Entity<UnusedAssets>,
    host: &Host,
    pending: bool,
    selected: bool,
    rehost: Option<Button>,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    jump: Option<&jump::Jump>,
    app: &App,
) -> AnyElement {
    let delete_target = assets.clone();
    let host = host.clone();
    let button = |button: Button, index| match jump {
        Some(jump) => jump.button(button, index, app),
        None => button.into_any_element(),
    };
    div()
        .flex()
        .flex_shrink_0()
        .flex_wrap()
        .gap_2()
        .child(button(
            Button::new("unused-note-assets-delete")
                .label("Delete Selected")
                .danger()
                .disabled(pending || !selected)
                .on_click(move |_, window, app| {
                    let _ = delete_target.update(app, |view, cx| {
                        view.delete_selected(&host, window, cx);
                    });
                }),
            0,
        ))
        .child(button(
            Button::new("unused-note-assets-close")
                .label("Close")
                .disabled(pending)
                .on_click(close),
            1,
        ))
        .children(rehost.map(|host| button(host, 2)))
        .into_any_element()
}

impl UnusedAssets {
    fn delete_selected(&mut self, host: &Host, window: &mut Window, cx: &mut Context<Self>) {
        let host_current = !window.has_active_dialog(cx)
            && window.window_handle().window_id() == host.window
            && window.is_window_active()
            && host.authority_current();
        if self.close_blocked(cx) || self.selected.is_empty() || !host_current {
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

#[derive(Clone)]
struct NativeBrowseOrigin {
    host: AnyWindowHandle,
    authority: Host,
    focus: FocusHandle,
}

impl NativeBrowseOrigin {
    fn retained(&self, root: &RootWindow) -> bool {
        self.authority
            .parent
            .as_ref()
            .is_some_and(utility_mount::MountReceipt::is_current)
            && root.quick_notes_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host.window_id()
                    && popup.native == Some(self.authority.native)
            })
            && !root.restart_admission.is_fenced()
            && checked_hash_popup_visible(self.authority.native)
    }
}

struct Attached {
    jump: jump::Jump,
    native_browse_origin: Option<NativeBrowseOrigin>,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    popout: bool,
    rehosting: bool,
    owner: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    return_focus: FocusHandle,
    return_mount: Option<utility_mount::MountReceipt>,
}

impl UnusedAssets {
    pub(super) fn mount(&self) -> Option<MountIdentity> {
        let host = self.attached.as_ref()?;
        if host.popout {
            return None;
        }
        let receipt = &host.receipt;
        if !receipt.is_current() {
            return None;
        }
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
    pub(super) fn open_unused_note_assets(
        &mut self,
        native: NativeWindow,
        return_focus: FocusHandle,
        return_mount: Option<utility_mount::MountReceipt>,
        from_native_browse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = Host::new(
            native,
            window,
            self.root_visibility.clone(),
            self.restart_admission.clone(),
            return_mount.clone(),
            from_native_browse,
        );
        if window.has_active_dialog(cx) || !host.authority_current() {
            return;
        }
        let browse_origin = from_native_browse.then(|| NativeBrowseOrigin {
            host: window.window_handle(),
            authority: host.clone(),
            focus: return_focus.clone(),
        });
        if let Some(origin) = &browse_origin
            && !origin.retained(self)
        {
            return;
        }
        if let Some(view) = self.unused_note_assets.clone() {
            if let Some(origin) = browse_origin {
                origin.focus.focus(window, cx);
                if view.read(cx).popout() {
                    self.reveal_unused_assets_from_native_browse(&view, &origin, cx);
                } else if !view.read(cx).close_blocked(cx) {
                    view.update(cx, |view, cx| view.start_native_browse_popout(origin, cx));
                }
            } else if view.read(cx).popout() {
                self.reveal_unused_assets_popup(window, cx);
            } else if let Some(mount) = view.read(cx).mount() {
                self.raise_floating_workspace_window(KEY, mount, window, cx);
            }
            return;
        }
        let (Some(window_handle), Some(root_native)) = (self.root_window, self.native_window)
        else {
            return;
        };
        let root = cx.weak_entity();
        let (return_focus, return_mount) = if from_native_browse {
            (self.query.focus_handle(cx), None)
        } else {
            (return_focus, return_mount)
        };
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let prefers_popout = UtilityToolKey::parse(<UnusedAssets as HostedUtility>::KEY)
            .ok()
            .is_some_and(|key| {
                self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
            });
        let origin =
            (prefers_popout && !from_native_browse).then(|| utility_host::ColdUtilityOrigin {
                host: window_handle,
                native,
                focus: return_focus.clone(),
                revision: host.revision,
            });
        let view = cx.new(|cx| {
            let owner = utility_mount::MountOwner::default();
            UnusedAssets {
                attached: Some(Attached {
                    jump: jump::Jump::new(self.search_jump_mode.fresh(), cx),
                    native_browse_origin: None,
                    root,
                    host: window_handle,
                    native: Some(root_native),
                    visibility,
                    admission,
                    popout: false,
                    rehosting: origin.is_some(),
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
        if let Some(browse_origin) = browse_origin {
            browse_origin.focus.focus(window, cx);
            self.floating_workspace.mount_preserving_focus(KEY, mount);
            view.update(cx, |view, cx| {
                view.start_native_browse_popout(browse_origin, cx)
            });
        } else if let Some(origin) = origin {
            origin.focus.focus(window, cx);
            self.floating_workspace.mount_preserving_focus(KEY, mount);
            let receipt = view.read(cx).receipt();
            let root = cx.weak_entity();
            cx.spawn(async move |_, cx| {
                let _ = root.update(cx, |root, cx| {
                    root.start_unused_assets_cold_rehost(receipt, origin, cx);
                });
            })
            .detach();
        } else {
            self.floating_workspace.mount(KEY, mount);
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
        load_inventory(&view, cx);
        cx.notify();
    }

    fn reveal_unused_assets_from_native_browse(
        &mut self,
        view: &Entity<UnusedAssets>,
        origin: &NativeBrowseOrigin,
        cx: &mut Context<Self>,
    ) {
        let Some(popup) = &self.unused_assets_popup else {
            return;
        };
        let Some(native) = popup.native else {
            return;
        };
        let host = popup.window;
        let view = view.read(cx);
        if view.rehosting()
            || !view.mounted(host.window_id(), true)
            || !origin.authority.authority_current()
            || !checked_hash_popup_visible(native)
        {
            return;
        }
        if activate_native_window(native).is_ok()
            && current_foreground_identity() == Some(native.identity)
        {
            cx.notify();
        }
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
        if self
            .unused_note_assets
            .as_ref()
            .is_some_and(|view| view.read(cx).close_blocked(cx))
        {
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
    if !root.floating_workspace.is_mounted(KEY, mount) {
        root.floating_workspace.mount_preserving_focus(KEY, mount);
    }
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
    window: &mut Window,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.unused_note_assets.clone()?;
    let publisher = view.update(cx, |view, cx| view.prepare_jump(window, cx));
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
    let rehost = host_button(&view, view.read(cx), false);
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
        .key_context("UnusedNoteAssetsPane")
        .child(render_inventory(
            &view,
            view.read(cx),
            &host,
            Some(rehost),
            move |_, window, app| {
                let _ = close.update(app, |root, cx| {
                    root.close_unused_note_assets(mount, window, cx)
                });
            },
            cx,
        ))
        .children(publisher)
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

fn host_button(view: &Entity<UnusedAssets>, assets: &UnusedAssets, popout: bool) -> Button {
    let target = view.downgrade();
    Button::new("unused-note-assets-host")
        .label(if popout { "Dock" } else { "Pop Out" })
        .disabled(assets.pending || assets.rehosting())
        .on_click(move |_, window, app| {
            let _ = target.update(app, |view, cx| view.request_rehost(!popout, window, cx));
        })
}

impl UnusedAssets {
    fn start_native_browse_popout(&mut self, origin: NativeBrowseOrigin, cx: &mut Context<Self>) {
        let Some(state) = &mut self.attached else {
            return;
        };
        let gesture = hash_dock::Gesture {
            source: origin.authority.native,
            foreground_authorized: true,
            visibility_revision: origin.authority.revision,
        };
        state.native_browse_origin = Some(origin);
        state.rehosting = true;
        let root = state.root.clone();
        let receipt = state.receipt.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_unused_assets_rehost(true, gesture, receipt, cx)
            });
        })
        .detach();
        cx.notify();
    }

    fn request_rehost(&mut self, popout: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_blocked(cx) {
            return;
        }
        let Some(state) = &mut self.attached else {
            return;
        };
        let Some(source) = state.native else {
            return;
        };
        let host = Host::new(
            source,
            window,
            state.visibility.clone(),
            state.admission.clone(),
            Some(state.receipt.clone()),
            state.popout,
        );
        if !window.is_window_active()
            || window.has_active_dialog(cx)
            || state.popout == popout
            || state.host.window_id() != host.window
            || !host.authority_current()
        {
            return;
        }
        let gesture = hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: host.revision,
        };
        state.rehosting = true;
        let root = state.root.clone();
        let receipt = state.receipt.clone();
        self.presentation_error = None;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_unused_assets_rehost(popout, gesture, receipt, cx)
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn destination_current(
        &self,
        window: WindowId,
        receipt: &utility_mount::MountReceipt,
    ) -> bool {
        self.mounted(window, false)
            && self
                .attached
                .as_ref()
                .is_some_and(|state| state.receipt.matches(receipt))
    }
}

impl Render for UnusedAssets {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.mounted(window.window_handle().window_id(), true) {
            return Empty.into_any_element();
        }
        let publisher = self.prepare_jump(window, cx);
        let Some(state) = self.attached.as_ref() else {
            return Empty.into_any_element();
        };
        let Some(native) = state.native else {
            return Empty.into_any_element();
        };
        let host = Host::new(
            native,
            window,
            state.visibility.clone(),
            state.admission.clone(),
            Some(state.receipt.clone()),
            true,
        );
        let view = cx.entity();
        let target = view.downgrade();
        div()
            .id("unused-assets-native")
            .size_full()
            .track_focus(&state.focus)
            .key_context("UnusedNoteAssetsPane")
            .child(render_inventory(
                &view,
                self,
                &host,
                Some(host_button(&view, self, true)),
                move |_, window, app| {
                    let _ = target.update(app, |view, cx| {
                        if view.mounted(window.window_handle().window_id(), true)
                            && !view.close_blocked(cx)
                        {
                            window.remove_window();
                        }
                    });
                },
                cx,
            ))
            .children(publisher)
            .into_any_element()
    }
}

impl HostedUtility for UnusedAssets {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::UnusedNoteAssets;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "unused-note-assets";
    const TITLE: &'static str = "Unused Note Assets";
    const INITIAL: (f32, f32) = (DEFAULT_SIZE.width, DEFAULT_SIZE.height);
    const MINIMUM: (f32, f32) = (MIN_SIZE.width, MIN_SIZE.height);

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.unused_note_assets.clone()
    }
    fn popup(root: &RootWindow) -> Option<&utility_mount::UtilityPopup> {
        root.unused_assets_popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<utility_mount::UtilityPopup> {
        &mut root.unused_assets_popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.unused_assets_retiring
    }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_unused_assets_geometry(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_unused_assets_geometry(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.unused_note_assets.clone() {
            view.update(cx, |view, cx| {
                view.geometry_error = message;
                cx.notify();
            });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(KEY);
        } else {
            root.floating_workspace.raise(KEY);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(
        root: &mut RootWindow,
        destination: &utility_mount::MountReceipt,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        let Some(window) = root.root_window else {
            return false;
        };
        let Some(view) = &root.unused_note_assets else {
            return false;
        };
        let view = view.read(cx);
        let Some(mount) = view.mount() else {
            return false;
        };
        if !view.destination_current(window.window_id(), destination) {
            return false;
        }
        root.floating_workspace.mount_preserving_focus(KEY, mount);
        true
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(mount) = root
            .unused_note_assets
            .as_ref()
            .and_then(|view| view.read(cx).mount())
        {
            root.floating_workspace.mount_preserving_focus(KEY, mount);
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.unused_note_assets.take() {
            view.update(cx, |view, cx| view.shutdown(cx));
        }
        root.floating_workspace.unmount(KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> {
        self.attached
            .as_ref()
            .expect("retained utility host")
            .root
            .clone()
    }
    fn open(&self) -> bool {
        self.attached
            .as_ref()
            .is_some_and(|state| state.receipt.is_current())
    }
    fn rehosting(&self) -> bool {
        self.attached.as_ref().is_some_and(|state| state.rehosting)
    }
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        if let Some(origin) = self.attached.as_ref()?.native_browse_origin.as_ref() {
            origin.retained(root).then_some((origin.host, true))
        } else {
            Some((root.root_window?, false))
        }
    }

    fn transfer_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
        modal: bool,
    ) -> bool {
        self.attached
            .as_ref()
            .and_then(|state| state.native_browse_origin.as_ref())
            .is_none_or(|origin| {
                !modal
                    && origin.retained(root)
                    && origin.host.window_id() == window.window_handle().window_id()
                    && window.focused(cx).as_ref() == Some(&origin.focus)
            })
    }

    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        self.attached
            .as_ref()
            .and_then(|state| state.native_browse_origin.as_ref())
            .is_none_or(|origin| origin.retained(root))
    }

    fn transfer_requires_activation(&self) -> bool {
        self.attached
            .as_ref()
            .is_some_and(|state| state.native_browse_origin.is_some())
    }

    fn close_blocked(&self, _: &App) -> bool {
        self.pending || self.rehosting()
    }
    fn popout(&self) -> bool {
        self.attached.as_ref().is_some_and(|state| state.popout)
    }
    fn fenced(&self) -> bool {
        self.attached
            .as_ref()
            .is_none_or(|state| state.admission.is_fenced())
    }
    fn receipt(&self) -> utility_mount::MountReceipt {
        self.attached
            .as_ref()
            .expect("retained utility host")
            .receipt
            .clone()
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open()
            && self
                .attached
                .as_ref()
                .is_some_and(|state| state.host.window_id() == id && state.popout == popout)
    }
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = &mut self.attached {
            state.jump = jump::Jump::new(state.jump.core.controller.fresh(), cx);
            state.receipt = state.owner.attach();
            state.host = host;
            state.native = native;
            state.focus = cx.focus_handle();
            state.resize_focus = cx.focus_handle();
        }
    }
    fn set_popout(&mut self, value: bool) {
        if let Some(state) = &mut self.attached {
            state.popout = value;
        }
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.attached {
            state.rehosting = value;
            if !value {
                state.native_browse_origin = None;
            }
        }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) {
        self.presentation_error = value;
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        self.geometry_error = value;
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        UnusedAssets::focus(self, window, cx);
    }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = &self.attached {
            state.owner.retire();
        }
        cx.notify();
    }
    fn pinned(_: &RootWindow) -> bool {
        false
    }
}

#[inline(never)]
pub(super) fn focus_dock_destination(
    root: &mut RootWindow,
    view: &Entity<UnusedAssets>,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) -> bool {
    let Some(mount) = view.read(cx).mount() else {
        return false;
    };
    if !root.floating_workspace.is_mounted(KEY, mount) || !root.floating_workspace.raise(KEY) {
        return false;
    }
    let focused = view.update(cx, |tool, cx| {
        tool.focus(window, cx);
        tool.owns_focus(window, cx)
    });
    cx.notify();
    focused
}
