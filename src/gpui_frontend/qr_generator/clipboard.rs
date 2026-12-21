use super::*;
use multi_launcher::clipboard_modify::clipboard::{ArboardClipboardBackend, ClipboardBackend};

#[derive(Clone, Copy)]
pub(super) enum Action {
    Paste,
    CopyText,
    CopyQr,
}

enum Payload {
    Paste,
    Text(String),
    Image(Arc<image::RgbaImage>),
}

enum Outcome {
    Pasted(String),
    CopiedText,
    CopiedQr,
    Failed,
    Stale,
}

trait Clipboard {
    fn read(&self) -> Result<String, ()>;
    fn text(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ()>;
    fn image(&self, image: &image::RgbaImage, current: &dyn Fn() -> bool) -> Result<bool, ()>;
}

struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn read(&self) -> Result<String, ()> {
        ArboardClipboardBackend.read_text().map_err(|_| ())
    }

    fn text(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ()> {
        external_launch::copy_if_current(&ArboardClipboardBackend, text, current).map_err(|_| ())
            .map(|()| current())
    }

    fn image(&self, image: &image::RgbaImage, current: &dyn Fn() -> bool) -> Result<bool, ()> {
        let mut clipboard = arboard::Clipboard::new().map_err(|_| ())?;
        let writer = clipboard.set();
        if !current() {
            return Ok(false);
        }
        writer.image(arboard::ImageData {
            width: image.width() as usize,
            height: image.height() as usize,
            bytes: std::borrow::Cow::Borrowed(image.as_raw()),
        }).map_err(|_| ())?;
        Ok(true)
    }
}

fn execute(payload: Payload, backend: &impl Clipboard, current: &dyn Fn() -> bool) -> Outcome {
    if !current() {
        return Outcome::Stale;
    }
    let result = match payload {
        Payload::Paste => backend.read().map(Outcome::Pasted),
        Payload::Text(text) => backend.text(&text, current).map(|written| {
            if written { Outcome::CopiedText } else { Outcome::Stale }
        }),
        Payload::Image(image) => backend.image(&image, current).map(|written| {
            if written { Outcome::CopiedQr } else { Outcome::Stale }
        }),
    };
    if !current() {
        return Outcome::Stale;
    }
    result.unwrap_or(Outcome::Failed)
}

impl QrGeneratorView {
    fn clipboard_host_current(&self, mount: MountIdentity, window: &mut Window, cx: &mut App) -> bool {
        if window.has_active_dialog(cx) || window.has_active_prompt() {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        let root = root.read(cx);
        self.is_current(mount)
            && root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
            && root.floating_workspace.focused_window() == Some(FLOATING_KEY)
            && self.owns_focus(window, cx)
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            && !root.restart_admission.is_fenced()
            && window.is_window_active()
            && root.root_window.is_some_and(|handle| handle.window_id() == window.window_handle().window_id())
            && root.native_window.is_some_and(|native| {
                checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity)
            })
    }

