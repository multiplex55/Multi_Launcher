//! Presentation state and checked native geometry for the Designer host.
use super::*;
use multi_launcher::settings::{NativeWindowGeometry, PreferredWindowSize, RadialDesignerMode, RadialDesignerPreferences, SavedWindowPosition, Settings};
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_millis(600);
const MAX_AUTOMATIC_ATTEMPTS: u8 = 3;

pub(super) struct WorkArea {
    pub preferences: RadialDesignerPreferences,
    path: String,
    dirty: Option<Instant>,
    failed_attempts: u8,
    restoring_until: Option<Instant>,
    pub error: Option<String>,
    pub pan_drag: Option<(f32, f32, f32, f32)>,
}

fn valid_scale(scale: f32) -> bool {
    scale.is_finite() && (RadialDesignerPreferences::MIN_WINDOW_SCALE_FACTOR
        ..=RadialDesignerPreferences::MAX_WINDOW_SCALE_FACTOR).contains(&scale)
}

fn suppress_capture(until: Option<Instant>, now: Instant) -> bool {
    until.is_some_and(|until| now < until)
}

fn layout_switch_allowed(owners: &[bool]) -> bool {
    !owners.iter().any(|owned| *owned)
}

pub(super) fn gallery_visible(prefs: &RadialDesignerPreferences) -> bool {
    prefs.inspector_visible && prefs.active_mode == RadialDesignerMode::Design
        && prefs.expanded_sections.get("Resources").copied().unwrap_or(true)
}

/// The persisted size is client points and the position is the outer origin.
/// The native restore API accepts outer dimensions in points at the given scale.
fn outer_geometry(prefs: &RadialDesignerPreferences, scale: f32, chrome: (i32, i32)) -> Option<NativeWindowGeometry> {
    let (x, y) = prefs.window_position?;
    let saved_scale = prefs.window_scale_factor.filter(|s| valid_scale(*s))?;
    if !valid_scale(scale) || !x.is_finite() || !y.is_finite() { return None; }
    NativeWindowGeometry::new(
        SavedWindowPosition { x: x * saved_scale / scale, y: y * saved_scale / scale },
        PreferredWindowSize {
            width: prefs.window_size.0 + chrome.0.max(0) as f32 / scale,
            height: prefs.window_size.1 + chrome.1.max(0) as f32 / scale,
        }, scale,
    ).ok()
}

fn captured_geometry(metrics: NativeWindowMetrics) -> Option<((f32, f32), (f32, f32), f32)> {
    let scale = metrics.scale_factor;
    if !valid_scale(scale) || !metrics.outer.is_valid() || metrics.client_width <= 0
        || metrics.client_height <= 0 || metrics.client_width > metrics.outer.width()
        || metrics.client_height > metrics.outer.height() { return None; }
    let size = (metrics.client_width as f32 / scale, metrics.client_height as f32 / scale);
    if !(520.0..=2400.0).contains(&size.0) || !(380.0..=1800.0).contains(&size.1) { return None; }
    Some((size, (metrics.outer.left as f32 / scale, metrics.outer.top as f32 / scale), scale))
}

fn metrics(window: &Window) -> Result<Option<NativeWindowMetrics>, String> {
    let Some(native) = checked_native_window(window)? else { return Ok(None); };
    let Some(target) = checked_geometry_target(native) else { return Ok(None); };
    native_window_metrics(target, 1.0)
}

impl WorkArea {
    pub(super) fn load(path: String) -> Self {
        let (preferences, error) = match Settings::load(&path) {
            Ok(settings) => (settings.radial_designer.migrate_layout(), None),
            Err(error) => (RadialDesignerPreferences::default(), Some(format!("Could not load Designer layout: {error}"))),
        };
        Self { preferences, path, dirty: None, failed_attempts: 0, restoring_until: None, error, pan_drag: None }
    }

