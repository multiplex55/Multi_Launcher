use super::*;
use multi_launcher::plugins::mouse_gestures::{
    add_ignore_window_title, collect_visible_window_titles,
};
use multi_launcher::settings::UtilityToolKey;

const PICKER_KEY: &str = "gesture-settings-window-picker";
const PICKER_SIZE: (f32, f32) = (480.0, 380.0);
const PICKER_MINIMUM: (i32, i32) = (300, 220);

pub(super) struct Picker {
    pub(super) epoch: u64,
    mount: utility_mount::MountReceipt,
    pub(super) ignore_basis: Vec<String>,
    result: Option<Result<Vec<String>, String>>,
    scroll: ScrollHandle,
    native: Option<NativePicker>,
    opening: bool,
}

struct NativePicker {
    host: AnyWindowHandle,
    native: NativeWindow,
    activation: Arc<AtomicU64>,
    geometry: Option<utility_host::ShellGeometry>,
    _closed: Subscription,
}

pub(super) struct PickerAuthority {
    native: NativeWindow,
    activation: Arc<AtomicU64>,
    revision: u64,
}

impl PickerAuthority {
    pub(super) fn current(&self) -> bool {
        self.activation.load(Ordering::Acquire) == self.revision
            && checked_hash_popup_visible(self.native)
            && current_foreground_identity() == Some(self.native.identity)
    }
}

struct PickerShell {
    editor: WeakEntity<GestureSettingsEditor>,
    epoch: u64,
    focus: FocusHandle,
    native: Option<NativeWindow>,
    _activation: Subscription,
}

impl Render for PickerShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.editor.upgrade().and_then(|editor| {
            let editor = editor.read(cx);
            editor
                .picker_current(self.epoch, window)
                .then(|| editor.render_window_picker(self.epoch, self.editor.clone(), true))
        });
        div()
            .id("gesture-window-picker-native")
            .role(Role::Group)
            .aria_label("Select window to ignore")
            .track_focus(&self.focus)
            .size_full()
            .min_h(px(0.0))
            .p_3()
            .children(body)
    }
}

impl Picker {
    fn owns(&self, epoch: u64, mount: &utility_mount::MountReceipt) -> bool {
        self.epoch == epoch && self.mount.is_current() && self.mount.matches(mount)
    }

    fn offers(&self, epoch: u64, ignore_basis: &[String], title: &str) -> bool {
        self.epoch == epoch
            && self.ignore_basis == ignore_basis
            && self.result.as_ref().is_some_and(|result| {
                result
                    .as_ref()
                    .is_ok_and(|titles| titles.iter().any(|offered| offered == title))
            })
    }
}

impl GestureSettingsEditor {
    pub(in crate::gpui_frontend) fn picker_reset_receipt(
        &self, root: &RootWindow,
    ) -> Option<utility_host::GestureChildResetReceipt> {
        let parent_native = self.native?;
        let picker = self.picker.as_ref()?;
        let host = picker.native.as_ref()?;
        let geometry = host.geometry.as_ref()?;
        if !self.mounted(self.host.window_id(), self.popout) || self.rehosting || self.transition.is_some()
            || !native_window_is_valid(parent_native) || !self.tracked_host(root, self.host.window_id(), parent_native, self.popout)
            || (!self.popout && !root.floating_workspace.is_mounted(FLOATING_KEY, self.floating_mount()))
            || picker.opening || !picker.owns(picker.epoch, &self.mount)
            || host.host.window_id() == self.host.window_id() || host.native == parent_native
            || !native_window_is_valid(host.native) || geometry.native != host.native
            || !geometry.receipt.is_current() || !geometry.receipt.matches(&self.mount)
        { return None; }
        Some(utility_host::GestureChildResetReceipt::picker(
            self.mount.clone(), host.host, host.native, picker.epoch, host.activation.clone(),
            PICKER_SIZE, (PICKER_MINIMUM.0 as f32, PICKER_MINIMUM.1 as f32),
        ))
    }

    pub(in crate::gpui_frontend) fn with_picker_reset_geometry<R>(
        &mut self, f: impl FnOnce(&mut utility_host::ShellGeometry) -> R,
    ) -> Option<R> {
        self.picker.as_mut()?.native.as_mut()?.geometry.as_mut().map(f)
    }

