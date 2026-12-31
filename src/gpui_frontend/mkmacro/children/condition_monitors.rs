use super::*;
use multi_launcher::mkmacro::{MonitorDescriptor, SearchRegion};
use std::{sync::atomic::Ordering, time::Duration};

fn inventory_current(
    generation: &Rc<()>,
    current_generation: &Rc<()>,
    displayed: Option<&[MonitorDescriptor]>,
    current: &[MonitorDescriptor],
) -> bool {
    Rc::ptr_eq(generation, current_generation)
        && displayed.is_some_and(|displayed| !displayed.is_empty() && displayed == current)
}

impl Pane {
    pub(super) fn condition_monitor_controls(
        &self, target: VisualTarget, enabled: bool, cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut form = div().id(("condition-monitors", target.node_id())).flex().flex_col().gap_1();
        let Some(monitors) = &self.visual_monitors else {
            return form.child(Label::new("Monitor information is unavailable. Refresh Monitors.")
                .id("condition-monitor-unavailable")).into_any_element();
        };
        if monitors.is_empty() {
            return form.child(Label::new("No monitors are currently available.")
                .id("condition-monitor-empty")).into_any_element();
        }
        let Some((_, fields)) = target.leaf(self, cx) else { return form.into_any_element(); };
        let Some(field) = fields.get(5) else { return form.into_any_element(); };
        let expected = field.read(cx).value().to_string();
        let field_id = field.entity_id();
        let selected = expected.trim().parse::<usize>().ok();
        if !monitors.iter().any(|monitor| Some(monitor.index) == selected) {
            form = form.child(Label::new(format!("Monitor {expected} is unavailable."))
                .id("condition-monitor-missing"));
        }
        for monitor in monitors {
            let monitor = monitor.clone();
            let generation = self.visual_monitor_generation.clone();
            let target = target.clone();
            let expected = expected.clone();
            form = form.child(Button::new(("condition-monitor-option", monitor.index as u64))
                .label(monitor.label()).small().selected(selected == Some(monitor.index)).disabled(!enabled)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if !pane.interactive(cx) || target.leaf(pane, cx).is_none() { return; }
                    let Ok(current) = multi_launcher::mkmacro::monitor_descriptors() else { return; };
                    if !inventory_current(&generation, &pane.visual_monitor_generation,
                        pane.visual_monitors.as_deref(), &current)
                        || !super::super::region::monitor_selection_current(&generation,
                            &pane.visual_monitor_generation, pane.visual_monitors.as_deref(), &monitor)
                    {
                        pane.region_capture_error = Some("Monitor information changed. Refresh Monitors.".into());
                        cx.notify();
                        return;
                    }
                    pane.edit_condition(&target.route, Edit::VisualField {
                        index: 5, field: field_id, expected: expected.clone(), value: monitor.index.to_string(),
                    }, window, cx);
                })));
        }
        form.into_any_element()
    }

    pub(super) fn condition_monitor_preview_control(
        &self, target: VisualTarget, enabled: bool, cx: &mut Context<Self>,
    ) -> AnyElement {
        let click = target.clone();
        let identify = target.clone();
        let refresh = target.clone();
        let available = self.visual_monitors.as_ref().is_some_and(|monitors| !monitors.is_empty());
        div().id(("condition-monitor-preview-controls", target.node_id())).flex().gap_1()
            .child(Button::new(("condition-monitor-preview", target.node_id())).label("Preview Region").small()
                .disabled(!enabled || !available)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.preview_condition_monitors(click.clone(), false, window, cx);
                })))
            .child(Button::new(("condition-monitor-identify", target.node_id())).label("Identify Monitors").small()
                .disabled(!enabled || !available)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.preview_condition_monitors(identify.clone(), true, window, cx);
                })))
            .child(Button::new(("condition-monitor-refresh-preview", target.node_id())).label("Refresh Monitors").small()
                .disabled(!enabled)
                .on_click(cx.listener(move |pane, _, _, cx| {
                    if pane.interactive(cx) && refresh.leaf(pane, cx).is_some() {
                        pane.refresh_visual_monitors(cx);
                    }
                })))
            .into_any_element()
    }

    fn preview_condition_monitors(&mut self, target: VisualTarget, identify_all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx) || !self.in_host(window) { return; }
        let Some(region) = target.test_region(self, cx) else { return; };
        let Some(displayed) = self.visual_monitors.as_ref() else { return; };
        let current = multi_launcher::mkmacro::monitor_descriptors();
        let valid = current.as_ref().is_ok_and(|current| inventory_current(
            &self.visual_monitor_generation, &self.visual_monitor_generation, Some(displayed), current));
        if !valid {
            self.region_capture_error = Some("Monitor information changed. Refresh Monitors.".into());
            cx.notify();
            return;
        }
        let selected = match region {
            SearchRegion::Desktop | SearchRegion::Monitor { .. } if identify_all => None,
            SearchRegion::Desktop => None,
            SearchRegion::Monitor { index } => {
                let Some(monitor) = displayed.iter().find(|monitor| monitor.index == index) else {
                    self.region_capture_error = Some("Selected monitor is unavailable.".into());
                    cx.notify();
                    return;
                };
                Some(monitor.clone())
            }
            _ => return,
        };
        let monitors = displayed.clone();
        let generation = self.visual_monitor_generation.clone();
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        if root.ocr_session.is_some() || root.mkmacro_region_overlay.get().is_some_and(|overlay| overlay.has_pending_selector()) {
            self.region_capture_error = Some(crate::gpui_frontend::ocr_selection::WAIT.into());
            cx.notify();
            return;
        }
        let Some(permit) = root.restart_admission.admit() else { return; };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let mount = self.mount.clone();
        let native = self.native_host;
        let popout = self.popout;
        let overlay = root.mkmacro_region_overlay.get_or_init(Default::default);
        let operation = match selected {
            Some(monitor) => overlay.preview_monitor(monitor),
            None => overlay.preview_desktop(monitors),
        };
        let token = Arc::new(());
        self.image_picker = Some(token.clone());
        self.region_capture_error = None;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            loop {
                let Some(view) = weak.upgrade() else { break; };
                let current = view.update(cx, |pane, cx| {
                    mount.is_current() && mount.matches(&pane.mount) && pane.native_host == native
                        && !admission.is_fenced()
                        && json_utility::native_host_current(&visibility, revision, native, popout)
                        && Rc::ptr_eq(&generation, &pane.visual_monitor_generation)
                        && pane.image_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token))
                        && target.test_region(pane, cx).is_some()
                });
                if !current || operation.poll_selection().is_some() { break; }
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }
            if let Some(view) = weak.upgrade() {
                let _ = view.update(cx, |pane, cx| {
                    if pane.image_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) {
                        pane.image_picker = None;
                        cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::mkmacro::ScreenRect;

    #[::core::prelude::v1::test]
    fn changed_monitor_inventory_or_generation_cannot_authorize_selection() {
        let generation = Rc::new(());
        let monitor = MonitorDescriptor { index: 1, bounds: ScreenRect::new(-100, 0, 100, 100), primary: false };
        let displayed = [monitor.clone()];
        assert!(inventory_current(&generation, &generation, Some(&displayed), &displayed));
        assert!(!inventory_current(&generation, &Rc::new(()), Some(&displayed), &displayed));
        let changed = [MonitorDescriptor { bounds: ScreenRect::new(-200, 0, 200, 100), ..monitor }];
        assert!(!inventory_current(&generation, &generation, Some(&displayed), &changed));
        assert!(!inventory_current(&generation, &generation, None, &displayed));
        assert!(!inventory_current(&generation, &generation, Some(&[]), &[]));
    }
}
