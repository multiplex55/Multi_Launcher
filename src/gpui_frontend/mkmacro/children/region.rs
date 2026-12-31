use super::*;
use multi_launcher::gui::mkmacro_dialog::visual_capture_workflow::RegionOverlayOperation;
use multi_launcher::mkmacro::{MkClickWithinRegionPayload, ScreenRect};

fn visual_preview_region(
    original: &multi_launcher::mkmacro::SearchRegion,
    values: &[String; 20],
) -> Result<multi_launcher::mkmacro::SearchRegion, &'static str> {
    action_draft::compose_visual_region(original, &values.each_ref().map(String::as_str))
}

fn preview_monitors(
    displayed: &[multi_launcher::mkmacro::MonitorDescriptor],
    current: &[multi_launcher::mkmacro::MonitorDescriptor],
    region: &multi_launcher::mkmacro::SearchRegion,
) -> Result<Option<multi_launcher::mkmacro::MonitorDescriptor>, &'static str> {
    use multi_launcher::mkmacro::SearchRegion;
    if displayed.is_empty() {
        return Err("No monitors are currently available.");
    }
    if displayed != current {
        return Err("Monitor information changed. Refresh Monitors before previewing.");
    }
    match region {
        SearchRegion::Desktop => Ok(None),
        SearchRegion::Monitor { index } => displayed
            .iter()
            .find(|monitor| monitor.index == *index)
            .cloned()
            .map(Some)
            .ok_or("Selected monitor is unavailable."),
        _ => Err("The region does not use a monitor list."),
    }
}

pub(super) fn monitor_selection_current(
    rendered_generation: &Rc<()>,
    current_generation: &Rc<()>,
    displayed: Option<&[multi_launcher::mkmacro::MonitorDescriptor]>,
    selected: &multi_launcher::mkmacro::MonitorDescriptor,
) -> bool {
    Rc::ptr_eq(rendered_generation, current_generation)
        && displayed.is_some_and(|list| list.iter().any(|monitor| monitor == selected))
}

// Preview overlays expire normally. Only an unfinished selection needs feedback.
fn selection_cancelled(selecting: bool, reference: bool) -> Option<String> {
    selecting.then(|| if reference {
        "Reference image capture cancelled".into()
    } else {
        "Visual capture cancelled".into()
    })
}

#[cfg(test)]
mod visual_preview_tests {
    use super::{monitor_selection_current, preview_monitors, visual_preview_region};
    use multi_launcher::mkmacro::{MkWindowMatcher, MonitorDescriptor, ScreenRect, SearchRegion};

    #[::core::prelude::v1::test]
    fn preview_expiry_is_silent_but_selection_cancellation_identifies_the_operation() {
        assert_eq!(super::selection_cancelled(false, false), None);
        assert_eq!(super::selection_cancelled(true, false).as_deref(), Some("Visual capture cancelled"));
        assert_eq!(super::selection_cancelled(true, true).as_deref(), Some("Reference image capture cancelled"));
    }

    #[::core::prelude::v1::test]
    fn monitor_preview_rejects_changed_descriptors_and_missing_indices() {
        let monitor = MonitorDescriptor {
            index: 0,
            bounds: ScreenRect::new(-100, 0, 100, 100),
            primary: false,
        };
        let displayed = vec![monitor.clone()];
        assert_eq!(
            preview_monitors(&displayed, &displayed, &SearchRegion::Desktop),
            Ok(None)
        );
        assert_eq!(
            preview_monitors(&displayed, &displayed, &SearchRegion::Monitor { index: 0 }),
            Ok(Some(monitor))
        );
        assert!(
            preview_monitors(&displayed, &displayed, &SearchRegion::Monitor { index: 1 }).is_err()
        );
        assert!(preview_monitors(&displayed, &[], &SearchRegion::Desktop).is_err());
        assert!(preview_monitors(&[], &[], &SearchRegion::Desktop).is_err());
    }

