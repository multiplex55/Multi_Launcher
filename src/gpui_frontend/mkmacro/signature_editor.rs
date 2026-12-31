//! Author signature metadata in the manager draft. Structural changes replace
//! the field epoch so positional choice callbacks cannot edit a different row.
use super::*;
use multi_launcher::mkmacro::{
    MK_PARAMETER_CHOICE_MAX_OPTIONS, MkMacroOutput, MkMacroParameter, MkParameterInputKind as Kind,
    MkPoint, MkValue, MkValueType as Type,
};

#[derive(Default)]
pub(super) struct Editor {
    epoch: Arc<()>,
    rows: Vec<Row>,
    subscriptions: Vec<Subscription>,
}

struct Row {
    name: Entity<InputState>,
    description: Entity<TextareaState>,
    options: Vec<Entity<InputState>>,
    default: Option<invocation_parameters::Field>,
}

impl Editor {
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.rows.iter().any(|row| {
            row.description.focus_handle(cx).is_focused(window)
                || row
                    .inputs()
                    .any(|field| field.focus_handle(cx).is_focused(window))
        })
    }

    pub(super) fn invalid(&self, cx: &App) -> bool {
        self.rows.iter().any(|row| {
            row.default
                .as_ref()
                .is_some_and(|field| field.value(cx).is_err())
                || row.description.read(cx).has_active_composition()
                || row
                    .inputs()
                    .any(|field| field.read(cx).has_active_composition())
        })
    }

    fn composing(&self, cx: &App) -> bool {
        self.rows.iter().any(|row| {
            row.description.read(cx).has_active_composition()
                || row
                    .inputs()
                    .any(|field| field.read(cx).has_active_composition())
        })
    }

    fn edit_state(&self, cx: &App) -> (bool, Vec<(usize, Type)>) {
        let composing = self.composing(cx);
        let invalid_defaults: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                row.default
                    .as_ref()
                    .filter(|field| field.value(cx).is_err())
                    .map(|field| (i, field.parameter.value_type))
            })
            .collect();
        (composing, invalid_defaults)
    }
}

// Recovery must retire only the affected field. Other partially typed values
// have no representation in the document yet.
fn permits_edit(
    index: usize,
    edit: &Edit,
    composing: bool,
    invalid_defaults: &[(usize, Type)],
) -> bool {
    if composing {
        return false;
    }
    if invalid_defaults.is_empty() {
        return true;
    }
    let Some((_, kind)) = invalid_defaults.iter().find(|(row, _)| *row == index) else {
        return false;
    };
    match edit {
        Edit::Order(ListEdit::Delete) | Edit::Default(None) => true,
        Edit::Type(next) => next != kind,
        _ => false,
    }
}

impl Row {
    fn inputs(&self) -> impl Iterator<Item = &Entity<InputState>> {
        std::iter::once(&self.name)
            .chain(self.options.iter())
            .chain(
                self.default
                    .iter()
                    .flat_map(|field| std::iter::once(&field.input).chain(field.y.iter())),
            )
    }
}

#[derive(Clone)]
struct Receipt {
    owner: u64,
    epoch: Arc<()>,
    mount: utility_mount::MountReceipt,
}

fn current(owner: u64, selected: Option<u64>, issued: &Arc<()>, epoch: &Arc<()>) -> bool {
    selected == Some(owner) && Arc::ptr_eq(issued, epoch)
}

impl Receipt {
    fn bind(owner: u64, editor: &mut Editor, mount: &utility_mount::MountReceipt) -> Self {
        editor.epoch = Arc::new(());
        Self {
            owner,
            epoch: editor.epoch.clone(),
            mount: mount.clone(),
        }
    }

    fn bound(
        &self,
        selected: Option<u64>,
        editor: &Editor,
        mount: &utility_mount::MountReceipt,
    ) -> bool {
        current(self.owner, selected, &self.epoch, &editor.epoch)
            && self.mount.matches(mount)
            && mount.is_current()
    }

    fn valid(&self, manager: &Manager, cx: &App) -> bool {
        self.bound(manager.selected, &manager.signature_editor, &manager.mount)
            && manager.open
            && !manager.rehosting
            && manager.authoring_unblocked(cx)
            && manager.property_presentation.signature_open()
    }
}

