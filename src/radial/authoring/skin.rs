//! Generic typed-style editor over the complete M4 override schema.

use crate::radial::authoring::{AssetMutations, ManagedAssetAddition, RadialAuthoringSession};
use crate::radial::model::{
    ApplicationStyleLayer, CellId, MenuId, Override, RadialDocument, RingId, SkinId,
};
use crate::radial::skin::{StyleField, StyleSource, compile_menu_tree};
use crate::radial::store::{ReferenceImpact, references_to_skin};
use crate::radial::model::{AssetId, AssetRecord, MediaKind, MediaReference};
use crate::radial::package::sha256_hex;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleScope {
    UserDefaults,
    Skin(SkinId),
    Menu(MenuId),
    Ring {
        menu_id: MenuId,
        ring_id: RingId,
    },
    Cell {
        menu_id: MenuId,
        ring_id: RingId,
        cell_id: CellId,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct StyleRow {
    pub section: String,
    pub field: String,
    pub current: serde_json::Value,
    pub inherited: serde_json::Value,
    pub source: Option<StyleSource>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleControlKind {
    Toggle,
    Scalar,
    Opacity,
    Color,
    Font,
    Text,
    Offset,
    TooltipMode,
    Quality,
    Resource,
}

/// The editor's explicit UI contract for every supported typed style field.
/// This is intentionally independent of serde's representation: JSON remains
/// an internal transport for the heterogeneous override slots, never a user
/// interface.
pub fn control_kind(section: &str, field: &str) -> Option<StyleControlKind> {
    use StyleControlKind::*;
    match (section, field) {
        (
            "images",
            "item_glow" | "menu_outer_rim" | "menu_background" | "item_background"
            | "item_foreground" | "item_shadow" | "menu_foreground" | "center_background"
            | "center_image" | "submenu_indicator",
        )
        | (
            "sounds",
            "on_show" | "on_close" | "on_select" | "on_submenu_show" | "on_submenu_close",
        ) => Some(Resource),
        (
            "images",
            "item_glow_opacity"
            | "menu_outer_rim_opacity"
            | "menu_background_opacity"
            | "item_background_opacity"
            | "item_foreground_opacity"
            | "item_shadow_opacity"
            | "menu_foreground_opacity"
            | "center_background_opacity"
            | "center_image_opacity"
            | "submenu_indicator_opacity"
            | "icon_opacity",
        ) => Some(Opacity),
        ("geometry", "item_background_on_center" | "item_background_on_items")
        | ("text", "visible" | "bold" | "italic" | "underline" | "strikeout" | "shadow_enabled")
        | ("effects", "glow_enabled")
        | ("effects", "emphasize_selection")
        | (
            "window",
            "always_on_top" | "activate_on_show" | "fill_center_hit_zone" | "fill_item_hit_zones",
        ) => Some(Toggle),
        ("text", "color" | "shadow_color")
        | ("effects", "menu_shadow_inner_color" | "menu_shadow_outer_color") => Some(Color),
        ("text", "font_family") => Some(Font),
        ("text", "submenu_indicator_text") => Some(Text),
        ("text", "shadow_offset") => Some(Offset),
        ("effects", "tooltip_mode") => Some(TooltipMode),
        ("quality", "text" | "shape" | "interpolation") => Some(Quality),
        (
            "geometry",
            "menu_scale"
            | "item_size"
            | "radius_scale"
            | "center_size"
            | "center_image_scale"
            | "item_image_scale"
            | "item_image_y_ratio"
            | "item_background_scale"
            | "item_foreground_scale"
            | "item_shadow_scale"
            | "menu_background_scale"
            | "menu_foreground_scale"
            | "center_background_scale"
            | "submenu_indicator_size"
            | "submenu_indicator_y_ratio"
            | "outer_ring_margin"
            | "outer_rim_width",
        )
        | ("text", "font_size" | "text_box_scale" | "vertical_ratio")
        | ("effects", "menu_shadow_width") => Some(Scalar),
        _ => None,
    }
}

pub fn override_payload(value: &serde_json::Value) -> Option<serde_json::Value> {
    value.get("value").cloned()
}

pub fn with_payload(payload: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "value": payload })
}

pub fn create_skin(
    session: &mut RadialAuthoringSession,
    name: &str,
) -> Result<SkinId, String> {
    let mut document = (*session.draft).clone();
    let mut ordinal = document.skins.len() + 1;
    let id = loop {
        let candidate = SkinId::new(format!("skin-{ordinal}"));
        if !document.skins.iter().any(|skin| skin.id == candidate) {
            break candidate;
        }
        ordinal += 1;
    };
    document.skins.push(crate::radial::model::SkinDefinition {
        id: id.clone(),
        name: name.to_owned(),
        style: Default::default(),
    });
    session
        .replace_document_atomic_and_select(
            document,
            Some(crate::radial::authoring::StableSelection::Skin(id.clone())),
        )
        .map_err(|error| format!("{error:?}"))?;
    Ok(id)
}

pub fn duplicate_skin(
    session: &mut RadialAuthoringSession,
    source: &SkinId,
) -> Result<SkinId, String> {
    let mut document = (*session.draft).clone();
    let mut copy = document
        .skins
        .iter()
        .find(|skin| &skin.id == source)
        .cloned()
        .ok_or("skin missing")?;
    let mut ordinal = document.skins.len() + 1;
    copy.id = loop {
        let id = SkinId::new(format!("skin-{ordinal}"));
        if !document.skins.iter().any(|skin| skin.id == id) {
            break id;
        }
        ordinal += 1;
    };
    copy.name = format!("{} copy", copy.name);
    let id = copy.id.clone();
    document.skins.push(copy);
    session
        .replace_document_atomic_and_select(
            document,
            Some(crate::radial::authoring::StableSelection::Skin(id.clone())),
        )
        .map_err(|error| format!("{error:?}"))?;
    Ok(id)
}

pub fn reset_scope(
    session: &mut RadialAuthoringSession,
    scope: &StyleScope,
) -> Result<(), String> {
    let mut document = (*session.draft).clone();
    let empty = match scope {
        StyleScope::Ring { .. } => {
            serde_json::to_value(crate::radial::model::RingStyleLayer::default())
        }
        StyleScope::Cell { .. } => {
            serde_json::to_value(crate::radial::model::CellStyleLayer::default())
        }
        _ => serde_json::to_value(crate::radial::model::StyleOverrides::default()),
    }
    .map_err(|error| error.to_string())?;
    set_scope_json(&mut document, scope, empty)?;
    session
        .replace_document_atomic(document)
        .map_err(|error| format!("{error:?}"))
}

pub fn delete_skin(
    session: &mut RadialAuthoringSession,
    id: &SkinId,
) -> Result<(), ReferenceImpact> {
    let impact = references_to_skin(&session.draft, id);
    if !impact.paths.is_empty() {
        return Err(impact);
    }
    let mut document = (*session.draft).clone();
    document.skins.retain(|skin| &skin.id != id);
    session
        .replace_document_atomic(document)
        .map_err(|_| ReferenceImpact {
            paths: vec!["authoring session rejected deletion".into()],
        })
}

pub fn rename_skin(
    session: &mut RadialAuthoringSession,
    id: &SkinId,
    name: String,
    phase: crate::radial::authoring::EditPhase,
) -> Result<(), String> {
    session
        .mutate(
            crate::radial::authoring::DocumentMutation::RenameSkin {
                id: id.clone(),
                name,
            },
            Some(crate::radial::authoring::EditKey {
                entity: format!("skin:{id}"),
                field: "name".into(),
            }),
            phase,
        )
        .map_err(|error| format!("{error:?}"))
}

/// Assign a skin to one exact menu in a single undoable document edit.
pub fn assign_menu_skin(
    session: &mut RadialAuthoringSession,
    menu_id: &MenuId,
    skin_id: &SkinId,
) -> Result<(), String> {
    let mut document = (*session.draft).clone();
    if !document.skins.iter().any(|skin| &skin.id == skin_id) {
        return Err("skin missing".into());
    }
    let menu = document.menus.iter_mut().find(|menu| &menu.id == menu_id)
        .ok_or("menu missing")?;
    menu.skin_id = skin_id.clone();
    session.replace_document_atomic(document).map_err(|error| format!("{error:?}"))
}

// Resolve the parent layers with the edited layer removed. The resulting
// values are also used when the editor promotes an inherited field to Set.
fn inherited_values(document: &RadialDocument, scope: &StyleScope) -> Result<serde_json::Value, String> {
    if matches!(scope, StyleScope::UserDefaults) {
        return serde_json::to_value(&ApplicationStyleLayer::fallback().values)
            .map_err(|error| error.to_string());
    }
    let mut parent = document.clone();
    let menu_id = match scope {
        StyleScope::Skin(id) => {
            let skin = parent.skins.iter_mut().find(|skin| &skin.id == id).ok_or("skin missing")?;
            skin.style = Default::default();
            // A skin can be edited before any menu references it.
            let mut menu = parent.menus.first().cloned()
                .or_else(|| RadialDocument::starter().menus.into_iter().next())
                .ok_or("no menu available for style resolution")?;
            menu.skin_id = id.clone();
            menu.style = Default::default();
            let tree = compile_menu_tree(&parent, &menu).map_err(|error| format!("{error:?}"))?;
            return serde_json::to_value(tree.menu.values).map_err(|error| error.to_string());
        }
        StyleScope::Menu(id) => id,
        StyleScope::Ring { menu_id, .. } | StyleScope::Cell { menu_id, .. } => menu_id,
        StyleScope::UserDefaults => unreachable!(),
    };
    let empty = match scope {
        StyleScope::Ring { .. } => serde_json::to_value(crate::radial::model::RingStyleLayer::default()),
        StyleScope::Cell { .. } => serde_json::to_value(crate::radial::model::CellStyleLayer::default()),
        _ => serde_json::to_value(crate::radial::model::StyleOverrides::default()),
    }.map_err(|error| error.to_string())?;
    set_scope_json(&mut parent, scope, empty)?;
    let menu = parent.menus.iter().find(|menu| &menu.id == menu_id).ok_or("menu missing")?;
    let tree = compile_menu_tree(&parent, menu).map_err(|error| format!("{error:?}"))?;
    let values = match scope {
        StyleScope::Ring { ring_id, .. } => &tree.rings.get(ring_id).ok_or("ring missing")?.values,
        StyleScope::Cell { cell_id, .. } => &tree.cells.get(cell_id).ok_or("cell missing")?.values,
        _ => &tree.menu.values,
    };
    serde_json::to_value(values).map_err(|error| error.to_string())
}

pub fn rows(document: &RadialDocument, scope: &StyleScope) -> Result<Vec<StyleRow>, String> {
    let current = scope_json(document, scope)?;
    let fallback = inherited_values(document, scope)?;
    let provenance = provenance(document, scope);
    let object = current.as_object().ok_or("style layer is not an object")?;
    let mut rows = Vec::new();
    for (section, fields) in object {
        let Some(fields) = fields.as_object() else {
            continue;
        };
        for (field, current) in fields {
            let inherited = fallback
                .get(section)
                .and_then(|section| section.get(field))
                .cloned()
                .unwrap_or(serde_json::Value::String("inherit".into()));
            rows.push(StyleRow {
                section: section.clone(),
                field: field.clone(),
                current: current.clone(),
                inherited,
                source: style_field(section, field).and_then(&provenance),
            });
        }
    }
    Ok(rows)
}

pub fn set_override(
    session: &mut RadialAuthoringSession,
    scope: &StyleScope,
    section: &str,
    field: &str,
    value: serde_json::Value,
) -> Result<(), String> {
    let mut document = (*session.draft).clone();
    let mut layer = scope_json(&document, scope)?;
    let slot = layer
        .get_mut(section)
        .and_then(|section| section.get_mut(field))
        .ok_or_else(|| format!("{section}.{field} is not legal at this scope"))?;
    *slot = value;
    set_scope_json(&mut document, scope, layer)?;
    session
        .replace_document_atomic(document)
        .map_err(|error| format!("{error:?}"))
}

pub fn set_override_edit(
    session: &mut RadialAuthoringSession,
    scope: &StyleScope,
    section: &str,
    field: &str,
    value: serde_json::Value,
    phase: crate::radial::authoring::EditPhase,
) -> Result<(), String> {
    let mut document = (*session.draft).clone();
    let mut layer = scope_json(&document, scope)?;
    let slot = layer
        .get_mut(section)
        .and_then(|section| section.get_mut(field))
        .ok_or_else(|| format!("{section}.{field} is not legal at this scope"))?;
    *slot = value;
    set_scope_json(&mut document, scope, layer)?;
    session
        .replace_document_edit(
            document,
            crate::radial::authoring::EditKey {
                entity: format!("style:{scope:?}"),
                field: format!("{section}.{field}"),
            },
            phase,
        )
        .map_err(|error| format!("{error:?}"))
}

pub fn set_media_override(
    session: &mut RadialAuthoringSession,
    scope: &StyleScope,
    section: &str,
    field: &str,
    choice: &ResourceChoice,
) -> Result<(), String> {
    let mut document = (*session.draft).clone();
    let mut layer = scope_json(&document, scope)?;
    let slot = layer
        .get_mut(section)
        .and_then(|section| section.get_mut(field))
        .ok_or_else(|| format!("{section}.{field} is not legal at this scope"))?;
    *slot = serde_json::to_value(Override::Value(choice.media_reference()))
        .map_err(|error| error.to_string())?;
    set_scope_json(&mut document, scope, layer)?;
    let mut mutations = session.pending_assets.clone();
    if let ResourceChoice::Managed { record, .. } = choice
        && !document.assets.iter().any(|asset| asset.id == record.id)
    {
        document.assets.push(record.clone());
    }
    choice.stage(&mut mutations);
    session
        .replace_document_and_assets_atomic(document, mutations)
        .map_err(|error| format!("{error:?}"))
}

pub fn inherit_value() -> serde_json::Value {
    serde_json::to_value(Override::<serde_json::Value>::Inherit).unwrap_or_default()
}

pub fn clear_value() -> serde_json::Value {
    serde_json::to_value(Override::<serde_json::Value>::Clear).unwrap_or_default()
}

pub fn is_media_field(section: &str, field: &str) -> bool {
    matches!(
        style_field(section, field),
        Some(
            StyleField::ItemGlow
                | StyleField::MenuOuterRim
                | StyleField::MenuBackground
                | StyleField::ItemBackground
                | StyleField::ItemForeground
                | StyleField::ItemShadow
                | StyleField::MenuForeground
                | StyleField::CenterBackground
                | StyleField::CenterImage
                | StyleField::SubmenuIndicator
                | StyleField::SoundOnShow
                | StyleField::SoundOnClose
                | StyleField::SoundOnSelect
                | StyleField::SoundOnSubmenuShow
                | StyleField::SoundOnSubmenuClose
        )
    )
}

fn scope_json(document: &RadialDocument, scope: &StyleScope) -> Result<serde_json::Value, String> {
    match scope {
        StyleScope::UserDefaults => serde_json::to_value(&document.user_style_defaults.values),
        StyleScope::Skin(id) => serde_json::to_value(
            &document
                .skins
                .iter()
                .find(|skin| &skin.id == id)
                .ok_or("skin missing")?
                .style
                .values,
        ),
        StyleScope::Menu(id) => serde_json::to_value(
            &document
                .menus
                .iter()
                .find(|menu| &menu.id == id)
                .ok_or("menu missing")?
                .style
                .values,
        ),
        StyleScope::Ring { menu_id, ring_id } => serde_json::to_value(
            &document
                .menus
                .iter()
                .find(|menu| &menu.id == menu_id)
                .and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
                .ok_or("ring missing")?
                .style,
        ),
        StyleScope::Cell {
            menu_id,
            ring_id,
            cell_id,
        } => serde_json::to_value(
            &document
                .menus
                .iter()
                .find(|menu| &menu.id == menu_id)
                .and_then(|menu| menu.rings.iter().find(|ring| &ring.id == ring_id))
                .and_then(|ring| ring.cells.iter().find(|cell| &cell.id == cell_id))
                .ok_or("cell missing")?
                .style,
        ),
    }
    .map_err(|error| error.to_string())
}

fn set_scope_json(
    document: &mut RadialDocument,
    scope: &StyleScope,
    value: serde_json::Value,
) -> Result<(), String> {
    match scope {
        StyleScope::UserDefaults => {
            document.user_style_defaults.values =
                serde_json::from_value(value).map_err(|error| error.to_string())?;
        }
        StyleScope::Skin(id) => {
            document
                .skins
                .iter_mut()
                .find(|skin| &skin.id == id)
                .ok_or("skin missing")?
                .style
                .values = serde_json::from_value(value).map_err(|error| error.to_string())?;
        }
        StyleScope::Menu(id) => {
            document
                .menus
                .iter_mut()
                .find(|menu| &menu.id == id)
                .ok_or("menu missing")?
                .style
                .values = serde_json::from_value(value).map_err(|error| error.to_string())?;
        }
        StyleScope::Ring { menu_id, ring_id } => {
            document
                .menus
                .iter_mut()
                .find(|menu| &menu.id == menu_id)
                .and_then(|menu| menu.rings.iter_mut().find(|ring| &ring.id == ring_id))
                .ok_or("ring missing")?
                .style = serde_json::from_value(value).map_err(|error| error.to_string())?;
        }
        StyleScope::Cell {
            menu_id,
            ring_id,
            cell_id,
        } => {
            document
                .menus
                .iter_mut()
                .find(|menu| &menu.id == menu_id)
                .and_then(|menu| menu.rings.iter_mut().find(|ring| &ring.id == ring_id))
                .and_then(|ring| ring.cells.iter_mut().find(|cell| &cell.id == cell_id))
                .ok_or("cell missing")?
                .style = serde_json::from_value(value).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn provenance<'a>(
    document: &'a RadialDocument,
    scope: &'a StyleScope,
) -> Box<dyn Fn(StyleField) -> Option<StyleSource> + 'a> {
    // Compile only the layers at or below the edited scope. A menu override
    // must not obscure the source shown for its skin or user defaults.
    let tree = match scope {
        StyleScope::Skin(skin_id) => document.menus.first().and_then(|menu| {
            let mut menu = menu.clone();
            menu.skin_id = skin_id.clone();
            menu.style = Default::default();
            compile_menu_tree(document, &menu).ok()
        }),
        StyleScope::UserDefaults => document.menus.first().and_then(|menu| {
            let mut document = document.clone();
            let mut menu = menu.clone();
            menu.style = Default::default();
            document.skins.iter_mut().find(|skin| skin.id == menu.skin_id)?.style = Default::default();
            compile_menu_tree(&document, &menu).ok()
        }),
        StyleScope::Menu(id)
        | StyleScope::Ring { menu_id: id, .. }
        | StyleScope::Cell { menu_id: id, .. } => document.menus.iter()
            .find(|menu| &menu.id == id)
            .and_then(|menu| compile_menu_tree(document, menu).ok()),
    };
    Box::new(move |field| match (scope, &tree) {
        (StyleScope::Menu(_) | StyleScope::Skin(_) | StyleScope::UserDefaults, Some(tree)) => {
            tree.menu.source(field).cloned()
        }
        (StyleScope::Ring { ring_id, .. }, Some(tree)) => {
            tree.rings.get(ring_id)?.source(field).cloned()
        }
        (StyleScope::Cell { cell_id, .. }, Some(tree)) => {
            tree.cells.get(cell_id)?.source(field).cloned()
        }
        _ => None,
    })
}

#[cfg(test)]
mod inherited_tests {
    use super::*;

    #[test]
    fn inherited_payload_comes_from_the_immediate_parent_at_each_scope() {
        let mut document = RadialDocument::starter();
        document.user_style_defaults.values.text.font_size = Override::Value(16.0);
        document.skins[0].style.values.text.font_size = Override::Value(20.0);
        document.menus[0].style.values.text.font_size = Override::Value(24.0);
        document.menus[0].rings[0].style.text.font_size = Override::Value(28.0);
        document.menus[0].rings[0].cells[0].style.text.font_size = Override::Value(32.0);
        let menu = &document.menus[0];
        let ring = &menu.rings[0];
        let cell = &ring.cells[0];
        let cases = [
            (StyleScope::Skin(document.skins[0].id.clone()), 16.0),
            (StyleScope::Menu(menu.id.clone()), 20.0),
            (StyleScope::Ring { menu_id: menu.id.clone(), ring_id: ring.id.clone() }, 24.0),
            (StyleScope::Cell { menu_id: menu.id.clone(), ring_id: ring.id.clone(), cell_id: cell.id.clone() }, 28.0),
        ];
        for (scope, expected) in cases {
            let row = rows(&document, &scope).unwrap().into_iter()
                .find(|row| row.section == "text" && row.field == "font_size").unwrap();
            assert_eq!(override_payload(&row.inherited).unwrap().as_f64(), Some(expected));
        }
    }
}

macro_rules! paths {
    ($( $section:ident . $field:ident => $variant:ident ),+ $(,)?) => {
        pub fn style_field(section: &str, field: &str) -> Option<StyleField> {
            match (section, field) {
                $((stringify!($section), stringify!($field)) => Some(StyleField::$variant),)+
                _ => None,
            }
        }
    };
}

paths!(
    images.item_glow => ItemGlow, images.menu_outer_rim => MenuOuterRim,
    images.menu_background => MenuBackground, images.item_background => ItemBackground,
    images.item_foreground => ItemForeground, images.item_shadow => ItemShadow,
    images.menu_foreground => MenuForeground, images.center_background => CenterBackground,
    images.center_image => CenterImage, images.submenu_indicator => SubmenuIndicator,
    images.item_glow_opacity => ItemGlowOpacity, images.menu_outer_rim_opacity => MenuOuterRimOpacity,
    images.menu_background_opacity => MenuBackgroundOpacity, images.item_background_opacity => ItemBackgroundOpacity,
    images.item_foreground_opacity => ItemForegroundOpacity, images.item_shadow_opacity => ItemShadowOpacity,
    images.menu_foreground_opacity => MenuForegroundOpacity, images.center_background_opacity => CenterBackgroundOpacity,
    images.center_image_opacity => CenterImageOpacity, images.submenu_indicator_opacity => SubmenuIndicatorOpacity,
    images.icon_opacity => IconOpacity,
    geometry.menu_scale => MenuScale, geometry.item_size => ItemSize, geometry.radius_scale => RadiusScale,
    geometry.center_size => CenterSize, geometry.center_image_scale => CenterImageScale,
    geometry.item_image_scale => ItemImageScale, geometry.item_image_y_ratio => ItemImageYRatio,
    geometry.item_background_scale => ItemBackgroundScale, geometry.item_foreground_scale => ItemForegroundScale,
    geometry.item_shadow_scale => ItemShadowScale, geometry.menu_background_scale => MenuBackgroundScale,
    geometry.menu_foreground_scale => MenuForegroundScale, geometry.center_background_scale => CenterBackgroundScale,
    geometry.submenu_indicator_size => SubmenuIndicatorSize, geometry.submenu_indicator_y_ratio => SubmenuIndicatorYRatio,
    geometry.outer_ring_margin => OuterRingMargin, geometry.outer_rim_width => OuterRimWidth,
    geometry.item_background_on_center => ItemBackgroundOnCenter, geometry.item_background_on_items => ItemBackgroundOnItems,
    text.visible => TextVisible, text.submenu_indicator_text => SubmenuIndicatorText,
    text.font_family => FontFamily, text.font_size => FontSize, text.color => TextColor,
    text.bold => Bold, text.italic => Italic, text.underline => Underline, text.strikeout => Strikeout,
    text.shadow_enabled => TextShadowEnabled, text.shadow_color => TextShadowColor,
    text.shadow_offset => TextShadowOffset, text.text_box_scale => TextBoxScale,
    text.vertical_ratio => TextVerticalRatio,
    effects.glow_enabled => GlowEnabled, effects.tooltip_mode => TooltipMode,
    effects.emphasize_selection => EmphasizeSelection,
    effects.menu_shadow_width => MenuShadowWidth, effects.menu_shadow_inner_color => MenuShadowInnerColor,
    effects.menu_shadow_outer_color => MenuShadowOuterColor,
    quality.text => TextQuality, quality.shape => ShapeQuality, quality.interpolation => InterpolationQuality,
    sounds.on_show => SoundOnShow, sounds.on_close => SoundOnClose, sounds.on_select => SoundOnSelect,
    sounds.on_submenu_show => SoundOnSubmenuShow, sounds.on_submenu_close => SoundOnSubmenuClose,
    window.always_on_top => AlwaysOnTop, window.activate_on_show => ActivateOnShow,
    window.fill_center_hit_zone => FillCenterHitZone, window.fill_item_hit_zones => FillItemHitZones,
);


#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceChoice {
    Managed {
        record: AssetRecord,
        bytes: Arc<[u8]>,
    },
    External {
        path: String,
    },
    SearchPath {
        file_name: String,
    },
    IconResource {
        path: String,
        index: u32,
    },
}

impl ResourceChoice {
    pub fn from_selected_file(
        path: &std::path::Path,
        bytes: Vec<u8>,
        kind: MediaKind,
        managed: bool,
    ) -> Result<Self, String> {
        crate::radial::assets::validate_packaged_media(&bytes, kind)
            .map_err(|error| error.to_string())?;
        if !managed {
            return Ok(Self::External {
                path: path.to_string_lossy().to_string(),
            });
        }
        let digest = sha256_hex(&bytes);
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .filter(|value| {
                value
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric())
            })
            .map(|value| format!(".{}", value.to_ascii_lowercase()))
            .unwrap_or_default();
        let prefix = match kind {
            MediaKind::Image => "image",
            MediaKind::Sound => "sound",
        };
        let id = AssetId::new(format!("{prefix}-{}", &digest[..16]));
        Ok(Self::Managed {
            record: AssetRecord {
                id,
                kind,
                relative_path: format!("{digest}{extension}"),
                content_sha256: digest,
                byte_len: bytes.len() as u64,
            },
            bytes: bytes.into(),
        })
    }

    pub fn media_reference(&self) -> MediaReference {
        match self {
            Self::Managed { record, .. } => MediaReference::Managed {
                asset_id: record.id.clone(),
            },
            Self::External { path } => MediaReference::ExternalFile { path: path.clone() },
            Self::SearchPath { file_name } => MediaReference::SearchPath {
                file_name: file_name.clone(),
            },
            Self::IconResource { path, index } => MediaReference::IconResource {
                path: path.clone(),
                index: *index,
            },
        }
    }

    pub fn portability_diagnostic(&self) -> &'static str {
        match self {
            Self::Managed { .. } => "Managed and portable",
            Self::External { .. } => "External path; excluded from portable packages",
            Self::SearchPath { .. } => "Search-path reference; excluded from portable packages",
            Self::IconResource { .. } => "System icon resource; excluded from portable packages",
        }
    }

    pub fn stage(&self, mutations: &mut AssetMutations) {
        if let Self::Managed { record, bytes } = self {
            mutations
                .additions
                .retain(|addition| addition.record.id != record.id);
            mutations.deletions.retain(|id| id != &record.id);
            mutations.additions.push(ManagedAssetAddition {
                record: record.clone(),
                bytes: Arc::clone(bytes),
            });
        }
    }
}