    pub(super) fn start_clipboard(
        &mut self, mount: MountIdentity, action: Action, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.clipboard_operation.is_some() || !self.clipboard_host_current(mount, window, cx) {
            return;
        }
        let source = self.editor.read(cx).value().to_string();
        let payload = match action {
            Action::Paste => Payload::Paste,
            Action::CopyText => {
                if source.is_empty() { return; }
                Payload::Text(source.clone())
            }
            Action::CopyQr => {
                let Some(raster) = self.preview.current_for(self.current_key())
                    .filter(|preview| preview.source == source)
                    .and_then(|preview| preview.raster()) else { return; };
                Payload::Image(raster)
            }
        };
        let Some(root_entity) = self.root.upgrade() else { return; };
        let root = root_entity.read(cx);
        let Some(permit) = root.restart_admission.admit() else { return; };
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let native = root.native_window;
        let admission = root.restart_admission.clone();
        let authority = Arc::new(AtomicBool::new(true));
        let blur = authority.clone();
        self.clipboard_focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release);
        }));
        let activation = authority.clone();
        self.clipboard_activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                activation.store(false, Ordering::Release);
            }
        }));
        let workspace = authority.clone();
        let workspace_window = window.window_handle();
        self.clipboard_workspace_guard = Some(cx.observe(&root_entity, move |_, root, cx| {
            let root = root.read(cx);
            if root.floating_workspace.focused_window() != Some(FLOATING_KEY)
                || !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
                || root.restart_admission.is_fenced()
            {
                workspace.store(false, Ordering::Release);
            }
            if workspace_window.update(cx, |_, window, cx| {
                if window.has_active_dialog(cx) || window.has_active_prompt() {
                    workspace.store(false, Ordering::Release);
                }
            }).is_err() {
                workspace.store(false, Ordering::Release);
            }
        }));
        self.clipboard_operation = Some(authority.clone());
        self.feedback = None;
        let worker_authority = authority.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let current = || worker_authority.load(Ordering::Acquire)
                && !admission.is_fenced()
                && json_utility::native_host_current(&visibility, revision, native, false)
                && native.is_some_and(|native| current_foreground_identity() == Some(native.identity));
            execute(payload, &SystemClipboard, &current)
        });
        let host = window.window_handle();
        let view = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            if let Some(view) = view.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if !view.clipboard_operation.as_ref().is_some_and(|live| Arc::ptr_eq(live, &authority)) {
                        return;
                    }
                    let current = authority.load(Ordering::Acquire)
                        && view.clipboard_host_current(mount, window, cx)
                        && view.editor.read(cx).value().as_str() == source;
                    view.clipboard_operation = None;
                    view.clipboard_focus_guard = None;
                    view.clipboard_activation_guard = None;
                    view.clipboard_workspace_guard = None;
                    if current {
                        match result {
                            Outcome::Pasted(text) => {
                                view.editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
                                view.changed(cx);
                                view.feedback = Some(QrFeedback::Pasted);
                            }
                            Outcome::CopiedText => view.feedback = Some(QrFeedback::CopiedText),
                            Outcome::CopiedQr => view.feedback = Some(QrFeedback::CopiedQr),
                            Outcome::Failed => view.feedback = Some(QrFeedback::ClipboardFailed),
                            Outcome::Stale => {}
                        }
                    }
                    cx.notify();
                });
            }
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        text: RefCell<Option<String>>,
        image: RefCell<Option<image::RgbaImage>>,
        fail: bool,
        revoke_on_acquire: Option<Arc<AtomicBool>>,
    }

    impl Clipboard for Fake {
        fn read(&self) -> Result<String, ()> {
            if self.fail { Err(()) } else { Ok(" pasted ".into()) }
        }

        fn text(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ()> {
            if self.fail { return Err(()); }
            if let Some(authority) = &self.revoke_on_acquire {
                authority.store(false, Ordering::Release);
            }
            if !current() { return Ok(false); }
            *self.text.borrow_mut() = Some(text.to_owned());
            Ok(true)
        }

        fn image(&self, image: &image::RgbaImage, current: &dyn Fn() -> bool) -> Result<bool, ()> {
            if self.fail { return Err(()); }
            if let Some(authority) = &self.revoke_on_acquire {
                authority.store(false, Ordering::Release);
            }
            if !current() { return Ok(false); }
            *self.image.borrow_mut() = Some(image.clone());
            Ok(true)
        }
    }

    #[::core::prelude::v1::test]
    fn clipboard_uses_exact_payload_and_rejects_stale_effects() {
        let backend = Fake::default();
        assert!(matches!(execute(Payload::Paste, &backend, &|| true), Outcome::Pasted(text) if text == " pasted "));
        assert!(matches!(execute(Payload::Text(" exact\n".into()), &backend, &|| true), Outcome::CopiedText));
        assert_eq!(backend.text.borrow().as_deref(), Some(" exact\n"));
        let raster = image::RgbaImage::from_pixel(2, 3, image::Rgba([1, 2, 3, 255]));
        assert!(matches!(execute(Payload::Image(Arc::new(raster.clone())), &backend, &|| true), Outcome::CopiedQr));
        assert_eq!(*backend.image.borrow(), Some(raster));
        assert!(matches!(execute(Payload::Text("stale".into()), &backend, &|| false), Outcome::Stale));
        assert_eq!(backend.text.borrow().as_deref(), Some(" exact\n"));
        let failing = Fake { fail: true, ..Fake::default() };
        assert!(matches!(execute(Payload::Paste, &failing, &|| true), Outcome::Failed));
    }

    #[::core::prelude::v1::test]
    fn clipboard_rechecks_authority_after_writer_acquisition() {
        let authority = Arc::new(AtomicBool::new(true));
        let backend = Fake { revoke_on_acquire: Some(authority.clone()), ..Fake::default() };
        let current = || authority.load(Ordering::Acquire);
        assert!(matches!(execute(Payload::Text("old".into()), &backend, &current), Outcome::Stale));
        assert!(backend.text.borrow().is_none());
        authority.store(true, Ordering::Release);
        let raster = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]));
        assert!(matches!(execute(Payload::Image(Arc::new(raster)), &backend, &current), Outcome::Stale));
        assert!(backend.image.borrow().is_none());
    }
}
