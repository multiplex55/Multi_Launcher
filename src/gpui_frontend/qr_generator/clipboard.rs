use super::*;
use multi_launcher::clipboard_modify::clipboard::{ArboardClipboardBackend, ClipboardBackend};

#[derive(Clone, Copy)]
pub(super) enum Action {
    Paste,
    CopyText,
    CopyQr,
    CopySelection,
    CutSelection,
    PasteSelection,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectionAction {
    Copy,
    Cut,
    Paste,
}

struct Selection {
    editor: EntityId,
    target: gpui_kit::base::input::PasteTarget,
    action: SelectionAction,
}

impl Selection {
    fn current(&self, input: &Entity<TextareaState>, window: &Window, cx: &App) -> bool {
        let editor = input.read(cx);
        input.entity_id() == self.editor
            && editor.focus_handle(cx).is_focused(window)
            && !editor.has_active_composition()
            && editor.paste_target() == self.target
            && (self.action == SelectionAction::Copy || editor.is_editable())
    }

    fn finish_cut(
        &self, input: &Entity<TextareaState>, written: bool, window: &mut Window, cx: &mut App,
    ) -> bool {
        self.action == SelectionAction::Cut && written && self.current(input, window, cx)
            && input.update(cx, |editor, cx| editor.delete_selection_if_current(&self.target, window, cx))
    }

    fn finish_paste(
        &self, input: &Entity<TextareaState>, text: String, window: &mut Window, cx: &mut App,
    ) -> bool {
        if self.action != SelectionAction::Paste || text.is_empty() || !self.current(input, window, cx) {
            return false;
        }
        input.update(cx, |editor, cx| editor.paste_plain_text(text, window, cx));
        true
    }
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
    pub(super) fn interaction_host_current(&self, mount: MountIdentity, window: &mut Window, cx: &mut App) -> bool {
        if window.has_active_dialog(cx) || window.has_active_prompt() {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        let root = root.read(cx);
        self.host_tracked(root, mount)
            && self.owns_focus(window, cx)
            && (self.popout || root.external_owner_is_current(window.focused(cx).as_ref(), window, cx))
            && !root.restart_admission.is_fenced()
            && window.is_window_active()
            && self.host == window.window_handle().window_id()
            && self.native.is_some_and(|native| {
                checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&root.root_visibility,
                        root.root_visibility.request_revision.load(Ordering::Acquire), Some(native), self.popout)
            })
    }

