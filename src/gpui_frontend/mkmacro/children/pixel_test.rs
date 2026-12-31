use super::*;
use multi_launcher::mkmacro::{MkAction, MkCoordinateTarget, MkPixelSearchPayload, MkPoint};

fn test_action(editor: &Editor, cx: &App) -> Result<MkAction, String> {
    if !matches!(editor.payload, action_draft::Payload::PixelFind(_) | action_draft::Payload::PixelCheck(_))
        || editor.fields.iter().any(|field| field.read(cx).has_active_composition())
    {
        return Err("The pixel action is no longer open.".into());
    }
    let values: Vec<_> = editor.fields.iter().take(editor.payload_field_count)
        .map(|field| field.read(cx).value()).collect();
    editor.payload.compose(values.iter().map(|value| value.as_str()).collect::<Vec<_>>())
        .map_err(str::to_owned)
}

fn evaluate(
    action: &MkAction,
    find: impl FnOnce(&MkPixelSearchPayload) -> Result<Option<MkPoint>, String>,
    check: impl FnOnce(&MkCoordinateTarget, &str, u8) -> Result<bool, String>,
) -> Result<String, String> {
    match action {
        MkAction::FindPixel(payload) => find(payload).map(|point| match point {
            Some(point) => format!("Pixel found at {}, {}", point.x, point.y),
            None => "Pixel not found".into(),
        }),
        MkAction::PixelCheck { target, color, tolerance } => check(target, color, *tolerance)
            .map(|matched| if matched { "Pixel matches" } else { "Pixel does not match" }.into()),
        _ => Err("The pixel action changed.".into()),
    }
}

#[cfg(windows)]
fn run_test(action: &MkAction, cancelled: &dyn Fn() -> bool) -> Result<String, String> {
    use multi_launcher::mkmacro::{
        AlphaPolicy, PixelScanOrder, ScreenBackend, ScreenCaptureBackend, WindowsScreenBackend,
        WindowsScreenCaptureBackend, find_pixel, parse_rgb,
    };
    evaluate(action, |payload| {
        let rgb = parse_rgb(&payload.color).map_err(|error| error.to_string())?;
        let frame = WindowsScreenCaptureBackend::bounded().capture(&payload.region, cancelled)
            .map_err(|error| error.to_string())?;
        find_pixel(&frame, image::Rgba([rgb[0], rgb[1], rgb[2], 255]), payload.tolerance,
            AlphaPolicy::Ignore, PixelScanOrder::TopLeftRows, cancelled)
            .map(|point| point.map(|(x, y)| MkPoint { x, y })).map_err(|error| error.to_string())
    }, |target, color, tolerance| {
        if cancelled() { return Err("Pixel test cancelled.".into()); }
        WindowsScreenBackend::system_bounded().pixel_matches(target, color, tolerance, &Default::default())
            .map_err(|error| error.to_string())
    })
}

#[cfg(not(windows))]
fn run_test(_: &MkAction, _: &dyn Fn() -> bool) -> Result<String, String> {
    Err("Pixel testing is available only on Windows.".into())
}

impl Pane {
    pub(super) fn pixel_test_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount.clone();
        let draft = self.editor.as_ref().map(|editor| editor.comment.entity_id());
        Button::new("mkmacro-test-pixel").label("Test Pixel").small()
            .disabled(!self.interactive(cx) || self.editor.as_ref().is_none_or(|editor| test_action(editor, cx).is_err()))
            .on_click(cx.listener(move |pane, _, window, cx| {
                if mount.is_current() && mount.matches(&pane.mount)
                    && pane.editor.as_ref().map(|editor| editor.comment.entity_id()) == draft
                {
                    pane.start_pixel_test(window, cx);
                }
            })).into_any_element()
    }

    fn start_pixel_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx) || !self.in_host(window) { return; }
        let Some(editor) = self.editor.as_ref() else { return; };
        let action = match test_action(editor, cx) {
            Ok(action) => action,
            Err(error) => { self.region_capture_error = Some(error); cx.notify(); return; }
        };
        let basis = EditorDraftReceipt::capture(editor, &editor.fields, cx);
        let Some(manager) = self.manager.upgrade() else { return; };
        let Some(macro_id) = manager.read(cx).selected else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        if root.ocr_session.is_some() {
            self.region_capture_error = Some(crate::gpui_frontend::ocr_selection::WAIT.into());
            cx.notify();
            return;
        }
        let Some(permit) = root.restart_admission.admit() else { return; };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(std::sync::atomic::Ordering::Acquire);
        let mount = self.mount.clone();
        let native = self.native_host;
        let popout = self.popout;
        let host = self.host;
        let token = Arc::new(());
        self.image_picker = Some(token.clone());
        self.region_capture_error = None;
        let worker_mount = mount.clone();
        let worker_admission = admission.clone();
        let task = cx.background_executor().spawn(async move {
            let cancelled = || !worker_mount.is_current() || worker_admission.is_fenced();
            if cancelled() { return None; }
            Some(run_test(&action, &cancelled))
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host, &view, cx, |pane, window, cx| {
                if !pane.image_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) { return; }
                pane.image_picker = None;
                if !mount.is_current() || !mount.matches(&pane.mount) || !pane.in_host(window)
                    || pane.native_host != native || admission.is_fenced()
                    || !json_utility::native_host_current(&visibility, revision, native, popout)
                    || !pane.interactive(cx)
                    || pane.root.upgrade().is_none_or(|root| root.read(cx).ocr_session.is_some())
                    || !pane.manager.upgrade().is_some_and(|manager| manager.read(cx).selected == Some(macro_id))
                    || !pane.editor.as_ref().is_some_and(|editor| basis.matches(editor, &editor.fields, cx)
                        && editor.fields.iter().all(|field| !field.read(cx).has_active_composition()))
                { cx.notify(); return; }
                if let Some(result) = result {
                    pane.region_capture_error = Some(result.unwrap_or_else(|error| error));
                }
                cx.notify();
            });
            let _ = view.update(cx, |pane, cx| {
                if pane.image_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) {
                    pane.image_picker = None;
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use action_draft::Kind;

    #[::core::prelude::v1::test]
    fn dispatches_to_read_only_fakes_without_runtime_outputs() {
        let find = Kind::PixelFind.default_action();
        assert_eq!(evaluate(&find, |_| Ok(Some(MkPoint { x: -3, y: 5 })), |_, _, _| panic!()),
            Ok("Pixel found at -3, 5".into()));
        assert_eq!(evaluate(&find, |_| Ok(None), |_, _, _| panic!()), Ok("Pixel not found".into()));
        let check = Kind::PixelCheck.default_action();
        assert_eq!(evaluate(&check, |_| panic!(), |_, _, _| Ok(false)), Ok("Pixel does not match".into()));
        assert_eq!(evaluate(&check, |_| panic!(), |_, _, _| Err("unavailable".into())), Err("unavailable".into()));
    }
}