#[derive(Clone, Copy, Debug)]
enum ListEdit {
    Up,
    Down,
    Delete,
}

fn rearrange<T>(items: &mut Vec<T>, index: usize, op: ListEdit) -> bool {
    if index >= items.len() {
        return false;
    }
    match op {
        ListEdit::Up if index > 0 => items.swap(index, index - 1),
        ListEdit::Down if index + 1 < items.len() => items.swap(index, index + 1),
        ListEdit::Delete => {
            items.remove(index);
        }
        _ => return false,
    }
    true
}

#[derive(Clone)]
enum Edit {
    Add(bool),
    Order(ListEdit),
    Type(Type),
    Kind(Kind),
    Default(Option<MkValue>),
    AddOption,
    OptionOrder(usize, ListEdit),
}

fn change(doc: &mut MkMacroDocument, owner: u64, row: usize, edit: Edit) -> bool {
    let id = if matches!(edit, Edit::Add(_)) {
        doc.next_signature_id(owner)
    } else {
        None
    };
    let Some(item) = doc.macros.iter_mut().find(|m| m.id == owner) else {
        return false;
    };
    let sig = &mut item.signature;
    if let Edit::Add(output) = edit {
        let Some(id) = id else { return false };
        if output {
            sig.outputs.push(MkMacroOutput {
                id,
                name: format!("output_{}", id.0),
                value_type: Type::String,
                description: String::new(),
            });
        } else {
            sig.parameters.push(MkMacroParameter {
                id,
                name: format!("parameter_{}", id.0),
                value_type: Type::String,
                description: String::new(),
                input_kind: Kind::Text,
                default_value: None,
            });
        }
        return true;
    }
    if row >= sig.parameters.len() {
        let index = row - sig.parameters.len();
        return match edit {
            Edit::Order(op) => rearrange(&mut sig.outputs, index, op),
            Edit::Type(kind) if index < sig.outputs.len() => {
                sig.outputs[index].value_type = kind;
                true
            }
            _ => false,
        };
    }
    if let Edit::Order(op) = edit {
        return rearrange(&mut sig.parameters, row, op);
    }
    let p = &mut sig.parameters[row];
    match edit {
        Edit::Type(kind) => p.value_type = kind,
        Edit::Kind(kind) => p.input_kind = kind,
        Edit::Default(value) => p.default_value = value,
        Edit::AddOption => {
            let Kind::Choice(items) = &mut p.input_kind else {
                return false;
            };
            if items.len() >= MK_PARAMETER_CHOICE_MAX_OPTIONS {
                return false;
            }
            items.push(String::new());
        }
        Edit::OptionOrder(i, op) => {
            let Kind::Choice(items) = &mut p.input_kind else {
                return false;
            };
            return rearrange(items, i, op);
        }
        _ => return false,
    }
    true
}

fn initial(kind: Type) -> MkValue {
    match kind {
        Type::String => MkValue::String(String::new()),
        Type::Number => MkValue::Number(0.),
        Type::Boolean => MkValue::Boolean(false),
        Type::Point => MkValue::Point(MkPoint::default()),
    }
}

