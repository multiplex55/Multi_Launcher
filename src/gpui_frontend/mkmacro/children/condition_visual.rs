use super::super::action_draft::{self, ClickTarget};
use multi_launcher::mkmacro::{
    AlphaPolicy, MkCondition, MkImageRef, MkImageSearchCondition, MkOcrLanguage,
    MkOcrMatchMode, MkOcrOccurrence, MkOcrSearchCondition, MkOcrSearchSpec, ReturnPoint,
};

pub(super) enum Draft {
    Image(MkImageSearchCondition),
    Ocr(MkOcrSearchCondition),
    Pixel(action_draft::pixel_draft::PixelCheckDraft),
}

impl Draft {
    pub(super) fn region(&self, values: &[&str]) -> Result<multi_launcher::mkmacro::SearchRegion, &'static str> {
        match self {
            Self::Image(s) => action_draft::compose_visual_region(&s.region, values),
            Self::Ocr(s) => action_draft::compose_visual_region(&s.search.region, values),
            Self::Pixel(_) => Err("A pixel target has no search region."),
        }
    }

    pub(super) fn from_condition(condition: MkCondition) -> Option<Self> {
        match condition {
            MkCondition::ImageSearch { search, .. } => Some(Self::Image(search)),
            MkCondition::OcrTextSearch { search, .. } => Some(Self::Ocr(search)),
            MkCondition::PixelResult { target, color, tolerance } =>
                Some(Self::Pixel(action_draft::pixel_draft::PixelCheckDraft::new(target, color, tolerance))),
            _ => None,
        }
    }

    pub(super) fn values(&self) -> Vec<String> {
        match self {
            Self::Image(s) => {
                let mut v = action_draft::visual_values(&s.region, None, None);
                v.extend([
                    s.image.filename().to_owned(), s.tolerance.to_string(),
                    match s.alpha { AlphaPolicy::Compare => "Compare", AlphaPolicy::Ignore => "Ignore" }.into(),
                    match s.return_point { ReturnPoint::Center => "Center", ReturnPoint::TopLeft => "Top Left" }.into(),
                ]);
                v
            }
            Self::Ocr(s) => {
                let s = &s.search;
                let mut v = action_draft::visual_values(&s.region, None, None);
                v.extend([
                    s.text.clone(),
                    match s.language { MkOcrLanguage::Auto => "Auto", MkOcrLanguage::LanguageTag(_) => "Language tag" }.into(),
                    match &s.language { MkOcrLanguage::Auto => String::new(), MkOcrLanguage::LanguageTag(t) => t.clone() },
                    match s.match_mode { MkOcrMatchMode::Contains => "Contains", MkOcrMatchMode::WholeWordPhrase => "Whole word phrase", MkOcrMatchMode::Regex => "Regex" }.into(),
                    if s.case_sensitive { "Yes" } else { "No" }.into(),
                    match s.occurrence { MkOcrOccurrence::First => "First", MkOcrOccurrence::Nth(_) => "Nth" }.into(),
                    match s.occurrence { MkOcrOccurrence::First => "1".into(), MkOcrOccurrence::Nth(n) => n.to_string() },
                ]);
                v
            }
            Self::Pixel(draft) => draft.values(),
        }
    }

    pub(super) fn compose(&self, v: &[&str], found: bool) -> Result<MkCondition, &'static str> {
        match self {
            Self::Image(s) if v.len() == 14 => {
                let image = MkImageRef::new(v[10]).map_err(|_| "Choose a valid reference PNG filename.")?;
                let mut search = s.clone();
                search.image = image;
                search.region = action_draft::compose_visual_region(&s.region, v)?;
                search.tolerance = v[11].trim().parse().map_err(|_| "Tolerance must be from 0 to 255.")?;
                search.alpha = match v[12] { "Compare" => AlphaPolicy::Compare, "Ignore" => AlphaPolicy::Ignore, _ => return Err("Choose an alpha policy.") };
                search.return_point = match v[13] { "Center" => ReturnPoint::Center, "Top Left" => ReturnPoint::TopLeft, _ => return Err("Choose a return point.") };
                Ok(MkCondition::ImageSearch { search, found })
            }
            Self::Ocr(s) if v.len() == 17 => {
                let search = MkOcrSearchSpec {
                    text: v[10].to_owned(),
                    region: action_draft::compose_visual_region(&s.search.region, v)?,
                    language: match v[11] { "Auto" => MkOcrLanguage::Auto, "Language tag" => MkOcrLanguage::LanguageTag(v[12].to_owned()), _ => return Err("Choose an OCR language.") },
                    match_mode: match v[13] { "Contains" => MkOcrMatchMode::Contains, "Whole word phrase" => MkOcrMatchMode::WholeWordPhrase, "Regex" => MkOcrMatchMode::Regex, _ => return Err("Choose an OCR match mode.") },
                    case_sensitive: match v[14] { "Yes" => true, "No" => false, _ => return Err("Choose case sensitivity.") },
                    occurrence: match v[15] { "First" => MkOcrOccurrence::First, "Nth" => MkOcrOccurrence::Nth(v[16].trim().parse().map_err(|_| "Enter an occurrence number.")?), _ => return Err("Choose an occurrence.") },
                };
                Ok(MkCondition::OcrTextSearch { search: MkOcrSearchCondition { search }, found })
            }
            Self::Pixel(draft) => match draft.compose(v)? {
                multi_launcher::mkmacro::MkAction::PixelCheck { target, color, tolerance } =>
                    Ok(MkCondition::PixelResult { target, color, tolerance }),
                _ => Err("Pixel condition changed."),
            },
            _ => Err("Visual condition fields changed."),
        }
    }

    pub(super) fn is_pixel(&self) -> bool { matches!(self, Self::Pixel(_)) }
    pub(super) fn is_image(&self) -> bool { matches!(self, Self::Image(_)) }
    pub(super) fn target(&self) -> Option<ClickTarget> {
        match self { Self::Pixel(p) => Some(p.target()), _ => None }
    }
    pub(super) fn select_target(&mut self, target: ClickTarget) {
        if let Self::Pixel(p) = self {
            p.select_target(target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::mkmacro::{MkCoordinateTarget, MkImageSearchCondition, MkPoint, SearchRegion, MkWindowMatcher};

    #[::core::prelude::v1::test]
    fn visual_conditions_roundtrip_when_nested_and_preserve_expected_result() {
        let image = MkCondition::ImageSearch {
            search: MkImageSearchCondition {
                image: MkImageRef::new("reference.png").unwrap(),
                region: SearchRegion::Window { matcher: MkWindowMatcher {
                    process: Some("app.exe".into()), title: Some("Title".into()), ..Default::default()
                } },
                tolerance: 42, alpha: AlphaPolicy::Ignore, return_point: ReturnPoint::TopLeft,
            },
            found: false,
        };
        let ocr = MkCondition::OcrTextSearch {
            search: MkOcrSearchCondition { search: MkOcrSearchSpec {
                text: "hello".into(), language: MkOcrLanguage::LanguageTag("en-US".into()),
                match_mode: MkOcrMatchMode::WholeWordPhrase, case_sensitive: true,
                occurrence: MkOcrOccurrence::Nth(2), ..Default::default()
            } },
            found: false,
        };
        let pixel = MkCondition::PixelResult {
            target: MkCoordinateTarget::Pixel { search_id: 17, offset: MkPoint { x: -2, y: 5 } },
            color: "#123456".into(), tolerance: 10,
        };
        let original = MkCondition::All { conditions: vec![
            image.clone(), MkCondition::Not { condition: Box::new(ocr.clone()) }, pixel.clone(),
        ] };
        let reopen = |condition: MkCondition, found| {
            let draft = Draft::from_condition(condition).unwrap();
            let fields = draft.values();
            draft.compose(&fields.iter().map(String::as_str).collect::<Vec<_>>(), found).unwrap()
        };
        let rebuilt = MkCondition::All { conditions: vec![
            reopen(image, false), MkCondition::Not { condition: Box::new(reopen(ocr, false)) },
            reopen(pixel, true),
        ] };
        assert_eq!(rebuilt, original);
    }

    #[::core::prelude::v1::test]
    fn visual_conditions_reject_invalid_edits() {
        let condition = MkCondition::ImageSearch {
            search: MkImageSearchCondition {
                image: MkImageRef::new("reference.png").unwrap(), region: Default::default(),
                tolerance: 0, alpha: Default::default(), return_point: Default::default(),
            }, found: true,
        };
        let draft = Draft::from_condition(condition).unwrap();
        let mut fields = draft.values();
        fields[10] = "../outside.png".into();
        assert!(draft.compose(&fields.iter().map(String::as_str).collect::<Vec<_>>(), true).is_err());
        fields[10] = "reference.png".into();
        fields[11] = "256".into();
        assert!(draft.compose(&fields.iter().map(String::as_str).collect::<Vec<_>>(), true).is_err());
    }

    #[::core::prelude::v1::test]
    fn nested_visual_picker_values_preserve_other_condition_data() {
        use multi_launcher::mkmacro::{MkCoordinateTarget, MkPoint};
        let original = MkCondition::ImageSearch {
            search: MkImageSearchCondition {
                image: MkImageRef::new("reference.png").unwrap(),
                region: SearchRegion::Window { matcher: MkWindowMatcher {
                    process: Some("old.exe".into()), ..Default::default()
                } },
                tolerance: 42, alpha: AlphaPolicy::Ignore, return_point: ReturnPoint::TopLeft,
            },
            found: false,
        };
        let draft = Draft::from_condition(original).unwrap();
        let mut values = draft.values();
        values[4] = "Rectangle".into();
        for (field, value) in values[..4].iter_mut().zip(["-30", "12", "200", "100"]) {
            *field = value.into();
        }
        let rectangle = draft.compose(&values.iter().map(String::as_str).collect::<Vec<_>>(), false).unwrap();
        let MkCondition::ImageSearch { search, found } = rectangle else { panic!("image required") };
        assert!(!found);
        assert_eq!(search.region, SearchRegion::Rectangle {
            rect: multi_launcher::mkmacro::ScreenRect::new(-30, 12, 200, 100)
        });
        assert_eq!(search.tolerance, 42);
        assert_eq!(search.alpha, AlphaPolicy::Ignore);
        assert_eq!(search.return_point, ReturnPoint::TopLeft);

        let pixel = Draft::from_condition(MkCondition::PixelResult {
            target: MkCoordinateTarget::WindowClient { matcher: MkWindowMatcher {
                process: Some("app.exe".into()), ..Default::default()
            }, point: MkPoint { x: 1, y: 2 } },
            color: "#123456".into(), tolerance: 8,
        }).unwrap();
        let mut values = pixel.values();
        values[0] = "-5".into();
        values[1] = "9".into();
        values[7] = "#ABCDEF".into();
        let rebuilt = pixel.compose(&values.iter().map(String::as_str).collect::<Vec<_>>(), true).unwrap();
        assert_eq!(rebuilt, MkCondition::PixelResult {
            target: MkCoordinateTarget::WindowClient { matcher: MkWindowMatcher {
                process: Some("app.exe".into()), ..Default::default()
            }, point: MkPoint { x: -5, y: 9 } },
            color: "#ABCDEF".into(), tolerance: 8,
        });
    }
}
