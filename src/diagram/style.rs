//! Bounded, source-authoritative Mermaid colors.
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::{collections::BTreeMap, fmt};
use super::rendering::DiagramFamily;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MermaidColor(pub [u8; 3]);

impl MermaidColor {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        let digits = value.strip_prefix('#').ok_or("color must begin with #")?;
        let expanded = match digits.len() {
            3 if digits.is_ascii() => digits.chars().flat_map(|c| [c, c]).collect::<String>(),
            6 if digits.is_ascii() => digits.to_owned(),
            _ => return Err("color must use #RGB or #RRGGBB"),
        };
        let value = u32::from_str_radix(&expanded, 16).map_err(|_| "invalid hexadecimal color")?;
        Ok(Self([(value >> 16) as u8, (value >> 8) as u8, value as u8]))
    }
    pub fn hex(self) -> String { format!("#{:02x}{:02x}{:02x}", self.0[0], self.0[1], self.0[2]) }
}
impl Serialize for MermaidColor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> { serializer.serialize_str(&self.hex()) }
}
impl<'de> Deserialize<'de> for MermaidColor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(de::Error::custom)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MermaidTheme { Default, Dark, Forest, Neutral }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct MermaidThemeVariables {
    #[serde(skip_serializing_if = "Option::is_none")] pub primary_color: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub primary_border_color: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub primary_text_color: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub line_color: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub background: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub secondary_color: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub tertiary_color: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub mindmap_root_fill: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub mindmap_root_text: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub mindmap_edge_color: Option<MermaidColor>,
    #[serde(default, deserialize_with = "bounded_palette", skip_serializing_if = "Vec::is_empty")] pub mindmap_section_colors: Vec<MermaidColor>,
    #[serde(default, deserialize_with = "bounded_palette", skip_serializing_if = "Vec::is_empty")] pub mindmap_section_label_colors: Vec<MermaidColor>,
    #[serde(default, deserialize_with = "bounded_palette", skip_serializing_if = "Vec::is_empty")] pub mindmap_section_line_colors: Vec<MermaidColor>,
    #[serde(default, deserialize_with = "bounded_palette", skip_serializing_if = "Vec::is_empty")] pub timeline_event_colors: Vec<MermaidColor>,
    #[serde(default, deserialize_with = "bounded_palette", skip_serializing_if = "Vec::is_empty")] pub pie_colors: Vec<MermaidColor>,
    #[serde(default, deserialize_with = "bounded_palette", skip_serializing_if = "Vec::is_empty")] pub git_colors: Vec<MermaidColor>,
    #[serde(default, deserialize_with = "bounded_palette", skip_serializing_if = "Vec::is_empty")] pub git_inv_colors: Vec<MermaidColor>,
    #[serde(default, deserialize_with = "bounded_palette", skip_serializing_if = "Vec::is_empty")] pub git_branch_label_colors: Vec<MermaidColor>,
}
fn bounded_palette<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<MermaidColor>, D::Error> {
    struct PaletteVisitor;
    impl<'de> de::Visitor<'de> for PaletteVisitor {
        type Value = Vec<MermaidColor>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("a palette of at most eight colors") }
        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut colors = Vec::new();
            while let Some(color) = seq.next_element()? {
                if colors.len() == 8 { return Err(de::Error::custom("palette exceeds eight colors")); }
                colors.push(color);
            }
            if colors.is_empty() { return Err(de::Error::custom("palette must not be empty")); }
            Ok(colors)
        }
    }
    deserializer.deserialize_seq(PaletteVisitor)
}
impl MermaidThemeVariables { pub fn is_empty(&self) -> bool { self == &Self::default() } }
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct MermaidStyle {
    #[serde(skip_serializing_if = "Option::is_none")] pub theme: Option<MermaidTheme>,
    #[serde(skip_serializing_if = "MermaidThemeVariables::is_empty")] pub theme_variables: Box<MermaidThemeVariables>,
}
impl MermaidStyle {
    pub fn is_empty(&self) -> bool { self.theme.is_none() && self.theme_variables.is_empty() }
    pub fn is_valid(&self) -> bool {
        let vars = &self.theme_variables;
        [&vars.mindmap_section_colors, &vars.mindmap_section_label_colors, &vars.mindmap_section_line_colors,
         &vars.timeline_event_colors, &vars.pie_colors, &vars.git_colors, &vars.git_inv_colors, &vars.git_branch_label_colors]
            .iter().all(|palette| palette.len() <= 8)
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MermaidNodeStyle {
    #[serde(skip_serializing_if = "Option::is_none")] pub fill: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub stroke: Option<MermaidColor>,
    #[serde(skip_serializing_if = "Option::is_none")] pub color: Option<MermaidColor>,
}
impl MermaidNodeStyle { pub fn is_empty(&self) -> bool { self == &Self::default() } }

/// Returns the recognized leading init line and its byte range. Other directive
/// syntax remains visible to the existing strict body admission.
pub fn extract_style(source: &str) -> Result<(MermaidStyle, Option<std::ops::Range<usize>>), (usize, String)> {
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let content = line.trim();
        if content.is_empty() { offset += line.len(); continue; }
        if content.starts_with("%%") && !content.starts_with("%%{") {
            offset += line.len();
            continue;
        }
        if !content.starts_with("%%{") { return Ok((MermaidStyle::default(), None)); }
        let body = content.strip_prefix("%%{init:").and_then(|s| s.strip_suffix("}%%"))
            .ok_or_else(|| (offset, "unsupported or malformed Mermaid init directive".to_owned()))?;
        let style: MermaidStyle = serde_json::from_str(body.trim()).map_err(|error| (offset, format!("invalid color init directive: {error}")))?;
        if style.is_empty() { return Err((offset, "empty color init directive".to_owned())); }
        return Ok((style, Some(offset..offset + line.len())));
    }
    Ok((MermaidStyle::default(), None))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectiveMermaidColors {
    pub explicit: bool,
    pub fill: MermaidColor,
    pub stroke: MermaidColor,
    pub text: MermaidColor,
    pub line: MermaidColor,
    pub background: MermaidColor,
    pub group_fill: MermaidColor,
    pub group_stroke: MermaidColor,
}
impl MermaidStyle {
    pub fn effective(&self) -> EffectiveMermaidColors {
        let mut colors = EffectiveMermaidColors {
            explicit: !self.is_empty(),
            fill: MermaidColor([255, 255, 255]), stroke: MermaidColor([51, 65, 85]),
            text: MermaidColor([15, 23, 42]), line: MermaidColor([71, 85, 105]),
            background: MermaidColor([249, 250, 251]),
            group_fill: MermaidColor([239, 246, 255]), group_stroke: MermaidColor([100, 116, 139]),
        };
        if let Some(theme) = self.theme {
            let name = match theme { MermaidTheme::Default => "default", MermaidTheme::Dark => "dark", MermaidTheme::Forest => "forest", MermaidTheme::Neutral => "neutral" };
            if let Some(preset) = mermaid_rs_renderer::Theme::from_name(name) {
                colors.fill = MermaidColor::parse(&preset.primary_color).unwrap_or(colors.fill);
                colors.stroke = MermaidColor::parse(&preset.primary_border_color).unwrap_or(colors.stroke);
                colors.text = MermaidColor::parse(&preset.primary_text_color).unwrap_or(colors.text);
                colors.background = MermaidColor::parse(&preset.background).unwrap_or(colors.background);
                colors.line = match preset.line_color.as_str() {
                    "lightgrey" => MermaidColor([211, 211, 211]),
                    "green" => MermaidColor([0, 128, 0]),
                    value => MermaidColor::parse(value).unwrap_or(colors.line),
                };
                colors.group_fill = MermaidColor::parse(&preset.cluster_background).unwrap_or(colors.group_fill);
                colors.group_stroke = if preset.cluster_border == "rgba(255, 255, 255, 0.25)" {
                    let [r, g, b] = colors.group_fill.0;
                    MermaidColor([((r as u16 * 3 + 255) / 4) as u8, ((g as u16 * 3 + 255) / 4) as u8, ((b as u16 * 3 + 255) / 4) as u8])
                } else { MermaidColor::parse(&preset.cluster_border).unwrap_or(colors.group_stroke) };
            }
        }
        let vars = &self.theme_variables;
        colors.fill = vars.primary_color.unwrap_or(colors.fill);
        colors.stroke = vars.primary_border_color.unwrap_or(colors.stroke);
        colors.text = vars.primary_text_color.unwrap_or(colors.text);
        colors.line = vars.line_color.unwrap_or(colors.line);
        colors.background = vars.background.unwrap_or(colors.background);
        colors.group_fill = vars.secondary_color.unwrap_or(colors.group_fill);
        colors
    }
}
impl MermaidNodeStyle {
    pub fn effective(&self, mut base: EffectiveMermaidColors) -> EffectiveMermaidColors {
        base.explicit |= !self.is_empty();
        base.fill = self.fill.unwrap_or(base.fill);
        base.stroke = self.stroke.unwrap_or(base.stroke);
        base.text = self.color.unwrap_or(base.text);
        base
    }
}

/// Replace only the recognized leading color envelope, preserving the body byte-for-byte.
pub fn edit_mermaid_style(source: &str, style: &MermaidStyle) -> Result<String, String> {
    if !style.is_valid() { return Err("palette exceeds eight colors".into()); }
    let (_, range) = extract_style(source).map_err(|(_, message)| message)?;
    let (prefix, body) = match range { Some(range) => (&source[..range.start], &source[range.end..]), None => ("", source) };
    if body.lines().any(|line| {
        let line = line.trim_start().trim_start_matches('\u{feff}').trim_start();
        line.starts_with("%%{") || line.trim() == "---"
    }) {
        return Err("unsupported directive or frontmatter must be resolved before changing colors".into());
    }
    let mut result = String::new();
    result.push_str(prefix);
    if !style.is_empty() {
        let json = serde_json::to_string(style).map_err(|error| format!("cannot format colors: {error}"))?;
        result.push_str("%%{init: "); result.push_str(&json); result.push_str("}%%\n");
    }
    result.push_str(body);
    super::mermaid::preflight_source(&result).map_err(|error| error.to_string())?;
    Ok(result)
}

/// Read a recognized leading color envelope without modifying the draft.
pub fn mermaid_source_style(source: &str) -> Result<MermaidStyle, String> {
    extract_style(source).map(|(style, _)| style).map_err(|(_, error)| error)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MermaidColorField {
    Fill, Border, Text, Line, Background, Secondary, RootFill, RootText,
    BranchFills, BranchText, BranchLines, GlobalEdge, TimelineCards, PieSlices,
    GitBranches, GitHighlights, GitBranchText,
}
impl MermaidColorField {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Fill => "fill", Self::Border => "border", Self::Text => "text", Self::Line => "line",
            Self::Background => "background", Self::Secondary => "secondary", Self::RootFill => "root_fill", Self::RootText => "root_text",
            Self::BranchFills => "branch_fills", Self::BranchText => "branch_text", Self::BranchLines => "branch_lines", Self::GlobalEdge => "global_edge",
            Self::TimelineCards => "timeline_cards", Self::PieSlices => "pie_slices", Self::GitBranches => "git_branches", Self::GitHighlights => "git_highlights", Self::GitBranchText => "git_branch_text",
        }
    }
}

pub fn mermaid_color_values(style: &MermaidStyle) -> BTreeMap<MermaidColorField, String> {
    use MermaidColorField as Field;
    let v = &style.theme_variables;
    let color = |c: Option<MermaidColor>| c.map_or_else(String::new, |c| c.hex());
    let list = |items: &[MermaidColor]| items.iter().map(|c| c.hex()).collect::<Vec<_>>().join(", ");
    BTreeMap::from([
        (Field::Fill, color(v.primary_color)), (Field::Border, color(v.primary_border_color)),
        (Field::Text, color(v.primary_text_color)), (Field::Line, color(v.line_color)),
        (Field::Background, color(v.background)), (Field::Secondary, color(v.secondary_color)),
        (Field::RootFill, color(v.mindmap_root_fill)), (Field::RootText, color(v.mindmap_root_text)),
        (Field::BranchFills, list(&v.mindmap_section_colors)), (Field::BranchText, list(&v.mindmap_section_label_colors)),
        (Field::BranchLines, list(&v.mindmap_section_line_colors)), (Field::GlobalEdge, color(v.mindmap_edge_color)),
        (Field::TimelineCards, list(&v.timeline_event_colors)), (Field::PieSlices, list(&v.pie_colors)),
        (Field::GitBranches, list(&v.git_colors)), (Field::GitHighlights, list(&v.git_inv_colors)),
        (Field::GitBranchText, list(&v.git_branch_label_colors)),
    ])
}

pub fn apply_mermaid_color_field(style: &mut MermaidStyle, field: MermaidColorField, value: &str) -> Result<(), String> {
    use MermaidColorField as Field;
    let parse_color = || -> Result<Option<MermaidColor>, String> {
        if value.trim().is_empty() { Ok(None) } else { MermaidColor::parse(value.trim()).map(Some).map_err(str::to_owned) }
    };
    let parse_list = || -> Result<Vec<MermaidColor>, String> {
        if value.trim().is_empty() { return Ok(Vec::new()); }
        let colors = value.split(',').map(|s| MermaidColor::parse(s.trim()).map_err(str::to_owned)).collect::<Result<Vec<_>, _>>()?;
        if colors.len() > 8 { return Err("A palette can contain at most eight colors.".into()); }
        Ok(colors)
    };
    let v = &mut style.theme_variables;
    match field {
        Field::Fill => v.primary_color = parse_color()?, Field::Border => v.primary_border_color = parse_color()?,
        Field::Text => v.primary_text_color = parse_color()?, Field::Line => v.line_color = parse_color()?,
        Field::Background => v.background = parse_color()?, Field::Secondary => v.secondary_color = parse_color()?,
        Field::RootFill => v.mindmap_root_fill = parse_color()?, Field::RootText => v.mindmap_root_text = parse_color()?,
        Field::BranchFills => v.mindmap_section_colors = parse_list()?, Field::BranchText => v.mindmap_section_label_colors = parse_list()?,
        Field::BranchLines => v.mindmap_section_line_colors = parse_list()?, Field::GlobalEdge => v.mindmap_edge_color = parse_color()?,
        Field::TimelineCards => v.timeline_event_colors = parse_list()?, Field::PieSlices => v.pie_colors = parse_list()?,
        Field::GitBranches => v.git_colors = parse_list()?, Field::GitHighlights => v.git_inv_colors = parse_list()?,
        Field::GitBranchText => v.git_branch_label_colors = parse_list()?,
    }
    Ok(())
}

pub fn mermaid_color_fields(family: Option<DiagramFamily>) -> &'static [(MermaidColorField, &'static str)] {
    use MermaidColorField as Field;
    match family {
        Some(DiagramFamily::Mindmap) => &[(Field::RootFill,"Root fill"),(Field::RootText,"Root text"),(Field::BranchFills,"Branch fills"),(Field::BranchText,"Branch text"),(Field::BranchLines,"Branch edges"),(Field::GlobalEdge,"Global edge (overrides branch edges)")],
        Some(DiagramFamily::EntityRelationship) => &[(Field::Secondary,"Entity header"),(Field::Background,"Body/background"),(Field::Border,"Border"),(Field::Text,"Text"),(Field::Line,"Relationship line")],
        Some(DiagramFamily::Gantt) => &[(Field::Border,"Task and section color"),(Field::Text,"Text and axis"),(Field::Line,"Axis line"),(Field::Background,"Background")],
        Some(DiagramFamily::Pie) => &[(Field::PieSlices,"Slice palette"),(Field::Text,"Title and legend text"),(Field::Line,"Outer stroke"),(Field::Background,"Background")],
        Some(DiagramFamily::GitGraph) => &[(Field::GitBranches,"Branch palette"),(Field::GitHighlights,"Commit highlight palette"),(Field::GitBranchText,"Branch label text palette"),(Field::Text,"Commit and tag text"),(Field::Line,"Branch line"),(Field::Background,"Background")],
        Some(DiagramFamily::Timeline) => &[(Field::TimelineCards,"Event card palette"),(Field::Fill,"Timeline marker"),(Field::Border,"Border"),(Field::Text,"Text"),(Field::Background,"Background")],
        Some(DiagramFamily::UserJourney) => &[(Field::Fill,"Task cards"),(Field::GitBranches,"Section and actor palette"),(Field::Border,"Border"),(Field::Text,"Text"),(Field::Line,"Line"),(Field::Background,"Background")],
        _ => &[(Field::Fill,"Fill"),(Field::Border,"Border"),(Field::Text,"Text"),(Field::Line,"Line"),(Field::Background,"Background")],
    }
}