    #[::core::prelude::v1::test]
    fn monitor_selection_rejects_retired_generation_and_changed_descriptor() {
        let generation = std::rc::Rc::new(());
        let monitor = MonitorDescriptor {
            index: 0,
            bounds: ScreenRect::new(0, 0, 100, 100),
            primary: true,
        };
        let displayed = [monitor.clone()];
        assert!(monitor_selection_current(
            &generation,
            &generation,
            Some(&displayed),
            &monitor
        ));
        assert!(!monitor_selection_current(
            &generation,
            &std::rc::Rc::new(()),
            Some(&displayed),
            &monitor
        ));
        let changed = MonitorDescriptor {
            bounds: ScreenRect::new(0, 0, 200, 100),
            ..monitor.clone()
        };
        assert!(!monitor_selection_current(
            &generation,
            &generation,
            Some(&[changed]),
            &monitor
        ));
        assert!(!monitor_selection_current(
            &generation,
            &generation,
            None,
            &monitor
        ));
    }

    #[::core::prelude::v1::test]
    fn visual_preview_resolves_current_mode_and_matcher() {
        let mut values: [String; 20] = std::array::from_fn(|_| String::new());
        values[4] = "Desktop".into();
        assert_eq!(
            visual_preview_region(&SearchRegion::Desktop, &values),
            Ok(SearchRegion::Desktop)
        );
        values[4] = "Monitor".into();
        values[5] = "3".into();
        assert_eq!(
            visual_preview_region(&SearchRegion::Desktop, &values),
            Ok(SearchRegion::Monitor { index: 3 })
        );
        values[4] = "Window".into();
        values[7] = "Editor".into();
        let matcher = MkWindowMatcher {
            title: Some("Editor".into()),
            ..Default::default()
        };
        assert_eq!(
            visual_preview_region(&SearchRegion::Desktop, &values),
            Ok(SearchRegion::Window {
                matcher: matcher.clone()
            })
        );
        values[4] = "Client Area".into();
        assert_eq!(
            visual_preview_region(&SearchRegion::Desktop, &values),
            Ok(SearchRegion::ClientArea { matcher })
        );
        values[7].clear();
        assert!(visual_preview_region(&SearchRegion::Desktop, &values).is_err());
    }
}

pub(super) struct RegionPick {
    condition: Option<condition::VisualTarget>,
    reference: Option<(EditorDraftReceipt, u64, crate::gpui_restart::EffectPermit)>,
    token: Rc<()>,
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    host: AnyWindowHandle,
    native: NativeWindow,
    draft: gpui::EntityId,
    fields: [(Entity<InputState>, String); 4],
    visual_monitor: Option<(Entity<InputState>, String)>,
    visual_preview: Option<Vec<(Entity<InputState>, String)>>,
    monitor_generation: Option<Rc<()>>,
    operation: RegionOverlayOperation,
    selecting: bool,
}