    pub(super) fn restore(&mut self, window: &Window) {
        self.restoring_until = Some(Instant::now() + SETTLE);
        let result = (|| -> Result<(), String> {
            let Some(native) = checked_native_window(window)? else { return Ok(()); };
            let Some(target) = checked_geometry_target(native) else { return Ok(()); };
            let Some(mut current) = native_window_metrics(target, 1.0)? else { return Ok(()); };
            // The first placement discovers the destination DPI. Recompute
            // frame thickness there before applying the saved client size.
            for _ in 0..2 {
                let chrome = (current.outer.width() - current.client_width, current.outer.height() - current.client_height);
                let Some(geometry) = outer_geometry(&self.preferences, current.scale_factor, chrome) else { return Ok(()); };
                let Some(placed) = restore_native_window_geometry(target, Some(geometry), (520, 380), 1.0)? else { return Ok(()); };
                if placed.scale_factor == current.scale_factor && placed.outer.width() - placed.client_width == chrome.0
                    && placed.outer.height() - placed.client_height == chrome.1 { break; }
                current = placed;
            }
            Ok(())
        })();
        if let Err(error) = result { self.error = Some(format!("Could not restore Designer geometry: {error}")); }
    }

    pub(super) fn capture(&mut self, window: &Window) {
        if suppress_capture(self.restoring_until, Instant::now()) { return; }
        self.restoring_until = None;
        match metrics(window) {
            Ok(Some(metrics)) => if let Some((size, position, scale)) = captured_geometry(metrics) {
                if self.preferences.window_size != size || self.preferences.window_position != Some(position)
                    || self.preferences.window_scale_factor != Some(scale) {
                    self.preferences.window_size = size;
                    self.preferences.window_position = Some(position);
                    self.preferences.window_scale_factor = Some(scale);
                    self.changed();
                }
            },
            Ok(None) => (),
            Err(error) => self.error = Some(format!("Could not read Designer geometry: {error}")),
        }
    }

    pub(super) fn changed(&mut self) {
        self.dirty = Some(Instant::now());
        self.failed_attempts = 0;
    }

    pub(super) fn reset_layout(&mut self) {
        let defaults = RadialDesignerPreferences::default();
        let prefs = &mut self.preferences;
        prefs.tree_width = defaults.tree_width;
        prefs.inspector_width = defaults.inspector_width;
        prefs.tree_visible = defaults.tree_visible;
        prefs.inspector_visible = defaults.inspector_visible;
        prefs.active_mode = RadialDesignerMode::Design;
        prefs.zoom = 1.0;
        prefs.pan = (0.0, 0.0);
        prefs.expanded_sections.clear();
        self.pan_drag = None;
        self.changed();
    }

    pub(super) fn fit(&mut self) {
        self.preferences.zoom = 1.0;
        self.preferences.pan = (0.0, 0.0);
        self.pan_drag = None;
        self.changed();
    }

    pub(super) fn section_open(&self, name: &str) -> bool {
        self.preferences.expanded_sections.get(name).copied().unwrap_or(true)
    }

    pub(super) fn flush_if_due(&mut self) -> Option<String> {
        if self.failed_attempts < MAX_AUTOMATIC_ATTEMPTS && self.dirty.is_some_and(|time| time.elapsed() >= SETTLE) { self.flush() }
        else { self.error.take() }
    }

    pub(super) fn flush(&mut self) -> Option<String> {
        if self.dirty.is_none() { return self.error.take(); }
        let preferences = self.preferences.clone().normalized();
        match Settings::update(&self.path, |settings| {
            settings.radial_designer = preferences;
            Ok(())
        }) {
            Ok(_) => {
                self.dirty = None;
                self.failed_attempts = 0;
                self.error.take()
            }
            Err(error) => {
                // Keep the latest preferences for the next debounced attempt
                // and for one final attempt when the host closes.
                self.dirty = Some(Instant::now());
                self.failed_attempts = self.failed_attempts.saturating_add(1);
                Some(format!("Could not save Designer layout: {error}"))
            }
        }
    }
}

impl Designer {
    pub(super) fn layout_switch_allowed(&self) -> bool {
        layout_switch_allowed(&[
            self.retired, self.prompt_close, self.delete_target.is_some(), self.session.conflict.is_some(),
            self.session.pending_request.is_some(), self.session.pending_native_preview.is_some(),
            self.action_picker.is_some(), self.style_picker.is_some(), self.style_field.is_some(),
            self.item_input.is_some(), self.bulk_field.is_some(), self.bulk_picker_token.is_some(),
            self.package_blocks_bulk(), self.native_preview_active(), self.admission.is_fenced(),
        ])
    }

