//! Style and skin controls backed by the shared authoring session.
use super::*;
use multi_launcher::radial::authoring::skin::{self, StyleControlKind, StyleScope};
use multi_launcher::radial::model::{MediaKind, MediaReference, MenuId};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FieldSelection {
    scope: StyleScope,
    section: String,
    field: String,
    generation: authoring::DraftGeneration,
}

fn selected_scope(selection: Option<&StableSelection>) -> Option<StyleScope> {
    match selection? {
        StableSelection::Skin(id) => Some(StyleScope::Skin(id.clone())),
        StableSelection::Menu(id) => Some(StyleScope::Menu(id.clone())),
        StableSelection::Ring { menu_id, ring_id } => Some(StyleScope::Ring {
            menu_id: menu_id.clone(), ring_id: ring_id.clone(),
        }),
        StableSelection::Cell { menu_id, ring_id, cell_id } => Some(StyleScope::Cell {
            menu_id: menu_id.clone(), ring_id: ring_id.clone(), cell_id: cell_id.clone(),
        }),
        _ => None,
    }
}

fn field_current(view: &Designer, field: &FieldSelection) -> bool {
    !view.retired && view.session.pending_request.is_none()
        && view.session.generation == field.generation
        && selected_scope(view.session.selection.as_ref()).as_ref() == Some(&field.scope)
        && view.style_field.as_ref() == Some(field)
}

fn display_value(kind: StyleControlKind, value: &Value) -> String {
    match kind {
        StyleControlKind::Color => {
            let component = |name| value.get(name).and_then(Value::as_u64).unwrap_or(255);
            format!("#{:02X}{:02X}{:02X}{:02X}", component("red"), component("green"), component("blue"), component("alpha"))
        }
        StyleControlKind::Offset => format!("{}, {}", value["x"].as_f64().unwrap_or(0.0), value["y"].as_f64().unwrap_or(0.0)),
        StyleControlKind::Resource => match serde_json::from_value::<MediaReference>(value.clone()) {
            Ok(MediaReference::ExternalFile { path }) => path,
            Ok(MediaReference::SearchPath { file_name }) => format!("search:{file_name}"),
            Ok(MediaReference::IconResource { path, index }) => format!("icon:{path}#{index}"),
            Ok(MediaReference::Managed { asset_id }) => format!("managed:{asset_id}"),
            Err(_) => String::new(),
        },
        _ => value.as_str().map(str::to_owned).unwrap_or_else(|| {
            if value.is_null() { String::new() } else { value.to_string() }
        }),
    }
}

pub(super) fn parse_value(kind: StyleControlKind, text: &str) -> Result<Value, String> {
    let text = text.trim();
    match kind {
        StyleControlKind::Toggle => text.parse::<bool>().map(Value::Bool).map_err(|_| "Enter true or false.".into()),
        StyleControlKind::Scalar | StyleControlKind::Opacity => {
            let number = text.parse::<f32>().map_err(|_| "Enter a number.")?;
            if !number.is_finite() || (kind == StyleControlKind::Opacity && !(0.0..=1.0).contains(&number)) {
                return Err("Enter a finite value in the supported range.".into());
            }
            Ok(json!(number))
        }
        StyleControlKind::Color => {
            let hex = text.strip_prefix('#').unwrap_or(text);
            if hex.len() != 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Enter a color as #RRGGBBAA.".into());
            }
            let component = |offset| u8::from_str_radix(&hex[offset..offset + 2], 16).unwrap_or(0);
            Ok(json!({"red": component(0), "green": component(2), "blue": component(4), "alpha": component(6)}))
        }
        StyleControlKind::Offset => {
            let (x, y) = text.split_once(',').ok_or("Enter x, y.")?;
            let x = x.trim().parse::<f32>().map_err(|_| "Invalid x offset.")?;
            let y = y.trim().parse::<f32>().map_err(|_| "Invalid y offset.")?;
            if !x.is_finite() || !y.is_finite() { return Err("Offsets must be finite.".into()); }
            Ok(json!({"x": x, "y": y}))
        }
        StyleControlKind::Resource => {
            let reference = if let Some(file_name) = text.strip_prefix("search:") {
                MediaReference::SearchPath { file_name: file_name.into() }
            } else if let Some(icon) = text.strip_prefix("icon:") {
                let (path, index) = icon.rsplit_once('#').ok_or("Enter icon:path#index.")?;
                MediaReference::IconResource { path: path.into(), index: index.parse().map_err(|_| "Invalid icon index.")? }
            } else if text.starts_with("managed:") {
                return Err("Choose a managed file to change this resource.".into());
            } else {
                MediaReference::ExternalFile { path: text.into() }
            };
            serde_json::to_value(reference).map_err(|error| error.to_string())
        }
        StyleControlKind::TooltipMode | StyleControlKind::Quality |
        StyleControlKind::Font | StyleControlKind::Text => Ok(json!(text)),
    }
}

