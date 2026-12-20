use super::{compose_visual_region, preserve_optional, visual_values, Kind};
use multi_launcher::mkmacro::{
    validate_authored_ocr_action, MkAction, MkMouseButton, MkOcrClickPayload,
    MkOcrFindPayload, MkOcrLanguage, MkOcrMatchMode, MkOcrOccurrence, MkOcrReadPayload,
    MkOcrSearchSpec, MkWaitOptions, MkImageNotFoundPolicy, SearchRegion,
};

pub(super) fn default_action(kind: Kind) -> MkAction {
    let search = MkOcrSearchSpec { text: "Text".into(), ..Default::default() };
    match kind {
        Kind::OcrFind => MkAction::OcrFindText(MkOcrFindPayload { search, ..Default::default() }),
        Kind::OcrClick => MkAction::OcrClickText(MkOcrClickPayload { search, ..Default::default() }),
        Kind::OcrRead => MkAction::OcrReadText(MkOcrReadPayload { output_variable: "text".into(), ..Default::default() }),
        _ => unreachable!("OCR kind required"),
    }
}

pub(super) fn region(action: &MkAction) -> Option<&SearchRegion> {
    match action {
        MkAction::OcrFindText(p) => Some(&p.search.region),
        MkAction::OcrClickText(p) => Some(&p.search.region),
        MkAction::OcrReadText(p) => Some(&p.region),
        _ => None,
    }
}

fn language_values(language: &MkOcrLanguage) -> [String; 2] {
    match language {
        MkOcrLanguage::Auto => ["Auto".into(), String::new()],
        MkOcrLanguage::LanguageTag(tag) => ["Language tag".into(), tag.clone()],
    }
}

fn button_name(button: &MkMouseButton) -> &'static str {
    match button {
        MkMouseButton::Left => "Left", MkMouseButton::Right => "Right",
        MkMouseButton::Middle => "Middle", MkMouseButton::X1 => "X1", MkMouseButton::X2 => "X2",
    }
}

pub(super) fn values(action: &MkAction) -> Vec<String> {
    let Some(region) = region(action) else { return Vec::new() };
    let mut fields = visual_values(region, None, None);
    let (search, wait, policy) = match action {
        MkAction::OcrFindText(p) => (&p.search, &p.wait, &p.not_found_policy),
        MkAction::OcrClickText(p) => (&p.search, &p.wait, &p.not_found_policy),
        MkAction::OcrReadText(p) => {
            fields.push(String::new());
            fields.extend(language_values(&p.language));
            fields.resize(20, String::new());
            fields.push(p.output_variable.clone());
            return fields;
        }
        _ => return fields,
    };
    fields.push(search.text.clone());
    fields.extend(language_values(&search.language));
    fields.extend([
        match search.match_mode {
            MkOcrMatchMode::Contains => "Contains",
            MkOcrMatchMode::WholeWordPhrase => "Whole word phrase",
            MkOcrMatchMode::Regex => "Regex",
        }.into(),
        if search.case_sensitive { "Yes" } else { "No" }.into(),
        match search.occurrence { MkOcrOccurrence::First => "First", MkOcrOccurrence::Nth(_) => "Nth" }.into(),
        match search.occurrence { MkOcrOccurrence::First => "1".into(), MkOcrOccurrence::Nth(n) => n.to_string() },
        wait.timeout_ms.to_string(), wait.poll_interval_ms.to_string(),
        match policy { MkImageNotFoundPolicy::Continue => "Continue", MkImageNotFoundPolicy::Fail => "Fail" }.into(),
    ]);
    fields.resize(30, String::new());
    match action {
        MkAction::OcrFindText(p) => {
            for (slot, value) in fields[20..26].iter_mut().zip([
                &p.outputs.found, &p.outputs.matched_text, &p.outputs.point,
                &p.outputs.x, &p.outputs.y, &p.outputs.match_count,
            ]) { *slot = value.clone().unwrap_or_default(); }
        }
        MkAction::OcrClickText(p) => {
            fields[26] = button_name(&p.button).into();
            fields[27] = p.clicks.to_string();
            fields[28] = p.x_offset.to_string();
            fields[29] = p.y_offset.to_string();
        }
        _ => {}
    }
    fields
}

fn language(fields: &[&str]) -> Result<MkOcrLanguage, &'static str> {
    match fields[11] {
        "Auto" => Ok(MkOcrLanguage::Auto),
        "Language tag" => Ok(MkOcrLanguage::LanguageTag(fields[12].to_owned())),
        _ => Err("Choose Auto or Language tag."),
    }
}