    pub(super) fn work_area_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = &self.work_area.preferences;
        let locked = !self.layout_switch_allowed();
        let mut controls = div().flex().gap_2()
            .child(Button::new("designer-tree-toggle").label(if prefs.tree_visible { "Hide tree" } else { "Show tree" })
                .disabled(locked)
                .on_click(cx.listener(|view, _, _, cx| {
                    if !view.layout_switch_allowed() { return; }
                    view.work_area.preferences.tree_visible ^= true; view.work_area.changed(); cx.notify();
                })))
            .child(Button::new("designer-inspector-toggle").label(if prefs.inspector_visible { "Hide inspector" } else { "Show inspector" })
                .disabled(locked)
                .on_click(cx.listener(|view, _, _, cx| {
                    if !view.layout_switch_allowed() { return; }
                    view.work_area.preferences.inspector_visible ^= true; view.work_area.changed(); view.suspend_hidden_gallery(); cx.notify();
                })));
        for (index, mode) in [RadialDesignerMode::Design, RadialDesignerMode::PreviewTest].into_iter().enumerate() {
            let label = match mode { RadialDesignerMode::Design => "Design", RadialDesignerMode::PreviewTest => "Preview test" };
            controls = controls.child(Button::new(("designer-mode", index)).label(label)
                .disabled(locked || prefs.active_mode == mode)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !view.layout_switch_allowed() { return; }
                    view.work_area.preferences.active_mode = mode; view.work_area.changed(); view.suspend_hidden_gallery(); cx.notify();
                })));
        }
        if prefs.tree_visible {
            for (index, delta) in [-20.0, 20.0].into_iter().enumerate() {
                controls = controls.child(Button::new(("designer-tree-width", index))
                    .label(if delta < 0.0 { "Narrow tree" } else { "Widen tree" })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let prefs = &mut view.work_area.preferences;
                        prefs.tree_width = (prefs.tree_width + delta).clamp(120.0, 420.0);
                        view.work_area.changed(); cx.notify();
                    })));
            }
        }
        if prefs.inspector_visible {
            for (index, delta) in [-20.0, 20.0].into_iter().enumerate() {
                controls = controls.child(Button::new(("designer-inspector-width", index))
                    .label(if delta < 0.0 { "Narrow inspector" } else { "Widen inspector" })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let prefs = &mut view.work_area.preferences;
                        prefs.inspector_width = (prefs.inspector_width + delta).clamp(220.0, 560.0);
                        view.work_area.changed(); cx.notify();
                    })));
            }
        }
        controls.child(Button::new("designer-reset-layout").label("Reset layout")
            .disabled(locked).on_click(cx.listener(|view, _, _, cx| {
                if view.layout_switch_allowed() { view.work_area.reset_layout(); view.suspend_hidden_gallery(); cx.notify(); }
            })))
    }

    pub(super) fn section_toggle(&self, name: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.work_area.section_open(name);
        Button::new(format!("designer-section-{name}")).label(format!("{} {name}", if open { "−" } else { "+" }))
            .disabled(!self.layout_switch_allowed())
            .on_click(cx.listener(move |view, _, _, cx| {
                if !view.layout_switch_allowed() { return; }
                view.work_area.preferences.expanded_sections.insert(name.to_owned(), !open);
                view.work_area.changed(); view.suspend_hidden_gallery(); cx.notify();
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn layout_switches_respect_active_owners_and_gallery_visibility() {
        assert!(layout_switch_allowed(&[false, false]));
        assert!(!layout_switch_allowed(&[false, true]));
        let mut prefs = RadialDesignerPreferences::default();
        assert!(!gallery_visible(&prefs));
        prefs.inspector_visible = true;
        assert!(gallery_visible(&prefs));
        prefs.expanded_sections.insert("Resources".into(), false);
        assert!(!gallery_visible(&prefs));
        prefs.expanded_sections.insert("Resources".into(), true);
        prefs.active_mode = RadialDesignerMode::PreviewTest;
        assert!(!gallery_visible(&prefs));
    }

    #[::core::prelude::v1::test]
    fn failed_save_remains_dirty_and_retries_are_bounded_until_final_flush() {
        let directory = tempfile::tempdir().unwrap();
        let mut area = WorkArea::load(directory.path().to_str().unwrap().to_owned());
        area.error = None;
        area.changed();
        for attempt in 1..=MAX_AUTOMATIC_ATTEMPTS {
            area.dirty = Some(Instant::now() - SETTLE);
            assert!(area.flush_if_due().is_some());
            assert!(area.dirty.is_some());
            assert_eq!(area.failed_attempts, attempt);
        }
        area.dirty = Some(Instant::now() - SETTLE);
        assert!(area.flush_if_due().is_none());
        area.path = directory.path().join("settings.json").to_str().unwrap().to_owned();
        assert!(area.flush().is_none());
        assert!(area.dirty.is_none());
        assert_eq!(area.failed_attempts, 0);
    }

    #[::core::prelude::v1::test]
    fn outer_conversion_preserves_signed_physical_origin_and_client_size() {
        let prefs = RadialDesignerPreferences { window_position: Some((-800.0, -40.0)),
            window_scale_factor: Some(1.5), window_size: (900.0, 650.0), ..Default::default() };
        let outer = outer_geometry(&prefs, 2.0, (16, 60)).unwrap();
        assert_eq!(outer.position.x, -600.0);
        assert_eq!(outer.position.y, -30.0);
        assert_eq!(outer.size.width, 908.0);
        assert_eq!(outer.size.height, 680.0);
    }

    #[::core::prelude::v1::test]
    fn legacy_and_invalid_scale_do_not_restore_position() {
        let mut prefs = RadialDesignerPreferences { window_position: Some((-10.0, 20.0)), ..Default::default() };
        assert!(outer_geometry(&prefs, 1.0, (0, 0)).is_none());
        prefs.window_scale_factor = Some(f32::NAN);
        assert!(outer_geometry(&prefs, 1.0, (0, 0)).is_none());
    }

    #[::core::prelude::v1::test]
    fn capture_uses_client_size_and_signed_outer_origin_at_window_scale() {
        let metrics = NativeWindowMetrics {
            outer: NativeWindowRect { left: -1500, top: -60, right: -100, bottom: 990 },
            client_width: 1380, client_height: 990, scale_factor: 1.5,
        };
        assert_eq!(captured_geometry(metrics), Some(((920.0, 660.0), (-1000.0, -40.0), 1.5)));
        assert!(captured_geometry(NativeWindowMetrics { client_width: 0, ..metrics }).is_none());
        assert!(captured_geometry(NativeWindowMetrics { scale_factor: f32::NAN, ..metrics }).is_none());
    }

    #[::core::prelude::v1::test]
    fn restore_suppression_expires() {
        let now = Instant::now();
        assert!(suppress_capture(Some(now + SETTLE), now));
        assert!(!suppress_capture(Some(now), now));
        assert!(!suppress_capture(None, now));
    }

    #[::core::prelude::v1::test]
    fn layout_save_preserves_other_settings_and_reset_preserves_geometry() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let path = path.to_str().unwrap();
        Settings::update(path, |settings| { settings.debug_logging = true; Ok(()) }).unwrap();
        let mut area = WorkArea::load(path.to_owned());
        area.preferences.window_position = Some((-100.0, 30.0));
        area.preferences.window_scale_factor = Some(1.5);
        area.preferences.zoom = 3.0;
        area.preferences.pan = (20.0, -40.0);
        area.reset_layout();
        assert_eq!(area.preferences.window_position, Some((-100.0, 30.0)));
        assert_eq!(area.preferences.window_scale_factor, Some(1.5));
        assert_eq!(area.preferences.zoom, 1.0);
        assert_eq!(area.preferences.pan, (0.0, 0.0));
        assert!(area.flush().is_none());
        let saved = Settings::load(path).unwrap();
        assert!(saved.debug_logging);
        assert_eq!(saved.radial_designer, area.preferences);
    }

    #[::core::prelude::v1::test]
    fn signed_work_area_clamps_oversized_windows() {
        let area = NativeWindowRect { left: -1920, top: -200, right: 0, bottom: 880 };
        let desired = NativeWindowRect { left: -2300, top: -400, right: 300, bottom: 1500 };
        assert_eq!(multi_launcher::utility_geometry_binding::clamp_outer_rect_to_work_area(desired, area, (520, 380)), Some(area));
    }
}
