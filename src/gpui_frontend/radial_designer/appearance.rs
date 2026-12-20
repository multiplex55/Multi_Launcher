//! Style and skin controls backed by the shared authoring session.
use super::*;
use multi_launcher::radial::authoring::skin::{self, StyleControlKind, StyleScope};
use multi_launcher::radial::model::{MediaKind, MediaReference, MenuId};
use serde_json::{Value, json};
mod controls;
pub(super) use controls::StyleWidgets;

#[derive(Clone, Debug)]
pub(super) struct FieldSelection {
    scope: StyleScope,
    section: String,
    field: String,
    generation: authoring::DraftGeneration,
    binding: Arc<()>,
}

impl PartialEq for FieldSelection {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.binding, &other.binding) && self.scope == other.scope
            && self.section == other.section && self.field == other.field && self.generation == other.generation
    }
}
impl Eq for FieldSelection {}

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

fn field_current(view: &Designer, field: &FieldSelection, cx: &Context<Designer>) -> bool {
    view.appearance_available(cx)
        && field_matches(field, view.session.generation, selected_scope(view.session.selection.as_ref()).as_ref(), view.style_field.as_ref())
}

fn style_permit(view: &Designer, field: &FieldSelection, cx: &Context<Designer>) -> Option<crate::gpui_restart::EffectPermit> {
    admit_style_binding(view.appearance_available(cx), field, view.session.generation,
        selected_scope(view.session.selection.as_ref()).as_ref(), view.style_field.as_ref(), &view.admission)
}

fn admit_style_binding(available: bool, field: &FieldSelection, generation: authoring::DraftGeneration,
    scope: Option<&StyleScope>, active: Option<&FieldSelection>, admission: &Arc<crate::gpui_restart::RestartAdmission>)
    -> Option<crate::gpui_restart::EffectPermit> {
    if !available || !field_matches(field, generation, scope, active) { return None; }
    admission.admit()
}

fn designer_permit(view: &Designer, cx: &Context<Designer>) -> Option<crate::gpui_restart::EffectPermit> {
    if !view.appearance_available(cx) { return None; }
    view.admission.admit()
}

fn selection_current(view: &Designer, selection: &Option<StableSelection>, generation: authoring::DraftGeneration) -> bool {
    view.session.selection == *selection && view.session.generation == generation
}

fn field_matches(field: &FieldSelection, generation: authoring::DraftGeneration, scope: Option<&StyleScope>, active: Option<&FieldSelection>) -> bool {
    generation == field.generation && scope == Some(&field.scope) && active == Some(field)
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
    if kind == StyleControlKind::Text { return Ok(json!(text)); }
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
            let path = match &reference {
                MediaReference::ExternalFile { path } | MediaReference::IconResource { path, .. } => path,
                MediaReference::SearchPath { file_name } => file_name,
                MediaReference::Managed { .. } => unreachable!(),
            };
            if path.trim().is_empty() { return Err("Enter a resource path or choose a managed file.".into()); }
            serde_json::to_value(reference).map_err(|error| error.to_string())
        }
        StyleControlKind::TooltipMode | StyleControlKind::Quality => {
            if choices(kind).contains(&text) { Ok(json!(text)) } else { Err("Choose a supported option.".into()) }
        }
        StyleControlKind::Font | StyleControlKind::Text => Ok(json!(text)),
    }
}

fn choices(kind: StyleControlKind) -> &'static [&'static str] {
    match kind {
        StyleControlKind::TooltipMode => &["disabled", "explicit", "automatic"],
        StyleControlKind::Quality => &["fast", "balanced", "high_quality"],
        _ => &[],
    }
}

// Match the authored style validation ranges. Values are never clamped on entry.
fn scalar_range(section: &str, field: &str) -> Option<(f32, f32)> {
    match (section, field) {
        ("geometry", "menu_scale") => Some((0.25, 4.)),
        ("geometry", "item_image_y_ratio" | "submenu_indicator_y_ratio") | ("text", "vertical_ratio") => Some((-4., 4.)),
        ("text", "font_size") => Some((1., 512.)),
        ("geometry", "item_size" | "center_size" | "submenu_indicator_size" | "outer_ring_margin" | "outer_rim_width")
        | ("effects", "menu_shadow_width") => Some((0., 2048.)),
        ("geometry", "radius_scale" | "center_image_scale" | "item_image_scale" | "item_background_scale"
            | "item_foreground_scale" | "item_shadow_scale" | "menu_background_scale" | "menu_foreground_scale"
            | "center_background_scale") | ("text", "text_box_scale") => Some((0., 16.)),
        _ => None,
    }
}

