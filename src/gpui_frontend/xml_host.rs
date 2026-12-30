//! Checked native presentation for the retained XML workspace.
use super::utility_host::{
    ShellGeometry, default_popup_geometry, retire_failed_utility_candidate,
    shell_geometry_mount_is_current,
};
use super::utility_mount::UtilityPopup;
use super::xml_utility::{self, XmlWorkspace};
use super::*;
use multi_launcher::settings::{RememberedPresentation, UtilityToolKey};

struct XmlShell {
    workspace: Entity<XmlWorkspace>,
    _activation: Subscription,
}
impl Render for XmlShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("xml-popout-scroll")
            .size_full()
            .overflow_y_scroll()
            .when(
                self.workspace
                    .read(cx)
                    .is_mounted_in(window.window_handle().window_id(), true),
                |div| div.child(self.workspace.clone()),
            )
    }
}
impl RootWindow {
    fn reattach_xml_geometry(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.xml_view.as_ref() else {
            return;
        };
        let Some(popup) = self.xml_popup.as_ref() else {
            return;
        };
        let Some(native) = popup.native else {
            return;
        };
        let workspace = view.read(cx);
        let receipt = workspace.mount_receipt();
        if !shell_geometry_mount_is_current(
            workspace.is_mounted_in(popup.window.window_id(), true),
            &receipt,
        ) {
            return;
        }
        let Ok(key) = UtilityToolKey::parse("xml-toolkit") else {
            return;
        };
        match ShellGeometry::attach(
            native,
            key,
            receipt,
            self.hash_geometry_sequence.clone(),
            self.hash_wake_signal.clone(),
        ) {
            Ok(binding) => {
                if let Some(popup) = self.xml_popup.as_mut() {
                    popup.geometry = Some(binding);
                }
            }
            Err(error) => self.set_xml_size_error(
                Some(format!(
                    "Could not observe XML Toolkit window geometry: {error}"
                )),
                cx,
            ),
        }
    }
    pub(super) fn drain_xml_native_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        let Some(popup) = self.xml_popup.as_mut() else {
            return;
        };
        let receipt = popup
            .geometry
            .as_ref()
            .map(|geometry| geometry.receipt.clone());
        let native = popup.native;
        let sample = popup.geometry.as_ref().and_then(ShellGeometry::take);
        let pending_reset = if detach { None } else {
            popup.geometry.as_mut().and_then(ShellGeometry::take_ready_reset)
        };
        if detach {
            if let Some(geometry) = popup.geometry.take() {
                drop(geometry);
            }
        }
        let key = UtilityToolKey::parse("xml-toolkit").unwrap();
        if let Some((sample, factory)) = sample {
            let mut store = self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let factory = if store.native_reset_size_is_current(key) {
                native.and_then(|native| super::utility_host::reset_factory_outer_size(native,
                    (xml_utility::DEFAULT_SIZE.width, xml_utility::DEFAULT_SIZE.height)))
            } else {
                store.effective_native_geometry(key).is_none().then_some(factory).flatten()
            };
            let result = store.observe_native_geometry(key, sample, factory);
            drop(store);
            match result {
                Ok(Some(_)) => self.start_utility_size_ack_poll(cx),
                Err(error) => {
                    let message = format!("Could not save XML Toolkit window geometry: {error}");
                    tracing::warn!(%message);
                    if let (Some(view), Some(receipt)) = (self.xml_view.as_ref(), receipt) {
                        let view = view.downgrade();
                        cx.spawn(async move |_, cx| {
                            let _ = view.update(cx, |view, cx| {
                                if receipt.is_current() && view.open {
                                    view.geometry_error = Some(message);
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                }
                _ => {}
            }
        }
        if let Some(revision) = pending_reset {
            self.schedule_dedicated_native_reset(super::utility_host::DedicatedResetHost::Xml, revision, cx);
        }
    }
    pub(super) fn set_xml_size_error(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        if let Some(view) = self.xml_view.clone() {
            view.update(cx, |view, cx| {
                view.geometry_error = message;
                cx.notify();
            });
        }
    }
    fn remember_xml_presentation(
        &mut self,
        presentation: RememberedPresentation,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse("xml-toolkit") else {
            return;
        };
        let store = self.utility_presentations.clone();
        let update = store.remember(key, presentation);
        if update == UtilityPresentationUpdate::Unchanged {
            return;
        }
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                let failures = store.poll();
                if !failures.is_empty() {
                    let _ = root.update(cx, |root, cx| {
                        root.report_presentation_failures(failures, cx)
                    });
                }
                if !store.has_pending() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
        .detach();
    }
    pub(super) fn start_xml_rehost(
        &mut self,
        popout: bool,
        gesture: Option<hash_dock::Gesture>,
        source: utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.xml_view.clone() else {
            return;
        };
        let cold_gesture = workspace.read(cx).gesture_origin();
        if !source.is_current()
            || !source.matches(&workspace.read(cx).mount_receipt())
            || !workspace.read(cx).rehosting
            || workspace.read(cx).popout == popout
        {
            workspace.update(cx, |view, cx| {
                if source.is_current() && source.matches(&view.mount_receipt()) { view.finish_rehost(cx); }
            });
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            workspace.update(cx, |view, cx| {
                if source.is_current() && source.matches(&view.mount_receipt()) { view.finish_rehost(cx); }
            });
            return;
        };
        let Some(root_window) = self.root_window else {
            workspace.update(cx, |view, cx| {
                if source.is_current() && source.matches(&view.mount_receipt()) { view.finish_rehost(cx); }
            });
            return;
        };
        let root = cx.entity().downgrade();
        let visibility = self.root_visibility.clone();
        let key = UtilityToolKey::parse("xml-toolkit").ok();
        let geometry = key.and_then(|key| {
            let mut store = self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            store.effective_native_geometry(key)
        });
        let root_native = self.native_window;
        if gesture.is_some_and(|gesture| !xml_rehost_source_current(gesture, &visibility, !popout))
            || (!popout && gesture.is_none())
        {
            workspace.update(cx, |view, cx| {
                view.feedback = Some("The XML Toolkit source no longer owns foreground.".into());
                view.finish_rehost(cx);
            });
            return;
        }
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            if let Some((origin, _)) = cold_gesture.as_ref() {
                let current = root.update(cx, |root, cx| workspace.read(cx).gesture_source_lease_current(root, cx)
                    && root.xml_gesture_source_current(origin, true, cx)).unwrap_or(false);
                if !current {
                    let _ = workspace.update(cx, |view, cx| {
                        if source.is_current() && source.matches(&view.mount_receipt()) { view.finish_rehost(cx); }
                    });
                    return;
                }
            }
            if popout {
                let shell_workspace = workspace.clone();
                let opened = cx.update(|app| {
                    let options = WindowOptions {
                        window_bounds: Some(WindowBounds::centered(
                            size(
                                px(xml_utility::DEFAULT_SIZE.width),
                                px(xml_utility::DEFAULT_SIZE.height),
                            ),
                            app,
                        )),
                        window_min_size: Some(size(
                            px(xml_utility::MIN_SIZE.width),
                            px(xml_utility::MIN_SIZE.height),
                        )),
                        titlebar: Some(TitlebarOptions {
                            title: Some("XML Toolkit".into()),
                            ..Default::default()
                        }),
                        show: false,
                        focus: false,
                        ..Default::default()
                    };
                    gpui_kit::open_window(options, app, move |window, app| {
                        let weak = shell_workspace.downgrade();
                        let local_id = window.window_handle().window_id();
                        window.on_window_should_close(app, move |_, app| {
                            weak.update(app, |view, cx| {
                                let tracked_source = view.root.upgrade().and_then(|root| {
                                    root.read(cx)
                                        .xml_popup
                                        .as_ref()
                                        .map(|popup| popup.window.window_id())
                                });
                                let source_in_transfer = utility_mount::transfer_source_is_owned(
                                    view.rehosting,
                                    tracked_source,
                                    local_id,
                                );
                                if source_in_transfer {
                                    return false;
                                }
                                if view.root.upgrade().is_some_and(|root| {
                                    root.read(cx).structured_pins.saved(Panel::XmlToolkitDialog)
                                }) && view.is_mounted_in(local_id, true)
                                {
                                    return false;
                                }
                                if !view.is_mounted_in(local_id, true) {
                                    return true;
                                }
                                if view.native_close_blocked() {
                                    return false;
                                }
                                let _ = view.root.update(cx, |root, cx| {
                                    root.drain_xml_native_geometry(cx, true)
                                });
                                view.shutdown(cx);
                                true
                            })
                            .unwrap_or(true)
                        });
                        app.new(|cx| {
                            let activation = cx.observe_window_activation(
                                window,
                                |shell: &mut XmlShell, window, cx| {
                                    if !window.is_window_active() {
                                        if shell
                                            .workspace
                                            .read(cx)
                                            .is_mounted_in(window.window_handle().window_id(), true)
                                        {
                                            shell
                                                .workspace
                                                .update(cx, |view, cx| view.retire_jump(cx));
                                        }
                                    } else {
                                        let root = shell.workspace.read(cx).root.clone();
                                        let id = window.window_handle().window_id();
                                        let _ = root.update(cx, |root, cx| {
                                            root.observe_structured_pin_activation(
                                                Panel::XmlToolkitDialog,
                                                id,
                                                cx,
                                            )
                                        });
                                    }
                                },
                            );
                            XmlShell {
                                workspace: shell_workspace,
                                _activation: activation,
                            }
                        })
                    })
                });
                let (window, _shell) = match opened {
                    Ok(opened) => opened,
                    Err(error) => {
                        let _ = workspace.update(cx, |view, cx| {
                            if source.is_current() && source.matches(&view.mount_receipt()) {
                                view.finish_rehost(cx);
                                if view.open { view.feedback = Some(format!("Could not open XML window: {error}")); }
                                cx.notify();
                            }
                        });
                        return;
                    }
                };
                let mounted =
                    update_kit_window_content(window, &workspace, cx, |view, window_ref, cx| {
                        let native = checked_native_window(window_ref)?
                            .ok_or("XML window has no checked native handle")?;
                        let receipt =
                            view.stage_rehost(&source, window, Some(native), window_ref, cx)?;
                        if gesture.is_some() {
                            view.focus_editor(window_ref, cx);
                        }
                        Ok::<_, String>((Some(native), receipt))
                    });
                let (native, mounted_receipt) = match mounted {
                    Ok(Ok(mounted)) => mounted,
                    failed => {
                        let message = failed
                            .ok()
                            .and_then(Result::err)
                            .unwrap_or_else(|| "Could not attach XML Toolkit window.".into());
                        let candidate_native = cx
                            .update(|app| {
                                window.update(app, |_, window, _| {
                                    checked_native_window(window).ok().flatten()
                                })
                            })
                            .ok()
                            .flatten();
                        let _ = workspace.update(cx, |view, cx| {
                            if source.is_current() && source.matches(&view.mount_receipt()) {
                                view.finish_rehost(cx);
                                if view.open { view.feedback = Some(message); }
                                cx.notify();
                            }
                        });
                        retire_failed_utility_candidate(
                            &root,
                            window,
                            candidate_native,
                            utility_mount::UtilityKind::Xml,
                            cx,
                        )
                        .await;
                        return;
                    }
                };
                if let Some(native) = native {
                    if mounted_receipt.is_current() && native_window_is_valid(native) {
                        if let Some(target) = checked_geometry_target(native) {
                            // Hidden GPUI creation can defer the requested client bounds.
                            let geometry = geometry.or_else(|| {
                                native_window_metrics(target, 1.0).ok().flatten().and_then(|metrics| {
                                    default_popup_geometry(metrics, (xml_utility::DEFAULT_SIZE.width, xml_utility::DEFAULT_SIZE.height))
                                })
                            });
                            if let Some(geometry) = geometry
                                && let Err(error) = restore_native_window_geometry(
                                target,
                                Some(geometry),
                                (480, 340),
                                1.0,
                            ) {
                                tracing::warn!(%error, "could not restore XML window geometry");
                            }
                        }
                    }
                }
                let installed = root
                    .update(cx, |root, cx| {
                        if root.xml_popup.is_some()
                            || !root
                                .xml_view
                                .as_ref()
                                .is_some_and(|view| view.entity_id() == workspace.entity_id())
                            || !mounted_receipt.is_current()
                            || root.restart_admission.is_fenced()
                            || (cold_gesture.is_some() && !workspace.read(cx).gesture_open_current(root, cx))
                        {
                            return false;
                        }
                        let root_weak = cx.entity().downgrade();
                        let receipt = mounted_receipt.clone();
                        let id = window.window_id();
                        let subscription = cx.on_window_closed(move |app, closed| {
                            if closed != id {
                                return;
                            }
                            let _ = root_weak.update(app, |root, cx| {
                                if root
                                    .xml_popup
                                    .as_ref()
                                    .is_some_and(|popup| popup.window.window_id() == id)
                                    && (receipt.is_current()
                                        || root
                                            .xml_view
                                            .as_ref()
                                            .is_some_and(|view| !view.read(cx).open))
                                {
                                    root.drain_xml_native_geometry(cx, true);
                                    root.xml_popup = None;
                                    let retiring = RetiringHashWindow {
                                        window,
                                        native_window: native,
                                    };
                                    root.xml_retiring.push(retiring);
                                    let retirement_owner = cx.entity().downgrade();
                                    cx.spawn(async move |_, cx| {
                                        if wait_for_hash_window_retirement(cx, native).await {
                                            let _ = retirement_owner.update(cx, |root, _| {
                                                root.xml_retiring
                                                    .retain(|item| item.window.window_id() != id)
                                            });
                                        }
                                    })
                                    .detach();
                                    root.retire_xml_workspace(cx);
                                    panel_stack::retire(
                                        &mut root.panel_stack,
                                        Panel::XmlToolkitDialog,
                                    );
                                    cx.notify();
                                }
                            });
                        });
                        root.xml_popup = Some(UtilityPopup {
                            window,
                            native,
                            _subscription: subscription,
                            geometry: None,
                            pending_reveal: None,
                        });
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                let cold_ready = |cx: &mut AsyncApp, target: NativeWindow| -> bool {
                    cold_gesture.as_ref().is_none_or(|(origin, _)| root.update(cx, |root, cx|
                        workspace.read(cx).gesture_source_lease_current(root, cx)
                            && root.xml_gesture_source_current(origin, true, cx)).unwrap_or(false)
                        && update_kit_window_content(window, &workspace, cx, |view, window, cx|
                            view.gesture_destination_unblocked(window, cx, target, false)).unwrap_or(false))
                };
                let adopted = native
                    .filter(|native| {
                        installed
                            && mounted_receipt.is_current()
                            && cold_ready(cx, *native)
                            && gesture.is_none_or(|gesture| {
                                xml_rehost_source_current(gesture, &visibility, false)
                            })
                            && set_native_window_visible(*native, true).is_ok()
                            && gesture.is_none_or(|gesture| {
                                xml_rehost_source_current(gesture, &visibility, false)
                                    && activate_native_window(*native).is_ok()
                                    && current_foreground_identity() == Some(native.identity)
                            })
                            && (cold_gesture.is_none() || (cold_ready(cx, *native)
                                && activate_native_window(*native).is_ok()
                                && current_foreground_identity() == Some(native.identity)))
                    })
                    .is_some_and(|native| {
                        update_kit_window_content(window, &workspace, cx, |view, window, cx| {
                            if checked_native_window(window).ok().flatten() != Some(native)
                                || !view.gesture_target_current(window, cx)
                                || (gesture.is_some()
                                    && (current_foreground_identity() != Some(native.identity)
                                        || !view.transfer_anchor_is_focused(window)))
                            {
                                return false;
                            }
                            if view.commit_rehost(&mounted_receipt, window, cx).is_err() { return false; }
                            view.accept_gesture_open(cx);
                            true
                        })
                        .unwrap_or(false)
                    });
                if adopted {
                    let _ = root.update(cx, |root, cx| {
                        #[cfg(windows)]
                        root.watch_utility_level(window, native, |root, id, native, app| {
                            root.xml_popup.as_ref().is_some_and(|popup|
                                popup.window.window_id() == id && popup.native == Some(native))
                                && root.xml_view.as_ref().is_some_and(|view| {
                                    let view = view.read(app);
                                    view.is_mounted_in(id, true) && view.mount_receipt().is_current()
                                })
                        }, cx);
                        root.floating_workspace.unmount(xml_utility::KEY);
                        if let (Some(native), Some(key)) = (native, key) {
                            match ShellGeometry::attach(
                                native,
                                key,
                                mounted_receipt.clone(),
                                root.hash_geometry_sequence.clone(),
                                root.hash_wake_signal.clone(),
                            ) {
                                Ok(binding) => {
                                    if let Some(popup) = root.xml_popup.as_mut() {
                                        popup.geometry = Some(binding);
                                    }
                                }
                                Err(error) => root.set_xml_size_error(
                                    Some(format!(
                                        "Could not observe XML Toolkit window geometry: {error}"
                                    )),
                                    cx,
                                ),
                            }
                        }
                        root.remember_xml_presentation(RememberedPresentation::Popout, cx);
                        workspace.update(cx, |view, cx| {
                            view.finish_rehost(cx);
                            cx.notify();
                        });
                    });
                    let _ =
                        update_kit_window_content(window, &workspace, cx, |view, window, cx| {
                            let cold_current = cold_gesture.as_ref().is_none_or(|(origin, receipt)| {
                                let contexts = window.context_stack();
                                window.is_window_active() && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && !context_stack_has_primary(&contexts, "PopupMenu")
                                    && !context_stack_has_primary(&contexts, "Dialog")
                                    && !context_stack_has_primary(&contexts, "AlertDialog")
                                    && native.is_some_and(|native| current_foreground_identity() == Some(native.identity))
                                    && root.update(cx, |root, cx| receipt.current(root, cx)
                                        && root.xml_gesture_source_current(origin, false, cx)).unwrap_or(false)
                            });
                            if mounted_receipt.is_current()
                                && view.is_mounted_in(window.window_handle().window_id(), true)
                                && (view.transfer_anchor_is_focused(window) || cold_gesture.is_some())
                                && cold_current
                            {
                                view.focus_editor(window, cx);
                            }
                        });
                } else {
                    let _ = root.update(cx, |root, _| {
                        if root
                            .xml_popup
                            .as_ref()
                            .is_some_and(|popup| popup.window.window_id() == window.window_id())
                        {
                            root.xml_popup = None;
                        }
                    });
                    let _ = workspace.update(cx, |view, cx| {
                        if view.rollback_rehost(&mounted_receipt) {
                            view.finish_rehost(cx);
                            view.feedback =
                                Some("Could not show or adopt the XML Toolkit window.".into());
                            cx.notify();
                        }
                    });
                    let _ = root.update(cx, |root, cx| {
                        root.sync_xml_workspace_mount(cx);
                        cx.notify();
                    });
                    retire_failed_utility_candidate(
                        &root,
                        window,
                        native,
                        utility_mount::UtilityKind::Xml,
                        cx,
                    )
                    .await;
                }
            } else {
                let source_popup = root
                    .update(cx, |root, _| {
                        root.xml_popup
                            .as_ref()
                            .map(|popup| (popup.window, popup.native))
                    })
                    .ok()
                    .flatten();
                let Some((popup, popup_native)) = source_popup.filter(|(popup, native)| {
                    gesture.is_some_and(|gesture| *native == Some(gesture.source))
                        && cx.update(|app| {
                            workspace.read(app).is_mounted_in(popup.window_id(), true)
                        })
                }) else {
                    let _ = workspace.update(cx, |view, cx| view.finish_rehost(cx));
                    return;
                };
                let _ = root.update(cx, |root, cx| root.drain_xml_native_geometry(cx, true));
                let mounted =
                    update_kit_window_content(root_window, &workspace, cx, |view, window, cx| {
                        view.stage_rehost(&source, root_window, root_native, window, cx)
                    });
                let mount = match mounted {
                    Ok(Ok(mount)) => mount,
                    failed => {
                        let message = failed.ok().and_then(Result::err).unwrap_or_else(|| {
                            "Could not attach XML Toolkit to the launcher.".into()
                        });
                        let _ = workspace.update(cx, |view, cx| {
                            view.finish_rehost(cx);
                            view.feedback = Some(message);
                            cx.notify();
                        });
                        let _ = root.update(cx, |root, cx| root.reattach_xml_geometry(cx));
                        return;
                    }
                };
                let staged = root
                    .update(cx, |root, cx| {
                        if !root
                            .xml_popup
                            .as_ref()
                            .is_some_and(|old| old.window.window_id() == popup.window_id())
                            || !mount.is_current()
                        {
                            return false;
                        }
                        let mounted = root.sync_xml_workspace_mount(cx).is_some();
                        cx.notify();
                        mounted
                    })
                    .unwrap_or(false);
                let dispatch = staged
                    .then(|| {
                        gesture.and_then(|gesture| {
                            visibility.request_xml_visible(gesture, mount.clone())
                        })
                    })
                    .flatten();
                let activated = if let Some((ack, accepted)) = dispatch {
                    ack.wait().await;
                    let revision = accepted.load(Ordering::Acquire);
                    revision != 0
                        && mount.is_current()
                        && root_native.is_some_and(|native| {
                            super::json_utility::native_host_current(
                                &visibility,
                                revision,
                                Some(native),
                                false,
                            ) && current_foreground_identity() == Some(native.identity)
                        })
                } else {
                    false
                };
                let adopted = activated
                    && update_kit_window_content(
                        root_window,
                        &workspace,
                        cx,
                        |view, window, cx| {
                            view.transfer_anchor_is_focused(window)
                                && view.commit_rehost(&mount, window, cx).is_ok()
                        },
                    )
                    .unwrap_or(false);
                if !adopted {
                    let _ = workspace.update(cx, |view, cx| {
                        if view.rollback_rehost(&mount) {
                            view.finish_rehost(cx);
                            view.feedback =
                                Some("Could not dock XML Toolkit in the launcher.".into());
                            cx.notify();
                        }
                    });
                    let _ = root.update(cx, |root, cx| {
                        root.sync_xml_workspace_mount(cx);
                        root.reattach_xml_geometry(cx);
                        cx.notify();
                    });
                    return;
                }
                let _ = root.update(cx, |root, cx| {
                    if root
                        .xml_popup
                        .as_ref()
                        .is_some_and(|old| old.window.window_id() == popup.window_id())
                    {
                        root.xml_popup = None;
                        #[cfg(windows)]
                        root.queue_window_level(cx);
                        root.xml_retiring.push(RetiringHashWindow {
                            window: popup,
                            native_window: popup_native,
                        });
                        root.remember_xml_presentation(RememberedPresentation::Docked, cx);
                        cx.notify();
                    }
                });
                let _ =
                    update_kit_window_content(root_window, &workspace, cx, |view, window, cx| {
                        view.finish_rehost(cx);
                        if mount.is_current()
                            && view.is_mounted_in(window.window_handle().window_id(), false)
                            && view.transfer_anchor_is_focused(window)
                            && root_native.is_some_and(|native| {
                                current_foreground_identity() == Some(native.identity)
                            })
                        {
                            view.focus_editor(window, cx);
                        }
                        cx.notify();
                    });
                let retired = remove_and_wait_for_hash_window(
                    cx,
                    RetiringHashWindow {
                        window: popup,
                        native_window: popup_native,
                    },
                )
                .await;
                if retired {
                    let _ = root.update(cx, |root, _| {
                        root.xml_retiring
                            .retain(|item| item.window.window_id() != popup.window_id())
                    });
                }
            }
        })
        .detach();
    }
}

fn xml_rehost_source_current(
    gesture: hash_dock::Gesture,
    visibility: &RootVisibility,
    native_source: bool,
) -> bool {
    gesture.foreground_authorized
        && current_foreground_identity() == Some(gesture.source.identity)
        && native_window_is_valid(gesture.source)
        && (native_source
            || super::json_utility::native_host_current(
                visibility,
                gesture.visibility_revision,
                Some(gesture.source),
                false,
            ))
}