impl Designer {
    pub(super) fn skin_assignment(&self, menu_id: MenuId, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().flex().flex_wrap().gap_1().child(Label::new("Menu skin"));
        let current = self.session.draft.menus.iter().find(|menu| menu.id == menu_id).map(|menu| menu.skin_id.clone());
        let generation = self.session.generation;
        for skin in &self.session.draft.skins {
            let id = skin.id.clone();
            let label = if current.as_ref() == Some(&id) { format!("{} (assigned)", skin.name) } else { skin.name.clone() };
            let menu_id = menu_id.clone();
            panel = panel.child(Button::new(format!("assign-skin-{}", id.as_str())).label(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.session.generation != generation || view.session.pending_request.is_some() || !view.apply_name(cx) { return; }
                    view.status = skin::assign_menu_skin(&mut view.session, &menu_id, &id).err();
                    cx.notify();
                })));
        }
        panel
    }

    pub(super) fn appearance_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().flex().flex_col().gap_2();
        if self.skins {
            panel = panel.child(Input::new(&self.name).aria_label("Skin name"))
                .child(Button::new("skin-name").label("Update skin name").on_click(cx.listener(|view, _, _, cx| { view.apply_name(cx); })))
                .child(Button::new("skin-new").label("New skin").on_click(cx.listener(|view, _, window, cx| {
                    if !view.apply_name(cx) { return; }
                    match skin::create_skin(&mut view.session, "New skin") {
                        Ok(id) => view.select(StableSelection::Skin(id), "New skin".into(), true, window, cx),
                        Err(error) => view.status = Some(error),
                    }
                    cx.notify();
                })));
            if let Some(StableSelection::Skin(id)) = self.session.selection.clone() {
                let duplicate = id.clone();
                panel = panel.child(Button::new("skin-duplicate").label("Duplicate skin").on_click(cx.listener(move |view, _, window, cx| {
                    if view.session.selection != Some(StableSelection::Skin(duplicate.clone())) || !view.apply_name(cx) { return; }
                    match skin::duplicate_skin(&mut view.session, &duplicate) {
                        Ok(id) => view.select(StableSelection::Skin(id), "Skin copy".into(), true, window, cx),
                        Err(error) => view.status = Some(error),
                    }
                    cx.notify();
                })))
                .child(Button::new("skin-delete").label("Delete skin").on_click(cx.listener(move |view, _, _, cx| {
                    if view.session.selection != Some(StableSelection::Skin(id.clone())) || !view.apply_name(cx) { return; }
                    if let Err(impact) = skin::delete_skin(&mut view.session, &id) {
                        view.status = Some(format!("Skin is referenced by: {}", impact.paths.join(", ")));
                    } else { view.status = None; }
                    cx.notify();
                })));
            }
        }
        let Some(scope) = selected_scope(self.session.selection.as_ref()) else { return panel; };
        if self.skins != matches!(scope, StyleScope::Skin(_)) { return panel; }
        let generation = self.session.generation;
        let reset_scope = scope.clone();
        panel = panel.child(Button::new("style-reset").label("Reset style overrides").on_click(cx.listener(move |view, _, _, cx| {
            if view.session.generation != generation || selected_scope(view.session.selection.as_ref()).as_ref() != Some(&reset_scope) || !view.apply_name(cx) || view.session.generation != generation { return; }
            view.status = skin::reset_scope(&mut view.session, &reset_scope).err();
            cx.notify();
        })));
        let rows = match skin::rows(&self.session.draft, &scope) {
            Ok(rows) => rows,
            Err(error) => {
                panel = panel.child(Label::new(error));
                return panel;
            }
        };
        let mut fields = div().id("radial-style-fields").overflow_y_scroll().max_h(px(260.)).flex().flex_col().gap_1();
        for row in rows {
            let Some(kind) = skin::control_kind(&row.section, &row.field) else { continue; };
            let field = FieldSelection { scope: scope.clone(), section: row.section.clone(), field: row.field.clone(), generation };
            let value = skin::override_payload(&row.current).or_else(|| skin::override_payload(&row.inherited)).unwrap_or(Value::Null);
            let mode = if row.current == skin::inherit_value() { "Inherit" }
                else if row.current == skin::clear_value() { "Clear" } else { "Set" };
            let label = format!("{}.{} · {} · {:?}", row.section, row.field, mode, row.source);
            fields = fields.child(Button::new(format!("style-{}-{}", row.section, row.field)).label(label)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.session.generation != generation || selected_scope(view.session.selection.as_ref()).as_ref() != Some(&field.scope) || !view.apply_name(cx) || view.session.generation != generation { return; }
                    let value = display_value(kind, &value);
                    view.style_input.update(cx, |input, cx| input.set_value(value, window, cx));
                    view.style_field = Some(field.clone());
                    cx.notify();
                })));
        }
        panel = panel.child(fields);
        if let Some(field) = self.style_field.clone().filter(|field| field_current(self, field)) {
            if let Some(kind) = skin::control_kind(&field.section, &field.field) {
                panel = panel.child(Label::new(format!("{}.{}", field.section, field.field)))
                    .child(Input::new(&self.style_input).aria_label("Style value"));
                let choices: &[&str] = match kind {
                    StyleControlKind::Toggle => &["true", "false"],
                    StyleControlKind::TooltipMode => &["disabled", "explicit", "automatic"],
                    StyleControlKind::Quality => &["fast", "balanced", "high_quality"],
                    _ => &[],
                };
                for &choice in choices {
                    let target = field.clone();
                    panel = panel.child(Button::new(format!("style-choice-{choice}")).label(choice)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !field_current(view, &target) { return; }
                            view.style_input.update(cx, |input, cx| input.set_value(choice, window, cx));
                            cx.notify();
                        })));
                }
                let hint = match kind {
                    StyleControlKind::Color => Some("Color format #RRGGBBAA"),
                    StyleControlKind::Offset => Some("Offset format x, y"),
                    StyleControlKind::Opacity => Some("Opacity from 0 to 1"),
                    StyleControlKind::Resource => Some("Enter a file path, search:filename, or icon:path#index"),
                    _ => None,
                };
                if let Some(hint) = hint { panel = panel.child(Label::new(hint)); }
                for (label, mode) in [("Inherit", 0), ("Clear", 1), ("Set value", 2)] {
                    let target = field.clone();
                    panel = panel.child(Button::new(format!("style-mode-{mode}")).label(label)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if !field_current(view, &target) || !view.apply_name(cx) || !field_current(view, &target) { return; }
                            let value = match mode {
                                0 => Ok(skin::inherit_value()),
                                1 => Ok(skin::clear_value()),
                                _ => parse_value(kind, &view.style_input.read(cx).value().to_string()).map(skin::with_payload),
                            };
                            view.status = match value {
                                Ok(value) => skin::set_override_edit(&mut view.session, &target.scope, &target.section, &target.field, value, EditPhase::End).err(),
                                Err(error) => Some(error),
                            };
                            view.style_field = None;
                            cx.notify();
                        })));
                }
                if kind == StyleControlKind::Resource {
                    panel = panel.child(Button::new("style-file").label("Import managed file")
                        .on_click(cx.listener(move |view, _, window, cx| view.pick_style_resource(field.clone(), window, cx))));
                }
            }
        }
        let _ = window;
        panel
    }

    fn pick_style_resource(&mut self, field: FieldSelection, window: &mut Window, cx: &mut Context<Self>) {
        if !field_current(self, &field) || self.style_picker.is_some() || !self.apply_name(cx) || !field_current(self, &field) { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let kind = if field.section == "sounds" { MediaKind::Sound } else { MediaKind::Image };
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let token = Arc::new(());
        self.style_picker = Some(token.clone());
        let task = cx.background_executor().spawn(async move { read_resource_choice(picker, kind) });
        // Keep this exact editor alive until the dialog and file read finish.
        // Closing its host and committing are blocked while the token is set.
        let owner = cx.entity().clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let choice = task.await;
                owner.update(cx, |view, cx| {
                    if !view.style_picker.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) { return; }
                    view.style_picker = None;
                    if !field_current(view, &field) { cx.notify(); return; }
                    view.status = match choice {
                        Ok(Some(choice)) => skin::set_media_override(&mut view.session, &field.scope, &field.section, &field.field, &choice).err(),
                        Ok(None) => None,
                        Err(error) => Some(error),
                    };
                    view.style_field = None;
                    cx.notify();
                });
        }).detach();
    }
}