    pub(super) fn start_clipboard(
        &mut self, mount: MountIdentity, action: Action, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.clipboard_operation.is_some() || !self.interaction_host_current(mount, window, cx) {
            return;
        }
        let editor = self.editor.read(cx);
        let source = editor.value().to_string();
        let selection_action = match action {
            Action::CopySelection => Some(SelectionAction::Copy),
            Action::CutSelection => Some(SelectionAction::Cut),
            Action::PasteSelection => Some(SelectionAction::Paste),
            _ => None,
        };
        let selection = if let Some(selection_action) = selection_action {
            if !editor.focus_handle(cx).is_focused(window) || editor.has_active_composition()
                || (selection_action != SelectionAction::Copy && !editor.is_editable())
            { return; }
            Some(Selection {
                editor: self.editor.entity_id(),
                target: editor.paste_target(),
                action: selection_action,
            })
        } else { None };
        let payload = match action {
            Action::Paste | Action::PasteSelection => Payload::Paste,
            Action::CopySelection | Action::CutSelection => {
                let Some(text) = editor.copyable_selected_text() else { return; };
                Payload::Text(text)
            }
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
        let native = self.native;
        let popout = self.popout;
        let admission = root.restart_admission.clone();
        let authority = Arc::new(AtomicBool::new(true));
        let blur = authority.clone();
        let focus = if selection.is_some() { editor.focus_handle(cx) } else { self.focus.clone() };
        self.clipboard_focus_guard = Some(cx.on_focus_out(&focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release);
        }));
        if let Some(selection) = &selection {
            let target = selection.target.clone();
            let editor = selection.editor;
            let authority = authority.clone();
            self.clipboard_editor_guard = Some(cx.observe(&self.editor, move |view, input, cx| {
                let state = input.read(cx);
                if view.editor.entity_id() != editor || state.paste_target() != target
                    || state.has_active_composition()
                { authority.store(false, Ordering::Release); }
            }));
        }
        let activation = authority.clone();
        self.clipboard_activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                activation.store(false, Ordering::Release);
            }
        }));
        let workspace = authority.clone();
        let workspace_window = window.window_handle();
        self.clipboard_workspace_guard = Some(cx.observe(&root_entity, move |view, root, cx| {
            let root = root.read(cx);
            if !view.host_tracked(root, mount)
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
                && json_utility::native_host_current(&visibility, revision, native, popout)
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
                        && view.interaction_host_current(mount, window, cx)
                        && view.editor.read(cx).value().as_str() == source
                        && selection.as_ref().is_none_or(|selection| selection.current(&view.editor, window, cx));
                    view.clipboard_operation = None;
                    view.clipboard_focus_guard = None;
                    view.clipboard_editor_guard = None;
                    view.clipboard_activation_guard = None;
                    view.clipboard_workspace_guard = None;
                    if current {
                        match result {
                            Outcome::Pasted(text) => {
                                if let Some(selection) = selection.as_ref() {
                                    if selection.finish_paste(&view.editor, text, window, cx) {
                                        view.feedback = Some(QrFeedback::Pasted);
                                    }
                                } else {
                                    view.editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
                                    view.changed(cx);
                                    view.feedback = Some(QrFeedback::Pasted);
                                }
                            }
                            Outcome::CopiedText => {
                                if let Some(selection) = selection.as_ref().filter(|selection| selection.action == SelectionAction::Cut) {
                                    if selection.finish_cut(&view.editor, true, window, cx) {
                                        view.feedback = Some(QrFeedback::CopiedText);
                                    }
                                } else {
                                    view.feedback = Some(QrFeedback::CopiedText);
                                }
                            }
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

    #[::core::prelude::v1::test]
    fn selection_cut_requires_a_successful_write_and_the_unchanged_focused_target() {
        struct Fixture(Entity<TextareaState>);
        impl Render for Fixture {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                Textarea::new(&self.0)
            }
        }
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| appearance::apply_saved_theme(
            &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
        ));
        let handle = app.open_window(size(px(320.), px(180.)), |window, cx| {
            Fixture(cx.new(|cx| TextareaState::new(window, cx).default_value("é🦀text".to_owned())))
        });
        handle.update(&mut app, |view, window, cx| {
            let input = &view.0;
            input.read(cx).focus_handle(cx).focus(window, cx);
            input.update(cx, |editor, cx| editor.set_selected_range(0..2, cx));
            let selection = Selection {
                editor: input.entity_id(), target: input.read(cx).paste_target(), action: SelectionAction::Cut,
            };
            let text = input.read(cx).copyable_selected_text().unwrap();
            assert_eq!(text, "é");
            let failure = execute(Payload::Text(text.clone()), &Fake { fail: true, ..Fake::default() }, &|| true);
            assert!(!selection.finish_cut(input, matches!(failure, Outcome::CopiedText), window, cx));
            assert_eq!(input.read(cx).value().as_str(), "é🦀text");
            input.update(cx, |editor, cx| editor.set_selected_range(2..6, cx));
            assert!(!selection.finish_cut(input, true, window, cx));
            assert_eq!(input.read(cx).value().as_str(), "é🦀text");
            let selection = Selection {
                editor: input.entity_id(), target: input.read(cx).paste_target(), action: SelectionAction::Cut,
            };
            let text = input.read(cx).copyable_selected_text().unwrap();
            assert_eq!(text, "🦀");
            let success = execute(Payload::Text(text), &Fake::default(), &|| true);
            assert!(selection.finish_cut(input, matches!(success, Outcome::CopiedText), window, cx));
            assert_eq!(input.read(cx).value().as_str(), "étext");
        }).unwrap();
    }

    #[::core::prelude::v1::test]
    fn selection_paste_requires_the_current_focused_target() {
        struct Fixture(Entity<TextareaState>);
        impl Render for Fixture {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                Textarea::new(&self.0)
            }
        }
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| appearance::apply_saved_theme(
            &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
        ));
        let handle = app.open_window(size(px(320.), px(180.)), |window, cx| {
            Fixture(cx.new(|cx| TextareaState::new(window, cx).default_value("é🦀text".to_owned())))
        });
        handle.update(&mut app, |view, window, cx| {
            let input = &view.0;
            input.read(cx).focus_handle(cx).focus(window, cx);
            input.update(cx, |editor, cx| editor.set_selected_range(2..6, cx));
            let selection = Selection {
                editor: input.entity_id(), target: input.read(cx).paste_target(), action: SelectionAction::Paste,
            };
            let failure = execute(Payload::Paste, &Fake { fail: true, ..Fake::default() }, &|| true);
            assert!(matches!(failure, Outcome::Failed));
            assert_eq!(input.read(cx).value().as_str(), "é🦀text");

            let Outcome::Pasted(text) = execute(Payload::Paste, &Fake::default(), &|| true) else {
                panic!("expected a successful fake clipboard read");
            };
            input.update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
            assert!(!selection.finish_paste(input, text, window, cx));
            assert_eq!(input.read(cx).value().as_str(), "é🦀text");

            input.update(cx, |editor, cx| editor.set_selected_range(2..6, cx));
            let selection = Selection {
                editor: input.entity_id(), target: input.read(cx).paste_target(), action: SelectionAction::Paste,
            };
            let Outcome::Pasted(text) = execute(Payload::Paste, &Fake::default(), &|| true) else {
                panic!("expected a successful fake clipboard read");
            };
            assert!(selection.finish_paste(input, text, window, cx));
            assert_eq!(input.read(cx).value().as_str(), "é pasted text");

            input.update(cx, |editor, cx| editor.set_selected_range(2..2, cx));
            let selection = Selection {
                editor: input.entity_id(), target: input.read(cx).paste_target(), action: SelectionAction::Paste,
            };
            assert!(selection.finish_paste(input, "insert".to_owned(), window, cx));
            assert_eq!(input.read(cx).value().as_str(), "éinsert pasted text");
        }).unwrap();
    }
}