    pub(in crate::gpui_frontend) fn drain_picker_geometry(&mut self, detach: bool) -> Option<utility_host::GestureChildGeometryDrain> {
        utility_host::drain_gesture_child_geometry(&mut self.picker.as_mut()?.native.as_mut()?.geometry, PICKER_SIZE, detach)
    }

    pub(super) fn visible_picker_for_parent(&self, root: &RootWindow) -> Option<NativeWindow> {
        let picker = self.picker.as_ref()?;
        let parent = self.native?;
        let child = picker.native.as_ref()?;
        (picker.owns(picker.epoch, &self.mount)
            && self.mounted(self.host.window_id(), self.popout)
            && !self.rehosting
            && !root.restart_admission.is_fenced()
            && self.tracked_host(root, self.host.window_id(), parent, self.popout)
            && checked_hash_popup_visible(child.native))
        .then_some(child.native)
    }

    fn picker_parent_current(&self, epoch: u64, cx: &App) -> bool {
        let (Some(picker), Some(native), Some(root)) =
            (&self.picker, self.native, self.root.upgrade())
        else {
            return false;
        };
        let root = root.read(cx);
        picker.owns(epoch, &self.mount)
            && self.mounted(self.host.window_id(), self.popout)
            && !self.rehosting
            && !root.restart_admission.is_fenced()
            && self.tracked_host(root, self.host.window_id(), native, self.popout)
            && if self.popout {
                checked_hash_popup_visible(native)
            } else {
                let revision = root
                    .root_visibility
                    .request_revision
                    .load(Ordering::Acquire);
                json_utility::native_host_current(
                    &root.root_visibility,
                    revision,
                    Some(native),
                    false,
                )
            }
    }

    fn picker_current(&self, epoch: u64, window: &Window) -> bool {
        self.picker.as_ref().is_some_and(|picker| {
            !picker.opening
                && picker.owns(epoch, &self.mount)
                && match &picker.native {
                    Some(native) => {
                        native.host.window_id() == window.window_handle().window_id()
                            && checked_native_window(window).ok().flatten() == Some(native.native)
                    }
                    None => self.current_window(window),
                }
        })
    }

