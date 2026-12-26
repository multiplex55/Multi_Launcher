use super::*;

impl RootWindow {
    pub(in crate::gpui_frontend) fn open_markdown_diagram(
        &mut self,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced()
            || !origin.current(cx)
            || !origin.authorizes_open(window)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let gesture = hash_dock::Gesture {
            source: origin.native,
            foreground_authorized: true,
            visibility_revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let existing = self
            .diagram_studio
            .clone()
            .filter(|view| view.read(cx).open);
        let result = if let Some(view) = existing {
            let host = view.read(cx).host;
            if host == origin.host {
                let result = view.update(cx, |studio, cx| {
                    studio.request_markdown_copy(origin.clone(), window, cx)
                });
                if result.is_ok() && !view.read(cx).popout {
                    self.raise_diagram_studio_workspace(window, cx);
                }
                result
            } else if !view.read(cx).popout {
                self.reveal_attached_markdown_diagram(view, origin.clone(), gesture, cx)
            } else {
                host.update(cx, |_, target, app| {
                    let studio = view.read(app);
                    if studio.busy() || studio.pending() {
                        return Err(
                            "Diagram Studio is busy. Finish its current operation first.".into(),
                        );
                    }
                    let native = studio.native.ok_or("Diagram Studio host is unavailable.")?;
                    if checked_native_window(target).ok().flatten() != Some(native)
                        || target.has_active_dialog(app)
                    {
                        return Err("Diagram Studio host is unavailable.".into());
                    }
                    activate_native_window(native)?;
                    if current_foreground_identity() != Some(native.identity)
                        || !origin.current(app)
                    {
                        return Err("Diagram Studio could not receive the Mermaid block.".into());
                    }
                    view.update(app, |studio, cx| {
                        studio.request_markdown_copy(origin.clone(), target, cx)?;
                        studio.focus_host(target, cx);
                        Ok(())
                    })
                })
                .unwrap_or_else(|_| Err("Diagram Studio host is unavailable.".into()))
            }
        } else {
            let root = cx.weak_entity();
            let admission = self.restart_admission.clone();
            let recent_index_path = self.app_data_root.path().join("diagram-recents.json");
            let view =
                cx.new(|cx| DiagramStudio::new(root, admission, Some(origin.native), recent_index_path, window, cx));
            let result = view.update(cx, |studio, cx| {
                studio.request_markdown_copy(origin.clone(), window, cx)
            });
            if result.is_ok() {
                self.diagram_studio = Some(view.clone());
                if origin.popout {
                    let mount = view.update(cx, |studio, cx| {
                        studio.opening_origin = Some(origin.clone());
                        studio.rehosting = true;
                        cx.notify();
                        studio.mount.clone()
                    });
                    self.start_diagram_studio_rehost(true, Some(gesture), mount, cx);
                } else {
                    self.raise_diagram_studio_workspace(window, cx);
                }
            }
            result
        };
        if let Err(error) = result {
            origin.report(error, cx);
        }
        cx.notify();
    }

    fn reveal_attached_markdown_diagram(
        &mut self,
        view: Entity<DiagramStudio>,
        origin: Origin,
        gesture: hash_dock::Gesture,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let studio = view.read(cx);
        if studio.busy() || studio.pending() || self.root_window != Some(studio.host) {
            return Err("Diagram Studio is busy. Finish its current operation first.".into());
        }
        let Some(permit) = self.restart_admission.admit() else {
            return Err("Diagram Studio is unavailable.".into());
        };
        let host = studio.host;
        let mount = studio.mount.clone();
        let visibility = self.root_visibility.clone();
        let Some((ack, revision)) = visibility.request_utility_visible(
            utility_mount::UtilityKind::DiagramStudio,
            gesture,
            mount.clone(),
        ) else {
            return Err("Could not reveal the attached Diagram Studio.".into());
        };
        view.update(cx, |studio, cx| {
            studio.rehosting = true;
            cx.notify();
        });
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            ack.wait().await;
            let revision = revision.load(Ordering::Acquire);
            let outcome = host.update(cx, |_, window, app| {
                let origin_current = origin.current(app);
                view.update(app, |studio, cx| {
                    if !studio.mount.matches(&mount) || !studio.rehosting {
                        return Err("The Diagram Studio host changed.".into());
                    }
                    studio.rehosting = false;
                    let authorized = revision != 0 && origin_current && window.is_window_active()
                        && studio.native.is_some_and(|native| {
                            super::super::json_utility::native_host_current(&visibility, revision, Some(native), false)
                                && current_foreground_identity() == Some(native.identity)
                        });
                    let result = if authorized {
                        studio.request_markdown_copy(origin.clone(), window, cx)
                    } else {
                        Err("Could not reveal the attached Diagram Studio for this Mermaid block.".into())
                    };
                    cx.notify();
                    result
                })
            }).unwrap_or_else(|_| Err("Diagram Studio host is unavailable.".into()));
            if let Err(error) = outcome {
                let _ = view.update(cx, |studio, cx| {
                    if studio.host == host && studio.mount.matches(&mount) && studio.rehosting {
                        studio.rehosting = false;
                        cx.notify();
                    }
                });
                cx.update(|app| origin.report(error, app));
            }
        }).detach();
        Ok(())
    }
}