fn checked_value(field: &FieldSelection, kind: StyleControlKind, text: &str, original: Option<Value>) -> Result<Value, String> {
    if kind == StyleControlKind::Font && text.trim().is_empty() { return Ok(skin::clear_value()); }
    if let Some(value) = original && display_value(kind, &value) == text {
        return Ok(skin::with_payload(value));
    }
    let value = parse_value(kind, text)?;
    if kind == StyleControlKind::Scalar {
        let (min, max) = scalar_range(&field.section, &field.field).ok_or("Unknown numeric field.")?;
        if !value.as_f64().is_some_and(|v| v >= f64::from(min) && v <= f64::from(max)) {
            return Err(format!("Enter a value from {min} to {max}."));
        }
    }
    if kind == StyleControlKind::Offset && ["x", "y"].iter().any(|axis| value[*axis].as_f64().is_none_or(|v| v.abs() > 512.)) {
        return Err("Offsets must be between -512 and 512.".into());
    }
    if kind == StyleControlKind::Font && text.len() > 256 { return Err("Font family is too long.".into()); }
    if kind == StyleControlKind::Text && (text.is_empty() || text.chars().count() > 8) {
        return Err("Enter one to eight characters.".into());
    }
    Ok(skin::with_payload(value))
}

fn stepped(field: &FieldSelection, kind: StyleControlKind, text: &str, axis: usize, direction: f32) -> Option<String> {
    let value = parse_value(kind, text).ok()?;
    match kind {
        StyleControlKind::Scalar => {
            let (min, max) = scalar_range(&field.section, &field.field)?;
            let number = value.as_f64()? as f32;
            Some(((number + direction * 0.05).clamp(min, max)).to_string())
        }
        StyleControlKind::Offset => {
            let mut x = value["x"].as_f64()? as f32;
            let mut y = value["y"].as_f64()? as f32;
            if axis == 0 { x = (x + direction).clamp(-512., 512.); }
            else { y = (y + direction).clamp(-512., 512.); }
            Some(format!("{x}, {y}"))
        }
        StyleControlKind::Color => {
            let alpha = value["alpha"].as_u64()? as i32;
            let alpha = (alpha + direction as i32).clamp(0, 255);
            Some(format!("#{:02X}{:02X}{:02X}{alpha:02X}", value["red"].as_u64()?, value["green"].as_u64()?, value["blue"].as_u64()?))
        }
        StyleControlKind::Resource if text.starts_with("icon:") => {
            let MediaReference::IconResource { path, index } = serde_json::from_value(value).ok()? else { return None; };
            let index = if direction < 0. { index.saturating_sub(1) } else { index.saturating_add(1) };
            Some(format!("icon:{path}#{index}"))
        }
        _ => None,
    }
}

fn resource_mode(text: &str, mode: u8) -> String {
    let path = parse_value(StyleControlKind::Resource, text).ok()
        .and_then(|v| serde_json::from_value::<MediaReference>(v).ok())
        .map(|reference| match reference {
            MediaReference::ExternalFile { path } | MediaReference::IconResource { path, .. } => path,
            MediaReference::SearchPath { file_name } => file_name,
            MediaReference::Managed { .. } => String::new(),
        }).unwrap_or_default();
    match mode { 0 => path, 1 => format!("search:{path}"), _ => format!("icon:{path}#0") }
}

fn original_payload(view: &Designer, field: &FieldSelection) -> Option<Value> {
    skin::rows(&view.session.draft, &field.scope).ok()?.into_iter()
        .find(|row| row.section == field.section && row.field == field.field)
        .and_then(|row| skin::override_payload(&row.current).or_else(|| skin::override_payload(&row.inherited)))
}

