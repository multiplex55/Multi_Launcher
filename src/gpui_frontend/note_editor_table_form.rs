use super::number_drag::{NumberDrag, Precision, number_drag_area};
use super::*;
use multi_launcher::notes_markdown::{
    MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION, prepare_insert_table_with_rows,
};
use multi_launcher::settings::{UtilitySizePreference, UtilitySizeRevision, UtilityToolKey};
use std::ops::Range;

const TITLE: &str = "Insert custom Markdown table";
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 460.,
    height: 460.,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 220.,
};

#[derive(Clone)]
struct TableBasis {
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
struct TableWindow {
    handle: AnyWindowHandle,
    native: NativeWindow,
    form: gpui::EntityId,
    generation: u64,
    popout: bool,
}

struct TableDock {
    _owner: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    target: AnyWindowHandle,
    action: TableReveal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TableReveal {
    Dock { focused: Option<usize> },
    Close { parent_presentation: u64 },
}

pub(in crate::gpui_frontend) struct TableHost {
    view: Entity<TableForm>,
    window: TableWindow,
    dock: Option<TableDock>,
    geometry: Option<TableNativeGeometry>,
}

struct TableNativeGeometry {
    window: TableWindow,
    owner: utility_mount::MountOwner,
    observer: utility_host::ShellGeometry,
    store: Arc<Mutex<UtilitySizeStore>>,
}

impl Drop for TableNativeGeometry {
    fn drop(&mut self) {
        self.owner.retire();
    }
}

impl TableNativeGeometry {
    fn drain(&self, expected: TableWindow) -> bool {
        if !table_geometry_mount_current(
            self.window == expected,
            expected.popout,
            &self.observer.receipt,
        ) {
            return false;
        }
        let Some((sample, factory)) = self.observer.take() else {
            return false;
        };
        let Some(key) = table_key() else { return false };
        let mut store = self
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let factory = factory.filter(|_| store.effective_native_geometry(key).is_none());
        match store.observe_native_geometry(key, sample, factory) {
            Ok(revision) => revision.is_some(),
            Err(error) => {
                tracing::warn!(%error, "Could not save custom table form native geometry");
                false
            }
        }
    }
}

fn table_geometry_mount_current(
    exact: bool,
    popout: bool,
    receipt: &utility_mount::MountReceipt,
) -> bool {
    exact && utility_host::shell_geometry_mount_is_current(popout, receipt)
}

#[derive(Clone, Copy)]
pub(in crate::gpui_frontend) struct PendingTableSize {
    size: PreferredWindowSize,
    revision: UtilitySizeRevision,
}

fn effective_table_size(
    preference: UtilitySizePreference,
    pending: Option<PendingTableSize>,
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

impl TableHost {
    fn key(&self) -> FloatingWindowKey {
        FloatingWindowKey::NoteTable(self.view.entity_id())
    }

    pub(in crate::gpui_frontend) fn attached_mount(&self) -> Option<MountIdentity> {
        (!self.window.popout).then_some(MountIdentity {
            generation: self.window.generation,
            session_epoch: 1,
        })
    }
}

use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

struct TableForm {
    editor: WeakEntity<NoteEditor>,
    basis: TableBasis,
    generation: u64,
    popout: bool,
    submitting: bool,
    rehosting: bool,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    last_field: Option<usize>,
    restored_dimension_focus: Option<gpui::EntityId>,
    dimensions: TableDimensions,
    dimension_drag: Option<DimensionDrag>,
    columns: Entity<InputState>,
    rows: Entity<InputState>,
    headers: Vec<Entity<InputState>>,
    error: Option<String>,
    _dimension_subscriptions: [Subscription; 2],
    _dimension_activation: Subscription,
    field_focus_subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DimensionField {
    Columns,
    Rows,
}

struct DimensionDrag {
    field: DimensionField,
    host: TableWindow,
    motion: NumberDrag,
}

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
        if !self.markdown_menu_available() || !self.current(window, cx) {
            return;
        }
        let input = self.body.read(cx);
        if input.value() != source || input.selected_range() != range {
            return;
        }
        let reversed = input.is_selection_reversed();

        let Some(native) = self.native else { return };
        let inherited_popout = self.presentation == note_editor_host::Presentation::Popout;
        let popout = inherited_popout
            || self.root.upgrade().is_some_and(|root| {
                table_key().is_some_and(|key| {
                    root.read(cx).utility_presentations.preference(key)
                        == Some(RememberedPresentation::Popout)
                })
            });
        if let Some(host) = self.table_form.as_ref() {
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
                self.take_table_window(cx);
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
                self.pop_table_form(receipt, focused, cx);
                return;
            } else {
                let focus = host.view.read(cx).focus.clone();
                focus.focus(window, cx);
                self.mount_table_form(cx);
                return;
            }
        }

        let basis = TableBasis {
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
            let opened = gpui_kit::open_window(table_window_options(cx), cx, move |window, app| {
                watch_table_close(close_owner, window, app);
                app.new(|cx| TableForm::new(editor, basis, true, window, cx))
            });
            let Ok((handle, view)) = opened else {
                self.message = Some("Could not open the custom table form.".into());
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
                self.message = Some("Could not verify the custom table window.".into());
                cx.notify();
                return;
            };
            let window = TableWindow {
                handle,
                native,
                form: view.entity_id(),
                generation: 1,
                popout: true,
            };
            self.table_form = Some(TableHost {
                window,
                view,
                dock: None,
                geometry: self.attach_table_geometry(window, cx),
            });
            self.remember_table_presentation(RememberedPresentation::Popout, cx);
        } else {
            let view = cx.new(|cx| TableForm::new(editor, basis, false, window, cx));
            self.table_form = Some(TableHost {
                window: TableWindow {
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
            self.mount_table_form(cx);
        }
        cx.notify();
    }
}

pub(in crate::gpui_frontend) fn table_key() -> Option<UtilityToolKey> {
    UtilityToolKey::parse("note-custom-table-builder").ok()
}

fn table_window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            size(px(DEFAULT_SIZE.width), px(DEFAULT_SIZE.height)),
            cx,
        )),
        window_min_size: Some(size(px(MIN_SIZE.width), px(MIN_SIZE.height))),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn watch_table_close(editor: WeakEntity<NoteEditor>, window: &mut Window, app: &mut App) {
    window.on_window_should_close(app, move |window, app| {
        let id = window.window_handle().window_id();
        let native = checked_native_window(window).ok().flatten();
        let expected = editor.upgrade().and_then(|owner| {
            let host = owner.read(app).table_form.as_ref()?;
            (host.window.popout
                && host.window.handle.window_id() == id
                && Some(host.window.native) == native)
                .then_some(host.window)
        });
        if let Some(expected) = expected
            && table_source_foreground(expected, window, app)
        {
            let editor = editor.clone();
            window.defer(app, move |window, app| {
                finish_table_action(editor, expected, window, app)
            });
            return false;
        }
        let _ = editor.update(app, |editor, cx| {
            if editor
                .table_form
                .as_ref()
                .is_some_and(|host| Some(host.window) == expected)
            {
                editor.take_table_window(cx);
            }
        });
        true
    });
}

impl TableForm {
    fn new(
        editor: WeakEntity<NoteEditor>,
        basis: TableBasis,
        popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = TableDraft {
            columns: "2".into(),
            rows: "1".into(),
            headers: vec!["Column 1".into(), "Column 2".into()],
        };
        let (columns, rows, headers, subscriptions, field_focus_subscriptions) =
            Self::inputs(draft, window, cx);
        let focus = cx.focus_handle();
        let activation = Self::observe_dimension_activation(window, cx);
        focus.focus(window, cx);
        Self {
            editor,
            basis,
            generation: 1,
            popout,
            submitting: false,
            rehosting: false,
            focus,
            resize_focus: cx.focus_handle(),
            last_field: None,
            restored_dimension_focus: None,
            dimensions: TableDimensions {
                columns: 2,
                rows: 1,
            },
            dimension_drag: None,
            columns,
            rows,
            headers,
            error: None,
            _dimension_subscriptions: subscriptions,
            _dimension_activation: activation,
            field_focus_subscriptions,
        }
    }