impl Manager {
    pub(super) fn install_signature_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.signature_editor = Editor::default();
        let Some(item) = self.selected() else { return };
        let sig = &item.signature;
        let mut rows = Vec::new();
        for (name, description, parameter) in sig
            .parameters
            .iter()
            .map(|p| (&p.name, &p.description, Some(p)))
            .chain(sig.outputs.iter().map(|o| (&o.name, &o.description, None)))
        {
            let name = cx.new(|cx| InputState::new(window, cx).default_value(name.clone()));
            let description = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .default_value(description.clone())
                    .auto_grow(2, 6)
            });
            let mut options = Vec::new();
            if let Some(p) = parameter
                && let Kind::Choice(items) = &p.input_kind
            {
                for text in items {
                    options
                        .push(cx.new(|cx| InputState::new(window, cx).default_value(text.clone())));
                }
            }
            let default = parameter
                .filter(|p| {
                    p.default_value
                        .as_ref()
                        .is_some_and(|v| p.value_type.accepts(v))
                })
                .map(|p| invocation_parameters::Field::new(p.clone(), window, cx));
            let row = Row {
                name,
                description,
                options,
                default,
            };
            rows.push(row);
        }
        self.signature_editor.rows = rows;
        self.rebind_signature_fields(cx);
    }

    pub(super) fn rebind_signature_fields(&mut self, cx: &mut Context<Self>) {
        self.signature_editor.subscriptions.clear();
        let Some(owner) = self.selected else { return };
        let receipt = Receipt::bind(owner, &mut self.signature_editor, &self.mount);
        let mut subscriptions = Vec::new();
        for (index, row) in self.signature_editor.rows.iter().enumerate() {
            for input in row.inputs() {
                let token = receipt.clone();
                subscriptions.push(cx.observe(input, move |view, _, cx| {
                    view.sync_signature_row(&token, index, cx)
                }));
            }
            let token = receipt.clone();
            subscriptions.push(cx.observe(&row.description, move |view, _, cx| {
                view.sync_signature_row(&token, index, cx)
            }));
        }
        self.signature_editor.subscriptions = subscriptions;
    }

    fn sync_signature_row(&mut self, receipt: &Receipt, index: usize, cx: &mut Context<Self>) {
        if !receipt.valid(self, cx) {
            return;
        }
        let Some(row) = self.signature_editor.rows.get(index) else {
            return;
        };
        if row.description.read(cx).has_active_composition()
            || row
                .inputs()
                .any(|field| field.read(cx).has_active_composition())
        {
            return;
        }
        let Some(item) = self.selected() else { return };
        let name = row.name.read(cx).value().to_string();
        let description = row.description.read(cx).value().to_string();
        let sig = &item.signature;
        if let Some(p) = sig.parameters.get(index) {
            let mut next = p.clone();
            next.name = name;
            next.description = description;
            if let Kind::Choice(items) = &mut next.input_kind {
                for (text, field) in items.iter_mut().zip(&row.options) {
                    *text = field.read(cx).value().to_string();
                }
            }
            if let Some(field) = &row.default
                && let Ok(value) = field.value(cx)
            {
                next.default_value = Some(value);
            }
            if next != *p
                && let Some(item) = self.selected_mut()
            {
                item.signature.parameters[index] = next;
            }
        } else {
            let i = index - sig.parameters.len();
            if let Some(o) = sig.outputs.get(i)
                && (o.name != name || o.description != description)
                && let Some(item) = self.selected_mut()
            {
                item.signature.outputs[i].name = name;
                item.signature.outputs[i].description = description;
            }
        }
        cx.notify();
    }

    pub(super) fn signature_editor_view(
        &self,
        item: &MkMacro,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = Receipt {
            owner: item.id,
            epoch: self.signature_editor.epoch.clone(),
            mount: self.mount.clone(),
        };
        let editor = &self.signature_editor;
        let (composing, invalid_defaults) = editor.edit_state(cx);
        let sig = &item.signature;
        let mut panel = div().id("mkmacro-signature-fields").flex().flex_col().gap_2().w_full()
            .child("Parameters are local inputs. Outputs return named values to callers. IDs stay stable when names or order change.");
        let mut serial = 0usize;
        let mut button =
            |index: usize, label: &str, edit: Edit, disabled: bool, cx: &mut Context<Self>| {
                serial += 1;
                let token = receipt.clone();
                let permitted = permits_edit(index, &edit, composing, &invalid_defaults);
                Button::new(("signature-action", serial))
                    .small()
                    .label(label.to_owned())
                    .disabled(locked || disabled || !permitted)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if locked
                            || disabled
                            || !token.valid(view, cx)
                            || !view.live(&token.mount, window)
                            || window.has_active_dialog(cx)
                            || window.has_active_prompt()
                        {
                            return;
                        }
                        let (composing, invalid) = view.signature_editor.edit_state(cx);
                        if !permits_edit(index, &edit, composing, &invalid) {
                            return;
                        }
                        if change(&mut view.draft, token.owner, index, edit.clone()) {
                            if invalid.is_empty() {
                                view.install_signature_editor(window, cx);
                            } else {
                                if matches!(edit, Edit::Order(ListEdit::Delete)) {
                                    view.signature_editor.rows.remove(index);
                                } else {
                                    // A changed type keeps the previous, incompatible
                                    // default in the draft until explicit replacement.
                                    view.signature_editor.rows[index].default = None;
                                }
                                view.rebind_signature_fields(cx);
                            }
                            cx.notify();
                        }
                    }))
            };
        let line = || div().flex().flex_wrap().gap_1().items_center().w_full();
        let input = |field: &Entity<InputState>, caption: String| {
            div()
                .flex_1()
                .min_w(px(90.))
                .child(Input::new(field).aria_label(caption).disabled(locked))
        };
        for output in [false, true] {
            let count = if output {
                sig.outputs.len()
            } else {
                sig.parameters.len()
            };
            let title = if output { "Output" } else { "Parameter" };
            panel = panel.child(format!("{title}s"));
            for i in 0..count {
                let index = if output { sig.parameters.len() + i } else { i };
                let Some(fields) = editor.rows.get(index) else {
                    continue;
                };
                let (id, kind) = if output {
                    (sig.outputs[i].id, sig.outputs[i].value_type)
                } else {
                    (sig.parameters[i].id, sig.parameters[i].value_type)
                };
                let caption = format!("{title} {} · #{}", i + 1, id.0);
                let mut row = div()
                    .id(("signature-definition", index))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w_full()
                    .child(
                        line()
                            .child(caption.clone())
                            .child(button(
                                index,
                                "Move up",
                                Edit::Order(ListEdit::Up),
                                i == 0,
                                cx,
                            ))
                            .child(button(
                                index,
                                "Move down",
                                Edit::Order(ListEdit::Down),
                                i + 1 == count,
                                cx,
                            ))
                            .child(button(
                                index,
                                "Delete",
                                Edit::Order(ListEdit::Delete),
                                false,
                                cx,
                            )),
                    )
                    .child(
                        line()
                            .child("Name")
                            .child(input(&fields.name, format!("{caption} name"))),
                    );
                let mut types = line().child("Type");
                for ty in [Type::String, Type::Number, Type::Boolean, Type::Point] {
                    types = types.child(
                        button(index, ty.label(), Edit::Type(ty), false, cx).selected(kind == ty),
                    );
                }
                row = row.child(types);
                if let Some(p) = sig.parameters.get(index) {
                    if kind == Type::String {
                        let mut kinds = line().child("Input control");
                        for (name, value) in [
                            ("Text", Kind::Text),
                            ("File picker", Kind::File),
                            ("Folder picker", Kind::Folder),
                            ("Choice list", Kind::Choice(Vec::new())),
                        ] {
                            let selected = std::mem::discriminant(&p.input_kind)
                                == std::mem::discriminant(&value);
                            kinds = kinds.child(
                                button(index, name, Edit::Kind(value), selected, cx)
                                    .selected(selected),
                            );
                        }
                        row = row.child(kinds);
                    } else if !matches!(p.input_kind, Kind::Text) {
                        row = row
                            .child("This saved input control requires a String parameter.")
                            .child(button(
                                index,
                                "Reset input control to Text",
                                Edit::Kind(Kind::Text),
                                false,
                                cx,
                            ));
                    }
                    if let Kind::Choice(items) = &p.input_kind {
                        row = row.child("Options are literal strings passed unchanged at runtime.");
                        for (j, field) in fields.options.iter().enumerate() {
                            row = row.child(
                                line()
                                    .child(format!("Option {}", j + 1))
                                    .child(input(field, format!("{caption} option {}", j + 1)))
                                    .child(button(
                                        index,
                                        "Move up",
                                        Edit::OptionOrder(j, ListEdit::Up),
                                        j == 0,
                                        cx,
                                    ))
                                    .child(button(
                                        index,
                                        "Move down",
                                        Edit::OptionOrder(j, ListEdit::Down),
                                        j + 1 == items.len(),
                                        cx,
                                    ))
                                    .child(button(
                                        index,
                                        "Remove option",
                                        Edit::OptionOrder(j, ListEdit::Delete),
                                        false,
                                        cx,
                                    )),
                            );
                        }
                        row = row.child(button(
                            index,
                            "Add option",
                            Edit::AddOption,
                            items.len() >= MK_PARAMETER_CHOICE_MAX_OPTIONS,
                            cx,
                        ));
                    }
                }
                row = row.child("Description").child(
                    div().w_full().min_h(px(54.)).child(
                        Textarea::new(&fields.description)
                            .aria_label(format!("{caption} description"))
                            .disabled(locked),
                    ),
                );
                if let Some(p) = sig.parameters.get(index) {
                    let has_default = p.default_value.is_some();
                    row = row.child(
                        button(
                            index,
                            "Default value",
                            Edit::Default((!has_default).then(|| initial(kind))),
                            false,
                            cx,
                        )
                        .selected(has_default),
                    );
                    if let Some(field) = &fields.default {
                        if kind == Type::String
                            && let Kind::Choice(items) = &p.input_kind
                        {
                            let mut options = line()
                                .child(format!("Default choice: {}", field.input.read(cx).value()));
                            for value in items {
                                let selected = p.default_value.as_ref()
                                    == Some(&MkValue::String(value.clone()));
                                options = options.child(
                                    button(
                                        index,
                                        value,
                                        Edit::Default(Some(MkValue::String(value.clone()))),
                                        false,
                                        cx,
                                    )
                                    .selected(selected),
                                );
                            }
                            row = row.child(options);
                        } else if kind == Type::Boolean {
                            let mut choices = line();
                            for value in [true, false] {
                                choices = choices.child(
                                    button(
                                        index,
                                        if value { "True" } else { "False" },
                                        Edit::Default(Some(MkValue::Boolean(value))),
                                        false,
                                        cx,
                                    )
                                    .selected(p.default_value == Some(MkValue::Boolean(value))),
                                );
                            }
                            row = row.child(choices);
                        } else {
                            let default_input = |entity: &Entity<InputState>, label, cx: &mut Context<Self>| {
                                let token = receipt.clone();
                                let issued = entity.clone();
                                div().flex_1().min_w(px(90.)).child(field.typed_input(
                                    entity, label, false, locked, token.epoch.clone(),
                                    move |view: &Manager, window, cx| {
                                        token.valid(view, cx)
                                            && view.live(&token.mount, window)
                                            && view.field_host == window.window_handle().window_id()
                                            && !view.signature_editor.composing(cx)
                                            && view.signature_editor.rows.get(index)
                                                .and_then(|row| row.default.as_ref())
                                                .is_some_and(|value| value.input == issued || value.y.as_ref() == Some(&issued))
                                    }, cx))
                            };
                            let mut values = line().child(default_input(&field.input, format!("{caption} default"), cx));
                            if let Some(y) = &field.y {
                                values = values.child(default_input(y, format!("{caption} default Y"), cx));
                            }
                            row = row.child(values);
                            if let Err(message) = field.value(cx) {
                                row = row.child(message);
                            }
                        }
                    } else if let Some(value) = &p.default_value {
                        row = row
                            .child(format!("Incompatible default: {value:?}"))
                            .child(button(
                                index,
                                &format!("Replace with {} default", kind.label()),
                                Edit::Default(Some(initial(kind))),
                                false,
                                cx,
                            ));
                    }
                }
                panel = panel.child(row);
            }
            panel = panel.child(button(
                0,
                if output {
                    "Add output"
                } else {
                    "Add parameter"
                },
                Edit::Add(output),
                false,
                cx,
            ));
        }
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn invalid_default_allows_only_explicit_same_row_recovery() {
        let invalid = [(2, Type::Number)];
        assert!(permits_edit(
            2,
            &Edit::Order(ListEdit::Delete),
            false,
            &invalid
        ));
        assert!(permits_edit(2, &Edit::Type(Type::String), false, &invalid));
        assert!(permits_edit(2, &Edit::Default(None), false, &invalid));
        assert!(!permits_edit(
            2,
            &Edit::Default(Some(MkValue::Number(0.))),
            false,
            &invalid
        ));
        assert!(!permits_edit(2, &Edit::Type(Type::Number), false, &invalid));
        assert!(!permits_edit(
            2,
            &Edit::Order(ListEdit::Up),
            false,
            &invalid
        ));
        assert!(!permits_edit(
            1,
            &Edit::Order(ListEdit::Delete),
            false,
            &invalid
        ));
        assert!(!permits_edit(
            2,
            &Edit::Order(ListEdit::Delete),
            true,
            &invalid
        ));
        let both = [(2, Type::Number), (3, Type::Point)];
        assert!(permits_edit(2, &Edit::Type(Type::String), false, &both));
        assert!(permits_edit(3, &Edit::Default(None), false, &both));
        assert!(!permits_edit(1, &Edit::Default(None), false, &both));
        assert!(!permits_edit(2, &Edit::Default(None), true, &[]));
        assert!(permits_edit(1, &Edit::Order(ListEdit::Up), false, &[]));
    }

    #[::core::prelude::v1::test]
    fn signature_editor_rollback_rebinds_edits_before_checked_save() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let baseline = store.authoring_baseline().unwrap();
        let mut doc = baseline.document().as_ref().clone();
        let owner = add_macro(&mut doc).unwrap();
        assert!(change(&mut doc, owner, 0, Edit::Add(false)));
        let baseline = store.save_authoring(&baseline, doc).unwrap();
        let mut draft = baseline.document().as_ref().clone();
        let mounts = utility_mount::MountOwner::default();
        let source = mounts.attach();
        let mut editor = Editor::default();
        let old = Receipt::bind(owner, &mut editor, &source);
        assert!(old.bound(Some(owner), &editor, &source));
        let destination = mounts.attach();
        let restored = mounts.attach();
        let rebound = Receipt::bind(owner, &mut editor, &restored);
        assert!(!old.bound(Some(owner), &editor, &restored));
        assert!(!rebound.bound(Some(owner), &editor, &destination));
        for (token, value) in [(&rebound, "after_rollback"), (&old, "stale")] {
            if token.bound(Some(owner), &editor, &restored) {
                draft.macros[0].signature.parameters[0].name = value.into();
            }
        }
        assert_ne!(
            store.snapshot().macros[0].signature.parameters[0].name,
            "after_rollback"
        );
        store.save_authoring(&baseline, draft).unwrap();
        let (reopened, _) = MkMacroStore::open(dir.path()).unwrap();
        assert_eq!(
            reopened.snapshot().macros[0].signature.parameters[0].name,
            "after_rollback"
        );
    }

    #[::core::prelude::v1::test]
    fn signature_editor_preserves_ids_literals_and_incompatible_metadata() {
        let mut doc = MkMacroDocument::default();
        let owner = add_macro(&mut doc).unwrap();
        assert!(change(&mut doc, owner, 0, Edit::Add(false)));
        assert!(change(&mut doc, owner, 0, Edit::Add(true)));
        assert!(change(&mut doc, owner, 0, Edit::Add(false)));
        let sig = &doc.macros[0].signature;
        let id = sig.parameters[0].id;
        assert_ne!(id, sig.outputs[0].id);
        assert_ne!(sig.parameters[1].id, sig.outputs[0].id);
        let literal = "  ${x} 東 ".to_owned();
        assert!(change(
            &mut doc,
            owner,
            0,
            Edit::Kind(Kind::Choice(vec![literal.clone(), "B".into()]))
        ));
        assert!(change(
            &mut doc,
            owner,
            0,
            Edit::Default(Some(MkValue::String(literal.clone())))
        ));
        assert!(change(
            &mut doc,
            owner,
            0,
            Edit::OptionOrder(0, ListEdit::Down)
        ));
        assert!(change(&mut doc, owner, 0, Edit::Type(Type::Point)));
        assert!(change(&mut doc, owner, 0, Edit::Order(ListEdit::Down)));
        assert!(change(&mut doc, owner, 0, Edit::Order(ListEdit::Delete)));
        let parameter = &doc.macros[0].signature.parameters[0];
        assert_eq!(parameter.id, id);
        assert_eq!(
            parameter.input_kind,
            Kind::Choice(vec!["B".into(), literal.clone()])
        );
        assert_eq!(parameter.default_value, Some(MkValue::String(literal)));
        assert!(change(&mut doc, owner, 1, Edit::Order(ListEdit::Delete)));
        assert!(doc.macros[0].signature.outputs.is_empty());
    }

    #[::core::prelude::v1::test]
    fn signature_editor_rejects_callbacks_after_reorder_or_selection_change() {
        let epoch = Arc::new(());
        assert!(current(2, Some(2), &epoch, &epoch));
        assert!(!current(2, Some(1), &epoch, &epoch));
        assert!(!current(2, Some(2), &epoch, &Arc::new(())));
    }
}