#[cfg(test)]
mod editing_tests {
    use super::*;
    #[test]
    fn mermaid_color_fields_keep_stock_family_palettes_and_bound_input() {
        assert!(mermaid_color_fields(Some(DiagramFamily::Mindmap)).iter().any(|(field, _)| *field == MermaidColorField::GlobalEdge));
        assert!(mermaid_color_fields(Some(DiagramFamily::GitGraph)).iter().any(|(field, _)| *field == MermaidColorField::GitBranchText));
        let mut style = MermaidStyle::default();
        apply_mermaid_color_field(&mut style, MermaidColorField::PieSlices, "#abc, #DEF").unwrap();
        let values = mermaid_color_values(&style);
        assert_eq!(values[&MermaidColorField::PieSlices], "#aabbcc, #ddeeff");
        let too_many = ["#abc"; 9].join(",");
        assert!(apply_mermaid_color_field(&mut style, MermaidColorField::PieSlices, &too_many).is_err());
        assert_eq!(style.theme_variables.pie_colors.len(), 2);
        apply_mermaid_color_field(&mut style, MermaidColorField::PieSlices, " ").unwrap();
        assert!(style.theme_variables.pie_colors.is_empty());
    }

    #[test]
    fn style_edit_preserves_body_and_refuses_unknown_configuration() {
        let source = "\r\n%%{init: {\"theme\":\"dark\"}}%%\r\nflowchart TD\r\nA[\"東京\"]\r\n";
        let removed = edit_mermaid_style(source, &MermaidStyle::default()).unwrap();
        assert_eq!(removed, "\r\nflowchart TD\r\nA[\"東京\"]\r\n");
        let invalid = "%%{init: {\"securityLevel\":\"loose\"}}%%\nflowchart TD\nA\n";
        assert!(edit_mermaid_style(invalid, &MermaidStyle::default()).is_err());
        assert!(edit_mermaid_style(&format!("\u{feff}{invalid}"), &MermaidStyle::default()).is_err());
        assert!(edit_mermaid_style("flowchart TD\n%%{unknown}%%\n", &MermaidStyle::default()).is_err());
        let broken_body = "flowchart TD\nA -->\n";
        let styled = edit_mermaid_style(broken_body, &MermaidStyle { theme: Some(MermaidTheme::Dark), ..Default::default() }).unwrap();
        assert!(styled.ends_with(broken_body));
    }
}
