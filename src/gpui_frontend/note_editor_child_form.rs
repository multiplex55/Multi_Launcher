use super::number_drag::{NumberDrag, Precision, number_drag_area};
use super::*;
use multi_launcher::notes_markdown::{
    MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION, prepare_insert_table_with_rows,
};
use multi_launcher::settings::{UtilitySizePreference, UtilitySizeRevision, UtilityToolKey};
use std::ops::Range;

pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 460.,
    height: 460.,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 220.,
};
const STALE_FORM: &str = "The note, editor, or selection changed. Close and reopen this form.";
const FORM_TITLE_HEIGHT: f32 = 43.0;

fn initial_form_position(
    kind: ChildKind,
    note: Option<FloatingRect>,
    viewport_height: f32,
) -> Option<(f32, f32)> {
    match kind {
        ChildKind::Table => Some((
            20.0,
            (viewport_height - DEFAULT_SIZE.height - 20.0).max(0.0),
        )),
        ChildKind::InsertLink | ChildKind::LinkNew => {
            note.map(|note| (note.x, note.y + note.height + 16.0))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum ChildKind {
    Table,
    InsertLink,
    LinkNew,
}

impl ChildKind {
    pub(in crate::gpui_frontend) const ALL: [Self; 3] =
        [Self::Table, Self::InsertLink, Self::LinkNew];

    fn index(self) -> usize {
        match self {
            Self::Table => 0,
            Self::InsertLink => 1,
            Self::LinkNew => 2,
        }
    }

    pub(in crate::gpui_frontend) fn title(self) -> &'static str {
        match self {
            Self::Table => "Insert custom Markdown table",
            Self::InsertLink => "Insert Link",
            Self::LinkNew => "Link new note",
        }
    }

    pub(in crate::gpui_frontend) fn geometry_key(self) -> Option<UtilityToolKey> {
        UtilityToolKey::parse(match self {
            Self::Table => "note-custom-table-builder",
            Self::InsertLink => "note-insert-link",
            Self::LinkNew => "note-link-new",
        })
        .ok()
    }
}

#[derive(Clone)]
struct FormBasis {
    mount: utility_mount::MountReceipt,
    presentation: u64,
    revision: u64,
    source: SharedString,
    range: Range<usize>,
    reversed: bool,
    slug: String,
    path: std::path::PathBuf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FormWindow {
    kind: ChildKind,
    handle: AnyWindowHandle,
    native: NativeWindow,
    form: gpui::EntityId,
    generation: u64,
    popout: bool,
}

#[derive(Clone)]
struct FormResetParent {
    editor: gpui::EntityId,
    mount: utility_mount::MountReceipt,
    presentation: u64,
    window: WindowId,
    native: NativeWindow,
}

impl FormResetParent {
    fn matches_current(&self, current: &Self) -> bool {
        self.editor == current.editor && self.mount.is_current() && self.mount.matches(&current.mount)
            && self.presentation == current.presentation && self.window == current.window && self.native == current.native
    }
}

#[derive(Clone)]
struct FormResetOwner {
    parent: FormResetParent,
    window: FormWindow,
    observer: utility_mount::MountReceipt,
}

impl FormResetOwner {
    fn matches_current(&self, current: &Self) -> bool {
        self.parent.matches_current(&current.parent) && self.window == current.window
            && self.observer.is_current() && self.observer.matches(&current.observer)
    }
}

struct FormDock {
    _owner: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    target: AnyWindowHandle,
    action: FormReveal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormReveal {
    Dock { focused: Option<usize> },
    Close { parent_presentation: u64 },
}

pub(in crate::gpui_frontend) struct FormHost {
    view: Entity<ChildForm>,
    window: FormWindow,
    dock: Option<FormDock>,
    geometry: Option<ChildNativeGeometry>,
}

#[derive(Default)]
pub(super) struct FormHosts([Option<FormHost>; ChildKind::ALL.len()]);

impl FormHosts {
    fn get(&self, kind: ChildKind) -> Option<&FormHost> {
        self.0[kind.index()].as_ref()
    }

    fn slot(&mut self, kind: ChildKind) -> &mut Option<FormHost> {
        &mut self.0[kind.index()]
    }

    fn iter(&self) -> impl Iterator<Item = &FormHost> {
        self.0.iter().flatten()
    }
}

struct ChildNativeGeometry {
    window: FormWindow,
    owner: utility_mount::MountOwner,
    observer: utility_host::ShellGeometry,
    store: Arc<Mutex<UtilitySizeStore>>,
}

impl Drop for ChildNativeGeometry {
    fn drop(&mut self) {
        self.owner.retire();
    }
}

impl ChildNativeGeometry {
    fn drain(&self, expected: FormWindow) -> bool {
        if !form_geometry_mount_current(
            self.window == expected,
            expected.popout,
            &self.observer.receipt,
        ) {
            return false;
        }
        let Some((sample, factory)) = self.observer.take() else {
            return false;
        };
        let Some(key) = expected.kind.geometry_key() else {
            return false;
        };
        let mut store = self
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let factory = if store.native_reset_size_is_current(key) {
            utility_host::reset_factory_outer_size(expected.native, (DEFAULT_SIZE.width, DEFAULT_SIZE.height))
        } else {
            factory.filter(|_| store.effective_native_geometry(key).is_none())
        };
        match store.observe_native_geometry(key, sample, factory) {
            Ok(revision) => revision.is_some(),
            Err(error) => {
                tracing::warn!(%error, form = expected.kind.title(), "Could not save Note Editor form native geometry");
                false
            }
        }
    }
}

fn form_geometry_mount_current(
    exact: bool,
    popout: bool,
    receipt: &utility_mount::MountReceipt,
) -> bool {
    exact && utility_host::shell_geometry_mount_is_current(popout, receipt)
}

#[derive(Clone, Copy)]
pub(in crate::gpui_frontend) struct PendingFormSize {
    size: PreferredWindowSize,
    revision: UtilitySizeRevision,
}

fn effective_form_size(
    preference: UtilitySizePreference,
    pending: Option<PendingFormSize>,
    acknowledged: Option<UtilitySizeRevision>,
    local_resize_is_pending: bool,
) -> PreferredWindowSize {
    let size = pending
        .filter(|pending| {
            local_resize_is_pending
                && acknowledged.is_none_or(|revision| revision < pending.revision)
        })
        .map(|pending| pending.size)
        .unwrap_or_else(|| match preference {
            UtilitySizePreference::Preferred(size) => size,
            _ => DEFAULT_SIZE,
        });
    PreferredWindowSize {
        width: size.width.clamp(MIN_SIZE.width, FLOATING_MAX_SIZE.width),
        height: size.height.clamp(MIN_SIZE.height, FLOATING_MAX_SIZE.height),
    }
}

impl FormHost {
    fn key(&self) -> FloatingWindowKey {
        FloatingWindowKey::NoteForm(self.view.entity_id())
    }

    pub(in crate::gpui_frontend) fn geometry_key(&self) -> Option<UtilityToolKey> {
        self.window.kind.geometry_key()
    }

    pub(in crate::gpui_frontend) fn attached_mount(&self) -> Option<MountIdentity> {
        (!self.window.popout).then_some(MountIdentity {
            generation: self.window.generation,
            session_epoch: 1,
        })
    }
}

use floating_workspace::{FloatingRect, FloatingWindowKey, MountIdentity, PointerKind};

struct ChildForm {
    editor: WeakEntity<NoteEditor>,
    basis: FormBasis,
    kind: ChildKind,
    generation: u64,
    popout: bool,
    submitting: bool,
    rehosting: bool,
    collapsed: bool,
    focus: FocusHandle,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    last_field: Option<usize>,
    fields: FormFields,
    error: Option<String>,
    _field_subscriptions: Vec<Subscription>,
    _dimension_activation: Option<Subscription>,
    field_focus_subscriptions: Vec<Subscription>,
}

enum FormFields {
    Table(TableFields),
    InsertLink(LinkFields),
    LinkNew(Entity<InputState>),
}

struct TableFields {
    restored_dimension_focus: Option<gpui::EntityId>,
    dimensions: TableDimensions,
    dimension_drag: Option<DimensionDrag>,
    columns: Entity<InputState>,
    rows: Entity<InputState>,
    headers: Vec<Entity<InputState>>,
}

struct LinkFields {
    text: Entity<InputState>,
    url: Entity<InputState>,
}

impl TableFields {
    fn dimension_input(&self, field: DimensionField) -> &Entity<InputState> {
        match field {
            DimensionField::Columns => &self.columns,
            DimensionField::Rows => &self.rows,
        }
    }
}

impl FormFields {
    fn inputs(&self) -> impl Iterator<Item = &Entity<InputState>> {
        let (first, second, more) = match self {
            Self::Table(fields) => (
                &fields.columns,
                Some(&fields.rows),
                fields.headers.as_slice(),
            ),
            Self::InsertLink(fields) => (&fields.text, Some(&fields.url), &[][..]),
            Self::LinkNew(name) => (name, None, &[][..]),
        };
        std::iter::once(first).chain(second).chain(more)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DimensionField {
    Columns,
    Rows,
}

struct DimensionDrag {
    field: DimensionField,
    host: FormWindow,
    motion: NumberDrag,
}

#[derive(Clone, Copy)]
struct TableDimensions {
    columns: usize,
    rows: usize,
}

impl TableDimensions {
    fn value(&self, field: DimensionField) -> usize {
        match field {
            DimensionField::Columns => self.columns,
            DimensionField::Rows => self.rows,
        }
    }

    fn accept(&mut self, field: DimensionField, value: usize) {
        match field {
            DimensionField::Columns => self.columns = value,
            DimensionField::Rows => self.rows = value,
        }
    }
}

struct TableDraft {
    columns: SharedString,
    rows: SharedString,
    headers: Vec<SharedString>,
    dimensions: TableDimensions,
}

enum FormDraft {
    Table(TableDraft),
    InsertLink {
        text: SharedString,
        url: SharedString,
    },
    LinkNew(SharedString),
}

enum FormSubmission {
    Edit(PreparedMarkdownEdit),
    LinkNew(String),
}

fn dimension(value: &str) -> Option<usize> {
    let text: String = value
        .chars()
        .filter(|character| !character.is_whitespace())
        .map(|character| if character == '−' { '-' } else { character })
        .collect();
    let value = text.parse::<f64>().ok()?;
    (!value.is_nan()).then(|| {
        <usize as eframe::egui::emath::Numeric>::from_f64(
            value.clamp(1., MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION as f64),
        )
    })
}

impl NoteEditor {
    pub(super) fn open_custom_table(
        &mut self,
        source: SharedString,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_child_form(ChildKind::Table, source, range, window, cx);
    }

    pub(super) fn open_child_form(
        &mut self,
        kind: ChildKind,
        source: SharedString,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.markdown_menu_available() || !self.current(window, cx) {
            return;
        }
        let input = self.body.read(cx);
        if input.value() != source
            || input.selected_range() != range
            || source.get(range.clone()).is_none()
        {
            return;
        }
        let reversed = input.is_selection_reversed();

        let Some(native) = self.native else { return };
        let inherited_popout = self.presentation == note_editor_host::Presentation::Popout;
        let popout = inherited_popout
            || self.root.upgrade().is_some_and(|root| {
                kind.geometry_key().is_some_and(|key| {
                    root.read(cx).utility_presentations.preference(key)
                        == Some(RememberedPresentation::Popout)
                })
            });
        if let Some(host) = self.child_forms.get(kind) {
            if host.window.popout {
                let target = host.window;
                if target
                    .handle
                    .update(cx, |_, window, _| {
                        if checked_native_window(window).ok().flatten() == Some(target.native) {
                            window.activate_window();
                            return true;
                        }
                        false
                    })
                    .unwrap_or(false)
                {
                    return;
                }
                self.take_form_window(kind, cx);
            } else if popout {
                let receipt = host.window;
                let view = host.view.clone();
                let focused = if receipt.handle == window.window_handle() {
                    view.read(cx).focused_field(window, cx)
                } else {
                    receipt
                        .handle
                        .update(cx, |_, window, app| {
                            view.read(app).focused_field(window, app)
                        })
                        .ok()
                        .flatten()
                };
                self.pop_child_form(receipt, focused, cx);
                return;
            } else {
                let focus = host.view.read(cx).focus.clone();
                focus.focus(window, cx);
                self.mount_child_form(kind, cx);
                return;
            }
        }

        let basis = FormBasis {
            mount: self.mount.clone(),
            presentation: self.presentation_epoch,
            revision: self.link_revision.load(Ordering::Acquire),
            source,
            range,
            reversed,
            slug: self.note.slug.clone(),
            path: self.note.path.clone(),
        };
        let editor = cx.weak_entity();
        if popout {
            let close_owner = editor.clone();
            let opened =
                crate::gpui_frontend::open_ordinary_window(form_window_options(kind, cx), cx, move |window, app| {
                    watch_form_close(close_owner, kind, window, app);
                    app.new(|cx| ChildForm::new(editor, basis, kind, true, window, cx))
                });
            let Ok((handle, view)) = opened else {
                self.message = Some(format!("Could not open {}.", kind.title()));
                cx.notify();
                return;
            };
            let native = handle
                .update(cx, |_, window, _| {
                    checked_native_window(window).ok().flatten()
                })
                .ok()
                .flatten();
            let Some(native) = native else {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
                self.message = Some(format!("Could not verify the {} window.", kind.title()));
                cx.notify();
                return;
            };
            let window = FormWindow {
                kind,
                handle,
                native,
                form: view.entity_id(),
                generation: 1,
                popout: true,
            };
            let geometry = self.attach_form_geometry(window, cx);
            *self.child_forms.slot(kind) = Some(FormHost {
                window,
                view,
                dock: None,
                geometry,
            });
            self.remember_form_presentation(kind, RememberedPresentation::Popout, cx);
        } else {
            let view = cx.new(|cx| ChildForm::new(editor, basis, kind, false, window, cx));
            *self.child_forms.slot(kind) = Some(FormHost {
                window: FormWindow {
                    kind,
                    handle: window.window_handle(),
                    native,
                    form: view.entity_id(),
                    generation: 1,
                    popout: false,
                },
                view,
                dock: None,
                geometry: None,
            });
            self.mount_child_form(kind, cx);
        }
        cx.notify();
    }
}

fn form_window_options(kind: ChildKind, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            size(px(DEFAULT_SIZE.width), px(DEFAULT_SIZE.height)),
            cx,
        )),
        window_min_size: Some(size(px(MIN_SIZE.width), px(MIN_SIZE.height))),
        titlebar: Some(TitlebarOptions {
            title: Some(kind.title().into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn watch_form_close(
    editor: WeakEntity<NoteEditor>,
    kind: ChildKind,
    window: &mut Window,
    app: &mut App,
) {
    window.on_window_should_close(app, move |window, app| {
        let id = window.window_handle().window_id();
        let native = checked_native_window(window).ok().flatten();
        let expected = editor.upgrade().and_then(|owner| {
            let host = owner.read(app).child_forms.get(kind)?;
            (host.window.popout
                && host.window.handle.window_id() == id
                && Some(host.window.native) == native)
                .then_some(host.window)
        });
        if let Some(expected) = expected
            && form_source_foreground(expected, window, app)
        {
            let editor = editor.clone();
            window.defer(app, move |window, app| {
                finish_form_action(editor, expected, window, app)
            });
            return false;
        }
        let _ = editor.update(app, |editor, cx| {
            if editor
                .child_forms
                .get(kind)
                .is_some_and(|host| Some(host.window) == expected)
            {
                editor.take_form_window(kind, cx);
            }
        });
        true
    });
}

impl ChildForm {
    fn new(
        editor: WeakEntity<NoteEditor>,
        basis: FormBasis,
        kind: ChildKind,
        popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = match kind {
            ChildKind::Table => FormDraft::Table(TableDraft {
                columns: "2".into(),
                rows: "1".into(),
                headers: vec!["Column 1".into(), "Column 2".into()],
                dimensions: TableDimensions {
                    columns: 2,
                    rows: 1,
                },
            }),
            ChildKind::InsertLink => FormDraft::InsertLink {
                text: basis
                    .source
                    .get(basis.range.clone())
                    .unwrap_or_default()
                    .to_owned()
                    .into(),
                url: "".into(),
            },
            ChildKind::LinkNew => FormDraft::LinkNew("".into()),
        };
        let (fields, subscriptions, field_focus_subscriptions) = Self::inputs(draft, window, cx);
        let focus = cx.focus_handle();
        let title_focus = cx.focus_handle();
        let activation =
            (kind == ChildKind::Table).then(|| Self::observe_dimension_activation(window, cx));
        focus.focus(window, cx);
        Self {
            editor,
            basis,
            kind,
            generation: 1,
            popout,
            submitting: false,
            rehosting: false,
            collapsed: false,
            focus,
            title_focus,
            resize_focus: cx.focus_handle(),
            last_field: None,
            fields,
            error: None,
            _field_subscriptions: subscriptions,
            _dimension_activation: activation,
            field_focus_subscriptions,
        }
    }

    fn inputs(
        draft: FormDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (FormFields, Vec<Subscription>, Vec<Subscription>) {
        let mut make = |value| cx.new(|cx| InputState::new(window, cx).default_value(value));
        let fields = match draft {
            FormDraft::Table(draft) => FormFields::Table(TableFields {
                columns: make(draft.columns),
                rows: make(draft.rows),
                headers: draft.headers.into_iter().map(make).collect(),
                dimensions: draft.dimensions,
                restored_dimension_focus: None,
                dimension_drag: None,
            }),
            FormDraft::InsertLink { text, url } => FormFields::InsertLink(LinkFields {
                text: make(text),
                url: make(url),
            }),
            FormDraft::LinkNew(name) => FormFields::LinkNew(make(name)),
        };
        let field_focus = fields
            .inputs()
            .enumerate()
            .map(|(index, field)| Self::track_field_focus(index, field, cx))
            .collect();
        let subscriptions = match &fields {
            FormFields::Table(fields) => vec![
                Self::track_dimension(DimensionField::Columns, &fields.columns, window, cx),
                Self::track_dimension(DimensionField::Rows, &fields.rows, window, cx),
            ],
            FormFields::InsertLink(_) | FormFields::LinkNew(_) => fields
                .inputs()
                .map(|input| {
                    cx.subscribe(input, |form, input, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change)
                            && form
                                .fields
                                .inputs()
                                .any(|current| current.entity_id() == input.entity_id())
                        {
                            form.error = None;
                            cx.notify();
                        }
                    })
                })
                .collect(),
        };
        (fields, subscriptions, field_focus)
    }

    fn track_dimension(
        field: DimensionField,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            input,
            window,
            move |form, input, event: &InputEvent, window, cx| {
                let FormFields::Table(fields) = &mut form.fields else {
                    return;
                };
                if fields.dimension_input(field) != input || form.rehosting || form.submitting {
                    return;
                }
                let value = fields.dimensions.value(field);
                match event {
                    InputEvent::Change => {
                        if let Some(value) = dimension(&input.read(cx).value()) {
                            form.accept_dimension(field, value, window, cx);
                        }
                    }
                    InputEvent::Focus => {
                        if fields.restored_dimension_focus.take() != Some(input.entity_id())
                            && input.focus_handle(cx).is_focused(window)
                        {
                            input.update(cx, |input, cx| input.select_all(window, cx));
                        }
                    }
                    InputEvent::PressEnter { .. } => {
                        form.write_dimension(field, value, window, cx);
                        form.focus.focus(window, cx);
                    }
                    InputEvent::Blur => {
                        form.write_dimension(field, value, window, cx);
                    }
                }
            },
        )
    }

    fn observe_dimension_activation(window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.observe_window_activation(window, |form, window, _| {
            if !window.is_window_active()
                && let FormFields::Table(fields) = &mut form.fields
            {
                fields.dimension_drag = None;
            }
        })
    }

    fn accept_dimension(
        &mut self,
        field: DimensionField,
        value: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let FormFields::Table(fields) = &mut self.fields else {
            return;
        };
        if fields.dimensions.value(field) == value {
            return;
        }
        fields.dimensions.accept(field, value);
        if matches!(field, DimensionField::Columns) {
            fields.headers.truncate(value);
            self.field_focus_subscriptions.truncate(value + 2);
            while fields.headers.len() < value {
                let header = cx.new(|cx| InputState::new(window, cx));
                self.field_focus_subscriptions.push(Self::track_field_focus(
                    fields.headers.len() + 2,
                    &header,
                    cx,
                ));
                fields.headers.push(header);
            }
        }
        cx.notify();
    }

    fn write_dimension(
        &mut self,
        field: DimensionField,
        value: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let FormFields::Table(fields) = &self.fields else {
            return;
        };
        let accepted = fields.dimension_input(field).update(cx, |input, cx| {
            let text = input.value();
            let next = value.to_string();
            if input.marked_text_range(window, cx).is_some() {
                return false;
            }
            if next.as_str() != text.as_str() {
                input.set_selected_range(0..text.len(), cx);
                input.replace(next, window, cx);
            }
            true
        });
        if accepted {
            self.accept_dimension(field, value, window, cx);
        }
    }

    fn dimension_control(
        &self,
        field: DimensionField,
        input: &Entity<InputState>,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = match field {
            DimensionField::Columns => "note-table-columns",
            DimensionField::Rows => "note-table-rows",
        };
        let input_id = input.entity_id();
        let press_owner = cx.weak_entity();
        let motion_owner = press_owner.clone();
        let release_owner = press_owner.clone();
        div()
            .id(id)
            .relative()
            .cursor_col_resize()
            .child(Input::new(input).aria_label(label).w(px(100.)))
            .child(number_drag_area(
                move |event, window, app| {
                    if press_owner
                        .update(app, |form, cx| {
                            form.start_dimension_drag(field, input_id, event.position, window, cx)
                        })
                        .unwrap_or(false)
                    {
                        window.prevent_default();
                        app.stop_propagation();
                    }
                },
                move |event, inside, window, app| {
                    if let Some(owner) = motion_owner.upgrade()
                        && owner
                            .read(app)
                            .dimension_drag_is_current_field(field, input_id)
                    {
                        owner.update(app, |form, cx| {
                            form.move_dimension_drag(event, inside, window, cx)
                        });
                    }
                },
                move |event, inside, window, app| {
                    if let Some(owner) = release_owner.upgrade()
                        && owner
                            .read(app)
                            .dimension_drag_is_current_field(field, input_id)
                    {
                        owner.update(app, |form, cx| {
                            form.release_dimension_drag(event, inside, window, cx)
                        });
                    }
                },
            ))
    }

    fn dimension_drag_is_current_field(
        &self,
        field: DimensionField,
        input_id: gpui::EntityId,
    ) -> bool {
        let FormFields::Table(fields) = &self.fields else {
            return false;
        };
        fields
            .dimension_drag
            .as_ref()
            .is_some_and(|drag| drag.field == field)
            && fields.dimension_input(field).entity_id() == input_id
    }

    fn start_dimension_drag(
        &mut self,
        field: DimensionField,
        input_id: gpui::EntityId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let FormFields::Table(fields) = &self.fields else {
            return false;
        };
        if fields.dimension_input(field).entity_id() != input_id
            || self.submitting
            || self.rehosting
            || fields
                .dimension_input(field)
                .focus_handle(cx)
                .is_focused(window)
        {
            return false;
        }
        let Some(host) = self.current(window, cx) else {
            return false;
        };
        let FormFields::Table(fields) = &mut self.fields else {
            return false;
        };
        fields.dimension_drag = Some(DimensionDrag {
            field,
            host,
            motion: table_dimension_drag(position, fields.dimensions.value(field)),
        });
        if !host.popout {
            let root = self
                .editor
                .upgrade()
                .map(|editor| editor.read(cx).root.clone());
            cx.defer(move |app| {
                if let Some(root) = root {
                    let _ = root.update(app, |root, cx| {
                        if root
                            .form_host_by_id(host.form, cx)
                            .is_some_and(|current| current.window == host)
                        {
                            root.floating_workspace
                                .raise(FloatingWindowKey::NoteForm(host.form));
                            cx.notify();
                        }
                    });
                }
            });
        }
        true
    }

    fn move_dimension_drag(
        &mut self,
        event: &MouseMoveEvent,
        pointer_inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let FormFields::Table(fields) = &mut self.fields else {
            return;
        };
        let Some(mut drag) = fields.dimension_drag.take() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left)
            || self.current(window, cx) != Some(drag.host)
            || self.submitting
            || self.rehosting
        {
            return;
        }
        let slow = event.modifiers
            == Modifiers {
                shift: true,
                ..Modifiers::default()
            };
        if let Some(value) =
            drag.motion
                .update(event.position, pointer_inside, slow, window.scale_factor())
        {
            self.write_dimension(drag.field, value as usize, window, cx);
        }
        if let FormFields::Table(fields) = &mut self.fields {
            fields.dimension_drag = Some(drag);
        }
    }

    fn release_dimension_drag(
        &mut self,
        event: &MouseUpEvent,
        pointer_inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let FormFields::Table(fields) = &mut self.fields else {
            return;
        };
        let Some(drag) = fields.dimension_drag.take() else {
            return;
        };
        if self.current(window, cx) != Some(drag.host) || self.submitting || self.rehosting {
            return;
        }
        if drag.motion.is_click(event.position, pointer_inside) {
            if let FormFields::Table(fields) = &self.fields {
                fields.dimension_input(drag.field).update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
            }
        }
    }

    fn track_field_focus(
        index: usize,
        field: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(field, move |form, _, event: &InputEvent, _| {
            if matches!(event, InputEvent::Focus) {
                form.last_field = Some(index);
            }
        })
    }

    fn focused_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.fields
            .inputs()
            .position(|input| input.focus_handle(cx).is_focused(window))
            .or(self
                .last_field
                .filter(|index| self.fields.inputs().nth(*index).is_some()))
    }

    fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window)
            || self.focus.contains_focused(window, cx)
            || self.title_focus.is_focused(window)
            || self.resize_focus.is_focused(window)
            || self
                .fields
                .inputs()
                .any(|input| input.focus_handle(cx).is_focused(window))
    }

    fn toggle_collapsed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.submitting || self.rehosting {
            return;
        }
        if self.collapsed {
            self.collapsed = false;
            let index = self.focused_field(window, cx).unwrap_or(0);
            if let Some(input) = self.fields.inputs().nth(index) {
                input.focus_handle(cx).focus(window, cx);
            } else {
                self.focus.focus(window, cx);
            }
        } else {
            self.collapsed = true;
            self.title_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn rebind(
        &mut self,
        host: FormWindow,
        focused: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if host.kind != self.kind || host.form != cx.entity_id() {
            return Err("The form changed before it could move to another window.".into());
        }
        let draft = match &self.fields {
            FormFields::Table(fields) => FormDraft::Table(TableDraft {
                columns: fields.columns.read(cx).value(),
                rows: fields.rows.read(cx).value(),
                headers: fields
                    .headers
                    .iter()
                    .map(|header| header.read(cx).value())
                    .collect(),
                dimensions: fields.dimensions,
            }),
            FormFields::InsertLink(fields) => FormDraft::InsertLink {
                text: fields.text.read(cx).value(),
                url: fields.url.read(cx).value(),
            },
            FormFields::LinkNew(name) => FormDraft::LinkNew(name.read(cx).value()),
        };
        let (mut fields, subscriptions, field_focus) = Self::inputs(draft, window, cx);
        let pairs = self.fields.inputs().zip(fields.inputs());
        let transfers = pairs
            .map(|(old, new)| {
                let old_state = old.read(cx);
                let new_state = new.read(cx);
                let receipt = old_state
                    .preflight_transfer_to(new_state)
                    .map_err(transfer_error_feedback)?;
                let transfer = old_state
                    .validate_transfer_to(new_state, receipt)
                    .map_err(transfer_error_feedback)?;
                Ok((old.clone(), new.clone(), transfer))
            })
            .collect::<Result<Vec<_>, String>>()?;
        for (old, new, transfer) in transfers {
            old.update(cx, |old, cx| {
                new.update(cx, |new, cx| {
                    new.apply_prevalidated_transfer_from(old, transfer, cx)
                })
            })
            .map_err(transfer_error_feedback)?;
        }
        if let FormFields::Table(table) = &mut fields {
            table.restored_dimension_focus = focused.and_then(|index| match index {
                0 => Some(table.columns.entity_id()),
                1 => Some(table.rows.entity_id()),
                _ => None,
            });
        }
        self.fields = fields;
        self._field_subscriptions = subscriptions;
        self.field_focus_subscriptions = field_focus;
        self._dimension_activation =
            (self.kind == ChildKind::Table).then(|| Self::observe_dimension_activation(window, cx));
        self.generation = host.generation;
        self.popout = host.popout;
        self.rehosting = false;
        let focus = if self.collapsed {
            self.title_focus.clone()
        } else {
            focused
                .and_then(|index| self.fields.inputs().nth(index))
                .map(|input| input.focus_handle(cx))
                .unwrap_or_else(|| self.focus.clone())
        };
        focus.focus(window, cx);
        cx.notify();
        Ok(())
    }
}

impl NoteEditor {
    fn attach_form_geometry(&self, window: FormWindow, cx: &App) -> Option<ChildNativeGeometry> {
        let key = window.kind.geometry_key()?;
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        let store = root.utility_size_store.clone();
        let sequence = root.hash_geometry_sequence.clone();
        let wake = root.hash_wake_signal.clone();
        let remembered = {
            let mut store = store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            store.effective_native_geometry(key)
        };
        if let Some(geometry) = remembered
            && let Some(target) = checked_geometry_target(window.native)
            && let Err(error) = restore_native_window_geometry(
                target,
                Some(geometry),
                (MIN_SIZE.width as i32, MIN_SIZE.height as i32),
                1.,
            )
        {
            tracing::warn!(%error, form = window.kind.title(), "Could not restore Note Editor form native geometry");
        }
        let owner = utility_mount::MountOwner::default();
        let observer = utility_host::ShellGeometry::attach(
            window.native,
            key,
            owner.attach(),
            sequence,
            wake,
        )
        .map_err(
            |error| tracing::warn!(%error, form = window.kind.title(), "Could not observe Note Editor form native geometry"),
        )
        .ok()?;
        Some(ChildNativeGeometry {
            window,
            owner,
            observer,
            store,
        })
    }

    fn poll_form_geometry(&self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| root.start_utility_size_ack_poll(cx));
        });
    }

    fn remember_form_presentation(
        &self,
        kind: ChildKind,
        presentation: RememberedPresentation,
        cx: &App,
    ) {
        if let (Some(root), Some(key)) = (self.root.upgrade(), kind.geometry_key()) {
            root.read(cx)
                .utility_presentations
                .remember(key, presentation);
        }
    }

    fn mount_child_form(&self, kind: ChildKind, cx: &mut Context<Self>) {
        let Some(host) = self.child_forms.get(kind) else {
            return;
        };
        let Some(mount) = host.attached_mount() else {
            return;
        };
        let key = host.key();
        let parent_key = self.floating_key;
        let root = self.root.clone();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                let FloatingWindowKey::NoteForm(id) = key else {
                    return;
                };
                if root
                    .form_host_by_id(id, cx)
                    .and_then(FormHost::attached_mount)
                    != Some(mount)
                {
                    return;
                }
                let viewport = root
                    .root_body_viewport
                    .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
                let note = root
                    .floating_workspace
                    .fitted_rect(parent_key, root.note_editor_factory_size(), viewport)
                    .map(|geometry| geometry.fitted);
                let initial = initial_form_position(kind, note, viewport.height);
                root.floating_workspace
                    .mount_at_initial_position(key, mount, initial);
                let preferred = root.form_attached_preference(kind);
                root.floating_workspace.seed_preferred_size(key, preferred);
                root.floating_workspace.raise(key);
                cx.notify();
            });
        });
    }

    fn remove_form_workspace(
        &self,
        key: FloatingWindowKey,
        preserve: bool,
        cx: &mut Context<Self>,
    ) {
        let root = self.root.clone();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                if preserve {
                    root.floating_workspace.unmount(key);
                } else {
                    root.floating_workspace.retire(key);
                }
                cx.notify();
            });
        });
    }

    fn pop_child_form(
        &mut self,
        expected: FormWindow,
        focused: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self
            .child_forms
            .get(expected.kind)
            .filter(|host| host.window == expected && !expected.popout && host.dock.is_none())
        else {
            return;
        };
        let key = host.key();
        let view = host.view.clone();
        if self.admission.is_fenced()
            || !self.open
            || self.transition_pending
            || view.read(cx).submitting
            || !native_window_is_valid(expected.native)
        {
            return;
        }
        let editor = cx.weak_entity();
        let entity = view.clone();
        let opened = crate::gpui_frontend::open_ordinary_window(
            form_window_options(expected.kind, cx),
            cx,
            move |window, app| {
                watch_form_close(editor, expected.kind, window, app);
                entity
            },
        );
        let Ok((handle, _)) = opened else {
            view.update(cx, |form, cx| {
                form.set_error(format!("Could not pop out {}.", expected.kind.title()), cx)
            });
            return;
        };
        let moved = handle
            .update(cx, |_, window, app| {
                let native = checked_native_window(window).ok().flatten()?;
                let next = FormWindow {
                    kind: expected.kind,
                    handle,
                    native,
                    generation: expected.generation.wrapping_add(1).max(1),
                    popout: true,
                    form: expected.form,
                };
                match view.update(app, |form, cx| form.rebind(next, focused, window, cx)) {
                    Ok(()) => Some(next),
                    Err(error) => {
                        view.update(app, |form, cx| form.set_error(error, cx));
                        None
                    }
                }
            })
            .ok()
            .flatten();
        if let Some(window) = moved {
            let geometry = self.attach_form_geometry(window, cx);
            if let Some(host) = self.child_forms.slot(expected.kind).as_mut() {
                host.window = window;
                host.geometry = geometry;
            }
            self.remove_form_workspace(key, true, cx);
            self.remember_form_presentation(expected.kind, RememberedPresentation::Popout, cx);
            cx.notify();
        } else {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            view.update(cx, |form, cx| {
                if form.error.is_none() {
                    form.set_error(
                        format!("Could not verify the {} window.", expected.kind.title()),
                        cx,
                    );
                }
            });
        }
    }

    fn reveal_form_destination(
        &mut self,
        expected: FormWindow,
        action: FormReveal,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(permit) = self.admission.admit() else {
            return false;
        };
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        let Some(target) = root.root_window else {
            return false;
        };
        let Some(host) = self
            .child_forms
            .slot(expected.kind)
            .as_mut()
            .filter(|host| host.window == expected && expected.popout && host.dock.is_none())
        else {
            return false;
        };
        if !self.open
            || self.transition_pending
            || (matches!(action, FormReveal::Dock { .. }) && host.view.read(cx).submitting)
        {
            return false;
        }
        let owner = utility_mount::MountOwner::default();
        let receipt = owner.attach();
        let gesture = hash_dock::Gesture {
            source: expected.native,
            foreground_authorized: true,
            visibility_revision: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let Some((ack, accepted)) = root.root_visibility.request_utility_visible(
            utility_mount::UtilityKind::NoteForm,
            gesture,
            receipt.clone(),
        ) else {
            host.view.update(cx, |view, cx| {
                view.set_error(
                    format!("Could not show the launcher for {}.", expected.kind.title()),
                    cx,
                )
            });
            return false;
        };
        host.dock = Some(FormDock {
            _owner: owner,
            receipt: receipt.clone(),
            target,
            action,
        });
        host.view.update(cx, |view, cx| {
            view.rehosting = true;
            cx.notify();
        });
        let root = self.root.clone();
        cx.spawn(async move |note, cx| {
            let _permit = permit;
            ack.wait().await;
            let revision = accepted.load(Ordering::Acquire);
            let retired = note
                .update(cx, |note, cx| match action {
                    FormReveal::Dock { focused } => {
                        note.finish_form_dock(expected, target, &receipt, revision, focused, cx)
                    }
                    FormReveal::Close { .. } => {
                        let exact = note.child_forms.get(expected.kind).is_some_and(|host| {
                            host.window == expected
                                && host.dock.as_ref().is_some_and(|dock| {
                                    dock.action == action
                                        && dock.target == target
                                        && dock.receipt.matches(&receipt)
                                })
                        });
                        if exact {
                            note.take_form_window(expected.kind, cx);
                            if revision == 0 {
                                note.message = Some(
                                    "The launcher could not restore focus to the Note Editor."
                                        .into(),
                                );
                                cx.notify();
                            }
                        }
                        exact
                    }
                })
                .unwrap_or(false);
            if retired {
                let _ = root.update(cx, |root, _| {
                    root.note_print_retiring.push(RetiringHashWindow {
                        window: expected.handle,
                        native_window: Some(expected.native),
                    })
                });
                let _ = expected.handle.update(cx, |_, window, _| {
                    if checked_native_window(window).ok().flatten() == Some(expected.native) {
                        window.remove_window();
                    }
                });
                if wait_for_hash_window_retirement(cx, Some(expected.native)).await {
                    let _ = root.update(cx, |root, cx| {
                        root.note_print_retiring
                            .retain(|item| item.window != expected.handle);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        true
    }

    fn finish_form_dock(
        &mut self,
        expected: FormWindow,
        target: AnyWindowHandle,
        receipt: &utility_mount::MountReceipt,
        revision: u64,
        focused: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(host) = self
            .child_forms
            .slot(expected.kind)
            .as_mut()
            .filter(|host| {
                host.window == expected
                    && host.dock.as_ref().is_some_and(|dock| {
                        matches!(dock.action, FormReveal::Dock { .. })
                            && dock.target == target
                            && dock.receipt.matches(receipt)
                    })
            })
        else {
            return false;
        };
        host.dock.take();
        let native = self.root.upgrade().and_then(|root| {
            let root = root.read(cx);
            let native = root.native_window?;
            (root.root_window == Some(target)
                && revision != 0
                && root
                    .root_visibility
                    .is_current_visible_revision(revision, native))
            .then_some(native)
        });
        let view = host.view.clone();
        let next = native
            .filter(|_| {
                self.open && !self.admission.is_fenced() && native_window_is_valid(expected.native)
            })
            .and_then(|native| {
                target
                    .update(cx, |_, window, app| {
                        if checked_native_window(window).ok().flatten() != Some(native)
                            || current_foreground_identity() != Some(native.identity)
                            || window.has_active_dialog(app)
                        {
                            return None;
                        }
                        let next = FormWindow {
                            kind: expected.kind,
                            handle: target,
                            native,
                            generation: expected.generation.wrapping_add(1).max(1),
                            popout: false,
                            form: expected.form,
                        };
                        match view.update(app, |view, cx| view.rebind(next, focused, window, cx)) {
                            Ok(()) => Some(next),
                            Err(error) => {
                                view.update(app, |view, cx| view.set_error(error, cx));
                                None
                            }
                        }
                    })
                    .ok()
                    .flatten()
            });
        if let Some(next) = next {
            let pending = host
                .geometry
                .take()
                .is_some_and(|geometry| geometry.drain(expected));
            host.window = next;
            if pending {
                self.poll_form_geometry(cx);
            }
            self.mount_child_form(expected.kind, cx);
            self.remember_form_presentation(expected.kind, RememberedPresentation::Docked, cx);
            cx.notify();
            true
        } else {
            view.update(cx, |view, cx| {
                view.rehosting = false;
                if view.error.is_none() {
                    view.set_error(
                        "The launcher could not accept this form. It is still open here.",
                        cx,
                    );
                }
            });
            false
        }
    }

    pub(super) fn close_child_forms(&mut self, cx: &mut Context<Self>) {
        for kind in ChildKind::ALL {
            if let Some(host) = self.take_form_window(kind, cx) {
                cx.defer(move |app| {
                    let _ = host.update(app, |_, window, _| window.remove_window());
                });
            }
        }
    }

    fn take_form_window(
        &mut self,
        kind: ChildKind,
        cx: &mut Context<Self>,
    ) -> Option<AnyWindowHandle> {
        let mut host = self.child_forms.slot(kind).take()?;
        let key = host.key();
        if host
            .geometry
            .take()
            .is_some_and(|geometry| geometry.drain(host.window))
        {
            self.poll_form_geometry(cx);
        }
        self.remove_form_workspace(key, false, cx);
        cx.notify();
        host.window.popout.then_some(host.window.handle)
    }
}

impl Owner {
    pub(in crate::gpui_frontend) fn note_form_windows(&self, cx: &App) -> Vec<AnyWindowHandle> {
        self.editors
            .values()
            .flat_map(|editor| editor.read(cx).child_forms.iter())
            .filter_map(|host| host.window.popout.then_some(host.window.handle))
            .collect()
    }

    pub(in crate::gpui_frontend) fn take_note_form_windows(
        &self,
        cx: &mut App,
    ) -> Vec<AnyWindowHandle> {
        self.editors
            .values()
            .flat_map(|editor| {
                editor.update(cx, |editor, cx| {
                    ChildKind::ALL.map(|kind| editor.take_form_window(kind, cx))
                })
            })
            .flatten()
            .collect()
    }
}

impl ChildForm {
    fn set_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        cx.notify();
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<FormWindow> {
        let editor = self.editor.upgrade()?;
        let parent = editor.read(cx);
        let host = parent.child_forms.get(self.kind)?;
        if !parent.open
            || parent.admission.is_fenced()
            || !form_window_matches(
                (
                    host.window.kind,
                    host.window.form,
                    host.window.generation,
                    host.window.handle.window_id(),
                ),
                (
                    self.kind,
                    cx.entity_id(),
                    self.generation,
                    window.window_handle().window_id(),
                ),
            )
            || !window.is_window_active()
            || checked_native_window(window).ok().flatten() != Some(host.window.native)
            || current_foreground_identity() != Some(host.window.native.identity)
        {
            return None;
        }
        let receipt = host.window;
        (!window.has_active_dialog(cx)).then_some(receipt)
    }

    fn change_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(expected) = self.current(window, cx) else {
            return;
        };
        if self.submitting || self.rehosting {
            return;
        }
        let editor = self.editor.clone();
        let focused = self.focused_field(window, cx);
        window.defer(cx, move |window, app| {
            if !form_source_foreground(expected, window, app) {
                return;
            }
            let _ = editor.update(app, |editor, cx| {
                if expected.popout {
                    editor.reveal_form_destination(expected, FormReveal::Dock { focused }, cx);
                } else {
                    editor.pop_child_form(expected, focused, cx);
                }
            });
        });
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(expected) = self.current(window, cx) else {
            return;
        };
        if self.submitting {
            return;
        }
        let editor = self.editor.clone();
        window.defer(cx, move |window, app| {
            if !form_source_foreground(expected, window, app) {
                return;
            }
            finish_form_action(editor, expected, window, app);
        });
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(expected) = self.current(window, cx) else {
            return;
        };
        if !begin_form_submit(&mut self.submitting, self.rehosting) {
            return;
        }
        let submission = match self.prepare_submission(window, cx) {
            Ok(submission) => submission,
            Err(error) => {
                self.submitting = false;
                self.set_error(error, cx);
                return;
            }
        };
        let editor = self.editor.clone();
        let view = cx.weak_entity();
        let basis = self.basis.clone();
        window.defer(cx, move |child_window, app| {
            let result = if !form_source_foreground(expected, child_window, app) {
                Err(STALE_FORM.into())
            } else if let Some(owner) = editor.upgrade() {
                let parent = owner.read(app).host;
                let apply = |window: &mut Window, app: &mut App| {
                    owner.update(app, |editor, cx| {
                        editor.apply_child_form(expected, &basis, submission, window, cx)
                    })
                };
                if parent == expected.handle {
                    apply(child_window, app)
                } else {
                    parent
                        .update(app, |_, window, app| apply(window, app))
                        .unwrap_or_else(|_| Err(STALE_FORM.into()))
                }
            } else {
                Err(STALE_FORM.into())
            };
            match result {
                Ok(()) => finish_form_action(editor, expected, child_window, app),
                Err(error) => {
                    let _ = view.update(app, |form, cx| {
                        form.submitting = false;
                        form.set_error(error, cx);
                    });
                }
            }
        });
        cx.notify();
    }

    fn prepare_submission(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<FormSubmission, String> {
        match &mut self.fields {
            FormFields::InsertLink(fields) => prepare_insert_link(
                &self.basis.source,
                self.basis.range.clone(),
                &fields.text.read(cx).value(),
                &fields.url.read(cx).value(),
            )
            .map(FormSubmission::Edit),
            FormFields::LinkNew(name) => {
                if name.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                }) {
                    return Err("Finish entering the new note name.".into());
                }
                let name = name.read(cx).value().trim().to_owned();
                if name.is_empty() {
                    return Err("Name is required.".into());
                }
                Ok(FormSubmission::LinkNew(name))
            }
            FormFields::Table(fields) => {
                fields.dimension_drag = None;
                let counts = [DimensionField::Columns, DimensionField::Rows].map(|field| {
                    (
                        field,
                        dimension(&fields.dimension_input(field).read(cx).value()),
                    )
                });
                for (field, typed) in counts {
                    if let Some(value) = typed {
                        self.accept_dimension(field, value, window, cx);
                    }
                }
                let FormFields::Table(fields) = &self.fields else {
                    return Err("The form changed before the table could be inserted.".into());
                };
                let headers: Vec<_> = fields
                    .headers
                    .iter()
                    .map(|input| input.read(cx).value().to_string())
                    .collect();
                prepare_insert_table_with_rows(
                    &self.basis.source,
                    self.basis.range.start,
                    &headers,
                    fields.dimensions.rows,
                )
                .map(FormSubmission::Edit)
                .map_err(|error| error.to_string())
            }
        }
    }
}

fn prepare_insert_link(
    source: &str,
    range: Range<usize>,
    text: &str,
    url: &str,
) -> Result<PreparedMarkdownEdit, String> {
    let selection = source
        .get(range.clone())
        .ok_or("The selected link text is no longer valid.")?;
    let text = if text.is_empty() { selection } else { text };
    PreparedMarkdownEdit::prepare(source, range, format!("[{text}]({url})"))
        .map_err(|error| error.to_string())
}

fn begin_form_submit(submitting: &mut bool, rehosting: bool) -> bool {
    if rehosting || *submitting {
        return false;
    }
    *submitting = true;
    true
}

fn form_window_matches(
    current: (ChildKind, gpui::EntityId, u64, WindowId),
    issued: (ChildKind, gpui::EntityId, u64, WindowId),
) -> bool {
    current == issued
}

fn form_source_foreground(expected: FormWindow, window: &mut Window, app: &mut App) -> bool {
    expected.handle == window.window_handle()
        && window.is_window_active()
        && checked_native_window(window).ok().flatten() == Some(expected.native)
        && current_foreground_identity() == Some(expected.native.identity)
        && !window.has_active_dialog(app)
}

fn finish_form_action(
    editor: WeakEntity<NoteEditor>,
    expected: FormWindow,
    child: &mut Window,
    app: &mut App,
) {
    let source_current = form_source_foreground(expected, child, app);
    let settled = editor
        .update(app, |editor, cx| {
            if editor
                .child_forms
                .get(expected.kind)
                .is_none_or(|host| host.window != expected)
            {
                return None;
            }
            let parent = editor.host;
            if source_current
                && expected.popout
                && editor.presentation == note_editor_host::Presentation::Docked
                && editor.reveal_form_destination(
                    expected,
                    FormReveal::Close {
                        parent_presentation: editor.presentation_epoch,
                    },
                    cx,
                )
            {
                return None;
            }
            editor.take_form_window(expected.kind, cx);
            if source_current && parent == expected.handle {
                editor.focus_content(child, cx);
                let root = editor.root.clone();
                let editor_id = cx.entity_id();
                let key = editor.floating_key;
                cx.defer(move |app| {
                    let _ =
                        root.update(app, |root, cx| {
                            if root.note_editors.editor_by_window_key(key, cx).is_some_and(
                                |owner| {
                                    owner.entity_id() == editor_id && owner.read(cx).host == parent
                                },
                            ) {
                                root.floating_workspace.raise(key);
                                cx.notify();
                            }
                        });
                });
            }
            Some((
                parent,
                editor.presentation == note_editor_host::Presentation::Popout,
            ))
        })
        .ok()
        .flatten();
    let Some((parent, parent_popout)) = settled else {
        return;
    };
    if source_current && parent_popout && parent != expected.handle {
        let _ = parent.update(app, |_, window, app| {
            let _ = editor.update(app, |editor, cx| {
                if editor.open
                    && !editor.transition_pending
                    && editor.host == parent
                    && current_foreground_identity() == Some(expected.native.identity)
                    && editor.native.is_some_and(|native| {
                        checked_native_window(window).ok().flatten() == Some(native)
                    })
                    && !window.has_active_dialog(cx)
                {
                    window.activate_window();
                    editor.focus_content(window, cx);
                }
            });
        });
    }
    if expected.popout {
        child.remove_window();
    }
}

impl NoteEditor {
    fn apply_child_form(
        &mut self,
        expected: FormWindow,
        basis: &FormBasis,
        submission: FormSubmission,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(host) = self
            .child_forms
            .get(expected.kind)
            .filter(|host| host.window == expected && host.dock.is_none())
        else {
            return Err(STALE_FORM.into());
        };
        let view = host.view.read(cx);
        let submission_is_current = match (&submission, &view.fields) {
            (FormSubmission::Edit(edit), FormFields::Table(_) | FormFields::InsertLink(_)) => {
                edit.expected_source() == basis.source.as_str()
            }
            (FormSubmission::LinkNew(name), FormFields::LinkNew(input)) => {
                input.read(cx).value().trim() == name
            }
            _ => false,
        };
        let Some(parent_native) = self.native else {
            return Err(STALE_FORM.into());
        };
        if !view.submitting
            || !submission_is_current
            || !self.markdown_menu_available()
            || !basis.mount.matches(&self.mount)
            || !basis.mount.is_current()
            || self.presentation_epoch != basis.presentation
            || self.link_revision.load(Ordering::Acquire) != basis.revision
            || self.note.slug != basis.slug
            || self.note.path != basis.path
            || self.host != window.window_handle()
            || current_foreground_identity() != Some(expected.native.identity)
            || checked_native_window(window).ok().flatten() != Some(parent_native)
            || window.has_active_dialog(cx)
        {
            return Err(STALE_FORM.into());
        }
        let Some(_permit) = self.admission.admit() else {
            return Err(STALE_FORM.into());
        };
        let current = || {
            basis.mount.is_current()
                && self.link_revision.load(Ordering::Acquire) == basis.revision
                && !self.admission.is_fenced()
                && native_window_is_valid(parent_native)
                && native_window_is_valid(expected.native)
                && current_foreground_identity() == Some(expected.native.identity)
        };
        self.body.update(cx, |input, cx| {
            if input.value() != basis.source
                || input.selected_range() != basis.range
                || input.is_selection_reversed() != basis.reversed
                || input.marked_text_range(window, cx).is_some()
                || !current()
            {
                return Err(STALE_FORM.into());
            }
            // Keep the checked input borrowed through publication and insertion. A close or
            // rehost cannot interleave after the canonical writer commits the new target.
            let edit = match submission {
                FormSubmission::Edit(edit) => Some(edit),
                FormSubmission::LinkNew(name) => super::insert_link::prepare_new_note_link(
                    &basis.source,
                    basis.range.clone(),
                    &basis.slug,
                    &name,
                    current,
                )?,
            };
            let Some(edit) = edit else { return Ok(()) };
            input.set_selected_range(edit.range(), cx);
            input.replace(edit.replacement().to_owned(), window, cx);
            Ok(())
        })
    }
}

impl Render for ChildForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (submit_id, cancel_id, submit_label, required_missing, controls) = match &self.fields {
            FormFields::Table(fields) => (
                "note-custom-table-submit",
                "note-custom-table-cancel",
                "Insert",
                false,
                self.table_controls(fields, cx),
            ),
            FormFields::InsertLink(fields) => (
                "note-insert-link-submit",
                "note-insert-link-cancel",
                "Insert",
                false,
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(Label::new("Text:"))
                    .child(
                        Input::new(&fields.text)
                            .small()
                            .w(px(280.))
                            .h(px(24.))
                            .aria_label("Link text"),
                    )
                    .child(Label::new("URL:"))
                    .child(
                        Input::new(&fields.url)
                            .small()
                            .w(px(280.))
                            .h(px(24.))
                            .aria_label("Link URL"),
                    )
                    .into_any_element(),
            ),
            FormFields::LinkNew(name) => {
                let empty = name.read(cx).value().trim().is_empty();
                (
                    "note-link-new-submit",
                    "note-link-new-cancel",
                    "Link",
                    empty,
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(Label::new("New note name"))
                        .child(
                            Input::new(name)
                                .small()
                                .w(px(280.))
                                .h(px(24.))
                                .aria_label("New note name"),
                        )
                        .when(empty, |fields| {
                            fields.child(
                                Label::new("Name is required")
                                    .text_color(cx.theme().muted_foreground),
                            )
                        })
                        .into_any_element(),
                )
            }
        };
        div()
            .id("note-editor-child-form")
            .track_focus(&self.focus)
            .capture_action(
                cx.listener(|form, _: &gpui_kit::base::input::Escape, window, cx| {
                    let owns_focus = if form.kind == ChildKind::Table {
                        form.focus.contains_focused(window, cx)
                    } else {
                        form.owns_focus(window, cx)
                    };
                    if owns_focus {
                        form.cancel(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .capture_key_down(cx.listener(|form, event: &KeyDownEvent, window, cx| {
                if form.kind != ChildKind::Table
                    && event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && !event.is_held
                    && !form.submitting
                    && !form.rehosting
                    && form.owns_focus(window, cx)
                {
                    form.cancel(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.modifiers != Modifiers::default()
                    || form.submitting
                    || form.rehosting
                {
                    return;
                }
                let step = match event.keystroke.key.as_str() {
                    "up" => 1,
                    "down" => -1,
                    _ => return,
                };
                let FormFields::Table(fields) = &form.fields else {
                    return;
                };
                if let Some(field) = [DimensionField::Columns, DimensionField::Rows]
                    .into_iter()
                    .find(|field| {
                        fields
                            .dimension_input(*field)
                            .focus_handle(cx)
                            .is_focused(window)
                    })
                {
                    let next = dimension_step(fields.dimensions.value(field), step);
                    form.write_dimension(field, next, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .flex()
            .flex_col()
            .relative()
            .flex_1()
            .size_full()
            .min_h(px(0.))
            .p_2()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child({
                        let button = Button::new("note-child-form-presentation")
                            .label(if self.popout {
                                "Dock"
                            } else if self.kind == ChildKind::Table {
                                "Pop out"
                            } else {
                                "Pop Out"
                            })
                            .disabled(self.submitting || self.rehosting)
                            .on_click(
                                cx.listener(|form, _, window, cx| form.change_host(window, cx)),
                            );
                        if self.kind == ChildKind::Table {
                            button
                        } else {
                            button.small()
                        }
                    })
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .child(Label::new(format!("Note: {}", self.basis.slug))),
                    ),
            )
            .child(
                div()
                    .id("note-child-form-fields")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_h(px(0.))
                    .flex_1()
                    .overflow_y_scroll()
                    .child(controls)
                    .children(self.error.as_ref().map(|error| {
                        Label::new(error.clone()).when(self.kind == ChildKind::LinkNew, |label| {
                            label.text_color(cx.theme().danger).whitespace_normal().max_w_full()
                        })
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_1()
                    .child({
                        let button = Button::new(submit_id)
                            .label(submit_label)
                            .disabled(required_missing || self.submitting || self.rehosting)
                            .on_click(cx.listener(|form, _, window, cx| form.submit(window, cx)));
                        if self.kind == ChildKind::Table {
                            button
                        } else {
                            button.small().h(px(24.))
                        }
                    })
                    .child({
                        let button = Button::new(cancel_id)
                            .label("Cancel")
                            .disabled(self.submitting)
                            .on_click(cx.listener(|form, _, window, cx| form.cancel(window, cx)));
                        if self.kind == ChildKind::Table {
                            button
                        } else {
                            button.small().h(px(24.))
                        }
                    }),
            )
    }
}

impl ChildForm {
    fn table_controls(&self, fields: &TableFields, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Columns"))
                    .child(self.dimension_control(
                        DimensionField::Columns,
                        &fields.columns,
                        "Columns",
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Data rows (excluding header)"))
                    .child(self.dimension_control(
                        DimensionField::Rows,
                        &fields.rows,
                        "Data rows",
                        cx,
                    )),
            )
            .children(fields.headers.iter().enumerate().map(|(index, input)| {
                let label = format!("Column {}", index + 1);
                div()
                    .id(("note-table-header", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(84.))
                            .flex_shrink_0()
                            .child(Label::new(label.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(input).aria_label(format!("{label} header"))),
                    )
            }))
            .into_any_element()
    }
}

fn dimension_step(value: usize, step: isize) -> usize {
    value
        .saturating_add_signed(step)
        .clamp(1, MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION)
}

fn table_dimension_drag(position: Point<Pixels>, value: usize) -> NumberDrag {
    NumberDrag::new(
        position,
        value as f64,
        0.25,
        Precision::Whole,
        1. ..=MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION as f64,
    )
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn clear_note_form_pending_size_for_reset(
        &mut self,
        key: UtilityToolKey,
        revision: UtilitySizeRevision,
    ) {
        for kind in ChildKind::ALL {
            if kind.geometry_key() == Some(key)
                && self.note_form_pending_size[kind.index()]
                    .is_some_and(|pending| pending.revision <= revision)
            {
                self.note_form_pending_size[kind.index()] = None;
            }
        }
    }

    fn form_attached_preference(&self, kind: ChildKind) -> PreferredWindowSize {
        let Some(key) = kind.geometry_key() else {
            return DEFAULT_SIZE;
        };
        let mut store = self
            .utility_size_store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        store.track_key(key);
        effective_form_size(
            store.preference(key),
            self.note_form_pending_size[kind.index()],
            store.acknowledged_revision(key),
            store.has_local_resize(key) && store.status(key).failure.is_none(),
        )
    }

    pub(in crate::gpui_frontend) fn save_note_form_attached_size(
        &mut self,
        id: gpui::EntityId,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.form_host_by_id(id, cx) else {
            return;
        };
        let kind = host.window.kind;
        let Some(key) = kind.geometry_key() else {
            return;
        };
        let Some(mount) = host.attached_mount() else {
            return;
        };
        if !self.floating_workspace.is_mounted(host.key(), mount) {
            return;
        }
        let result = self
            .utility_size_store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set_preferred_size(key, size);
        match result {
            Ok(revision) => {
                self.note_form_pending_size[kind.index()] =
                    Some(PendingFormSize { size, revision });
                self.start_utility_size_ack_poll(cx);
            }
            Err(error) => {
                tracing::warn!(%error, form = kind.title(), "Could not save Note Editor form attached size")
            }
        }
    }

    fn note_form_reset_owner(
        &self, editor_id: gpui::EntityId, kind: ChildKind, cx: &App,
    ) -> Option<FormResetOwner> {
        if self.restart_admission.is_fenced() { return None; }
        let editor = self.note_editors.editors.values().find(|editor| editor.entity_id() == editor_id)?;
        let note = editor.read(cx);
        let native = note.native?;
        if !note.open || !note.mount.is_current() || note.transition_pending || note.admission.is_fenced()
            || !native_window_is_valid(native)
        { return None; }
        let parent_current = match note.presentation {
            note_editor_host::Presentation::Docked => {
                self.root_window == Some(note.host) && self.native_window == Some(native)
                    && self.floating_workspace.is_mounted(note.floating_key, note.floating_mount)
            }
            note_editor_host::Presentation::Popout => note.host_receipt().is_some_and(|host| {
                note.native_host_liveness.as_ref().is_some_and(|(issued, live)| *issued == host && live.load(Ordering::Acquire))
                    && self.inherited_note_host_current(note_editor_host::InheritedSource { key: host.key, native, host }, cx)
            }),
        };
        if !parent_current { return None; }
        let host = note.child_forms.get(kind)?;
        let form = host.view.read(cx);
        let geometry = host.geometry.as_ref()?;
        let key = kind.geometry_key()?;
        if !host.window.popout || host.dock.is_some() || host.window.kind != kind || host.window.form != host.view.entity_id()
            || form.kind != kind || !form.popout || form.rehosting || form.generation != host.window.generation
            || form.editor.upgrade().is_none_or(|parent| parent.entity_id() != editor_id)
            || !form.basis.mount.is_current() || !form.basis.mount.matches(&note.mount)
            || geometry.window != host.window || !native_window_is_valid(host.window.native)
            || !geometry.observer.reset_owner_current(key, host.window.native, &geometry.observer.receipt)
        { return None; }
        Some(FormResetOwner {
            parent: FormResetParent { editor: editor_id, mount: note.mount.clone(), presentation: note.presentation_epoch,
                window: note.host.window_id(), native },
            window: host.window, observer: geometry.observer.receipt.clone(),
        })
    }

    fn with_note_form_reset_geometry<R>(
        &self, owner: &FormResetOwner, cx: &mut Context<Self>, f: impl FnOnce(&mut utility_host::ShellGeometry) -> R,
    ) -> Option<R> {
        let editor = self.note_editors.editors.values().find(|editor| editor.entity_id() == owner.parent.editor)?.clone();
        editor.update(cx, |note, _| {
            let host = note.child_forms.slot(owner.window.kind).as_mut()?;
            let geometry = host.geometry.as_mut()?;
            if host.window != owner.window || geometry.window != owner.window
                || !geometry.observer.receipt.matches(&owner.observer) || !owner.observer.is_current()
            { return None; }
            Some(f(&mut geometry.observer))
        })
    }

    fn prepare_note_form_native_reset(
        &mut self, owner: &FormResetOwner, key: UtilityToolKey, revision: UtilitySizeRevision, cx: &mut Context<Self>,
    ) -> Option<(CheckedNativeWindow, multi_launcher::utility_geometry_binding::NativeGeometrySuppression)> {
        let current = self.note_form_reset_owner(owner.parent.editor, owner.window.kind, cx)?;
        if !owner.matches_current(&current) { return None; }
        let target = checked_geometry_target(owner.window.native)?;
        if !owner.window.handle.update(cx, |_, window, _| {
            checked_native_window(window).ok().flatten() == Some(owner.window.native)
        }).unwrap_or(false) { return None; }
        self.with_note_form_reset_geometry(owner, cx, |geometry| geometry.clear_pending_reset(revision))?;
        // All forms sharing this key can contribute a newer native size.
        self.drain_note_form_geometry(cx);
        let current = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_current_accepted_native_reset(key, revision);
        if !current { return None; }
        let suppression = self.with_note_form_reset_geometry(owner, cx, |geometry| geometry.prepare_reset(revision))??;
        Some((target, suppression))
    }

    fn schedule_note_form_reset_owner(
        &mut self, owner: FormResetOwner, key: UtilityToolKey, revision: UtilitySizeRevision, cx: &mut Context<Self>,
    ) {
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let prepared = root.update(cx, |root, cx| root.prepare_note_form_native_reset(&owner, key, revision, cx)).ok().flatten();
            let Some((target, suppression)) = prepared else { return; };
            let result = multi_launcher::utility_geometry_binding::reset_native_window_client_size(
                target, (DEFAULT_SIZE.width, DEFAULT_SIZE.height), (MIN_SIZE.width, MIN_SIZE.height), 1.0,
            );
            drop(suppression);
            if let Err(error) = result {
                tracing::warn!(%error, form = owner.window.kind.title(), "Could not reset Note Editor form window size");
            }
        }).detach();
    }

    pub(in crate::gpui_frontend) fn schedule_note_form_native_reset(
        &mut self, key: UtilityToolKey, revision: UtilitySizeRevision, cx: &mut Context<Self>,
    ) {
        let Some(kind) = ChildKind::ALL.into_iter().find(|kind| kind.geometry_key() == Some(key)) else { return; };
        let owners = self.note_editors.editors.values()
            .filter_map(|editor| self.note_form_reset_owner(editor.entity_id(), kind, cx)).collect::<Vec<_>>();
        for owner in owners { self.schedule_note_form_reset_owner(owner, key, revision, cx); }
    }

    pub(in crate::gpui_frontend) fn drain_note_form_geometry(&mut self, cx: &mut Context<Self>) {
        let mut pending = false;
        let mut resets = Vec::new();
        let editors = self.note_editors.editors.values().cloned().collect::<Vec<_>>();
        for editor in editors {
            let id = editor.entity_id();
            editor.update(cx, |note, _| {
                for kind in ChildKind::ALL {
                    let Some(host) = note.child_forms.slot(kind).as_mut() else { continue; };
                    let Some(geometry) = host.geometry.as_mut() else { continue; };
                    pending |= geometry.drain(host.window);
                    if form_geometry_mount_current(geometry.window == host.window, host.window.popout, &geometry.observer.receipt)
                        && let Some(revision) = geometry.observer.take_ready_reset()
                    { resets.push((id, kind, revision)); }
                }
            });
        }
        if pending {
            self.start_utility_size_ack_poll(cx);
        }
        for (id, kind, revision) in resets {
            if let (Some(owner), Some(key)) = (self.note_form_reset_owner(id, kind, cx), kind.geometry_key()) {
                self.schedule_note_form_reset_owner(owner, key, revision, cx);
            }
        }
    }

    pub(in crate::gpui_frontend) fn form_host_by_id<'a>(
        &self,
        id: gpui::EntityId,
        cx: &'a App,
    ) -> Option<&'a FormHost> {
        let (owner, kind) = self.form_owner(id, cx)?;
        owner.read(cx).child_forms.get(kind)
    }

    fn form_owner(&self, id: gpui::EntityId, cx: &App) -> Option<(Entity<NoteEditor>, ChildKind)> {
        self.note_editors.editors.values().find_map(|editor| {
            editor
                .read(cx)
                .child_forms
                .iter()
                .find(|host| host.view.entity_id() == id)
                .map(|host| (editor.clone(), host.window.kind))
        })
    }

    fn form_dock_owner(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> Option<(Entity<NoteEditor>, ChildKind, FormReveal)> {
        if self
            .root_window
            .is_none_or(|root| root.window_id() != window)
        {
            return None;
        }
        self.note_editors.editors.values().find_map(|owner| {
            let editor = owner.read(cx);
            editor.child_forms.iter().find_map(|host| {
                let dock = host.dock.as_ref()?;
                let destination_current = match dock.action {
                    FormReveal::Dock { .. } => true,
                    FormReveal::Close {
                        parent_presentation,
                    } => {
                        editor.host == dock.target
                            && editor.presentation_epoch == parent_presentation
                            && !editor.transition_pending
                    }
                };
                (editor.open
                    && host.window.popout
                    && dock.target.window_id() == window
                    && dock.receipt.matches(receipt)
                    && dock.receipt.is_current()
                    && destination_current)
                    .then(|| (owner.clone(), host.window.kind, dock.action))
            })
        })
    }

    pub(in crate::gpui_frontend) fn note_form_dock_current(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> bool {
        self.form_dock_owner(receipt, window, cx).is_some()
    }

    pub(in crate::gpui_frontend) fn focus_note_form_dock(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some((owner, kind, action)) =
            self.form_dock_owner(receipt, window.window_handle().window_id(), cx)
        else {
            return false;
        };
        match action {
            FormReveal::Dock { .. } => {
                let Some(host) = owner.read(cx).child_forms.get(kind) else {
                    return false;
                };
                let view = host.view.read(cx);
                let focus = if view.collapsed {
                    view.title_focus.clone()
                } else {
                    view.focus.clone()
                };
                focus.focus(window, cx);
                focus.is_focused(window)
            }
            FormReveal::Close { .. } => {
                self.floating_workspace.raise(owner.read(cx).floating_key);
                owner.update(cx, |editor, cx| {
                    editor.focus_content(window, cx);
                    editor.owns_focus(window, cx)
                })
            }
        }
    }

    pub(in crate::gpui_frontend) fn focus_note_form(
        &self,
        id: gpui::EntityId,
        resize: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(host) = self
            .form_host_by_id(id, cx)
            .filter(|host| host.attached_mount().is_some())
        {
            let view = host.view.read(cx);
            let focus = if resize {
                view.resize_focus.clone()
            } else if view.collapsed {
                view.title_focus.clone()
            } else {
                view.focus.clone()
            };
            if resize || !focus.contains_focused(window, cx) {
                focus.focus(window, cx);
            }
        }
    }

    pub(in crate::gpui_frontend) fn note_form_resize_focused(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.form_host_by_id(id, cx).is_some_and(|host| {
            host.attached_mount().is_some() && host.view.read(cx).resize_focus.is_focused(window)
        })
    }

    pub(in crate::gpui_frontend) fn note_form_owns_focus(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.form_host_by_id(id, cx).is_some_and(|host| {
            let view = host.view.read(cx);
            host.attached_mount().is_some()
                && (if view.kind == ChildKind::Table {
                    view.focus.contains_focused(window, cx) || view.resize_focus.is_focused(window)
                } else {
                    view.owns_focus(window, cx)
                })
        })
    }

    pub(in crate::gpui_frontend) fn render_note_form(
        &mut self,
        id: gpui::EntityId,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let host = self.form_host_by_id(id, cx)?;
        let kind = host.window.kind;
        let mount = host.attached_mount()?;
        let key = host.key();
        let view = host.view.clone();
        let state = view.read(cx);
        let resize_focus = state.resize_focus.clone();
        let link_form = kind != ChildKind::Table;
        let collapsed = link_form && state.collapsed;
        let focused = if link_form {
            state.owns_focus(window, cx)
        } else {
            state.focus.contains_focused(window, cx) || resize_focus.is_focused(window)
        };
        let viewport = self
            .root_body_viewport
            .unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
        let preferred = self.floating_workspace.preferred_size(key, DEFAULT_SIZE);
        let fitted = self
            .floating_workspace
            .fitted_rect(key, preferred, viewport)?;
        let visible = if collapsed {
            fitted.fit_title_only(FORM_TITLE_HEIGHT, viewport)
        } else {
            fitted
        };
        let movement = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Move)?;
        let resizing = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Resize)?;
        let title = if link_form {
            let title_focus = state.title_focus.clone();
            let title_view = view.clone();
            let title_for_escape = title_focus.clone();
            let escape_view = view.clone();
            let collapse = Button::new(("note-child-form-collapse", id))
                .label(if collapsed { "▶" } else { "▼" })
                .accessibility_label(if collapsed {
                    format!("Expand {}", kind.title())
                } else {
                    format!("Collapse {}", kind.title())
                })
                .small()
                .ghost()
                .text_size(px(metrics.body_text_size))
                .w(px(28.))
                .track_focus(&title_focus)
                .tab_stop(true)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root
                        .form_host_by_id(id, cx)
                        .and_then(FormHost::attached_mount)
                        == Some(mount)
                    {
                        title_view.update(cx, |form, cx| form.toggle_collapsed(window, cx));
                    }
                }));
            let close_view = view.clone();
            let close = Button::new(("note-child-form-close", id))
                .label("×")
                .accessibility_label(format!("Close {}", kind.title()))
                .small()
                .ghost()
                .text_size(px(metrics.body_text_size))
                .w(px(28.))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root
                        .form_host_by_id(id, cx)
                        .and_then(FormHost::attached_mount)
                        == Some(mount)
                    {
                        close_view.update(cx, |form, cx| form.cancel(window, cx));
                    }
                }));
            div()
                .id(("note-child-form-titlebar", id))
                .flex()
                .flex_shrink_0()
                .w_full()
                .h(px(FORM_TITLE_HEIGHT))
                .items_center()
                .bg(appearance::to_hsla(if focused {
                    palette.control_active_fill
                } else {
                    palette.panel_surface
                }))
                .text_color(appearance::to_hsla(palette.primary_text))
                .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape"
                        && event.keystroke.modifiers == Modifiers::default()
                        && !event.is_held
                        && title_for_escape.is_focused(window)
                        && root
                            .form_host_by_id(id, cx)
                            .and_then(FormHost::attached_mount)
                            == Some(mount)
                    {
                        escape_view.update(cx, |form, cx| form.cancel(window, cx));
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }))
                .child(collapse)
                .child(floating_workspace::pointer_region(
                    div()
                        .id(("note-child-form-title", id))
                        .flex()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .child(
                            Label::new(kind.title())
                                .text_size(px(metrics.heading_text_size))
                                .truncate(),
                        ),
                    movement,
                    if collapsed {
                        visible.drag_visible_size()
                    } else {
                        fitted
                    },
                    cx,
                ))
                .child(close)
                .into_any_element()
        } else {
            let title = div()
                .id(("note-table-title", id))
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .child(Label::new(kind.title()).text_size(px(metrics.heading_text_size)));
            let close_view = view.clone();
            div()
                .flex()
                .flex_shrink_0()
                .h(px(36.))
                .items_center()
                .px_2()
                .child(floating_workspace::pointer_region(
                    title, movement, fitted, cx,
                ))
                .child(
                    Button::new(("note-table-close", id))
                        .label("×")
                        .accessibility_label(format!("Close {}", kind.title()))
                        .tab_stop(false)
                        .on_click(cx.listener(move |root, _, window, cx| {
                            if root
                                .form_host_by_id(id, cx)
                                .and_then(FormHost::attached_mount)
                                == Some(mount)
                            {
                                close_view.update(cx, |form, cx| form.cancel(window, cx));
                            }
                        })),
                )
                .into_any_element()
        };
        let grip = div()
            .id(("note-table-resize", id))
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .track_focus(&resize_focus)
            .tab_index(0)
            .role(Role::Button)
            .aria_label(format!("Resize {}", kind.title()))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        key,
                        mount,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .child(Label::new("↘"));
        let body = div().relative().flex().flex_1().min_h(px(0.)).min_w(px(0.));
        let body = if collapsed {
            body
        } else {
            body.child(view.clone())
                .child(floating_workspace::pointer_region(
                    grip, resizing, fitted, cx,
                ))
        };
        Some(
            floating_workspace::floating_frame(
                SharedString::from(format!("note-editor-form-{id}")),
                kind.title(),
                if link_form {
                    visible.relative_to(self.root_scroll.bounds().origin)
                } else {
                    visible
                },
                appearance::to_hsla(if link_form {
                    palette.window_surface
                } else {
                    palette.panel_surface
                }),
                appearance::to_hsla(if focused {
                    palette.focus
                } else {
                    palette.control_border
                }),
                metrics.corner_radius,
                title,
                body,
            )
            .capture_any_mouse_down(
                cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, _, window, cx| {
                    root.raise_floating_workspace_window(key, mount, window, cx)
                }),
            )
            .on_drag_move(cx.listener(
                move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                    let payload = event.drag(cx).clone();
                    root.update_floating_workspace_pointer_drag(
                        key,
                        &payload,
                        event.event.position,
                        cx,
                    );
                },
            ))
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ChildKind, DEFAULT_SIZE, FloatingRect, MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION, MIN_SIZE,
        PendingFormSize, begin_form_submit, dimension, dimension_step, effective_form_size,
        form_geometry_mount_current, form_window_matches, initial_form_position,
        prepare_insert_link, table_dimension_drag,
    };
    use crate::gpui_frontend::utility_mount::MountOwner;
    use gpui_kit::{EntityId, WindowId, point, px};
    use multi_launcher::settings::{
        PreferredWindowSize, UtilitySizePreference, UtilitySizeRevision,
    };

    #[test]
    fn custom_table_submit_is_single_and_refuses_transfer() {
        let mut submitting = false;
        assert!(!begin_form_submit(&mut submitting, true));
        assert!(begin_form_submit(&mut submitting, false));
        assert!(!begin_form_submit(&mut submitting, false));
        submitting = false;
        assert!(begin_form_submit(&mut submitting, false));
    }

    #[test]
    fn custom_table_receipt_refuses_replaced_form_and_previous_window_generation() {
        let original = (ChildKind::Table, EntityId::from(7), 1, WindowId::from(3));
        assert!(form_window_matches(original, original));
        assert!(!form_window_matches(
            (original.0, EntityId::from(8), 1, original.3),
            original
        ));
        assert!(!form_window_matches(
            (original.0, original.1, 2, WindowId::from(4)),
            original
        ));
        assert!(!form_window_matches(
            (original.0, original.1, 2, original.3),
            original
        ));
        assert!(!form_window_matches(
            (ChildKind::InsertLink, original.1, original.2, original.3),
            original
        ));
    }

    #[test]
    fn note_child_form_kinds_keep_independent_slot_and_geometry_identities() {
        let table = ChildKind::Table;
        let link = ChildKind::InsertLink;
        assert_ne!(table.index(), link.index());
        assert_eq!(
            table.geometry_key().unwrap().as_str(),
            "note-custom-table-builder"
        );
        assert_eq!(link.geometry_key().unwrap().as_str(), "note-insert-link");
        let link_new = ChildKind::LinkNew;
        assert_ne!(link_new.index(), table.index());
        assert_ne!(link_new.index(), link.index());
        assert_eq!(link_new.geometry_key().unwrap().as_str(), "note-link-new");
    }

    #[test]
    fn note_link_forms_open_below_their_note_and_table_placement_stays_unchanged() {
        let note = FloatingRect {
            x: 17.0,
            y: 47.0,
            width: 420.0,
            height: 320.0,
        };
        assert_eq!(
            initial_form_position(ChildKind::InsertLink, Some(note), 937.0),
            Some((17.0, 383.0))
        );
        assert_eq!(
            initial_form_position(ChildKind::LinkNew, Some(note), 937.0),
            Some((17.0, 383.0))
        );
        assert_eq!(
            initial_form_position(ChildKind::Table, Some(note), 937.0),
            Some((20.0, 457.0))
        );
    }

    #[test]
    fn insert_link_preserves_unicode_selection_and_empty_text_falls_back_to_it() {
        let source = "a é🙂 b";
        let edit = prepare_insert_link(source, 2..8, "", "https://example.com/a").unwrap();
        assert_eq!(
            edit.apply(source).unwrap().source,
            "a [é🙂](https://example.com/a) b"
        );
        let edit = prepare_insert_link(source, 2..8, "replacement", "some url").unwrap();
        assert_eq!(
            edit.apply(source).unwrap().source,
            "a [replacement](some url) b"
        );
        assert!(edit.apply("a changed source").is_err());
        assert!(prepare_insert_link(source, 3..8, "text", "url").is_err());
    }

    #[test]
    fn custom_table_dimension_keys_keep_stock_bounds() {
        assert_eq!(dimension_step(1, -1), 1);
        assert_eq!(dimension_step(2, 1), 3);
        let max = MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION;
        assert_eq!(dimension_step(max, 1), max);
    }

    #[test]
    fn custom_table_dimension_drag_uses_integral_stock_motion_and_bounds() {
        let origin = point(px(0.), px(0.));
        let mut columns = table_dimension_drag(origin, 10);
        assert_eq!(columns.update(point(px(4.), px(0.)), true, false, 1.), None);
        assert!(columns.is_click(point(px(4.), px(0.)), true));
        assert_eq!(
            columns.update(point(px(8.), px(0.)), true, false, 1.),
            Some(11.)
        );
        assert!(!columns.is_click(point(px(8.), px(0.)), true));
        assert_eq!(
            columns.update(point(px(8.), px(-8.)), true, false, 2.),
            Some(13.)
        );
        assert_eq!(
            columns.update(point(px(48.), px(-8.)), true, true, 2.),
            Some(14.)
        );

        let mut rows = table_dimension_drag(origin, 2);
        assert_eq!(
            rows.update(point(px(-80.), px(0.)), true, false, 1.),
            Some(1.)
        );
        let mut columns = table_dimension_drag(origin, MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION - 1);
        assert_eq!(
            columns.update(point(px(80.), px(0.)), true, false, 1.),
            Some(MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION as f64)
        );
    }

    #[test]
    fn custom_table_dimension_text_matches_stock_parse_and_clamp() {
        assert_eq!(dimension(""), None);
        assert_eq!(dimension("NaN"), None);
        assert_eq!(dimension("−4"), Some(1));
        assert_eq!(dimension("1 2"), Some(12));
        assert_eq!(
            dimension("99999"),
            Some(MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION)
        );
    }

    #[test]
    fn custom_table_attached_size_uses_pending_resize_until_current_acknowledgement() {
        let committed = PreferredWindowSize {
            width: 600.,
            height: 450.,
        };
        let pending = PendingFormSize {
            size: PreferredWindowSize {
                width: 740.,
                height: 530.,
            },
            revision: UtilitySizeRevision(8),
        };
        let preference = UtilitySizePreference::Preferred(committed);
        assert_eq!(
            effective_form_size(
                preference,
                Some(pending),
                Some(UtilitySizeRevision(7)),
                true
            ),
            pending.size
        );
        assert_eq!(
            effective_form_size(
                preference,
                Some(pending),
                Some(UtilitySizeRevision(8)),
                true
            ),
            committed
        );
        assert_eq!(
            effective_form_size(
                UtilitySizePreference::Reset,
                Some(pending),
                Some(UtilitySizeRevision(9)),
                false
            ),
            DEFAULT_SIZE
        );
        let undersized = PreferredWindowSize {
            width: 100.,
            height: 90.,
        };
        assert_eq!(
            effective_form_size(
                UtilitySizePreference::Preferred(undersized),
                None,
                None,
                false
            ),
            MIN_SIZE
        );
    }

    #[test]
    fn custom_table_geometry_rejects_other_hosts_and_retired_native_receipts() {
        let owner = MountOwner::default();
        let previous = owner.attach();
        assert!(form_geometry_mount_current(true, true, &previous));
        let current = owner.attach();
        assert!(!form_geometry_mount_current(true, true, &previous));
        assert!(!form_geometry_mount_current(false, true, &current));
        assert!(!form_geometry_mount_current(true, false, &current));
        owner.retire();
        assert!(!form_geometry_mount_current(true, true, &current));
    }

    #[::core::prelude::v1::test]
    fn form_reset_parent_requires_exact_editor_mount_presentation_and_native_host() {
        use super::FormResetParent;
        use crate::gpui_frontend::{ForegroundIdentity, NativeWindow};
        let owner = MountOwner::default();
        let parent = FormResetParent {
            editor: EntityId::from(7), mount: owner.attach(), presentation: 3,
            window: WindowId::from(4),
            native: NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } },
        };
        assert!(parent.matches_current(&parent));
        assert!(!parent.matches_current(&FormResetParent { editor: EntityId::from(8), ..parent.clone() }));
        assert!(!parent.matches_current(&FormResetParent { presentation: 4, ..parent.clone() }));
        assert!(!parent.matches_current(&FormResetParent { window: WindowId::from(5), ..parent.clone() }));
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 9, process_id: 2, thread_id: 3 } };
        assert!(!parent.matches_current(&FormResetParent { native, ..parent.clone() }));
        let observer_owner = MountOwner::default();
        let observer = observer_owner.attach();
        assert!(form_geometry_mount_current(true, true, &observer));
        let replacement = owner.attach();
        assert!(!parent.matches_current(&FormResetParent { mount: replacement, ..parent.clone() }));
        assert!(form_geometry_mount_current(true, true, &observer));
        observer_owner.retire();
        assert!(!form_geometry_mount_current(true, true, &observer));
    }
}