impl RegionPick {
    fn current(&self, pane: &Pane, window: &mut Window, cx: &mut Context<Pane>) -> bool {
        self.mount.is_current()
            && self
                .monitor_generation
                .as_ref()
                .is_none_or(|generation| Rc::ptr_eq(generation, &pane.visual_monitor_generation))
            && self.mount.matches(&pane.mount)
            && self.receipt == pane.receipt
            && pane.in_host(window)
            && pane.host.window_id() == self.host.window_id()
            && pane.field_host == self.host.window_id()
            && pane.native_host == Some(self.native)
            && native_window_is_valid(self.native)
            && pane.picker_parent_interactive(cx)
            && pane.window_picker.is_none()
            && pane.position_picker.is_none()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && pane.manager.upgrade().is_some_and(|manager| {
                manager
                    .read(cx)
                    .action_editor
                    .as_ref()
                    .is_some_and(|editor| editor.entity_id() == cx.entity_id())
            })
            && if let Some(target) = &self.condition {
                (if self.reference.is_some() {
                    target.all_fields(pane, cx)
                } else {
                    target.picker_fields(pane, cx)
                }).is_some_and(|fields| {
                    fields.len() >= self.fields.len() && fields.iter().zip(&self.fields)
                        .all(|(field, (issued, _))| field == issued)
                })
            } else { pane.editor.as_ref().is_some_and(|editor| {
                editor.comment.entity_id() == self.draft
                    && (if let Some((basis, revision, _)) = &self.reference {
                        basis.matches(editor, &editor.fields, cx)
                            && editor.fields.iter().all(|field| !field.read(cx).has_active_composition())
                            && pane.root.upgrade().is_some_and(|root| {
                                let root = root.read(cx);
                                !root.restart_admission.is_fenced()
                                    && root.root_visibility.request_revision.load(Ordering::Acquire) == *revision
                            })
                    } else if let Some(fields) = &self.visual_preview {
                        matches!(
                            editor.payload,
                            action_draft::Payload::Screenshot(_)
                                | action_draft::Payload::VisualWait(_) | action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. } | action_draft::Payload::PixelFind(_)
                        ) && fields.iter().enumerate().all(|(index, (field, value))| {
                            editor.fields.get(index + 4) == Some(field)
                                && field.read(cx).value().as_str() == value
                                && !field.read(cx).has_active_composition()
                        })
                    } else {
                        matches!(editor.payload, action_draft::Payload::ClickWithinRegion(_))
                            || (matches!(
                                editor.payload,
                                action_draft::Payload::Screenshot(_)
                                    | action_draft::Payload::VisualWait(_) | action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. } | action_draft::Payload::PixelFind(_)
                            ) && if let Some((field, value)) = &self.visual_monitor {
                                editor.fields[4].read(cx).value().as_str() == "Monitor"
                                    && editor.fields.get(5) == Some(field)
                                    && field.read(cx).value().as_str() == value.as_str()
                            } else {
                                editor.fields[4].read(cx).value().as_str() == "Rectangle"
                            })
                    })
                    && self
                        .fields
                        .iter()
                        .enumerate()
                        .all(|(index, (field, value))| {
                            editor.fields.get(index) == Some(field)
                                && field.read(cx).value().as_str() == value.as_str()
                                && !field.read(cx).has_active_composition()
                        })
            }) }
    }
}

impl Pane {
    pub(super) fn refresh_visual_monitors(&mut self, cx: &mut Context<Self>) {
        self.visual_monitor_generation = Rc::new(());
        match multi_launcher::mkmacro::monitor_descriptors() {
            Ok(monitors) => {
                self.visual_monitors = Some(monitors);
                self.region_capture_error = None;
            }
            Err(_) => {
                self.visual_monitors = None;
                self.region_capture_error = Some("Monitor information is unavailable.".into());
            }
        }
        cx.notify();
    }

    pub(super) fn selecting_region(&self) -> bool {
        self.region_pick.as_ref().is_some_and(|pick| pick.selecting)
    }

    pub(in crate::gpui_frontend) fn region_owns_escape(&self, window: &Window, cx: &App) -> bool {
        self.selecting_region() && self.owns_focus(window, cx)
    }

    pub(super) fn region_escape(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.keystroke.key != "escape"
            || event.keystroke.modifiers != Modifiers::default()
            || !self.region_owns_escape(window, cx)
        {
            return false;
        }
        let Some(pick) = self
            .region_pick
            .as_ref()
            .filter(|pick| pick.current(self, window, cx))
        else {
            return false;
        };
        if !event.is_held {
            let token = pick.token.clone();
            self.region_capture_error = selection_cancelled(pick.selecting, pick.reference.is_some());
            self.clear_region(&token, cx);
        }
        true
    }

    pub(super) fn begin_region(
        &mut self,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_region_operation(select, false, window, cx);
    }