pub(super) fn read_resource_choice(picker: rfd::FileDialog, kind: MediaKind) -> Result<Option<skin::ResourceChoice>, String> {
            let Some(path) = picker.pick_file() else { return Ok(None); };
            let metadata = std::fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
            #[cfg(windows)]
            let reparse = { use std::os::windows::fs::MetadataExt; metadata.file_attributes() & 0x400 != 0 };
            #[cfg(not(windows))]
            let reparse = false;
            if reparse || metadata.file_type().is_symlink() || !metadata.is_file()
                || metadata.len() > multi_launcher::radial::assets::MAX_SOURCE_BYTES {
                return Err("Choose a regular file within the media size limit.".to_owned());
            }
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(&path).map_err(|error| error.to_string())?
                .take(multi_launcher::radial::assets::MAX_SOURCE_BYTES + 1)
                .read_to_end(&mut bytes).map_err(|error| error.to_string())?;
            if bytes.len() as u64 > multi_launcher::radial::assets::MAX_SOURCE_BYTES {
                return Err("Media exceeds the source size limit.".to_owned());
            }
            skin::ResourceChoice::from_selected_file(&path, bytes, kind, true).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::radial::model::SkinId;

    #[::core::prelude::v1::test]
    fn style_values_preserve_typed_payloads() {
        assert_eq!(parse_value(StyleControlKind::Color, "#10203040").unwrap(), json!({"red":16,"green":32,"blue":48,"alpha":64}));
        assert!(parse_value(StyleControlKind::Opacity, "1.1").is_err());
        assert!(parse_value(StyleControlKind::Scalar, "NaN").is_err());
        assert_eq!(parse_value(StyleControlKind::Offset, "1, -2").unwrap(), json!({"x":1.0,"y":-2.0}));
    }

    #[::core::prelude::v1::test]
    fn assignment_is_undoable_and_rejects_missing_skin() {
        let document = RadialDocument::starter();
        let menu = document.menus[0].id.clone();
        let skin_id = document.skins[0].id.clone();
        let mut session = RadialAuthoringSession::new(authoring::AuthoringSnapshot::new(Arc::new(document), "test"));
        let other = skin::create_skin(&mut session, "Other").unwrap();
        skin::assign_menu_skin(&mut session, &menu, &other).unwrap();
        assert!(session.undo());
        assert_eq!(session.draft.menus[0].skin_id, skin_id);
        assert!(skin::assign_menu_skin(&mut session, &menu, &SkinId::new("missing")).is_err());
    }
}