    fn inputs(
        draft: TableDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (
        Entity<InputState>,
        Entity<InputState>,
        Vec<Entity<InputState>>,
        [Subscription; 2],
        Vec<Subscription>,
    ) {
        let mut number = |value| cx.new(|cx| InputState::new(window, cx).default_value(value));
        let columns = number(draft.columns);
        let rows = number(draft.rows);
        let headers: Vec<_> = draft
            .headers
            .into_iter()
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)))
            .collect();
        let field_focus = std::iter::once(&columns)
            .chain(std::iter::once(&rows))
            .chain(headers.iter())
            .enumerate()
            .map(|(index, field)| Self::track_field_focus(index, field, cx))
            .collect();
        let dimension_subscriptions = [
            Self::track_dimension(DimensionField::Columns, &columns, window, cx),
            Self::track_dimension(DimensionField::Rows, &rows, window, cx),
        ];
        (columns, rows, headers, dimension_subscriptions, field_focus)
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
                if form.dimension_input(field) != input || form.rehosting || form.submitting {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        if let Some(value) = dimension(&input.read(cx).value()) {
                            form.accept_dimension(field, value, window, cx);
                        }
                    }
                    InputEvent::Focus => {
                        if form.restored_dimension_focus.take() != Some(input.entity_id())
                            && input.focus_handle(cx).is_focused(window)
                        {
                            input.update(cx, |input, cx| input.select_all(window, cx));
                        }
                    }
                    InputEvent::PressEnter { .. } => {
                        form.write_dimension(field, form.dimensions.value(field), window, cx);
                        form.focus.focus(window, cx);
                    }
                    InputEvent::Blur => {
                        form.write_dimension(field, form.dimensions.value(field), window, cx);
                    }
                }
            },
        )
    }

    fn observe_dimension_activation(window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.observe_window_activation(window, |form, window, _| {
            if !window.is_window_active() {
                form.dimension_drag = None;
            }
        })
    }

    fn dimension_input(&self, field: DimensionField) -> &Entity<InputState> {
        match field {
            DimensionField::Columns => &self.columns,
            DimensionField::Rows => &self.rows,
        }
    }

    fn accept_dimension(
        &mut self,
        field: DimensionField,
        value: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dimensions.value(field) == value {
            return;
        }
        self.dimensions.accept(field, value);
        if matches!(field, DimensionField::Columns) {
            self.headers.truncate(value);
            self.field_focus_subscriptions.truncate(value + 2);
            while self.headers.len() < value {
                let header = cx.new(|cx| InputState::new(window, cx));
                self.field_focus_subscriptions.push(Self::track_field_focus(
                    self.headers.len() + 2,
                    &header,
                    cx,
                ));
                self.headers.push(header);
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
        let accepted = self.dimension_input(field).update(cx, |input, cx| {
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
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = match field {
            DimensionField::Columns => "note-table-columns",
            DimensionField::Rows => "note-table-rows",
        };
        let input = self.dimension_input(field);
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
                            form.dimension_input(field).entity_id() == input_id
                                && form.start_dimension_drag(field, event.position, window, cx)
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
        self.dimension_drag
            .as_ref()
            .is_some_and(|drag| drag.field == field)
            && self.dimension_input(field).entity_id() == input_id
    }

    fn start_dimension_drag(
        &mut self,
        field: DimensionField,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.submitting
            || self.rehosting
            || self
                .dimension_input(field)
                .focus_handle(cx)
                .is_focused(window)
        {
            return false;
        }
        let Some(host) = self.current(window, cx) else {
            return false;
        };
        self.dimension_drag = Some(DimensionDrag {
            field,
            host,
            motion: table_dimension_drag(position, self.dimensions.value(field)),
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
                            .table_host_by_id(host.form, cx)
                            .is_some_and(|current| current.window == host)
                        {
                            root.floating_workspace
                                .raise(FloatingWindowKey::NoteTable(host.form));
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
        let Some(mut drag) = self.dimension_drag.take() else {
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
        self.dimension_drag = Some(drag);
    }

    fn release_dimension_drag(
        &mut self,
        event: &MouseUpEvent,
        pointer_inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.dimension_drag.take() else {
            return;
        };
        if self.current(window, cx) != Some(drag.host) || self.submitting || self.rehosting {
            return;
        }
        if drag.motion.is_click(event.position, pointer_inside) {
            self.dimension_input(drag.field).update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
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
        std::iter::once(&self.columns)
            .chain(std::iter::once(&self.rows))
            .chain(self.headers.iter())
            .position(|input| input.focus_handle(cx).is_focused(window))
            .or(self
                .last_field
                .filter(|index| *index < self.headers.len() + 2))
    }

    fn rebind(
        &mut self,
        host: TableWindow,
        focused: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let draft = TableDraft {
            columns: self.columns.read(cx).value(),
            rows: self.rows.read(cx).value(),
            headers: self
                .headers
                .iter()
                .map(|header| header.read(cx).value())
                .collect(),
        };
        let (columns, rows, headers, subscriptions, field_focus) = Self::inputs(draft, window, cx);
        let pairs = std::iter::once((&self.columns, &columns))
            .chain(std::iter::once((&self.rows, &rows)))
            .chain(self.headers.iter().zip(&headers));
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
        (
            self.columns,
            self.rows,
            self.headers,
            self._dimension_subscriptions,
        ) = (columns, rows, headers, subscriptions);
        self.field_focus_subscriptions = field_focus;
        self._dimension_activation = Self::observe_dimension_activation(window, cx);
        self.dimension_drag = None;
        self.restored_dimension_focus = focused.and_then(|index| match index {
            0 => Some(self.columns.entity_id()),
            1 => Some(self.rows.entity_id()),
            _ => None,
        });
        self.generation = host.generation;
        self.popout = host.popout;
        self.rehosting = false;
        let focus = focused
            .and_then(|index| {
                std::iter::once(&self.columns)
                    .chain(std::iter::once(&self.rows))
                    .chain(self.headers.iter())
                    .nth(index)
            })
            .map(|input| input.focus_handle(cx))
            .unwrap_or_else(|| self.focus.clone());
        focus.focus(window, cx);
        cx.notify();
        Ok(())
    }
}

impl NoteEditor {
    fn attach_table_geometry(&self, window: TableWindow, cx: &App) -> Option<TableNativeGeometry> {
        let key = table_key()?;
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
            tracing::warn!(%error, "Could not restore custom table form native geometry");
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
            |error| tracing::warn!(%error, "Could not observe custom table form native geometry"),
        )
        .ok()?;
        Some(TableNativeGeometry {
            window,
            owner,
            observer,
            store,
        })
    }

    fn poll_table_geometry(&self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| root.start_utility_size_ack_poll(cx));
        });
    }

    fn remember_table_presentation(&self, presentation: RememberedPresentation, cx: &App) {
        if let (Some(root), Some(key)) = (self.root.upgrade(), table_key()) {
            root.read(cx)
                .utility_presentations
                .remember(key, presentation);
        }
    }

    fn mount_table_form(&self, cx: &mut Context<Self>) {
        let Some(host) = self.table_form.as_ref() else {
            return;
        };
        let Some(mount) = host.attached_mount() else {
            return;
        };
        let key = host.key();
        let root = self.root.clone();
        cx.defer(move |app| {
            let _ = root.update(app, |root, cx| {
                let FloatingWindowKey::NoteTable(id) = key else {
                    return;
                };
                if root
                    .table_host_by_id(id, cx)
                    .and_then(TableHost::attached_mount)
                    != Some(mount)
                {
                    return;
                }
                let height = root
                    .root_body_viewport
                    .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()))
                    .height;
                let initial = (20., (height - DEFAULT_SIZE.height - 20.).max(0.));
                root.floating_workspace
                    .mount_at_initial_position(key, mount, Some(initial));
                let preferred = root.table_attached_preference();
                root.floating_workspace.seed_preferred_size(key, preferred);
                root.floating_workspace.raise(key);
                cx.notify();
            });
        });
    }

    fn remove_table_workspace(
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

    fn pop_table_form(
        &mut self,
        expected: TableWindow,
        focused: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self
            .table_form
            .as_ref()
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
        let opened = gpui_kit::open_window(table_window_options(cx), cx, move |window, app| {
            watch_table_close(editor, window, app);
            entity
        });
        let Ok((handle, _)) = opened else {
            view.update(cx, |form, cx| {
                form.set_error("Could not pop out the custom table form.", cx)
            });
            return;
        };
        let moved = handle
            .update(cx, |_, window, app| {
                let native = checked_native_window(window).ok().flatten()?;
                let next = TableWindow {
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
            let geometry = self.attach_table_geometry(window, cx);
            if let Some(host) = self.table_form.as_mut() {
                host.window = window;
                host.geometry = geometry;
            }
            self.remove_table_workspace(key, true, cx);
            self.remember_table_presentation(RememberedPresentation::Popout, cx);
            cx.notify();
        } else {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            view.update(cx, |form, cx| {
                if form.error.is_none() {
                    form.set_error("Could not verify the custom table window.", cx);
                }
            });
        }
    }

    fn reveal_table_destination(
        &mut self,
        expected: TableWindow,
        action: TableReveal,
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
            .table_form
            .as_mut()
            .filter(|host| host.window == expected && expected.popout && host.dock.is_none())
        else {
            return false;
        };
        if !self.open
            || self.transition_pending
            || (matches!(action, TableReveal::Dock { .. }) && host.view.read(cx).submitting)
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
            utility_mount::UtilityKind::NoteTable,
            gesture,
            receipt.clone(),
        ) else {
            host.view.update(cx, |view, cx| {
                view.set_error("Could not show the launcher for the custom table form.", cx)
            });
            return false;
        };
        host.dock = Some(TableDock {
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
                    TableReveal::Dock { focused } => {
                        note.finish_table_dock(expected, target, &receipt, revision, focused, cx)
                    }
                    TableReveal::Close { .. } => {
                        let exact = note.table_form.as_ref().is_some_and(|host| {
                            host.window == expected
                                && host.dock.as_ref().is_some_and(|dock| {
                                    dock.action == action
                                        && dock.target == target
                                        && dock.receipt.matches(&receipt)
                                })
                        });
                        if exact {
                            note.take_table_window(cx);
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

    fn finish_table_dock(
        &mut self,
        expected: TableWindow,
        target: AnyWindowHandle,
        receipt: &utility_mount::MountReceipt,
        revision: u64,
        focused: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(host) = self.table_form.as_mut().filter(|host| {
            host.window == expected
                && host.dock.as_ref().is_some_and(|dock| {
                    matches!(dock.action, TableReveal::Dock { .. })
                        && dock.target == target
                        && dock.receipt.matches(receipt)
                })
        }) else {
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
                        let next = TableWindow {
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
                self.poll_table_geometry(cx);
            }
            self.mount_table_form(cx);
            self.remember_table_presentation(RememberedPresentation::Docked, cx);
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

    pub(super) fn close_table_form(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.take_table_window(cx) {
            cx.defer(move |app| {
                let _ = host.update(app, |_, window, _| window.remove_window());
            });
        }
    }

    fn take_table_window(&mut self, cx: &mut Context<Self>) -> Option<AnyWindowHandle> {
        let mut host = self.table_form.take()?;
        let key = host.key();
        if host
            .geometry
            .take()
            .is_some_and(|geometry| geometry.drain(host.window))
        {
            self.poll_table_geometry(cx);
        }
        self.remove_table_workspace(key, false, cx);
        cx.notify();
        host.window.popout.then_some(host.window.handle)
    }
}

impl Owner {
    pub(in crate::gpui_frontend) fn table_form_windows(&self, cx: &App) -> Vec<AnyWindowHandle> {
        self.editors
            .values()
            .filter_map(|editor| {
                let host = editor.read(cx).table_form.as_ref()?;
                host.window.popout.then_some(host.window.handle)
            })
            .collect()
    }

    pub(in crate::gpui_frontend) fn take_table_form_windows(
        &self,
        cx: &mut App,
    ) -> Vec<AnyWindowHandle> {
        self.editors
            .values()
            .filter_map(|editor| editor.update(cx, |editor, cx| editor.take_table_window(cx)))
            .collect()
    }
}

impl TableForm {
    fn set_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        cx.notify();
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<TableWindow> {
        let editor = self.editor.upgrade()?;
        let parent = editor.read(cx);
        let host = parent.table_form.as_ref()?;
        if !parent.open
            || parent.admission.is_fenced()
            || !table_window_matches(
                (
                    host.window.form,
                    host.window.generation,
                    host.window.handle.window_id(),
                ),
                (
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
            if !table_source_foreground(expected, window, app) {
                return;
            }
            let _ = editor.update(app, |editor, cx| {
                if expected.popout {
                    editor.reveal_table_destination(expected, TableReveal::Dock { focused }, cx);
                } else {
                    editor.pop_table_form(expected, focused, cx);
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
            if !table_source_foreground(expected, window, app) {
                return;
            }
            finish_table_action(editor, expected, window, app);
        });
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(expected) = self.current(window, cx) else {
            return;
        };
        if !begin_table_submit(&mut self.submitting, self.rehosting) {
            return;
        }
        self.dimension_drag = None;
        for field in [DimensionField::Columns, DimensionField::Rows] {
            let typed = dimension(&self.dimension_input(field).read(cx).value());
            if let Some(value) = typed {
                self.accept_dimension(field, value, window, cx);
            }
        }
        let headers: Vec<_> = self
            .headers
            .iter()
            .map(|input| input.read(cx).value().to_string())
            .collect();
        let result = prepare_insert_table_with_rows(
            &self.basis.source,
            self.basis.range.start,
            &headers,
            self.dimensions.rows,
        )
        .map_err(|error| error.to_string());
        let edit = match result {
            Ok(edit) => edit,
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
            let accepted = table_source_foreground(expected, child_window, app)
                && editor.upgrade().is_some_and(|owner| {
                    let parent = owner.read(app).host;
                    let apply = |window: &mut Window, app: &mut App| {
                        owner.update(app, |editor, cx| {
                            editor.apply_table_form(expected, &basis, edit, window, cx)
                        })
                    };
                    if parent == expected.handle {
                        apply(child_window, app)
                    } else {
                        parent
                            .update(app, |_, window, app| apply(window, app))
                            .unwrap_or(false)
                    }
                });
            if accepted {
                finish_table_action(editor, expected, child_window, app);
            } else {
                let _ = view.update(app, |form, cx| {
                    form.submitting = false;
                    form.set_error(
                        "The note, editor, or selection changed. Close and reopen this form.",
                        cx,
                    );
                });
            }
        });
        cx.notify();
    }
}

fn begin_table_submit(submitting: &mut bool, rehosting: bool) -> bool {
    if rehosting || *submitting {
        return false;
    }
    *submitting = true;
    true
}

fn table_window_matches(
    current: (gpui::EntityId, u64, WindowId),
    issued: (gpui::EntityId, u64, WindowId),
) -> bool {
    current == issued
}

fn table_source_foreground(expected: TableWindow, window: &mut Window, app: &mut App) -> bool {
    expected.handle == window.window_handle()
        && window.is_window_active()
        && checked_native_window(window).ok().flatten() == Some(expected.native)
        && current_foreground_identity() == Some(expected.native.identity)
        && !window.has_active_dialog(app)
}

fn finish_table_action(
    editor: WeakEntity<NoteEditor>,
    expected: TableWindow,
    child: &mut Window,
    app: &mut App,
) {
    let source_current = table_source_foreground(expected, child, app);
    let settled = editor
        .update(app, |editor, cx| {
            if editor
                .table_form
                .as_ref()
                .is_none_or(|host| host.window != expected)
            {
                return None;
            }
            let parent = editor.host;
            if source_current
                && expected.popout
                && editor.presentation == note_editor_host::Presentation::Docked
                && editor.reveal_table_destination(
                    expected,
                    TableReveal::Close {
                        parent_presentation: editor.presentation_epoch,
                    },
                    cx,
                )
            {
                return None;
            }
            editor.take_table_window(cx);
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
    fn apply_table_form(
        &mut self,
        expected: TableWindow,
        basis: &TableBasis,
        edit: PreparedMarkdownEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(host) = self
            .table_form
            .as_ref()
            .filter(|host| host.window == expected && host.dock.is_none())
        else {
            return false;
        };
        if !host.view.read(cx).submitting
            || !self.markdown_menu_available()
            || !basis.mount.matches(&self.mount)
            || !basis.mount.is_current()
            || self.presentation_epoch != basis.presentation
            || self.link_revision.load(Ordering::Acquire) != basis.revision
            || self.note.slug != basis.slug
            || self.note.path != basis.path
            || self.host != window.window_handle()
            || current_foreground_identity() != Some(expected.native.identity)
            || self
                .native
                .is_none_or(|native| checked_native_window(window).ok().flatten() != Some(native))
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(_permit) = self.admission.admit() else {
            return false;
        };
        let applied = self.body.update(cx, |input, cx| {
            if input.value().as_str() != edit.expected_source()
                || input.selected_range() != basis.range
                || input.is_selection_reversed() != basis.reversed
                || input.marked_text_range(window, cx).is_some()
            {
                return false;
            }
            input.set_selected_range(edit.range(), cx);
            input.replace(edit.replacement().to_owned(), window, cx);
            true
        });
        applied
    }
}

impl Render for TableForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("note-table-form")
            .track_focus(&self.focus)
            .capture_action(
                cx.listener(|form, _: &gpui_kit::base::input::Escape, window, cx| {
                    if form.focus.contains_focused(window, cx) {
                        form.cancel(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .capture_key_down(cx.listener(|form, event: &KeyDownEvent, window, cx| {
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
                if let Some(field) = [DimensionField::Columns, DimensionField::Rows]
                    .into_iter()
                    .find(|field| {
                        form.dimension_input(*field)
                            .focus_handle(cx)
                            .is_focused(window)
                    })
                {
                    let next = dimension_step(form.dimensions.value(field), step);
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
                    .child(
                        Button::new("note-table-presentation")
                            .label(if self.popout { "Dock" } else { "Pop out" })
                            .disabled(self.submitting || self.rehosting)
                            .on_click(
                                cx.listener(|form, _, window, cx| form.change_host(window, cx)),
                            ),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .child(Label::new(format!("Note: {}", self.basis.slug))),
                    ),
            )
            .child(
                div()
                    .id("note-table-fields")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_h(px(0.))
                    .flex_1()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Label::new("Columns"))
                            .child(self.dimension_control(DimensionField::Columns, "Columns", cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Label::new("Data rows (excluding header)"))
                            .child(self.dimension_control(DimensionField::Rows, "Data rows", cx)),
                    )
                    .children(self.headers.iter().enumerate().map(|(index, input)| {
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
                    .children(self.error.as_ref().map(|error| Label::new(error.clone()))),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_1()
                    .child(
                        Button::new("note-custom-table-submit")
                            .label("Insert")
                            .disabled(self.submitting || self.rehosting)
                            .on_click(cx.listener(|form, _, window, cx| form.submit(window, cx))),
                    )
                    .child(
                        Button::new("note-custom-table-cancel")
                            .label("Cancel")
                            .disabled(self.submitting)
                            .on_click(cx.listener(|form, _, window, cx| form.cancel(window, cx))),
                    ),
            )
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
    fn table_attached_preference(&self) -> PreferredWindowSize {
        let Some(key) = table_key() else {
            return DEFAULT_SIZE;
        };
        let mut store = self
            .utility_size_store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        store.track_key(key);
        effective_table_size(
            store.preference(key),
            self.note_table_pending_size,
            store.acknowledged_revision(key),
            store.has_local_resize(key) && store.status(key).failure.is_none(),
        )
    }

    pub(in crate::gpui_frontend) fn save_note_table_attached_size(
        &mut self,
        id: gpui::EntityId,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = table_key() else { return };
        let Some(host) = self.table_host_by_id(id, cx) else {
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
                self.note_table_pending_size = Some(PendingTableSize { size, revision });
                self.start_utility_size_ack_poll(cx);
            }
            Err(error) => tracing::warn!(%error, "Could not save custom table form attached size"),
        }
    }

    pub(in crate::gpui_frontend) fn drain_note_table_geometry(&self, cx: &mut Context<Self>) {
        let mut pending = false;
        for editor in self.note_editors.editors.values() {
            if let Some(host) = editor.read(cx).table_form.as_ref()
                && let Some(geometry) = &host.geometry
            {
                pending |= geometry.drain(host.window);
            }
        }
        if pending {
            self.start_utility_size_ack_poll(cx);
        }
    }

    pub(in crate::gpui_frontend) fn table_host_by_id<'a>(
        &self,
        id: gpui::EntityId,
        cx: &'a App,
    ) -> Option<&'a TableHost> {
        self.table_owner(id, cx)?.read(cx).table_form.as_ref()
    }

    fn table_owner(&self, id: gpui::EntityId, cx: &App) -> Option<Entity<NoteEditor>> {
        self.note_editors
            .editors
            .values()
            .find(|editor| {
                editor
                    .read(cx)
                    .table_form
                    .as_ref()
                    .is_some_and(|host| host.view.entity_id() == id)
            })
            .cloned()
    }

    fn table_dock_owner(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> Option<(Entity<NoteEditor>, TableReveal)> {
        if self
            .root_window
            .is_none_or(|root| root.window_id() != window)
        {
            return None;
        }
        self.note_editors.editors.values().find_map(|owner| {
            let editor = owner.read(cx);
            let host = editor.table_form.as_ref()?;
            let dock = host.dock.as_ref()?;
            let destination_current = match dock.action {
                TableReveal::Dock { .. } => true,
                TableReveal::Close {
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
                .then(|| (owner.clone(), dock.action))
        })
    }

    pub(in crate::gpui_frontend) fn note_table_dock_current(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
        cx: &App,
    ) -> bool {
        self.table_dock_owner(receipt, window, cx).is_some()
    }

    pub(in crate::gpui_frontend) fn focus_note_table_dock(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some((owner, action)) =
            self.table_dock_owner(receipt, window.window_handle().window_id(), cx)
        else {
            return false;
        };
        match action {
            TableReveal::Dock { .. } => {
                let Some(host) = owner.read(cx).table_form.as_ref() else {
                    return false;
                };
                let focus = host.view.read(cx).focus.clone();
                focus.focus(window, cx);
                focus.is_focused(window)
            }
            TableReveal::Close { .. } => {
                self.floating_workspace.raise(owner.read(cx).floating_key);
                owner.update(cx, |editor, cx| {
                    editor.focus_content(window, cx);
                    editor.owns_focus(window, cx)
                })
            }
        }
    }

    pub(in crate::gpui_frontend) fn focus_note_table(
        &self,
        id: gpui::EntityId,
        resize: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(host) = self
            .table_host_by_id(id, cx)
            .filter(|host| host.attached_mount().is_some())
        {
            let view = host.view.read(cx);
            let focus = if resize {
                view.resize_focus.clone()
            } else {
                view.focus.clone()
            };
            if resize || !focus.contains_focused(window, cx) {
                focus.focus(window, cx);
            }
        }
    }

    pub(in crate::gpui_frontend) fn note_table_resize_focused(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.table_host_by_id(id, cx).is_some_and(|host| {
            host.attached_mount().is_some() && host.view.read(cx).resize_focus.is_focused(window)
        })
    }

    pub(in crate::gpui_frontend) fn note_table_owns_focus(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.table_host_by_id(id, cx).is_some_and(|host| {
            let view = host.view.read(cx);
            host.attached_mount().is_some()
                && (view.focus.contains_focused(window, cx) || view.resize_focus.is_focused(window))
        })
    }

    pub(in crate::gpui_frontend) fn render_note_table(
        &mut self,
        id: gpui::EntityId,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let host = self.table_host_by_id(id, cx)?;
        let mount = host.attached_mount()?;
        let key = host.key();
        let view = host.view.clone();
        let state = view.read(cx);
        let resize_focus = state.resize_focus.clone();
        let focused = state.focus.contains_focused(window, cx) || resize_focus.is_focused(window);
        let viewport = self
            .root_body_viewport
            .unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
        let preferred = self.floating_workspace.preferred_size(key, DEFAULT_SIZE);
        let fitted = self
            .floating_workspace
            .fitted_rect(key, preferred, viewport)?;
        let movement = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Move)?;
        let resizing = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Resize)?;
        let title = div()
            .id(("note-table-title", id))
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .child(Label::new(TITLE).text_size(px(metrics.heading_text_size)));
        let title = div()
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
                    .accessibility_label("Close custom table form")
                    .tab_stop(false)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if root
                            .table_host_by_id(id, cx)
                            .and_then(TableHost::attached_mount)
                            == Some(mount)
                            && let Some(owner) = root.table_owner(id, cx)
                        {
                            let form = owner
                                .read(cx)
                                .table_form
                                .as_ref()
                                .map(|host| host.view.clone());
                            if let Some(form) = form {
                                form.update(cx, |form, cx| form.cancel(window, cx));
                            }
                        }
                    })),
            );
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
            .aria_label("Resize custom table form")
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
        Some(
            floating_workspace::floating_frame(
                SharedString::from(format!("note-table-form-{id}")),
                TITLE,
                fitted,
                appearance::to_hsla(palette.panel_surface),
                appearance::to_hsla(if focused {
                    palette.focus
                } else {
                    palette.control_border
                }),
                metrics.corner_radius,
                title,
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .child(view)
                    .child(floating_workspace::pointer_region(
                        grip, resizing, fitted, cx,
                    )),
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
        DEFAULT_SIZE, MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION, MIN_SIZE, PendingTableSize,
        begin_table_submit, dimension, dimension_step, effective_table_size, table_dimension_drag,
        table_geometry_mount_current, table_window_matches,
    };
    use crate::gpui_frontend::utility_mount::MountOwner;
    use gpui_kit::{EntityId, WindowId, point, px};
    use multi_launcher::settings::{
        PreferredWindowSize, UtilitySizePreference, UtilitySizeRevision,
    };

    #[test]
    fn custom_table_submit_is_single_and_refuses_transfer() {
        let mut submitting = false;
        assert!(!begin_table_submit(&mut submitting, true));
        assert!(begin_table_submit(&mut submitting, false));
        assert!(!begin_table_submit(&mut submitting, false));
        submitting = false;
        assert!(begin_table_submit(&mut submitting, false));
    }

    #[test]
    fn custom_table_receipt_refuses_replaced_form_and_previous_window_generation() {
        let original = (EntityId::from(7), 1, WindowId::from(3));
        assert!(table_window_matches(original, original));
        assert!(!table_window_matches(
            (EntityId::from(8), 1, original.2),
            original
        ));
        assert!(!table_window_matches(
            (original.0, 2, WindowId::from(4)),
            original
        ));
        assert!(!table_window_matches((original.0, 2, original.2), original));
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
        let pending = PendingTableSize {
            size: PreferredWindowSize {
                width: 740.,
                height: 530.,
            },
            revision: UtilitySizeRevision(8),
        };
        let preference = UtilitySizePreference::Preferred(committed);
        assert_eq!(
            effective_table_size(
                preference,
                Some(pending),
                Some(UtilitySizeRevision(7)),
                true
            ),
            pending.size
        );
        assert_eq!(
            effective_table_size(
                preference,
                Some(pending),
                Some(UtilitySizeRevision(8)),
                true
            ),
            committed
        );
        assert_eq!(
            effective_table_size(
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
            effective_table_size(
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
        assert!(table_geometry_mount_current(true, true, &previous));
        let current = owner.attach();
        assert!(!table_geometry_mount_current(true, true, &previous));
        assert!(!table_geometry_mount_current(false, true, &current));
        assert!(!table_geometry_mount_current(true, false, &current));
        owner.retire();
        assert!(!table_geometry_mount_current(true, true, &current));
    }
}