    pub(super) fn picker_operation(
        &self,
        epoch: u64,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Option<PickerAuthority>> {
        if !self.picker_parent_current(epoch, cx) || !self.picker_current(epoch, window) {
            return None;
        }
        let picker = self.picker.as_ref()?;
        match &picker.native {
            Some(native) => {
                let authority = PickerAuthority {
                    native: native.native,
                    activation: native.activation.clone(),
                    revision: native.activation.load(Ordering::Acquire),
                };
                (authority.current() && !window.has_active_dialog(cx)).then_some(Some(authority))
            }
            None => window.has_active_dialog(cx).then_some(None),
        }
    }

    pub(super) fn open_window_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cfg!(windows)
            || self.busy()
            || !self.current_window(window)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || self.picker.is_some()
        {
            return;
        }
        self.close_color_popup(cx);
        let Some(session) = &self.session else { return };
        self.picker_epoch = self.picker_epoch.wrapping_add(1);
        let epoch = self.picker_epoch;
        let mount = self.mount.clone();
        self.picker = Some(Picker {
            epoch,
            mount: mount.clone(),
            ignore_basis: session.shown().ignore_window_titles.clone(),
            result: None,
            scroll: ScrollHandle::new(),
            native: None,
            opening: false,
        });
        let owner = cx.weak_entity();
        let task = cx
            .background_executor()
            .spawn(async { collect_visible_window_titles().map_err(|error| error.to_string()) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if mount.is_current()
                    && mount.matches(&view.mount)
                    && let Some(picker) =
                        view.picker.as_mut().filter(|picker| picker.epoch == epoch)
                {
                    picker.result = Some(result);
                    cx.notify();
                    view.refresh_picker(cx);
                }
            });
        })
        .detach();
        window.open_dialog(cx, move |dialog, _, app| {
            let body = owner.upgrade().map(|view| {
                view.read(app)
                    .render_window_picker(epoch, owner.clone(), false)
            });
            dialog
                .title("Select window to ignore")
                .width(px(480.0))
                .keyboard(false)
                .close_button(false)
                .overlay_closable(false)
                .children(body)
        });
        if self.popout {
            let owner = cx.weak_entity();
            window.defer(cx, move |window, app| {
                let _ = owner.update(app, |editor, cx| editor.pop_out_picker(epoch, window, cx));
            });
        }
        cx.notify();
    }

    pub(super) fn refresh_picker(&self, cx: &mut Context<Self>) {
        if let Some(native) = self
            .picker
            .as_ref()
            .and_then(|picker| picker.native.as_ref())
        {
            let _ = native.host.update(cx, |_, window, _| window.refresh());
        }
    }

    fn pop_out_picker(&mut self, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || !self.picker_parent_current(epoch, cx)
            || !self.current_window(window)
            || !window.has_active_dialog(cx)
            || self
                .picker
                .as_ref()
                .is_none_or(|picker| picker.opening || picker.native.is_some())
        {
            return;
        }
        let Some(parent) = self.native else { return };
        if !window.is_window_active() || current_foreground_identity() != Some(parent.identity) {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Ok(key) = UtilityToolKey::parse(PICKER_KEY) else {
            return;
        };
        let state = root.read(cx);
        let Some(permit) = state.restart_admission.admit() else {
            return;
        };
        let sequence = state.hash_geometry_sequence.clone();
        let wake = state.hash_wake_signal.clone();
        let saved_geometry = {
            let mut store = state
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            store.effective_native_geometry(key)
        };
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        picker.opening = true;
        let host = self.host;
        let mount = self.mount.clone();
        let editor = cx.weak_entity();
        let activation = Arc::new(AtomicU64::new(0));
        let signal = activation.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                size(px(PICKER_SIZE.0), px(PICKER_SIZE.1)),
                cx,
            )),
            window_min_size: Some(size(
                px(PICKER_MINIMUM.0 as f32),
                px(PICKER_MINIMUM.1 as f32),
            )),
            titlebar: Some(TitlebarOptions {
                title: Some("Select window to ignore".into()),
                ..Default::default()
            }),
            show: false,
            focus: false,
            ..Default::default()
        };
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let failed = |cx: &mut AsyncApp, message: &str| {
                let _ = editor.update(cx, |view, cx| {
                    if let Some(picker) = view
                        .picker
                        .as_mut()
                        .filter(|picker| picker.opening && picker.owns(epoch, &mount))
                    {
                        picker.opening = false;
                        view.set_host_error(Some(message.into()), cx);
                    }
                });
            };
            let source_current = |cx: &mut AsyncApp| {
                editor
                    .update(cx, |view, cx| {
                        view.picker_opening_current(epoch, &mount, host, parent, cx)
                    })
                    .unwrap_or(false)
                    && current_foreground_identity() == Some(parent.identity)
            };
            if !source_current(cx) {
                failed(cx, "The picker parent is no longer active.");
                return;
            }
            let shell_editor = editor.clone();
            // Kit draws the new shell before open_window returns. Open outside
            // the retained editor update so that draw can read the editor.
            let opened = cx.update(|app| {
                crate::gpui_frontend::open_ordinary_window(options, app, move |window, app| {
                    let native = checked_native_window(window).ok().flatten();
                    let close = shell_editor.clone();
                    window.on_window_should_close(app, move |window, app| {
                        if close.upgrade().is_none() {
                            return true;
                        }
                        let close = close.clone();
                        window.defer(app, move |window, app| {
                            let _ = close.update(app, |editor, cx| {
                                editor.finish_picker_popup(epoch, false, window, cx);
                            });
                        });
                        false
                    });
                    app.new(|cx| PickerShell {
                        editor: shell_editor,
                        epoch,
                        native,
                        focus: cx.focus_handle(),
                        _activation: cx.observe_window_activation(window, move |_, _, _| {
                            signal.fetch_add(1, Ordering::AcqRel);
                        }),
                    })
                })
            });
            let Ok((popup, shell)) = opened else {
                failed(cx, "Could not open the window picker.");
                return;
            };
            let candidate = cx.update(|app| shell.read(app).native);
            let prepared = candidate
                .filter(|native| *native != parent && source_current(cx))
                .filter(|native| {
                    let geometry_restored = (|| -> Result<(), String> {
                        let target = checked_geometry_target(*native)
                            .ok_or("Picker HWND could not be checked.")?;
                        let geometry = saved_geometry
                            .or_else(|| {
                                native_window_metrics(target, 1.0).ok().flatten().and_then(
                                    |metrics| {
                                        utility_host::default_popup_geometry(metrics, PICKER_SIZE)
                                    },
                                )
                            })
                            .ok_or("Could not bound the picker window geometry.")?;
                        restore_native_window_geometry(
                            target,
                            Some(geometry),
                            PICKER_MINIMUM,
                            1.0,
                        )?;
                        Ok(())
                    })();
                    if let Err(error) = geometry_restored {
                        tracing::warn!(%error, "could not restore window picker geometry");
                        return false;
                    }
                    true
                });
            let geometry = prepared.and_then(|native| {
                utility_host::ShellGeometry::attach(
                    native,
                    key,
                    mount.clone(),
                    sequence,
                    wake,
                )
                .map_err(|error| tracing::warn!(%error, "could not observe window picker geometry"))
                .ok()
            });
            let accepted = prepared.filter(|native| {
                source_current(cx)
                    && set_native_window_visible(*native, true).is_ok()
                    && checked_hash_popup_visible(*native)
                    && current_foreground_identity() == Some(parent.identity)
                    && activate_native_window(*native).is_ok()
                    && current_foreground_identity() == Some(native.identity)
            });
            let committed = accepted.is_some_and(|native| {
                editor
                    .update(cx, |view, cx| {
                        if !view.picker_opening_current(epoch, &mount, host, parent, cx)
                            || !checked_hash_popup_visible(native)
                            || current_foreground_identity() != Some(native.identity)
                        {
                            return false;
                        }
                        let Some(picker) = view.picker.as_mut() else {
                            return false;
                        };
                        let id = popup.window_id();
                        let editor = cx.weak_entity();
                        let closed = cx.on_window_closed(move |app, closed| {
                            if closed == id {
                                let _ = editor.update(app, |editor, cx| {
                                    if let Some(picker) = editor.picker.as_mut().filter(|picker| {
                                        picker.epoch == epoch
                                            && picker
                                                .native
                                                .as_ref()
                                                .is_some_and(|native| native.host.window_id() == id)
                                    }) {
                                        let popup = picker.native.take();
                                        editor.persist_picker_geometry(popup.as_ref(), cx);
                                        cx.notify();
                                    }
                                });
                            }
                        });
                        picker.opening = false;
                        picker.native = Some(NativePicker {
                            host: popup,
                            native,
                            activation,
                            geometry,
                            _closed: closed,
                        });
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
            });
            if !committed {
                // Restore the source only when this exact failed window still
                // owns foreground and the original parent remains installed.
                if candidate
                    .is_some_and(|native| current_foreground_identity() == Some(native.identity))
                    && editor
                        .update(cx, |view, cx| {
                            view.picker_opening_current(epoch, &mount, host, parent, cx)
                        })
                        .unwrap_or(false)
                {
                    let _ = activate_native_window(parent);
                }
                let _ = cx.update(|app| popup.update(app, |_, window, _| window.remove_window()));
                failed(cx, "Could not activate the window picker.");
                return;
            }
            let _ = cx.update(|app| {
                popup.update(app, |_, window, app| {
                    shell.read(app).focus.clone().focus(window, app);
                    window.refresh();
                })
            });
        })
        .detach();
        cx.notify();
    }

    fn picker_opening_current(
        &self,
        epoch: u64,
        mount: &utility_mount::MountReceipt,
        host: AnyWindowHandle,
        parent: NativeWindow,
        cx: &App,
    ) -> bool {
        mount.matches(&self.mount)
            && host.window_id() == self.host.window_id()
            && self.native == Some(parent)
            && self
                .picker
                .as_ref()
                .is_some_and(|picker| picker.opening && picker.native.is_none())
            && self.picker_parent_current(epoch, cx)
    }

    fn finish_picker_popup(
        &mut self,
        epoch: u64,
        dock: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.picker_current(epoch, window) {
            return;
        }
        let Some(parent) = self.native else { return };
        let Some(native) = self
            .picker
            .as_ref()
            .and_then(|picker| picker.native.as_ref())
            .map(|popup| popup.native)
        else {
            return;
        };
        let parent_current = self.picker_parent_current(epoch, cx)
            && self
                .host
                .update(cx, |_, window, app| {
                    checked_native_window(window).ok().flatten() == Some(parent)
                        && window.has_active_dialog(app)
                })
                .unwrap_or(false);
        let child_current =
            window.is_window_active() && current_foreground_identity() == Some(native.identity);
        if dock
            && (!parent_current
                || !child_current
                || activate_native_window(parent).is_err()
                || current_foreground_identity() != Some(parent.identity))
        {
            self.set_host_error(
                Some("Could not return the picker to Mouse Gesture Settings.".into()),
                cx,
            );
            window.refresh();
            return;
        }
        if !dock && parent_current && child_current {
            let _ = activate_native_window(parent);
        }
        let popup = self.picker.as_mut().and_then(|picker| picker.native.take());
        self.persist_picker_geometry(popup.as_ref(), cx);
        if !dock {
            self.picker = None;
            if parent_current {
                let _ = self
                    .host
                    .update(cx, |_, window, app| window.close_dialog(app));
            }
        }
        window.remove_window();
        cx.notify();
    }

    pub(super) fn retire_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(popup) = self.picker.take().and_then(|picker| picker.native) {
            popup.activation.fetch_add(1, Ordering::AcqRel);
            self.persist_picker_geometry(Some(&popup), cx);
            let _ = popup.host.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn persist_picker_geometry(&self, popup: Option<&NativePicker>, cx: &mut Context<Self>) {
        let Some(popup) = popup else { return; };
        let native = popup.native;
        let Some((sample, factory)) = popup.geometry.as_ref()
            .and_then(utility_host::ShellGeometry::take)
        else {
            return;
        };
        let Ok(key) = UtilityToolKey::parse(PICKER_KEY) else {
            return;
        };
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let result = {
                    let mut store = root
                        .utility_size_store
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let factory = if store.native_reset_size_is_current(key) {
                        utility_host::reset_factory_outer_size(native, PICKER_SIZE)
                    } else {
                        store.effective_native_geometry(key).is_none().then_some(factory).flatten()
                    };
                    store.observe_native_geometry(key, sample, factory)
                };
                match result {
                    Ok(Some(_)) => root.start_utility_size_ack_poll(cx),
                    Err(error) => tracing::warn!(%error, "could not save window picker geometry"),
                    Ok(None) => {}
                }
            });
        })
        .detach();
    }

    fn add_picked_title(
        &mut self,
        epoch: u64,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.picker_current(epoch, window) {
            return;
        }
        let (Some(picker), Some(session)) = (&self.picker, &self.session) else {
            return;
        };
        if !picker.offers(epoch, &session.shown().ignore_window_titles, title) {
            return;
        }
        let Some(edit) = session.stage_live_edit(|settings| {
            add_ignore_window_title(&mut settings.ignore_window_titles, title);
        }) else {
            return;
        };
        self.run_with_picker(Work::Live(Box::new(edit), None), Some(epoch), window, cx);
    }

    fn dismiss_window_picker(&mut self, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.native.is_some())
        {
            self.finish_picker_popup(epoch, false, window, cx);
            return;
        }
        if !self.busy() && self.picker_current(epoch, window) && window.has_active_dialog(cx) {
            self.picker = None;
            window.close_dialog(cx);
            cx.notify();
        }
    }

    #[inline(never)]
    fn render_window_picker(
        &self,
        epoch: u64,
        owner: WeakEntity<Self>,
        native: bool,
    ) -> AnyElement {
        let Some(picker) = self.picker.as_ref().filter(|picker| picker.epoch == epoch) else {
            return Empty.into_any_element();
        };
        let busy = self.busy() || picker.opening;
        if !native && picker.native.is_some() {
            return div()
                .child(Label::new("The window picker is open in its own window."))
                .into_any_element();
        }
        let escape = owner.clone();

        let close = owner.clone();
        let mut list = div()
            .id("gesture-window-picker-list")
            .track_scroll(&picker.scroll)
            .max_h(px(280.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        match picker.result.as_ref() {
            None => list = list.child(Label::new("Loading windows…")),
            Some(Err(error)) => {
                list = list.child(Label::new(format!("Failed to enumerate windows: {error}")))
            }
            Some(Ok(titles)) if titles.is_empty() => {
                list = list.child(Label::new("No visible windows found."))
            }
            Some(Ok(titles)) => {
                for (index, title) in titles.iter().enumerate() {
                    let owner = owner.clone();
                    let title = title.clone();
                    let already_ignored = picker
                        .ignore_basis
                        .iter()
                        .any(|ignored| ignored.trim().eq_ignore_ascii_case(&title));
                    let label =
                        Label::new(title.clone()).id(("gesture-window-picker-title", index));
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new(("gesture-window-picker-add", index))
                                    .label("Add")
                                    .small()
                                    .accessibility_label(format!("Ignore {title}"))
                                    .disabled(busy || already_ignored)
                                    .on_click(move |_, window, app| {
                                        let owner = owner.clone();
                                        let title = title.clone();
                                        window.defer(app, move |window, app| {
                                            let _ = owner.update(app, |view, cx| {
                                                view.add_picked_title(epoch, &title, window, cx);
                                            });
                                        });
                                    }),
                            )
                            .child(label),
                    );
                }
            }
        }
        div()
            .id("gesture-window-picker")
            .flex()
            .flex_col()
            .gap_2()
            .capture_key_down(move |event, window, app| {
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                {
                    window.prevent_default();
                    app.stop_propagation();
                    if !event.is_held {
                        let _ = escape.update(app, |view, cx| {
                            view.dismiss_window_picker(epoch, window, cx)
                        });
                    }
                }
            })
            .when(!native, |body| {
                let owner = owner.clone();
                body.child(
                    Button::new("gesture-window-picker-pop-out")
                        .label("Pop Out")
                        .small()
                        .disabled(busy)
                        .on_click(move |_, window, app| {
                            let owner = owner.clone();
                            window.defer(app, move |window, app| {
                                let _ = owner.update(app, |editor, cx| {
                                    editor.pop_out_picker(epoch, window, cx)
                                });
                            });
                        }),
                )
            })
            .child(list)
            .children(self.error.clone().map(Label::new))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(native, |footer| {
                        let owner = owner.clone();
                        footer.child(
                            Button::new("gesture-window-picker-dock")
                                .label("Dock")
                                .disabled(busy)
                                .on_click(move |_, window, app| {
                                    let owner = owner.clone();
                                    window.defer(app, move |window, app| {
                                        let _ = owner.update(app, |editor, cx| {
                                            editor.finish_picker_popup(epoch, true, window, cx)
                                        });
                                    });
                                }),
                        )
                    })
                    .child(
                        Button::new("gesture-window-picker-close")
                            .label("Close")
                            .disabled(busy)
                            .on_click(move |_, window, app| {
                                let close = close.clone();
                                window.defer(app, move |window, app| {
                                    let _ = close.update(app, |view, cx| {
                                        view.dismiss_window_picker(epoch, window, cx)
                                    });
                                });
                            }),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Picker, utility_mount};

    #[test]
    fn gesture_window_picker_rejects_stale_epoch_basis_and_unoffered_title() {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let picker = Picker {
            epoch: 2,
            mount: mount.clone(),
            ignore_basis: vec!["Example".into()],
            result: Some(Ok(vec!["Synthetic Editor".into()])),
            scroll: Default::default(),
            native: None,
            opening: false,
        };
        assert!(picker.offers(2, &["Example".into()], "Synthetic Editor"));
        assert!(!picker.offers(1, &["Example".into()], "Synthetic Editor"));
        assert!(!picker.offers(2, &[], "Synthetic Editor"));
        assert!(!picker.offers(2, &["Example".into()], "synthetic editor"));
        assert!(picker.owns(2, &mount));
        assert!(!picker.owns(1, &mount));
        assert!(!picker.owns(2, &utility_mount::MountOwner::default().attach()));
        owner.retire();
        assert!(!picker.owns(2, &mount));
    }
}
