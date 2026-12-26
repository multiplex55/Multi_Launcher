//! Exact document ownership for the shared Export / Print preview.
use super::*;
use crate::gpui_frontend::markdown_studio::Studio;

#[derive(Clone)]
pub(in crate::gpui_frontend) enum PrintParent {
    Note(WeakEntity<NoteEditor>),
    Studio(WeakEntity<Studio>),
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum PrintAssets {
    Note(PathBuf),
    Studio(Option<PathBuf>),
}

pub(in crate::gpui_frontend) struct PrintDraft {
    pub source: SharedString,
    pub path: Option<PathBuf>,
    pub assets: PrintAssets,
}

pub(in crate::gpui_frontend) struct PrintParentContext<'a> {
    pub root: &'a WeakEntity<RootWindow>,
    pub mount: &'a utility_mount::MountReceipt,
    pub revision: &'a Arc<AtomicU64>,
    pub admission: &'a Arc<RestartAdmission>,
    pub popout: bool,
    pub ready: bool,
}

pub(in crate::gpui_frontend) trait PrintParentRead {
    fn print_host(&self) -> Option<&PreviewHost>;
    fn print_context(&self) -> PrintParentContext<'_>;
    fn print_draft(&self, app: &App) -> Option<PrintDraft>;
}

impl PrintParentContext<'_> {
    pub(super) fn current(&self) -> bool {
        self.ready && self.mount.is_current() && !self.admission.is_fenced()
    }
}

macro_rules! update_parent {
    ($owner:expr, $app:expr, |$parent:ident, $cx:ident| $body:expr) => {
        match $owner {
            PrintParent::Note(view) => view.update($app, |$parent, $cx| $body),
            PrintParent::Studio(view) => view.update($app, |$parent, $cx| $body),
        }
    };
}

impl PrintParent {
    pub(super) fn with_host_mut<R>(&self, app: &mut App, f: impl FnOnce(&mut PreviewHost) -> R) -> Option<R> {
        update_parent!(self, app, |parent, _cx| parent.print_slot().as_mut().map(f)).ok().flatten()
    }

    pub(super) fn id(&self) -> Option<gpui::EntityId> {
        match self {
            Self::Note(view) => Some(view.upgrade()?.entity_id()),
            Self::Studio(view) => Some(view.upgrade()?.entity_id()),
        }
    }

    pub(super) fn read<R>(
        &self,
        app: &App,
        read: impl FnOnce(&dyn PrintParentRead) -> R,
    ) -> Option<R> {
        Some(match self {
            Self::Note(view) => read(view.upgrade()?.read(app)),
            Self::Studio(view) => read(view.upgrade()?.read(app)),
        })
    }

    pub(super) fn close_registered_preview(&self, app: &mut App) {
        let _ = update_parent!(self, app, |view, cx| view.close_print_preview(cx));
    }
    pub(super) fn watch_native_close(&self, window: &Window, app: &mut App) {
        let _ = update_parent!(self, app, |view, cx| {
            if view
                .print_host()
                .and_then(PreviewHost::native_window)
                .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            {
                view.take_print_preview(cx);
                cx.notify();
            }
        });
    }

    pub(super) fn close_preview(
        &self,
        preview: gpui::EntityId,
        generation: u64,
        window: &mut Window,
        app: &mut App,
    ) {
        let _ = update_parent!(self, app, |view, cx| {
            if view.print_host().is_some_and(|host| {
                host.accepts(preview, generation, window.window_handle().window_id())
            }) {
                if view.take_print_preview(cx).is_some() {
                    window.remove_window();
                }
                cx.notify();
            }
        });
    }

    pub(super) fn rehost_preview(
        &self,
        preview: gpui::EntityId,
        generation: u64,
        source: NativeWindow,
        window: &mut Window,
        app: &mut App,
    ) {
        let _ = update_parent!(self, app, |view, cx| {
            view.rehost_print_preview(preview, generation, source, window, cx);
        });
    }
}

impl PrintParentRead for NoteEditor {
    fn print_host(&self) -> Option<&PreviewHost> {
        self.print_preview.as_ref()
    }

    fn print_context(&self) -> PrintParentContext<'_> {
        PrintParentContext {
            root: &self.root,
            mount: &self.mount,
            revision: &self.link_revision,
            admission: &self.admission,
            popout: self.presentation != note_editor_host::Presentation::Docked,
            ready: self.open && !self.pending && !self.transition_pending,
        }
    }

    fn print_draft(&self, app: &App) -> Option<PrintDraft> {
        Some(PrintDraft {
            source: self.body.read(app).value(),
            path: (!self.note.path.as_os_str().is_empty()).then(|| self.note.path.clone()),
            assets: PrintAssets::Note(note::notes_dir().join("assets")),
        })
    }
}

impl PreviewParent for NoteEditor {
    fn weak_print_parent(view: WeakEntity<Self>) -> PrintParent {
        PrintParent::Note(view)
    }

    fn print_slot(&mut self) -> &mut Option<PreviewHost> {
        &mut self.print_preview
    }

    fn set_print_error(&mut self, message: String) {
        self.message = Some(message);
    }
}

impl NoteEditor {
    pub(in crate::gpui_frontend::note_editor) fn open_print_preview(
        &mut self,
        source: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current(window, cx) && self.body.read(cx).value() == source {
            self.open_shared_print_preview(window, cx);
        }
    }
}