    pub(super) fn begin_region_operation(
        &mut self, select: bool, reference: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.interactive(cx)
            || !self.in_host(window)
            || !self.mount.is_current()
            || self.field_host != self.host.window_id()
            || !window.is_window_active()
            || self.position_picker.is_some()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return;
        }
        let Some(native) = checked_native_window(window)
            .ok()
            .flatten()
            .filter(|native| {
                self.native_host == Some(*native)
                    && current_foreground_identity() == Some(native.identity)
                    && native_window_is_valid(*native)
            })
        else {
            return;
        };
        if !self.manager.upgrade().is_some_and(|manager| {
            manager
                .read(cx)
                .action_editor
                .as_ref()
                .is_some_and(|editor| editor.entity_id() == cx.entity_id())
        }) {
            return;
        }
        if !select
            && self.visual_monitors.is_none()
            && self.editor.as_ref().is_some_and(|editor| {
                matches!(
                    editor.payload,
                    action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_) | action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. } | action_draft::Payload::PixelFind(_)
                ) && matches!(
                    editor.fields[4].read(cx).value().as_str(),
                    "Desktop" | "Monitor"
                )
            })
        {
            self.refresh_visual_monitors(cx);
        }
        let Some(editor) = self.editor.as_ref().filter(|editor| {
            matches!(editor.payload, action_draft::Payload::ClickWithinRegion(_))
                || (matches!(
                    editor.payload,
                    action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_) | action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. } | action_draft::Payload::PixelFind(_)
                ) && (editor.fields[4].read(cx).value().as_str() == "Rectangle" || !select
                    || (reference && matches!(editor.payload, action_draft::Payload::Image { .. }))))
        }) else {
            return;
        };
        let fields = std::array::from_fn(|index| {
            let field = editor.fields[index].clone();
            let value = field.read(cx).value().to_string();
            (field, value)
        });
        if fields
            .iter()
            .any(|(field, _)| field.read(cx).has_active_composition())
        {
            return;
        }
        self.region_capture_error = None;
        let visual_preview = if !select
            && matches!(
                editor.payload,
                action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_) | action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. } | action_draft::Payload::PixelFind(_)
            ) {
            Some(
                (4..10)
                    .map(|index| {
                        let field = editor.fields[index].clone();
                        let value = field.read(cx).value().to_string();
                        (field, value)
                    })
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };
        if visual_preview.as_ref().is_some_and(|fields| {
            fields
                .iter()
                .any(|(field, _)| field.read(cx).has_active_composition())
        }) {
            return;
        }
        let visual_monitor = if !reference && matches!(
            editor.payload,
            action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_) | action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. } | action_draft::Payload::PixelFind(_)
        ) && editor.fields[4].read(cx).value().as_str() == "Monitor"
        {
            let field = editor.fields[5].clone();
            let value = field.read(cx).value().to_string();
            Some((field, value))
        } else {
            None
        };
        let mut monitor_preview = None;
        let rect = if let Some(visual_fields) = &visual_preview {
            use multi_launcher::mkmacro::ScreenCaptureBackend;
            let original = match &editor.payload {
                action_draft::Payload::Screenshot(payload) => &payload.region,
                action_draft::Payload::VisualWait(payload) => &payload.region,
                action_draft::Payload::Image { payload, .. } => &payload.region,
                action_draft::Payload::PixelFind(payload) => &payload.region,
                action_draft::Payload::Ocr { action, .. } => {
                    let Some(region) = action_draft::ocr_region(action) else { return; };
                    region
                }
                _ => return,
            };
            let mut values = std::array::from_fn::<_, 20, _>(|index| {
                editor.fields[index].read(cx).value().to_string()
            });
            for (index, (_, value)) in visual_fields.iter().enumerate() {
                values[index + 4] = value.clone();
            }
            let region = match visual_preview_region(original, &values) {
                Ok(region) => region,
                Err(error) => {
                    self.region_error(error.into(), cx);
                    return;
                }
            };
            if matches!(
                region,
                multi_launcher::mkmacro::SearchRegion::Desktop
                    | multi_launcher::mkmacro::SearchRegion::Monitor { .. }
            ) {
                let Some(displayed) = self.visual_monitors.as_ref() else {
                    self.region_error("No monitors are currently available.".into(), cx);
                    return;
                };
                let current = match multi_launcher::mkmacro::monitor_descriptors() {
                    Ok(current) => current,
                    Err(_) => {
                        self.region_error("Monitor information is unavailable.".into(), cx);
                        return;
                    }
                };
                let selected = match preview_monitors(displayed, &current, &region) {
                    Ok(selected) => selected,
                    Err(error) => {
                        self.region_error(error.into(), cx);
                        return;
                    }
                };
                monitor_preview = Some((displayed.clone(), selected));
            }
            #[cfg(windows)]
            let resolved = multi_launcher::mkmacro::WindowsScreenCaptureBackend::system()
                .region_bounds(&region);
            #[cfg(not(windows))]
            let resolved: Result<ScreenRect, _> =
                Err("Screen preview is available only on Windows");
            match resolved {
                Ok(rect) => Some(rect),
                Err(_) => {
                    self.region_error("Unable to resolve the selected region.".into(), cx);
                    return;
                }
            }
        } else if let Some((_, index)) = &visual_monitor {
            let index = index.parse::<usize>().ok();
            match multi_launcher::mkmacro::monitor_descriptors() {
                Ok(monitors) => match monitors
                    .into_iter()
                    .find(|monitor| Some(monitor.index) == index)
                {
                    Some(monitor) => Some(monitor.bounds),
                    None => {
                        self.region_error("Selected monitor is unavailable.".into(), cx);
                        return;
                    }
                },
                Err(_) => {
                    self.region_error("Monitor information is unavailable.".into(), cx);
                    return;
                }
            }
        } else if select {
            None
        } else {
            match action_draft::compose_region_rect(std::array::from_fn(|index| {
                fields[index].1.as_str()
            })) {
                Ok(rect) => Some(rect),
                Err(error) => {
                    self.region_error(error.to_owned(), cx);
                    return;
                }
            }
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        if select && let Err(error) = root.read(cx).recording.admit_capture() {
            self.region_error(error, cx);
            return;
        }
        if root.read(cx).ocr_session.is_some() {
            self.region_error(crate::gpui_frontend::ocr_selection::WAIT.to_owned(), cx);
            return;
        }
        let draft = editor.comment.entity_id();
        let capture = if reference {
            if !matches!(editor.payload, action_draft::Payload::Image { .. }) { return; }
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else { return };
            Some((EditorDraftReceipt::capture(editor, &editor.fields, cx),
                root.root_visibility.request_revision.load(Ordering::Acquire), permit))
        } else { None };
        self.region_pick = None;
        let overlay = root
            .read(cx)
            .mkmacro_region_overlay
            .get_or_init(Default::default);
        let operation = if let Some((monitors, selected)) = monitor_preview {
            match selected {
                Some(monitor) => overlay.preview_monitor(monitor),
                None => overlay.preview_desktop(monitors),
            }
        } else if let Some(fields) = &visual_preview {
            match (fields[0].1.as_str(), rect) {
                ("Window", Some(rect)) => overlay.preview_window(rect, false),
                ("Client Area", Some(rect)) => overlay.preview_window(rect, true),
                (_, Some(rect)) => overlay.preview(rect),
                (_, None) => return,
            }
        } else {
            match rect {
                Some(rect) => overlay.preview(rect),
                None => match if reference { overlay.select_reference() } else { overlay.select() } {
                    Ok(operation) => operation,
                    Err(error) => {
                        self.region_error(error, cx);
                        return;
                    }
                },
            }
        };
        let token = Rc::new(());
        let pick = RegionPick {
            condition: None,
            reference: capture,
            token: token.clone(),
            mount: self.mount.clone(),
            receipt: self.receipt,
            host: self.host,
            native,
            draft,
            fields,
            visual_monitor,
            visual_preview,
            monitor_generation: if !select
                && self.editor.as_ref().is_some_and(|editor| {
                    matches!(
                        editor.payload,
                        action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_) | action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. } | action_draft::Payload::PixelFind(_)
                    ) && matches!(
                        editor.fields[4].read(cx).value().as_str(),
                        "Desktop" | "Monitor"
                    )
                }) {
                Some(self.visual_monitor_generation.clone())
            } else {
                None
            },
            operation,
            selecting: select,
        };
        if !pick.current(self, window, cx) {
            return;
        }
        self.launch_region_pick(pick, token, select, window, cx);
    }

    fn launch_region_pick(
        &mut self, pick: RegionPick, token: Rc<()>, select: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        let host = self.host;
        self.region_pick = Some(pick);
        if select {
            self.focus.focus(window, cx);
        }
        cx.notify();
        cx.spawn(async move |pane, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let Some(view) = pane.upgrade() else {
                    return;
                };
                match update_kit_window_content(host, &view, cx, |pane, window, cx| {
                    pane.poll_region(&token, window, cx)
                }) {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(_) => {
                        let _ = pane.update(cx, |pane, cx| pane.clear_region(&token, cx));
                        return;
                    }
                }
            }
        })
        .detach();
    }

    pub(super) fn begin_condition_region_picker(
        &mut self, target: condition::VisualTarget, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.begin_condition_region_operation(target, false, window, cx);
    }

    pub(super) fn begin_condition_image_capture(
        &mut self, target: condition::VisualTarget, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.begin_condition_region_operation(target, true, window, cx);
    }

    fn begin_condition_region_operation(
        &mut self, target: condition::VisualTarget, reference: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.interactive(cx) || !self.in_host(window) || !self.mount.is_current()
            || self.field_host != self.host.window_id() || !window.is_window_active()
            || self.position_picker.is_some() || window.has_active_dialog(cx)
            || window.has_active_prompt() || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        { return; }
        let Some(native) = checked_native_window(window).ok().flatten().filter(|native|
            self.native_host == Some(*native) && current_foreground_identity() == Some(native.identity)
                && native_window_is_valid(*native)) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        if let Err(error) = root.read(cx).recording.admit_capture() {
            self.region_error(error, cx); return;
        }
        if root.read(cx).ocr_session.is_some() {
            self.region_error(crate::gpui_frontend::ocr_selection::WAIT.into(), cx); return;
        }
        let target_fields = if reference {
            if target.image_field(self, cx).is_none() { return; }
            target.all_fields(self, cx)
        } else { target.picker_fields(self, cx) };
        let Some(fields) = target_fields.filter(|fields| fields.len() >= 4).map(|fields| {
            std::array::from_fn(|index| {
                let field = fields[index].clone();
                let value = field.read(cx).value().to_string();
                (field, value)
            })
        }) else { return; };
        let Some(editor) = self.editor.as_ref() else { return; };
        let overlay = root.read(cx).mkmacro_region_overlay.get_or_init(Default::default);
        let reference = if reference {
            if self.pending_image_import.is_some() || self.image_picker.is_some() { return; }
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else { return; };
            Some((EditorDraftReceipt::capture(editor, &editor.fields, cx),
                root.root_visibility.request_revision.load(Ordering::Acquire), permit))
        } else { None };
        let operation = match if reference.is_some() { overlay.select_reference() } else { overlay.select() } {
            Ok(operation) => operation,
            Err(error) => { self.region_error(error, cx); return; }
        };
        let token = Rc::new(());
        let pick = RegionPick {
            condition: Some(target), reference, token: token.clone(),
            mount: self.mount.clone(), receipt: self.receipt, host: self.host, native,
            draft: editor.comment.entity_id(), fields, visual_monitor: None,
            visual_preview: None, monitor_generation: None, operation, selecting: true,
        };
        if !pick.current(self, window, cx) { return; }
        self.region_capture_error = None;
        self.launch_region_pick(pick, token, true, window, cx);
    }

    fn clear_region(&mut self, token: &Rc<()>, cx: &mut Context<Self>) {
        if self
            .region_pick
            .as_ref()
            .is_some_and(|pick| Rc::ptr_eq(token, &pick.token))
        {
            self.region_pick = None;
            cx.notify();
        }
    }

    fn poll_region(&mut self, token: &Rc<()>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pick) = self
            .region_pick
            .as_ref()
            .filter(|pick| Rc::ptr_eq(token, &pick.token))
        else {
            return false;
        };
        if !pick.current(self, window, cx) {
            self.clear_region(token, cx);
            return false;
        }
        let Some(result) = pick.operation.poll_selection() else {
            return true;
        };
        let Some(pick) = self.region_pick.take() else {
            return false;
        };
        match result {
            Ok(Some(rect)) if pick.selecting => {
                self.region_capture_error = None;
                if let Some((basis, revision, permit)) = pick.reference {
                    self.capture_image_reference(rect, basis, revision, permit, pick.condition.clone(), cx);
                } else {
                    self.set_region(&pick, rect, window, cx);
                }
            }
            Ok(None) => {
                self.region_capture_error = selection_cancelled(pick.selecting, pick.reference.is_some());
            }
            Err(error) => self.region_error(error, cx),
            _ => {}
        }
        cx.notify();
        false
    }

    fn set_region(
        &mut self,
        pick: &RegionPick,
        rect: ScreenRect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let values = [
            rect.x.to_string(),
            rect.y.to_string(),
            rect.width.to_string(),
            rect.height.to_string(),
        ];
        for ((field, _), value) in pick.fields.iter().zip(values) {
            field.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    fn region_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.region_capture_error = Some(error);
        cx.notify();
    }

    pub(super) fn region_fields(
        &self,
        payload: &MkClickWithinRegionPayload,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(editor) = self.editor.as_ref() else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let values: [_; 6] = std::array::from_fn(|index| editor.fields[index].read(cx).value());
        let validation = editor
            .payload
            .compose(values.each_ref().map(|value| value.as_str()))
            .err();
        let field = |index: usize, label: &'static str| {
            let characters = values[index].as_str().chars().take(11).count();
            let width = 40. + 8. * characters.saturating_sub(3) as f32;
            div()
                .id(("mkmacro-region-field", index as u64))
                .flex()
                .items_center()
                .gap_1()
                .child(Label::new(label).id("label").text_sm())
                .child(
                    div().w(px(width)).child(
                        Input::new(&editor.fields[index])
                            .small()
                            .h(px(28.))
                            .text_size(px(13.))
                            .aria_label(label)
                            .disabled(!enabled),
                    ),
                )
        };
        div()
            .id("mkmacro-region-fields")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Label::new("Screen rectangle")
                    .id("mkmacro-region-title")
                    .text_sm(),
            )
            .child(
                div().flex().flex_wrap().gap_1().children(
                    ["X", "Y", "Width", "Height"]
                        .into_iter()
                        .enumerate()
                        .map(|(index, label)| field(index, label)),
                ),
            )
            .child(
                div().flex().gap_2().children(
                    [
                        ("mkmacro-select-region", "Select Region", true),
                        ("mkmacro-preview-region", "Preview Region", false),
                    ]
                    .map(|(id, label, select)| {
                        Button::new(id)
                            .label(label)
                            .small()
                            .h(px(28.))
                            .disabled(!enabled)
                            .tab_stop(enabled)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                pane.begin_region(select, window, cx)
                            }))
                    }),
                ),
            )
            .children(self.region_capture_error.as_deref().map(|error| {
                Label::new(error.to_owned())
                    .id("mkmacro-region-capture-error")
                    .text_sm()
                    .text_color(appearance::to_hsla(appearance::current(cx).palette.error))
            }))
            .children(validation.map(|error| {
                Label::new(error)
                    .id("mkmacro-region-validation")
                    .text_sm()
                    .text_color(appearance::to_hsla(appearance::current(cx).palette.error))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.mouse_button_choice(&payload.button, enabled, cx))
                    .child(
                        Label::new("Button")
                            .id("mkmacro-region-button-label")
                            .text_sm(),
                    ),
            )
            .child(field(4, "Click count"))
            .child(field(5, "Edge padding (px)"))
            .into_any_element()
    }
}