impl Designer {
    pub(super) fn synchronize_style(&mut self, cx: &Context<Self>) {
        let available = self.style_resource_token.as_ref().map_or_else(
            || self.appearance_available(cx),
            |token| self.appearance_available_for_picker(cx, token),
        );
        let current = self.style_field.as_ref().is_some_and(|field| {
            field_matches(field, self.session.generation, selected_scope(self.session.selection.as_ref()).as_ref(), self.style_field.as_ref())
        });
        if !available || !current {
            self.style_field = None;
            self.style_widgets = Default::default();
        }
    }

    pub(super) fn skin_assignment(&self, menu_id: MenuId, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().flex().flex_wrap().gap_1().child(Label::new("Menu skin"));
        let current = self.session.draft.menus.iter().find(|menu| menu.id == menu_id).map(|menu| menu.skin_id.clone());
        let generation = self.session.generation;
        let selection = self.session.selection.clone();
        for skin in &self.session.draft.skins {
            let id = skin.id.clone();
            let label = if current.as_ref() == Some(&id) { format!("{} (assigned)", skin.name) } else { skin.name.clone() };
            let menu_id = menu_id.clone();
            let selection = selection.clone();
            panel = panel.child(Button::new(format!("assign-skin-{}", id.as_str())).label(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    let Some(_permit) = designer_permit(view, cx) else { return; };
                    if !selection_current(view, &selection, generation) || !view.apply_name(cx) { return; }
                    if !selection_current(view, &selection, generation) || !view.appearance_available(cx) { return; }
                    view.retire_test_authority();
                    view.status = skin::assign_menu_skin(&mut view.session, &menu_id, &id).err();
                    cx.notify();
                })));
        }
        panel
    }

    pub(super) fn appearance_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().flex().flex_col().gap_2();
        if !self.appearance_available(cx) { return panel; }
        if self.skins {
            let selection = self.session.selection.clone();
            let generation = self.session.generation;
            let name_selection = selection.clone();
            let new_selection = selection.clone();
            panel = panel.child(Input::new(&self.name).aria_label("Skin name"))
                .child(Button::new("skin-name").label("Update skin name").on_click(cx.listener(move |view, _, _, cx| {
                    let Some(_permit) = designer_permit(view, cx) else { return; };
                    if !selection_current(view, &name_selection, generation) { return; }
                    view.apply_name(cx);
                })))
                .child(Button::new("skin-new").label("New skin").on_click(cx.listener(move |view, _, window, cx| {
                    let Some(_permit) = designer_permit(view, cx) else { return; };
                    if !selection_current(view, &new_selection, generation) { return; }
                    if !view.apply_name(cx) { return; }
                    view.retire_test_authority();
                    match skin::create_skin(&mut view.session, "New skin") {
                        Ok(id) => view.select(StableSelection::Skin(id), "New skin".into(), true, window, cx),
                        Err(error) => view.status = Some(error),
                    }
                    cx.notify();
                })));
            if let Some(StableSelection::Skin(id)) = self.session.selection.clone() {
                let duplicate = id.clone();
                panel = panel.child(Button::new("skin-duplicate").label("Duplicate skin").on_click(cx.listener(move |view, _, window, cx| {
                    let Some(_permit) = designer_permit(view, cx) else { return; };
                    if view.session.generation != generation || view.session.selection != Some(StableSelection::Skin(duplicate.clone())) || !view.apply_name(cx) { return; }
                    view.retire_test_authority();
                    match skin::duplicate_skin(&mut view.session, &duplicate) {
                        Ok(id) => view.select(StableSelection::Skin(id), "Skin copy".into(), true, window, cx),
                        Err(error) => view.status = Some(error),
                    }
                    cx.notify();
                })))
                .child(Button::new("skin-delete").label("Delete skin").on_click(cx.listener(move |view, _, _, cx| {
                    let Some(_permit) = designer_permit(view, cx) else { return; };
                    if view.session.generation != generation || view.session.selection != Some(StableSelection::Skin(id.clone())) || !view.apply_name(cx) { return; }
                    view.retire_test_authority();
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
            let Some(_permit) = designer_permit(view, cx) else { return; };
            if view.session.generation != generation || selected_scope(view.session.selection.as_ref()).as_ref() != Some(&reset_scope) || !view.apply_name(cx) || view.session.generation != generation || !view.appearance_available(cx) { return; }
            view.retire_test_authority();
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
            let field = FieldSelection { scope: scope.clone(), section: row.section.clone(), field: row.field.clone(), generation, binding: Arc::new(()) };
            let value = skin::override_payload(&row.current).or_else(|| skin::override_payload(&row.inherited)).unwrap_or(Value::Null);
            let mode = if row.current == skin::inherit_value() { "Inherit" }
                else if row.current == skin::clear_value() { "Clear" } else { "Set" };
            let label = format!("{}.{} · {} · {:?}", row.section, row.field, mode, row.source);
            fields = fields.child(Button::new(format!("style-{}-{}", row.section, row.field)).label(label)
                .on_click(cx.listener(move |view, _, window, cx| {
                    let Some(_permit) = designer_permit(view, cx) else { return; };
                    if view.session.generation != generation || selected_scope(view.session.selection.as_ref()).as_ref() != Some(&field.scope) || !view.apply_name(cx) || view.session.generation != generation || !view.appearance_available(cx) { return; }
                    let value = display_value(kind, &value);
                    let payload = parse_value(kind, &value).unwrap_or(Value::Null);
                    view.style_input.update(cx, |input, cx| input.set_value(value, window, cx));
                    view.style_field = Some(field.clone());
                    view.style_widgets = StyleWidgets::new(&field, kind, &payload, window, cx);
                    cx.notify();
                })));
        }
        panel = panel.child(fields);
        if let Some(field) = self.style_field.clone().filter(|field| field_current(self, field, cx)) {
            if let Some(kind) = skin::control_kind(&field.section, &field.field) {
                panel = panel.child(Label::new(format!("{}.{}", field.section, field.field)))
                    .child(Input::new(&self.style_input).aria_label("Style value"));
                if let Some(control) = self.style_widgets.control(cx) { panel = panel.child(control); }
                if matches!(kind, StyleControlKind::Scalar | StyleControlKind::Offset | StyleControlKind::Color | StyleControlKind::Resource) {
                    let mut steps = div().flex().gap_1();
                    let axes: &[(usize, &str)] = match kind {
                        StyleControlKind::Offset => &[(0, "X"), (1, "Y")],
                        StyleControlKind::Color => &[(0, "Alpha")],
                        StyleControlKind::Resource => &[(0, "Icon index")],
                        _ => &[(0, "Value")],
                    };
                    for &(axis, label) in axes {
                        for (direction, sign) in [(-1., "−"), (1., "+")] {
                            let target = field.clone();
                            steps = steps.child(Button::new(format!("style-step-{axis}-{sign}")).label(format!("{label} {sign}"))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    let Some(_permit) = style_permit(view, &target, cx) else { return; };
                                    let text = view.style_input.read(cx).value().to_string();
                                    if let Some(value) = stepped(&target, kind, &text, axis, direction) {
                                        view.style_input.update(cx, |input, cx| input.set_value(value, window, cx));
                                        cx.notify();
                                    }
                                })));
                        }
                    }
                    panel = panel.child(steps);
                }
                if kind == StyleControlKind::Resource {
                    for (mode, label) in [(0, "File path"), (1, "Search path"), (2, "Icon resource")] {
                        let target = field.clone();
                        panel = panel.child(Button::new(format!("style-resource-mode-{mode}")).label(label)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let Some(_permit) = style_permit(view, &target, cx) else { return; };
                                let text = resource_mode(view.style_input.read(cx).value().as_str(), mode);
                                view.style_input.update(cx, |input, cx| input.set_value(text, window, cx));
                                cx.notify();
                            })));
                    }
                }
                let options: &[&str] = match kind {
                    StyleControlKind::Toggle => &["true", "false"],
                    _ => choices(kind),
                };
                for &choice in options {
                    let target = field.clone();
                    panel = panel.child(Button::new(format!("style-choice-{choice}")).label(choice)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            let Some(_permit) = style_permit(view, &target, cx) else { return; };
                            view.style_input.update(cx, |input, cx| input.set_value(choice, window, cx));
                            cx.notify();
                        })));
                }
                if kind == StyleControlKind::Font {
                    let mut fonts = div().id("style-fonts").overflow_y_scroll().max_h(px(150.)).flex().flex_col().gap_1();
                    let target = field.clone();
                    fonts = fonts.child(Button::new("style-system-font").label("System fallback")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            let Some(_permit) = style_permit(view, &target, cx) else { return; };
                            view.style_input.update(cx, |input, cx| input.set_value("", window, cx));
                            cx.notify();
                        })));
                    for family in self.session.font_families.iter() {
                        let target = field.clone();
                        let name = family.clone();
                        fonts = fonts.child(Button::new(format!("style-font-{family}")) .label(family.clone())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let Some(_permit) = style_permit(view, &target, cx) else { return; };
                                view.style_input.update(cx, |input, cx| input.set_value(name.clone(), window, cx));
                                cx.notify();
                            })));
                    }
                    panel = panel.child(fonts);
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
                            let Some(_permit) = style_permit(view, &target, cx) else { return; };
                            if !view.apply_name(cx) || !field_current(view, &target, cx) { return; }
                            let value = match mode {
                                0 => Ok(skin::inherit_value()),
                                1 => Ok(skin::clear_value()),
                                _ => checked_value(&target, kind, view.style_input.read(cx).value().as_str(), original_payload(view, &target)),
                            };
                            match value {
                                Ok(value) => {
                                    view.retire_test_authority();
                                    view.status = skin::set_override_edit(&mut view.session, &target.scope, &target.section, &target.field, value, EditPhase::Atomic).err();
                                    if view.status.is_none() { view.style_field = None; view.style_widgets = Default::default(); }
                                }
                                Err(error) => view.status = Some(error),
                            }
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
        let Some(permit) = style_permit(self, &field, cx) else { return; };
        if !self.apply_name(cx) || !field_current(self, &field, cx) { return; }
        let kind = if field.section == "sounds" { MediaKind::Sound } else { MediaKind::Image };
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let token = Arc::new(());
        self.retire_test_authority();
        self.style_picker = Some(token.clone());
        self.style_resource_token = Some(token.clone());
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
                    if view.style_resource_token.as_ref().is_some_and(|active| Arc::ptr_eq(active, &token)) {
                        view.style_resource_token = None;
                    }
                    let Some(_commit_permit) = style_permit(view, &field, cx) else { cx.notify(); return; };
                    view.status = match choice {
                        Ok(Some(choice)) => skin::set_media_override(&mut view.session, &field.scope, &field.section, &field.field, &choice).err(),
                        Ok(None) => None,
                        Err(error) => Some(error),
                    };
                    view.style_field = None;
                    view.style_widgets = Default::default();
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

    fn field(scope: StyleScope, section: &str, name: &str) -> FieldSelection {
        FieldSelection { scope, section: section.into(), field: name.into(), generation: authoring::DraftGeneration(7), binding: Arc::new(()) }
    }

    #[::core::prelude::v1::test]
    fn all_style_controls_have_typed_values_and_numeric_bounds() {
        let document = RadialDocument::starter();
        let scope = StyleScope::Skin(document.skins[0].id.clone());
        let rows = skin::rows(&document, &scope).unwrap();
        assert_eq!(rows.len(), 72);
        for row in rows {
            let kind = skin::control_kind(&row.section, &row.field).unwrap();
            let target = field(scope.clone(), &row.section, &row.field);
            let sample = match kind {
                StyleControlKind::Toggle => "true".to_owned(),
                StyleControlKind::Scalar => {
                    let (min, max) = scalar_range(&row.section, &row.field).unwrap();
                    assert!(checked_value(&target, kind, &(max + 1.).to_string(), None).is_err());
                    min.to_string()
                }
                StyleControlKind::Opacity => "0.5".into(),
                StyleControlKind::Color => "#10203040".into(),
                StyleControlKind::Font => "Segoe UI".into(),
                StyleControlKind::Text => "›".into(),
                StyleControlKind::Offset => "1, -2".into(),
                StyleControlKind::TooltipMode | StyleControlKind::Quality => choices(kind)[0].into(),
                StyleControlKind::Resource => "icon:shell32.dll#42".into(),
            };
            let value = checked_value(&target, kind, &sample, None).unwrap();
            let payload = skin::override_payload(&value).unwrap();
            assert_eq!(checked_value(&target, kind, &display_value(kind, &payload), Some(payload.clone())).unwrap(), value);
        }
    }

    #[::core::prelude::v1::test]
    fn invalid_values_and_stale_bindings_are_rejected() {
        let document = RadialDocument::starter();
        let scope = StyleScope::Skin(document.skins[0].id.clone());
        let target = field(scope.clone(), "text", "shadow_offset");
        assert!(field_matches(&target, target.generation, Some(&scope), Some(&target)));
        assert!(!field_matches(&target, authoring::DraftGeneration(8), Some(&scope), Some(&target)));
        assert!(!field_matches(&target, target.generation, Some(&StyleScope::Menu(document.menus[0].id.clone())), Some(&target)));
        assert!(!field_matches(&target, target.generation, Some(&scope), None));
        assert!(!field_matches(&target, target.generation, Some(&scope), Some(&field(scope.clone(), "text", "shadow_offset"))));
        assert!(checked_value(&target, StyleControlKind::Offset, "513, 0", None).is_err());
        assert!(checked_value(&target, StyleControlKind::Quality, "invented", None).is_err());
        assert!(checked_value(&target, StyleControlKind::TooltipMode, "invented", None).is_err());
        assert!(checked_value(&target, StyleControlKind::Opacity, "1.1", None).is_err());
        let managed = serde_json::to_value(MediaReference::Managed { asset_id: multi_launcher::radial::model::AssetId::new("asset") }).unwrap();
        assert_eq!(checked_value(&target, StyleControlKind::Resource, &display_value(StyleControlKind::Resource, &managed), Some(managed.clone())).unwrap(), skin::with_payload(managed));
        assert!(parse_value(StyleControlKind::Resource, "managed:other").is_err());
    }

    #[::core::prelude::v1::test]
    fn controller_style_admission_rejects_modal_fence_and_stale_selection() {
        use super::super::gallery::AppearanceAdmission;
        use crate::gpui_restart::RestartAdmission;

        let document = RadialDocument::starter();
        let scope = StyleScope::Skin(document.skins[0].id.clone());
        let target = field(scope.clone(), "text", "bold");
        let admission = Arc::new(RestartAdmission::default());
        let attempt = |available, selected: Option<&StyleScope>| {
            admit_style_binding(available, &target, target.generation, selected, Some(&target), &admission)
        };
        assert!(attempt(AppearanceAdmission::default().allowed(), Some(&scope)).is_some());
        for blocked in [
            AppearanceAdmission { closed_or_retired: true, ..Default::default() },
            AppearanceAdmission { prompt_or_delete: true, ..Default::default() },
            AppearanceAdmission { conflict_or_pending: true, ..Default::default() },
            AppearanceAdmission { package_or_picker: true, ..Default::default() },
            AppearanceAdmission { native_or_owner: true, ..Default::default() },
            AppearanceAdmission { fenced: true, ..Default::default() },
        ] {
            assert!(attempt(blocked.allowed(), Some(&scope)).is_none());
        }
        assert!(attempt(true, Some(&StyleScope::Menu(document.menus[0].id.clone()))).is_none());
        admission.fence();
        assert!(attempt(true, Some(&scope)).is_none());
    }

    #[::core::prelude::v1::test]
    fn style_edit_is_atomic_and_leaves_other_overrides_unchanged() {
        let document = RadialDocument::starter();
        let scope = StyleScope::Skin(document.skins[0].id.clone());
        let mut session = RadialAuthoringSession::new(authoring::AuthoringSnapshot::new(Arc::new(document.clone()), "test"));
        let before = skin::rows(&session.draft, &scope).unwrap();
        skin::set_override_edit(&mut session, &scope, "text", "bold", skin::with_payload(json!(true)), EditPhase::Atomic).unwrap();
        let after = skin::rows(&session.draft, &scope).unwrap();
        for (a, b) in before.iter().zip(after.iter()) {
            if a.section != "text" || a.field != "bold" { assert_eq!(a.current, b.current); }
        }
        assert!(session.undo());
        assert_eq!(*session.draft, document);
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