pub(super) fn compose(original: &MkAction, fields: &[&str]) -> Result<MkAction, &'static str> {
    let expected = if matches!(original, MkAction::OcrReadText(_)) { 21 } else { 30 };
    if fields.len() != expected { return Err("OCR fields changed."); }
    let region = compose_visual_region(region(original).ok_or("OCR action changed.")?, fields)?;
    let mut action = original.clone();
    if let MkAction::OcrReadText(p) = &mut action {
        p.region = region;
        p.language = language(fields)?;
        p.output_variable = fields[20].to_owned();
    } else {
        let search = MkOcrSearchSpec {
            text: fields[10].to_owned(), region, language: language(fields)?,
            match_mode: match fields[13] {
                "Contains" => MkOcrMatchMode::Contains,
                "Whole word phrase" => MkOcrMatchMode::WholeWordPhrase,
                "Regex" => MkOcrMatchMode::Regex,
                _ => return Err("Choose an OCR match mode."),
            },
            case_sensitive: match fields[14] { "Yes" => true, "No" => false, _ => return Err("Choose Yes or No.") },
            occurrence: match fields[15] {
                "First" => MkOcrOccurrence::First,
                "Nth" => MkOcrOccurrence::Nth(fields[16].parse().map_err(|_| "Enter an occurrence number.")?),
                _ => return Err("Choose First or Nth."),
            },
        };
        let wait = MkWaitOptions {
            timeout_ms: fields[17].parse().map_err(|_| "Enter a timeout in milliseconds.")?,
            poll_interval_ms: fields[18].parse().map_err(|_| "Enter a polling interval in milliseconds.")?,
        };
        let original_wait = match original {
            MkAction::OcrFindText(p) => &p.wait,
            MkAction::OcrClickText(p) => &p.wait,
            _ => return Err("OCR action changed."),
        };
        if (wait.timeout_ms > 86_400_000 && wait.timeout_ms != original_wait.timeout_ms)
            || (wait.poll_interval_ms > 86_400_000 && wait.poll_interval_ms != original_wait.poll_interval_ms)
        {
            return Err("Timeout and polling must be at most 86400000 ms.");
        }
        let policy = match fields[19] {
            "Continue" => MkImageNotFoundPolicy::Continue,
            "Fail" => MkImageNotFoundPolicy::Fail,
            _ => return Err("Choose Continue or Fail."),
        };
        match &mut action {
            MkAction::OcrFindText(p) => {
                p.search = search; p.wait = wait; p.not_found_policy = policy;
                for (output, value) in [
                    &mut p.outputs.found, &mut p.outputs.matched_text, &mut p.outputs.point,
                    &mut p.outputs.x, &mut p.outputs.y, &mut p.outputs.match_count,
                ].into_iter().zip(&fields[20..26]) {
                    // Empty optional output names are normalized on authoring.
                    *output = if value.trim().is_empty() && output.as_deref().unwrap_or_default() != *value {
                        None
                    } else { preserve_optional(output, value) };
                }
                // Normalize legacy empty slots for validation and retain their original
                // representation when no output field was changed.
            }
            MkAction::OcrClickText(p) => {
                p.search = search; p.wait = wait; p.not_found_policy = policy;
                p.button = match fields[26] {
                    "Left" => MkMouseButton::Left, "Right" => MkMouseButton::Right,
                    "Middle" => MkMouseButton::Middle, "X1" => MkMouseButton::X1, "X2" => MkMouseButton::X2,
                    _ => return Err("Choose a mouse button."),
                };
                p.clicks = fields[27].parse().map_err(|_| "Enter a click count.")?;
                if p.clicks > 1_000_000
                    && !matches!(original, MkAction::OcrClickText(old) if old.clicks == p.clicks)
                {
                    return Err("Click count must be at most 1000000.");
                }
                p.x_offset = fields[28].parse().map_err(|_| "Enter an X offset.")?;
                p.y_offset = fields[29].parse().map_err(|_| "Enter a Y offset.")?;
            }
            _ => return Err("OCR action changed."),
        }
    }
    let mut validation_action = action.clone();
    if let MkAction::OcrFindText(p) = &mut validation_action { p.outputs.normalize(); }
    if let Some(diagnostic) = validate_authored_ocr_action(&validation_action).first() {
        return Err(match diagnostic.code {
            "empty_ocr_search_text" => "Enter OCR search text.",
            "invalid_ocr_regex" => "Enter a valid OCR regular expression.",
            "invalid_ocr_search_interpolation" => "Correct the OCR text template.",
            "invalid_ocr_occurrence" => "Occurrence must be at least 1.",
            "invalid_ocr_language_tag" => "Enter a valid language tag.",
            "invalid_ocr_output" | "duplicate_ocr_output" => "Use valid, distinct output variable names.",
            "invalid_ocr_click_count" => "Click count must be at least 1.",
            "missing_ocr_read_output" | "invalid_ocr_read_output" => "Enter a valid output variable.",
            "ocr_poll_interval_too_short" => "OCR polling must be at least 100 ms.",
            "invalid_wait" => "Polling must fit within the timeout.",
            _ => "Correct the OCR search region or window matcher.",
        });
    }
    Ok(action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Payload;
    use multi_launcher::mkmacro::{MkOcrOutputs, MkWindowMatcher, ScreenRect};

    fn roundtrip(action: MkAction) {
        let draft = Payload::from_action(action.clone()).unwrap();
        let fields = draft.values();
        assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
    }

    #[::core::prelude::v1::test]
    fn stock_defaults_and_search_aliases() {
        for kind in [Kind::OcrFind, Kind::OcrClick, Kind::OcrRead] {
            assert!(Kind::ALL.contains(&kind));
            assert_eq!(kind.category(), "Visual");
            for query in ["ocr", "text", "recognize"] { assert!(kind.matches_query(query)); }
            let action = kind.default_action();
            assert_eq!(Kind::of(&action), Some(kind));
            match &action {
                MkAction::OcrFindText(p) => {
                    assert_eq!(p.search.text, "Text");
                    assert_eq!(p.wait.timeout_ms, 5_000);
                    assert_eq!(p.wait.poll_interval_ms, 250);
                    assert_eq!(p.not_found_policy, MkImageNotFoundPolicy::Continue);
                    assert_eq!(p.outputs, MkOcrOutputs::default());
                }
                MkAction::OcrClickText(p) => {
                    assert_eq!(p.search.text, "Text");
                    assert_eq!(p.wait.poll_interval_ms, 250);
                    assert_eq!(p.not_found_policy, MkImageNotFoundPolicy::Fail);
                    assert_eq!(p.button, MkMouseButton::Left);
                    assert_eq!(p.clicks, 1);
                }
                MkAction::OcrReadText(p) => assert_eq!(p.output_variable, "text"),
                _ => unreachable!(),
            }
            roundtrip(action);
        }
        assert!(Kind::OcrFind.matches_query("search"));
        assert!(Kind::OcrClick.matches_query("click"));
        assert!(Kind::OcrRead.matches_query("variable"));
    }

    #[::core::prelude::v1::test]
    fn all_search_modes_regions_and_legacy_fields_roundtrip() {
        let matcher = MkWindowMatcher { title: Some("Window".into()), ..Default::default() };
        for region in [
            SearchRegion::Desktop, SearchRegion::Monitor { index: 2 },
            SearchRegion::Rectangle { rect: ScreenRect::new(-40, 20, 100, 80) },
            SearchRegion::Window { matcher: matcher.clone() },
            SearchRegion::ClientArea { matcher },
        ] {
            for mode in [MkOcrMatchMode::Contains, MkOcrMatchMode::WholeWordPhrase, MkOcrMatchMode::Regex] {
                for occurrence in [MkOcrOccurrence::First, MkOcrOccurrence::Nth(1), MkOcrOccurrence::Nth(3)] {
                    let search = MkOcrSearchSpec {
                        text: "Ready".into(), region: region.clone(), language: MkOcrLanguage::LanguageTag("en-US".into()),
                        match_mode: mode, case_sensitive: true, occurrence,
                    };
                    roundtrip(MkAction::OcrFindText(MkOcrFindPayload {
                        search: search.clone(), outputs: MkOcrOutputs {
                            found: Some("found".into()), matched_text: Some("matched".into()),
                            point: Some("point".into()), x: Some("x".into()), y: Some("y".into()),
                            match_count: Some("count".into()),
                        }, ..Default::default()
                    }));
                    roundtrip(MkAction::OcrClickText(MkOcrClickPayload {
                        search, button: MkMouseButton::X2, clicks: 2, x_offset: -5, y_offset: 8,
                        not_found_policy: MkImageNotFoundPolicy::Continue, ..Default::default()
                    }));
                }
            }
            roundtrip(MkAction::OcrReadText(MkOcrReadPayload {
                region, language: MkOcrLanguage::LanguageTag("fr-FR".into()), output_variable: "result".into(),
            }));
        }
    }

    #[::core::prelude::v1::test]
    fn invalid_edits_are_rejected_without_mutating_original() {
        let original = Kind::OcrFind.default_action();
        let draft = Payload::from_action(original.clone()).unwrap();
        let mut fields = draft.values();
        fields[10].clear();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[10] = "[".into();
        fields[13] = "Regex".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[10] = "Ready".into();
        fields[15] = "Nth".into();
        fields[16] = "0".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[16] = "1".into();
        fields[18] = "99".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[18] = "250".into();
        fields[20] = "same".into();
        fields[21] = "same".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[21] = "bad name".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        roundtrip(original);
        let click = Payload::from_action(Kind::OcrClick.default_action()).unwrap();
        let mut fields = click.values();
        fields[27] = "0".into();
        assert!(click.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        let read = Payload::from_action(Kind::OcrRead.default_action()).unwrap();
        let mut fields = read.values();
        fields[20].clear();
        assert!(read.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
    }

    #[::core::prelude::v1::test]
    fn edited_numeric_bounds_preserve_existing_large_values() {
        let action = MkAction::OcrClickText(MkOcrClickPayload {
            search: MkOcrSearchSpec { text: "Ready".into(), ..Default::default() },
            wait: MkWaitOptions { timeout_ms: 100_000_000, poll_interval_ms: 90_000_000 },
            clicks: 1_000_001, ..Default::default()
        });
        let draft = Payload::from_action(action.clone()).unwrap();
        let mut fields = draft.values();
        assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
        fields[10] = "Changed".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_ok());
        fields[17] = "100000001".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[17] = "100000000".into();
        fields[27] = "1000002".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
    }
}
