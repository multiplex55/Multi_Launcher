use super::*;
use multi_launcher::gui::mkmacro_dialog::action_catalog;

// Keep the GPUI palette order and typed actions independent of descriptor order.
// Index the visible stock metadata once, rather than rebuilding it for each row.
fn catalog_descriptor(name: &str) -> Option<&'static action_catalog::ActionDescriptor> {
    static VISIBLE: std::sync::LazyLock<std::collections::HashMap<&'static str, action_catalog::ActionDescriptor>> =
        std::sync::LazyLock::new(|| action_catalog::visible_descriptors()
            .map(|descriptor| (descriptor.name, descriptor)).collect());
    VISIBLE.get(name)
}

pub(super) fn catalog_matches(name: &str, query: &str) -> bool {
    catalog_descriptor(name).is_some_and(|descriptor| action_catalog::matches(descriptor, query))
}

#[cfg(test)]
mod catalog_search_tests {
    use super::{Kind, VisualWaitPreset, catalog_descriptor};

    #[::core::prelude::v1::test]
    fn mkmacro_catalog_matches_stock_descriptions_and_preserves_presets() {
        let hits = Kind::ALL.into_iter().filter(|kind| kind.matches_query("percentage of PIXELS"))
            .collect::<Vec<_>>();
        assert_eq!(hits, [Kind::WaitForVisualChange]);
        assert!(Kind::Press.matches_query("keyboard & TEXT"));
        assert!(!Kind::WaitForVisualChange.matches_query("keyboard & TEXT"));
        for kind in Kind::ALL {
            let descriptor = catalog_descriptor(kind.name()).expect("missing visible action");
            assert!(kind.matches_query(descriptor.description), "{}", kind.name());
        }
        for preset in VisualWaitPreset::ALL {
            let descriptor = catalog_descriptor(preset.name()).expect("missing visual preset");
            assert!(preset.matches_query(descriptor.description), "{}", preset.name());
            assert!(preset.matches_query("VISUAL"));
            assert!(!preset.matches_query("percentage of PIXELS"));
        }
    }
}

#[cfg(test)]
mod image_action_tests {
    use super::{Kind, MkAction, Payload, SearchRegion, MkImageRef, MkImageNotFoundPolicy};

    #[test]
    fn image_action_catalog_and_drafts_roundtrip() {
        for kind in [Kind::ImageFind, Kind::ImageClick] {
            assert!(Kind::ALL.contains(&kind));
            assert_eq!(kind.category(), "Visual");
            let mut action = kind.default_action();
            let payload = match &mut action {
                MkAction::ImageFind(payload) | MkAction::ImageClick(payload) => payload,
                _ => panic!("Expected image action"),
            };
            assert!(payload.image.is_empty());
            assert_eq!(payload.wait.timeout_ms, 5000);
            assert_eq!(payload.not_found_policy, if kind == Kind::ImageFind {
                MkImageNotFoundPolicy::Continue
            } else { MkImageNotFoundPolicy::Fail });
            payload.image = MkImageRef::new("reference.png").unwrap();
            payload.region = SearchRegion::Monitor { index: 2 };
            let draft = Payload::from_action(action.clone()).unwrap();
            let fields = draft.values();
            assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
        }
    }

    #[::core::prelude::v1::test]
    fn image_click_forces_failure_on_apply_but_find_keeps_the_choice() {
        let mut action = Kind::ImageClick.default_action();
        let MkAction::ImageClick(payload) = &mut action else { unreachable!() };
        payload.image = MkImageRef::new("reference.png").unwrap();
        payload.not_found_policy = MkImageNotFoundPolicy::Continue;
        let find = Payload::from_action(MkAction::ImageFind(payload.clone())).unwrap();
        let click = Payload::from_action(action).unwrap();
        let fields = click.values();
        let mut values = fields.iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(values[16], "Continue");
        assert!(matches!(click.compose(&values), Ok(MkAction::ImageClick(p)) if p.not_found_policy == MkImageNotFoundPolicy::Fail));
        assert!(matches!(find.compose(&values), Ok(MkAction::ImageFind(p)) if p.not_found_policy == MkImageNotFoundPolicy::Continue));
        values[16] = "Fail";
        assert!(matches!(find.compose(&values), Ok(MkAction::ImageFind(p)) if p.not_found_policy == MkImageNotFoundPolicy::Fail));
    }

    #[test]
    fn image_action_rejects_invalid_reference_and_outputs() {
        let draft = Payload::from_action(Kind::ImageFind.default_action()).unwrap();
        let mut fields = draft.values();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[10] = "reference.png".into();
        fields[17] = "invalid name".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[17] = "found".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_ok());
    }
}

#[cfg(test)]
mod window_action_tests {
    use super::{Kind, Payload};
    use multi_launcher::mkmacro::{MkAction, MkWaitOptions, MkWindowMatcher, MkWindowPayload};

    #[test]
    fn window_catalog_defaults_and_roundtrip() {
        let matcher = MkWindowMatcher { title: Some("Window".into()), ..Default::default() };
        let payload = MkWindowPayload {
            matcher: matcher.clone(),
            wait: Some(MkWaitOptions { timeout_ms: 5_000, poll_interval_ms: 100 }),
        };
        for (kind, action) in [
            (Kind::WindowActivate, MkAction::WindowActivate(payload.clone())),
            (Kind::WindowClose, MkAction::WindowClose(matcher)),
            (Kind::WindowWait, MkAction::WindowWait(payload)),
        ] {
            assert!(Kind::ALL.contains(&kind));
            assert_eq!(kind.category(), "Windows");
            assert_eq!(kind.default_action(), action);
            assert_eq!(Kind::of(&action), Some(kind));
            let draft = Payload::from_action(action.clone()).unwrap();
            let fields = draft.values();
            let fields: Vec<_> = fields.iter().map(String::as_str).collect();
            assert_eq!(draft.compose(fields), Ok(action));
        }
    }

    #[test]
    fn window_drafts_preserve_optional_fields_and_wait_and_edit_only_requested_values() {
        let matcher = MkWindowMatcher {
            title: Some("Original".into()),
            title_regex: Some("^Original$".into()),
            process: Some(String::new()),
            class: None,
        };
        for wait in [None, Some(MkWaitOptions { timeout_ms: 0, poll_interval_ms: 10 })] {
            for action in [
                MkAction::WindowActivate(MkWindowPayload { matcher: matcher.clone(), wait: wait.clone() }),
                MkAction::WindowWait(MkWindowPayload { matcher: matcher.clone(), wait: wait.clone() }),
            ] {
                let draft = Payload::from_action(action.clone()).unwrap();
                let mut fields = draft.values();
                assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
                fields[3] = "EditedClass".into();
                let edited = draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
                let expected = MkWindowMatcher { class: Some("EditedClass".into()), ..matcher.clone() };
                assert!(matches!(edited, MkAction::WindowActivate(ref p) | MkAction::WindowWait(ref p)
                    if p.matcher == expected && p.wait == wait));
            }
        }
    }

    #[test]
    fn window_matcher_and_wait_validation_are_safe_and_shared() {
        let draft = Payload::from_action(Kind::WindowWait.default_action()).unwrap();
        assert!(draft.compose(["", " ", "", "", "5000", "100"]).is_err());
        let error = draft.compose(["", "", "secret[", "", "5000", "100"]).unwrap_err();
        assert!(!error.contains("secret"));
        assert!(draft.compose(["", "Window", "", "", "5000", "0"]).is_err());
        assert!(draft.compose(["", "Window", "", "", "20", "100"]).is_err());
        assert!(draft.compose(["", "Window", "", "", "invalid", "100"]).is_err());
        assert!(draft.compose(["", "Window", "", "", "0", "100"]).is_ok());
        let changed = draft.compose(["app.exe", "", "^New$", "", "5000", "100"]).unwrap();
        assert!(matches!(changed, MkAction::WindowWait(p)
            if p.matcher.title.is_none() && p.matcher.title_regex.as_deref() == Some("^New$")
                && p.matcher.process.as_deref() == Some("app.exe")));
    }

    #[test]
    fn window_wait_bounds_apply_only_to_changed_fields() {
        let action = MkAction::WindowWait(MkWindowPayload {
            matcher: MkWindowMatcher { title: Some("Window".into()), ..Default::default() },
            wait: Some(MkWaitOptions { timeout_ms: 100_000_000, poll_interval_ms: 90_000_000 }),
        });
        let draft = Payload::from_action(action.clone()).unwrap();
        assert_eq!(draft.compose(["", "Window", "", "", "100000000", "90000000"]), Ok(action));
        assert!(draft.compose(["", "Other", "", "", "100000000", "90000000"]).is_ok());
        assert!(draft.compose(["", "Window", "", "", "100000001", "90000000"]).is_err());
        assert!(draft.compose(["", "Window", "", "", "100000000", "90000001"]).is_err());
        assert!(draft.compose(["", "Window", "", "", "86400000", "86400000"]).is_ok());
        assert!(draft.compose(["", "Window", "", "", "0", "1"]).is_ok());
        assert!(draft.compose(["", "Window", "", "", "0", "86400001"]).is_err());
    }
}
#[path = "ocr_draft.rs"]
pub(super) mod ocr_draft;
#[path = "pixel_draft.rs"]
pub(super) mod pixel_draft;

pub(super) fn ocr_region(action: &MkAction) -> Option<&SearchRegion> { ocr_draft::region(action) }

#[derive(Clone, Copy)]
pub(super) enum VisualWaitPreset {
    Image(bool),
    Text(bool),
}

impl VisualWaitPreset {
    pub(super) const ALL: [Self; 4] = [Self::Image(true), Self::Image(false), Self::Text(true), Self::Text(false)];

    pub(super) fn index(self) -> u64 {
        match self { Self::Image(true) => 0, Self::Image(false) => 1, Self::Text(true) => 2, Self::Text(false) => 3 }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Image(true) => "Wait for Image",
            Self::Image(false) => "Wait for Image to Disappear",
            Self::Text(true) => "Wait for Text",
            Self::Text(false) => "Wait for Text to Disappear",
        }
    }

    pub(super) fn matches_query(self, query: &str) -> bool {
        catalog_matches(self.name(), query)
            || (matches!(self, Self::Text(_)) && "ocr".contains(query))
    }

    pub(super) fn action(self) -> MkAction {
        use multi_launcher::mkmacro::{MkImageSearchCondition, MkOcrSearchCondition, MkOcrSearchSpec};
        let (condition, poll_interval_ms) = match self {
            Self::Image(found) => (MkCondition::ImageSearch {
                search: MkImageSearchCondition {
                    image: Default::default(), region: Default::default(), tolerance: 0,
                    alpha: Default::default(), return_point: Default::default(),
                }, found,
            }, 100),
            Self::Text(found) => (MkCondition::OcrTextSearch {
                search: MkOcrSearchCondition {
                    search: MkOcrSearchSpec { text: "Text".into(), ..Default::default() },
                }, found,
            }, 250),
        };
        MkAction::WaitUntil { condition, wait: MkWaitOptions { timeout_ms: 5_000, poll_interval_ms } }
    }
}

#[cfg(test)]
mod visual_wait_preset_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn stock_visual_wait_presets_preserve_result_and_timing() {
        for preset in VisualWaitPreset::ALL {
            let MkAction::WaitUntil { condition, wait } = preset.action() else { panic!("expected wait") };
            match (preset, condition) {
                (VisualWaitPreset::Image(expected), MkCondition::ImageSearch { search, found }) => {
                    assert_eq!(found, expected);
                    assert!(search.image.is_empty());
                    assert_eq!(search.region, SearchRegion::Desktop);
                    assert_eq!(wait.poll_interval_ms, 100);
                }
                (VisualWaitPreset::Text(expected), MkCondition::OcrTextSearch { search, found }) => {
                    assert_eq!(found, expected);
                    assert_eq!(search.search.text, "Text");
                    assert_eq!(wait.poll_interval_ms, 250);
                }
                _ => panic!("wrong preset condition"),
            }
            assert_eq!(wait.timeout_ms, 5_000);
            assert!(preset.matches_query("wait for"));
        }
    }
}

use multi_launcher::mkmacro::{
    MkScreenshotPayload, MkScreenshotDestination, MkScreenshotFormat, MkFileCollisionPolicy,
    SearchRegion, WaitForVisualChange, MkImagePayload, MkImageRef, MkImageOutputs, MkImageNotFoundPolicy,
    MkClickWithinRegionPayload, MkCondition, MkCoordinateTarget, MkErrorPolicy, MkKey,
    MkMouseButton, MkMouseDragPayload, MkMouseMovePayload, MkMousePayload, MkMouseScrollAxis,
    MkLauncherCommandPayload, MkNotifyPayload, MkOpenFolderPayload, MkOpenUrlPayload, MkPlaySoundPayload, MkPoint, MkProcessPayload, MkPromptInputPayload,
    MkRetry, MkStep, MkStepMetadata, MkTextMode, MkCallMacroPayload, MkReturnPayload,
    MkTextPayload, MkValue, MkValueSource, MkWriteClipboardTextPayload, MkWaitOptions, MkWindowMatcher, MkWindowPayload, MkWindowMoveResizePayload, MkWindowState, ScreenRect,
    keyboard::{display_name, key_inventory, key_validation_error},
    validate_wait_options, validate_window_matcher,
    variables::validate_variable_name,
};

fn window_matcher_values(matcher: &MkWindowMatcher) -> Vec<String> {
    vec![matcher.process.clone().unwrap_or_default(), matcher.title.clone().unwrap_or_default(),
        matcher.title_regex.clone().unwrap_or_default(), matcher.class.clone().unwrap_or_default()]
}

fn condition_contains_ocr(condition: &MkCondition) -> bool {
    match condition {
        MkCondition::OcrTextSearch { .. } => true,
        MkCondition::All { conditions } | MkCondition::Any { conditions } => {
            conditions.iter().any(condition_contains_ocr)
        }
        MkCondition::Not { condition } => condition_contains_ocr(condition),
        _ => false,
    }
}

fn validate_wait_until(condition: &MkCondition, wait: &MkWaitOptions) -> Result<(), &'static str> {
    validate_wait_options(wait)?;
    // Match the Wait Until OCR minimum in mkmacro::validation.
    if condition_contains_ocr(condition) && wait.poll_interval_ms < 100 {
        return Err("Wait Until conditions containing OCR must poll no faster than every 100 ms.");
    }
    Ok(())
}

/// Format the editable argument field for the same parser used on Apply.
/// This is display text only, so embedded NULs can remain in the draft.
pub(super) fn editable_arguments(arguments: &[String]) -> String {
    arguments
        .iter()
        .map(|arg| {
            shlex::try_quote(arg)
                .map(|quoted| quoted.into_owned())
                .unwrap_or_else(|_| format!("'{}'", arg.replace('\'', "'\\''")))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn preserve_optional(original: &Option<String>, value: &str) -> Option<String> {
    if original.as_deref().unwrap_or_default() == value {
        original.clone()
    } else if value.is_empty() {
        None
    } else {
        Some(value.to_owned())
    }
}

fn parse_optional_number<T: std::str::FromStr>(value: &str) -> Result<Option<T>, &'static str> {
    if value.trim().is_empty() {
        Ok(None)
    } else {
        value.trim().parse().map(Some).map_err(|_| "Enter a supported whole number or leave the field blank.")
    }
}

pub(super) fn visual_values(region: &SearchRegion, screenshot: Option<&MkScreenshotPayload>, wait: Option<&WaitForVisualChange>) -> Vec<String> {
    let rect = match region {
        SearchRegion::Rectangle { rect } => *rect,
        _ => ScreenRect::new(0, 0, 640, 480),
    };
    let (region_name, monitor, matcher) = match region {
        SearchRegion::Desktop => ("Desktop", 0, MkWindowMatcher::default()),
        SearchRegion::Monitor { index } => ("Monitor", *index, MkWindowMatcher::default()),
        SearchRegion::Window { matcher } => ("Window", 0, matcher.clone()),
        SearchRegion::ClientArea { matcher } => ("Client Area", 0, matcher.clone()),
        SearchRegion::Rectangle { .. } => ("Rectangle", 0, MkWindowMatcher::default()),
    };
    let mut values = vec![
        rect.x.to_string(), rect.y.to_string(), rect.width.to_string(), rect.height.to_string(),
        region_name.into(), monitor.to_string(),
    ];
    values.extend(window_matcher_values(&matcher));
    if let Some(p) = screenshot {
        values.extend([
            match p.destination { MkScreenshotDestination::File => "File", MkScreenshotDestination::Clipboard => "Clipboard", MkScreenshotDestination::Both => "Both" }.into(),
            p.path.clone().unwrap_or_default(),
            match p.format { MkScreenshotFormat::Png => "PNG", MkScreenshotFormat::Jpeg => "JPEG", MkScreenshotFormat::Bmp => "BMP" }.into(),
            match p.collision { MkFileCollisionPolicy::Error => "Error", MkFileCollisionPolicy::Overwrite => "Overwrite", MkFileCollisionPolicy::Unique => "Unique" }.into(),
            p.path_output.clone().unwrap_or_default(),
        ]);
        values.extend((0..5).map(|_| String::new()));
    }
    if let Some(p) = wait {
        values.extend((0..5).map(|_| String::new()));
        values.extend([
            p.timeout_ms.to_string(), p.poll_interval_ms.to_string(), p.change_threshold_percent.to_string(),
            p.per_pixel_tolerance.map(|v| v.to_string()).unwrap_or_default(),
            p.consecutive_changed_frames.map(|v| v.to_string()).unwrap_or_default(),
        ]);
    }
    values
}

pub(super) fn compose_visual_region(original: &SearchRegion, fields: &[&str]) -> Result<SearchRegion, &'static str> {
    if fields.len() < 10 { return Err("Visual action fields changed."); }
    match fields[4].trim() {
        "Desktop" => Ok(SearchRegion::Desktop),
        "Monitor" => Ok(SearchRegion::Monitor { index: fields[5].trim().parse().map_err(|_| "Enter a monitor index.")? }),
        "Rectangle" => {
            // Visual searches use ScreenRect directly. Click Within Region has
            // narrower authoring bounds that do not apply to imported searches.
            let coordinate = |field| region_number(field, i32::MIN..=i32::MAX, "Enter a valid screen coordinate.");
            let dimension = |field| region_number(field, 1..=u32::MAX, "Enter a positive rectangle dimension.");
            let rect = ScreenRect::new(coordinate(fields[0])?, coordinate(fields[1])?,
                dimension(fields[2])?, dimension(fields[3])?);
            rect.validate_capture().map_err(|_| "The screen rectangle is invalid.")?;
            Ok(SearchRegion::Rectangle { rect })
        }
        "Window" | "Client Area" => {
            let matcher = match (original, fields[4].trim()) {
                (SearchRegion::Window { matcher }, "Window")
                | (SearchRegion::ClientArea { matcher }, "Client Area") => matcher.clone(),
                _ => MkWindowMatcher::default(),
            };
            let matcher = compose_window_matcher(&matcher, &fields[6..10])?;
            if fields[4].trim() == "Window" { Ok(SearchRegion::Window { matcher }) }
            else { Ok(SearchRegion::ClientArea { matcher }) }
        }
        _ => Err("Region must be Desktop, Monitor, Rectangle, Window or Client Area."),
    }
}

#[cfg(test)]
mod visual_action_tests {
    use super::{Kind, Payload};
    use multi_launcher::mkmacro::{MkAction, MkWindowMatcher, ScreenRect, SearchRegion};

    #[::core::prelude::v1::test]
    fn visual_action_catalog_and_regions_roundtrip() {
        let matcher = MkWindowMatcher { title: Some("Example".into()), ..Default::default() };
        for region in [
            SearchRegion::Desktop,
            SearchRegion::Monitor { index: 2 },
            SearchRegion::Rectangle { rect: ScreenRect::new(-100, 20, 200, 150) },
            SearchRegion::Window { matcher: matcher.clone() },
            SearchRegion::ClientArea { matcher },
        ] {
            for kind in [Kind::CaptureScreenshot, Kind::WaitForVisualChange] {
                assert!(Kind::ALL.contains(&kind));
                let mut action = kind.default_action();
                match &mut action {
                    MkAction::CaptureScreenshot(p) => p.region = region.clone(),
                    MkAction::WaitForVisualChange(p) => p.region = region.clone(),
                    _ => unreachable!(),
                }
                assert_eq!(Kind::of(&action), Some(kind));
                let draft = Payload::from_action(action.clone()).unwrap();
                let fields = draft.values();
                assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn visual_actions_reject_truncated_and_extra_fields() {
        for kind in [Kind::CaptureScreenshot, Kind::WaitForVisualChange] {
            let draft = Payload::from_action(kind.default_action()).unwrap();
            let fields = draft.values();
            let mut values = fields.iter().map(String::as_str).collect::<Vec<_>>();
            for len in 0..values.len() {
                assert!(draft.compose(&values[..len]).is_err());
            }
            values.push("");
            assert!(draft.compose(&values).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn screenshot_written_path_roundtrips_and_can_be_cleared() {
        let draft = Payload::from_action(Kind::CaptureScreenshot.default_action()).unwrap();
        let mut fields = draft.values();
        fields[14] = "screenshot_path".into();
        let saved = draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        let reopened = Payload::from_action(saved).unwrap();
        assert_eq!(reopened.values()[14], "screenshot_path");
        fields[14].clear();
        let cleared = reopened.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        assert!(matches!(cleared, MkAction::CaptureScreenshot(p) if p.path_output.is_none() && p.path.is_some()));
    }

    #[::core::prelude::v1::test]
    fn visual_action_rejects_invalid_edits_and_preserves_other_fields() {
        let draft = Payload::from_action(Kind::CaptureScreenshot.default_action()).unwrap();
        let mut fields = draft.values();
        fields[10] = "Clipboard".into();
        let edited = draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        assert!(matches!(edited, MkAction::CaptureScreenshot(p) if p.path.is_none() && p.path_output.is_none()));
        fields[10] = "File".into();
        fields[11].clear();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[4] = "Rectangle".into();
        fields[2] = "0".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());

        let draft = Payload::from_action(Kind::WaitForVisualChange.default_action()).unwrap();
        let mut fields = draft.values();
        fields[17] = "NaN".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[17] = "5".into();
        fields[16] = "0".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[16] = "100".into();
        fields[15] = "86400001".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[15] = "10000".into();
        fields[17] = "0.001".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[17] = "5".into();
        fields[19] = "1001".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[18].clear();
        fields[19].clear();
        assert!(matches!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()),
            Ok(MkAction::WaitForVisualChange(p)) if p.per_pixel_tolerance.is_none() && p.consecutive_changed_frames.is_none()));
    }
}

fn compose_window_matcher(original: &MkWindowMatcher, fields: &[&str]) -> Result<MkWindowMatcher, &'static str> {
    if fields.len() != 4 { return Err("Window fields changed."); }
    fn update(original: &mut Option<String>, text: &str) -> bool {
        if original.as_deref().unwrap_or_default() == text { return false; }
        *original = if text.is_empty() { None } else { Some(text.to_owned()) };
        true
    }
    let mut matcher = original.clone();
    update(&mut matcher.process, fields[0]);
    let title_changed = update(&mut matcher.title, fields[1]);
    let regex_changed = update(&mut matcher.title_regex, fields[2]);
    update(&mut matcher.class, fields[3]);
    if title_changed && matcher.title.is_some() { matcher.title_regex = None; }
    else if regex_changed && matcher.title_regex.is_some() { matcher.title = None; }
    validate_window_matcher(&matcher).map_err(|error| match error.code {
        "invalid_regex" => "Window title regex is invalid.",
        _ => "Enter at least one non-whitespace window criterion.",
    })?;
    Ok(matcher)
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct StepSettings {
    pub metadata: MkStepMetadata,
    pub on_error: MkErrorPolicy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ErrorChoice {
    Stop,
    Continue,
    Retry,
}

impl StepSettings {
    pub fn from_step(step: &MkStep) -> Self {
        Self {
            metadata: step.metadata.clone(),
            on_error: step.on_error.clone(),
        }
    }

    pub fn apply(&self, step: &mut MkStep) {
        step.metadata = self.metadata.clone();
        step.on_error = self.on_error.clone();
    }

    pub fn select_error_policy(&mut self, choice: ErrorChoice) {
        self.on_error = match choice {
            ErrorChoice::Stop => MkErrorPolicy::Stop,
            ErrorChoice::Continue => MkErrorPolicy::Continue,
            ErrorChoice::Retry if matches!(&self.on_error, MkErrorPolicy::Retry(_)) => {
                self.on_error.clone()
            }
            ErrorChoice::Retry => MkErrorPolicy::Retry(MkRetry {
                attempts: 3,
                delay_ms: 100,
            }),
        };
    }
}

impl Default for StepSettings {
    fn default() -> Self {
        Self {
            metadata: MkStepMetadata::default(),
            on_error: MkErrorPolicy::Stop,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Delay,
    Press,
    Down,
    Up,
    Hotkey,
    Text,
    MouseScroll,
    MouseClick,
    MouseMove,
    MouseDrag,
    MouseDown,
    MouseUp,
    ClickWithinRegion,
    Repeat,
    If,
    While,
    Break,
    Continue,
    DesktopCreate,
    DesktopLeft,
    DesktopRight,
    DesktopClose,
    DesktopGoTo,
    CaptureScreenshot,
    WaitForVisualChange,
    ImageFind,
    ImageClick,
    OcrFind,
    OcrClick,
    OcrRead,
    PixelFind,
    PixelCheck,
    Notify,
    PlaySound,
    Process,
    LauncherCommand,
    OpenFolder,
    OpenUrl,
    WaitUntil,
    WindowActivate,
    WindowClose,
    WindowWait,
    WindowMoveResize,
    WindowMinimize,
    WindowMaximize,
    WindowRestore,
    SetVariable,
    UnsetVariable,
    PromptInput,
    ReadClipboardText,
    WriteClipboardText,
    CallMacro,
    Return,
}

pub(super) const CALL_DESCRIPTION: &str = "Call a reusable macro";
pub(super) const RETURN_DESCRIPTION: &str = "Return from the current macro";
pub(super) const NOTIFY_DESCRIPTION: &str = "Display a silent Windows notification";
pub(super) const EMPTY_NOTIFY_TITLE: &str = "Notification title cannot be empty";
pub(super) const LAUNCHER_COMMAND_DESCRIPTION: &str = "Run a launcher command";
pub(super) const RUN_PROGRAM_DESCRIPTION: &str = "Start a program";
pub(super) const OPEN_FOLDER_DESCRIPTION: &str = "Open a folder in File Explorer";
pub(super) const OPEN_URL_DESCRIPTION: &str = "Open an HTTP or HTTPS URL in the default browser";
pub(super) const PROCESS_ARGUMENTS_FIELD: usize = 1;
pub(super) const PROCESS_WORKING_DIRECTORY_FIELD: usize = 2;
pub(super) const PROCESS_FIELD_COUNT: usize = 3;
pub(super) const PLAY_SOUND_DESCRIPTION: &str = "Start sound playback and continue the macro";
pub(super) const WAIT_UNTIL_DESCRIPTION: &str = "Wait for a condition";
pub(super) const SET_VARIABLE_DESCRIPTION: &str = "Store a value";
pub(super) const UNSET_VARIABLE_DESCRIPTION: &str = "Remove a value";
pub(super) const PROMPT_INPUT_DESCRIPTION: &str = "Ask for text and store it in a variable";
pub(super) const WRITE_CLIPBOARD_DESCRIPTION: &str = "Write literal text or a String variable to the clipboard";
pub(super) const READ_CLIPBOARD_DESCRIPTION: &str = "Read the current clipboard text into a String variable";

impl Kind {
    pub fn is_desktop(self) -> bool {
        matches!(self, Self::DesktopCreate | Self::DesktopLeft | Self::DesktopRight | Self::DesktopClose | Self::DesktopGoTo)
    }

    pub fn is_direct_desktop(self) -> bool {
        matches!(self, Self::DesktopCreate | Self::DesktopLeft | Self::DesktopRight | Self::DesktopClose)
    }

    pub const ALL: [Self; 53] = [
        Self::Delay,
        Self::Press,
        Self::Down,
        Self::Up,
        Self::Hotkey,
        Self::Text,
        Self::MouseMove,
        Self::MouseDrag,
        Self::MouseClick,
        Self::ClickWithinRegion,
        Self::MouseDown,
        Self::MouseUp,
        Self::MouseScroll,
        Self::Notify,
        Self::PlaySound,
        Self::WaitUntil,
        Self::CallMacro,
        Self::Return,
        Self::If,
        Self::Repeat,
        Self::While,
        Self::SetVariable,
        Self::UnsetVariable,
        Self::Process,
        Self::LauncherCommand,
        Self::OpenFolder,
        Self::OpenUrl,
        Self::PromptInput,
        Self::ReadClipboardText,
        Self::WriteClipboardText,
        Self::WindowActivate,
        Self::WindowClose,
        Self::WindowWait,
        Self::WindowMoveResize,
        Self::WindowMinimize,
        Self::WindowMaximize,
        Self::WindowRestore,
        Self::Break,
        Self::Continue,
        Self::DesktopCreate,
        Self::DesktopLeft,
        Self::DesktopRight,
        Self::DesktopClose,
        Self::DesktopGoTo,
        Self::CaptureScreenshot,
        Self::WaitForVisualChange,
        Self::ImageFind,
        Self::ImageClick,
        Self::OcrFind,
        Self::OcrClick,
        Self::OcrRead,
        Self::PixelFind,
        Self::PixelCheck,
    ];
    pub fn index(self) -> usize {
        match self {
            Self::Delay => 0,
            Self::Press => 1,
            Self::Down => 2,
            Self::Up => 3,
            Self::Hotkey => 4,
            Self::Text => 5,
            Self::MouseScroll => 6,
            Self::MouseClick => 7,
            Self::MouseMove => 8,
            Self::MouseDrag => 11,
            Self::MouseDown => 9,
            Self::MouseUp => 10,
            Self::ClickWithinRegion => 12,
            Self::Repeat => 13,
            Self::If => 14,
            Self::While => 15,
            Self::Notify => 16,
            Self::PlaySound => 17,
            Self::WaitUntil => 18,
            Self::SetVariable => 19,
            Self::UnsetVariable => 20,
            Self::Return => 21,
            Self::CallMacro => 22,
            Self::LauncherCommand => 23,
            Self::Process => 24,
            Self::OpenFolder => 25,
            Self::OpenUrl => 26,
            Self::PromptInput => 27,
            Self::ReadClipboardText => 28,
            Self::WriteClipboardText => 29,
            Self::WindowActivate => 30,
            Self::WindowClose => 31,
            Self::WindowWait => 32,
            Self::WindowMoveResize => 33,
            Self::WindowMinimize => 34,
            Self::WindowMaximize => 35,
            Self::WindowRestore => 36,
            Self::Break => 37,
            Self::Continue => 38,
            Self::DesktopCreate => 39,
            Self::DesktopLeft => 40,
            Self::DesktopRight => 41,
            Self::DesktopClose => 42,
            Self::DesktopGoTo => 43,
            Self::CaptureScreenshot => 44,
            Self::WaitForVisualChange => 45,
            Self::ImageFind => 46,
            Self::ImageClick => 47,
            Self::OcrFind => 48,
            Self::OcrClick => 49,
            Self::OcrRead => 50,
            Self::PixelFind => 51,
            Self::PixelCheck => 52,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Delay => "Delay",
            Self::CaptureScreenshot => "Capture Screenshot",
            Self::WaitForVisualChange => "Wait for Visual Change",
            Self::ImageFind => "Find Image",
            Self::ImageClick => "Click Image",
            Self::OcrFind => "Find Text",
            Self::OcrClick => "Click Text",
            Self::OcrRead => "Read Text Into Variable",
            Self::PixelFind => "Find Pixel Color",
            Self::PixelCheck => "Check Pixel Color",
            Self::Press => "Key Press",
            Self::Down => "Key Down",
            Self::Up => "Key Up",
            Self::Hotkey => "Hotkey",
            Self::Text => "Text",
            Self::MouseScroll => "Mouse Scroll",
            Self::MouseClick => "Mouse Click",
            Self::MouseMove => "Mouse Move",
            Self::MouseDrag => "Mouse Drag",
            Self::MouseDown => "Mouse Down",
            Self::MouseUp => "Mouse Up",
            Self::ClickWithinRegion => "Click Within Region",
            Self::Repeat => "Repeat",
            Self::If => "If",
            Self::While => "While",
            Self::Break => "Break",
            Self::Continue => "Continue",
            Self::DesktopCreate => "Create Virtual Desktop",
            Self::DesktopLeft => "Switch Virtual Desktop Left",
            Self::DesktopRight => "Switch Virtual Desktop Right",
            Self::DesktopClose => "Close Current Virtual Desktop",
            Self::DesktopGoTo => "Go To Virtual Desktop",
            Self::Notify => "Notify",
            Self::PlaySound => "Play Sound",
            Self::WaitUntil => "Wait Until",
            Self::WindowActivate => "Activate Window",
            Self::WindowClose => "Close Window",
            Self::WindowWait => "Wait for Window",
            Self::WindowMoveResize => "Move / Resize Window",
            Self::WindowMinimize => "Minimize Window",
            Self::WindowMaximize => "Maximize Window",
            Self::WindowRestore => "Restore Window",
            Self::SetVariable => "Set Variable",
            Self::UnsetVariable => "Unset Variable",
            Self::Return => "Return",
            Self::CallMacro => "Call Macro",
            Self::Process => "Run Program",
            Self::LauncherCommand => "Launcher Command",
            Self::OpenFolder => "Open Folder",
            Self::OpenUrl => "Open URL",
            Self::PromptInput => "Prompt for Input",
            Self::ReadClipboardText => "Read Clipboard Text",
            Self::WriteClipboardText => "Write Clipboard Text",
        }
    }
    pub fn of(action: &MkAction) -> Option<Self> {
        match action {
            MkAction::CaptureScreenshot(_) => Some(Self::CaptureScreenshot),
            MkAction::WaitForVisualChange(_) => Some(Self::WaitForVisualChange),
            MkAction::ImageFind(_) => Some(Self::ImageFind),
            MkAction::ImageClick(_) => Some(Self::ImageClick),
            MkAction::OcrFindText(_) => Some(Self::OcrFind),
            MkAction::OcrClickText(_) => Some(Self::OcrClick),
            MkAction::OcrReadText(_) => Some(Self::OcrRead),
            MkAction::FindPixel(_) => Some(Self::PixelFind),
            MkAction::PixelCheck { .. } => Some(Self::PixelCheck),
            MkAction::Delay(_) => Some(Self::Delay),
            MkAction::KeyPress(_) => Some(Self::Press),
            MkAction::KeyDown(_) => Some(Self::Down),
            MkAction::KeyUp(_) => Some(Self::Up),
            MkAction::Hotkey(_) => Some(Self::Hotkey),
            MkAction::Text(_) => Some(Self::Text),
            MkAction::MouseScroll { .. } => Some(Self::MouseScroll),
            MkAction::MouseClick(_) => Some(Self::MouseClick),
            MkAction::MouseMove(_) => Some(Self::MouseMove),
            MkAction::MouseDrag(_) => Some(Self::MouseDrag),
            MkAction::MouseDown(_) => Some(Self::MouseDown),
            MkAction::MouseUp(_) => Some(Self::MouseUp),
            MkAction::ClickWithinRegion(_) => Some(Self::ClickWithinRegion),
            MkAction::RepeatStart { .. } => Some(Self::Repeat),
            MkAction::If(_) => Some(Self::If),
            MkAction::WhileStart { .. } => Some(Self::While),
            MkAction::Break => Some(Self::Break),
            MkAction::Continue => Some(Self::Continue),
            MkAction::VirtualDesktop(action) => Some(match action {
                multi_launcher::mkmacro::MkVirtualDesktopAction::Create => Self::DesktopCreate,
                multi_launcher::mkmacro::MkVirtualDesktopAction::SwitchLeft => Self::DesktopLeft,
                multi_launcher::mkmacro::MkVirtualDesktopAction::SwitchRight => Self::DesktopRight,
                multi_launcher::mkmacro::MkVirtualDesktopAction::CloseCurrent => Self::DesktopClose,
                multi_launcher::mkmacro::MkVirtualDesktopAction::GoTo { .. } => Self::DesktopGoTo,
            }),
            MkAction::Notify(_) => Some(Self::Notify),
            MkAction::PlaySound(_) => Some(Self::PlaySound),
            MkAction::WaitUntil { .. } => Some(Self::WaitUntil),
            MkAction::WindowActivate(_) => Some(Self::WindowActivate),
            MkAction::WindowClose(_) => Some(Self::WindowClose),
            MkAction::WindowWait(_) => Some(Self::WindowWait),
            MkAction::WindowMoveResize(_) => Some(Self::WindowMoveResize),
            MkAction::WindowState { state, .. } => Some(match state {
                MkWindowState::Minimize => Self::WindowMinimize,
                MkWindowState::Maximize => Self::WindowMaximize,
                MkWindowState::Restore => Self::WindowRestore,
            }),
            MkAction::SetVariable { .. } => Some(Self::SetVariable),
            MkAction::UnsetVariable { .. } => Some(Self::UnsetVariable),
            MkAction::PromptInput(_) => Some(Self::PromptInput),
            MkAction::ReadClipboardText { .. } => Some(Self::ReadClipboardText),
            MkAction::WriteClipboardText(_) => Some(Self::WriteClipboardText),
            MkAction::Return(_) => Some(Self::Return),
            MkAction::CallMacro(_) => Some(Self::CallMacro),
            MkAction::Process(_) => Some(Self::Process),
            MkAction::LauncherCommand(_) => Some(Self::LauncherCommand),
            MkAction::OpenFolder(_) => Some(Self::OpenFolder),
            MkAction::OpenUrl(_) => Some(Self::OpenUrl),
            _ => None,
        }
    }
    pub fn default_action(self) -> MkAction {
        match self {
            Self::DesktopCreate => MkAction::VirtualDesktop(multi_launcher::mkmacro::MkVirtualDesktopAction::Create),
            Self::DesktopLeft => MkAction::VirtualDesktop(multi_launcher::mkmacro::MkVirtualDesktopAction::SwitchLeft),
            Self::DesktopRight => MkAction::VirtualDesktop(multi_launcher::mkmacro::MkVirtualDesktopAction::SwitchRight),
            Self::DesktopClose => MkAction::VirtualDesktop(multi_launcher::mkmacro::MkVirtualDesktopAction::CloseCurrent),
            Self::DesktopGoTo => MkAction::VirtualDesktop(multi_launcher::mkmacro::MkVirtualDesktopAction::GoTo { desktop: 1 }),
            Self::CaptureScreenshot => MkAction::CaptureScreenshot(MkScreenshotPayload {
                region: SearchRegion::Desktop, destination: MkScreenshotDestination::File,
                path: Some("screenshots/screenshot.png".into()), format: MkScreenshotFormat::Png,
                collision: MkFileCollisionPolicy::Unique, path_output: None,
            }),
            Self::WaitForVisualChange => MkAction::WaitForVisualChange(WaitForVisualChange::default()),
            Self::OcrFind | Self::OcrClick | Self::OcrRead => ocr_draft::default_action(self),
            Self::PixelFind | Self::PixelCheck => pixel_draft::default_action(self),
            Self::ImageFind | Self::ImageClick => {
                let payload = MkImagePayload {
                    image: MkImageRef::default(), wait: MkWaitOptions { timeout_ms: 5000, poll_interval_ms: 100 },
                    region: SearchRegion::Desktop, tolerance: 0, alpha: Default::default(),
                    return_point: Default::default(), outputs: MkImageOutputs::default(),
                    not_found_policy: if self == Self::ImageFind { MkImageNotFoundPolicy::Continue } else { MkImageNotFoundPolicy::Fail },
                };
                if self == Self::ImageFind { MkAction::ImageFind(payload) } else { MkAction::ImageClick(payload) }
            }
            Self::WindowActivate | Self::WindowClose | Self::WindowWait => {
                let matcher = MkWindowMatcher { title: Some("Window".into()), ..Default::default() };
                let payload = MkWindowPayload {
                    matcher: matcher.clone(),
                    wait: Some(MkWaitOptions { timeout_ms: 5_000, poll_interval_ms: 100 }),
                };
                match self {
                    Self::WindowActivate => MkAction::WindowActivate(payload),
                    Self::WindowClose => MkAction::WindowClose(matcher),
                    _ => MkAction::WindowWait(payload),
                }
            }
            Self::WindowMoveResize => MkAction::WindowMoveResize(MkWindowMoveResizePayload {
                matcher: MkWindowMatcher { title: Some("Window".into()), ..Default::default() },
                x: Some(0), y: Some(0), width: None, height: None,
            }),
            Self::WindowMinimize | Self::WindowMaximize | Self::WindowRestore => MkAction::WindowState {
                matcher: MkWindowMatcher { title: Some("Window".into()), ..Default::default() },
                state: match self {
                    Self::WindowMinimize => MkWindowState::Minimize,
                    Self::WindowMaximize => MkWindowState::Maximize,
                    _ => MkWindowState::Restore,
                },
            },
            Self::Delay => MkAction::Delay(MkDelayPayload::default()),
            Self::WaitUntil => MkAction::WaitUntil {
                condition: MkCondition::All { conditions: vec![] },
                wait: MkWaitOptions { timeout_ms: 5_000, poll_interval_ms: 100 },
            },
            Self::Notify => MkAction::Notify(MkNotifyPayload::default()),
            Self::PlaySound => MkAction::PlaySound(MkPlaySoundPayload::default()),
            Self::OpenFolder => MkAction::OpenFolder(MkOpenFolderPayload { path: r"C:\Temp\DirectOpenDemo".into() }),
            Self::OpenUrl => MkAction::OpenUrl(MkOpenUrlPayload { url: "https://example.test/".into() }),
            Self::Return => MkAction::Return(MkReturnPayload::default()),
            Self::CallMacro => MkAction::CallMacro(Default::default()),
            Self::Process => MkAction::Process(MkProcessPayload {
                program: "program".into(),
                arguments: vec![],
                working_directory: None,
                wait: false,
            }),
            Self::LauncherCommand => MkAction::LauncherCommand(MkLauncherCommandPayload {
                query: "note list".into(),
                legacy_resolved_action: None,
            }),
            Self::Press => MkAction::KeyPress(MkKey::Enter),
            Self::Down => MkAction::KeyDown(MkKey::Enter),
            Self::Up => MkAction::KeyUp(MkKey::Enter),
            Self::Hotkey => MkAction::Hotkey(vec![MkKey::Control, MkKey::Character("C".into())]),
            Self::Text => MkAction::Text(MkTextPayload {
                text: String::new(),
                mode: MkTextMode::Type,
            }),
            Self::MouseClick => MkAction::MouseClick(MkMousePayload {
                target: MkCoordinateTarget::Screen {
                    point: MkPoint::default(),
                },
                button: MkMouseButton::Left,
                clicks: 1,
            }),
            Self::MouseScroll => MkAction::MouseScroll {
                axis: MkMouseScrollAxis::Vertical,
                i32_delta: -120,
            },
            Self::MouseMove => MkAction::MouseMove(MkMouseMovePayload {
                target: MkCoordinateTarget::Screen {
                    point: MkPoint::default(),
                },
                duration_ms: 0,
            }),
            Self::MouseDrag => MkAction::MouseDrag(MkMouseDragPayload {
                from: MkCoordinateTarget::Screen { point: MkPoint::default() },
                to: MkCoordinateTarget::Screen { point: MkPoint::default() },
                button: MkMouseButton::Left,
                duration_ms: 400,
            }),
            Self::MouseDown => MkAction::MouseDown(MkMouseButton::Left),
            Self::MouseUp => MkAction::MouseUp(MkMouseButton::Left),
            Self::Repeat => MkAction::RepeatStart { count: 5 },
            Self::Break => MkAction::Break,
            Self::Continue => MkAction::Continue,
            Self::If => MkAction::If(multi_launcher::mkmacro::MkCondition::All { conditions: vec![] }),
            Self::While => MkAction::WhileStart {
                condition: multi_launcher::mkmacro::MkCondition::All { conditions: vec![] },
            },
            Self::ClickWithinRegion => MkAction::ClickWithinRegion(MkClickWithinRegionPayload {
                rect: ScreenRect::new(0, 0, 100, 100),
                button: MkMouseButton::Left,
                clicks: 1,
                edge_padding_px: 0,
            }),
            Self::SetVariable => MkAction::SetVariable {
                name: "value".into(),
                value: MkValue::Null,
            },
            Self::UnsetVariable => MkAction::UnsetVariable {
                name: "value".into(),
            },
            Self::PromptInput => MkAction::PromptInput(MkPromptInputPayload::default()),
            Self::WriteClipboardText => MkAction::WriteClipboardText(MkWriteClipboardTextPayload {
                source: MkValueSource::Literal(MkValue::String(String::new())),
            }),
            Self::ReadClipboardText => MkAction::ReadClipboardText {
                variable: "clipboard_text".into(),
            },
        }
    }
    pub fn category(self) -> &'static str {
        match self {
            Self::Delay | Self::WaitUntil => "Timing",
            Self::CaptureScreenshot | Self::WaitForVisualChange | Self::ImageFind | Self::ImageClick | Self::OcrFind | Self::OcrClick | Self::OcrRead | Self::PixelFind | Self::PixelCheck => "Visual",
            Self::WindowActivate | Self::WindowClose | Self::WindowWait | Self::WindowMoveResize | Self::WindowMinimize | Self::WindowMaximize | Self::WindowRestore | Self::DesktopCreate | Self::DesktopLeft | Self::DesktopRight | Self::DesktopClose | Self::DesktopGoTo => "Windows",
            Self::Notify | Self::PlaySound => "Notifications",
            Self::Process | Self::LauncherCommand | Self::OpenFolder | Self::OpenUrl => "Programs & Launcher",
            Self::SetVariable | Self::UnsetVariable | Self::PromptInput | Self::ReadClipboardText | Self::WriteClipboardText => "Variables",
            Self::Repeat | Self::If | Self::While | Self::Break | Self::Continue | Self::Return | Self::CallMacro => "Logic",
            Self::MouseClick | Self::MouseMove | Self::MouseDrag | Self::MouseScroll | Self::MouseDown | Self::MouseUp | Self::ClickWithinRegion => "Mouse",
            Self::Press | Self::Down | Self::Up | Self::Hotkey | Self::Text => "Keyboard & Text",
        }
    }
    pub fn matches_query(self, query: &str) -> bool {
        catalog_matches(self.name(), query)
            // Keep existing GPUI aliases in addition to stock search terms.
            || (self.is_desktop() && ["desktop", "workspace"].iter().any(|term| term.contains(query)))
            || (self == Self::DesktopCreate && ["create", "new"].iter().any(|term| term.contains(query)))
            || (self == Self::DesktopLeft && ["left", "previous"].iter().any(|term| term.contains(query)))
            || (self == Self::DesktopRight && ["right", "next"].iter().any(|term| term.contains(query)))
            || (self == Self::DesktopClose && "close".contains(query))
            || (self == Self::DesktopGoTo && ["go", "goto", "number"].iter().any(|term| term.contains(query)))
            || self.category().to_ascii_lowercase().contains(query)
            || (self == Self::CaptureScreenshot && ["screenshot", "capture", "clipboard", "image"].iter().any(|term| term.contains(query)))
            || (matches!(self, Self::OcrFind | Self::OcrClick | Self::OcrRead) && ["ocr", "text", "recognize"].iter().any(|term| term.contains(query)))
            || (self == Self::OcrFind && "search".contains(query))
            || (self == Self::OcrClick && "click".contains(query))
            || (self == Self::OcrRead && ["read", "variable"].iter().any(|term| term.contains(query)))
            || (self == Self::ImageFind && "image".contains(query))
            || (matches!(self, Self::PixelFind | Self::PixelCheck) && ["pixel", "color", "screen", "search"].iter().any(|term| term.contains(query)))
            || (self == Self::ImageClick && ["image", "click"].iter().any(|term| term.contains(query)))
            || (self == Self::WaitForVisualChange && ["wait", "change", "screen", "visual"].iter().any(|term| term.contains(query)))
            || (self == Self::Break && "exit a loop".contains(query))
            || (self == Self::Continue && "continue a loop".contains(query))
            || (self == Self::Return && RETURN_DESCRIPTION.to_ascii_lowercase().contains(query))
            || (self == Self::CallMacro && CALL_DESCRIPTION.to_ascii_lowercase().contains(query))
            || (self == Self::WaitUntil && WAIT_UNTIL_DESCRIPTION.to_ascii_lowercase().contains(query))
            || (self == Self::MouseDrag && "drag while holding a mouse button".contains(query))
            || (self == Self::Notify
                && (NOTIFY_DESCRIPTION.to_ascii_lowercase().contains(query)
                    || ["notification", "toast", "message", "alert"]
                        .iter().any(|term| term.contains(query))))
            || (self == Self::PlaySound
                && (PLAY_SOUND_DESCRIPTION.to_ascii_lowercase().contains(query)
                    || ["audio", "sound", "alarm", "reminder"]
                        .iter().any(|term| term.contains(query))))
            || (self == Self::SetVariable
                && SET_VARIABLE_DESCRIPTION.to_ascii_lowercase().contains(query))
            || (self == Self::UnsetVariable
                && UNSET_VARIABLE_DESCRIPTION.to_ascii_lowercase().contains(query))
            || (self == Self::PromptInput
                && (PROMPT_INPUT_DESCRIPTION.to_ascii_lowercase().contains(query)
                    || ["prompt", "input", "ask", "variable", "clipboard"].iter().any(|term| term.contains(query))))
            || (self == Self::WriteClipboardText
                && (WRITE_CLIPBOARD_DESCRIPTION.to_ascii_lowercase().contains(query)
                    || ["clipboard", "write", "text", "variable"].iter().any(|term| term.contains(query))))
            || (self == Self::ReadClipboardText
                && (READ_CLIPBOARD_DESCRIPTION.to_ascii_lowercase().contains(query)
                    || ["clipboard", "read", "text", "variable"].iter().any(|term| term.contains(query))))
            || (self == Self::Process
                && (RUN_PROGRAM_DESCRIPTION.to_ascii_lowercase().contains(query)
                    || ["run", "launch"].iter().any(|term| term.contains(query))))
            || (self == Self::LauncherCommand
                && (LAUNCHER_COMMAND_DESCRIPTION.to_ascii_lowercase().contains(query)
                    || ["run", "launch"].iter().any(|term| term.contains(query))))
            || (self == Self::OpenFolder
                && (OPEN_FOLDER_DESCRIPTION.to_ascii_lowercase().contains(query)
                    || ["folder", "directory", "browse", "explorer", "path"].iter().any(|term| term.contains(query))))
            || (self == Self::OpenUrl
                && (OPEN_URL_DESCRIPTION.to_ascii_lowercase().contains(query)
                    || ["url", "http", "https", "browser", "website", "direct"].iter().any(|term| term.contains(query))))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VariableValueKind {
    String,
    Number,
    Boolean,
    Point,
    Null,
}

impl VariableValueKind {
    fn of(value: &MkValue) -> Self {
        match value {
            MkValue::String(_) => Self::String,
            MkValue::Number(_) => Self::Number,
            MkValue::Boolean(_) => Self::Boolean,
            MkValue::Point(_) => Self::Point,
            MkValue::Null => Self::Null,
        }
    }

    fn default_value(self) -> MkValue {
        match self {
            Self::String => MkValue::String(String::new()),
            Self::Number => MkValue::Number(0.),
            Self::Boolean => MkValue::Boolean(false),
            Self::Point => MkValue::Point(MkPoint::default()),
            Self::Null => MkValue::Null,
        }
    }
}

pub(super) const VARIABLE_NAME_FIELD: usize = 0;
pub(super) const VARIABLE_VALUE_FIELD: usize = 1;
pub(super) const VARIABLE_POINT_X_FIELD: usize = 2;
pub(super) const VARIABLE_POINT_Y_FIELD: usize = 3;
pub(super) const VARIABLE_FIELD_COUNT: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClickTarget {
    CurrentPosition,
    Screen,
    ActiveWindow,
    MatchedWindow,
    Variable,
    Image,
    Pixel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MoveMode {
    Instant,
    Smooth,
}

const MAX_MOVE_DURATION_MS: u64 = 86_400_000;
pub(super) const DEFAULT_SMOOTH_DURATION_MS: u64 = 250;

impl ClickTarget {
    pub const ALL: [Self; 7] = [
        Self::CurrentPosition,
        Self::Screen,
        Self::ActiveWindow,
        Self::MatchedWindow,
        Self::Variable,
        Self::Image,
        Self::Pixel,
    ];

    pub const STANDARD: [Self; 6] = [
        Self::Screen, Self::ActiveWindow, Self::MatchedWindow,
        Self::Variable, Self::Image, Self::Pixel,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CurrentPosition => "Current Position",
            Self::Screen => "Screen",
            Self::ActiveWindow => "Active Window",
            Self::MatchedWindow => "Matched Window",
            Self::Variable => "Variable",
            Self::Image => "Image Result",
            Self::Pixel => "Pixel Result",
        }
    }

    /// Coordinate-specific fields reset when the user chooses a different
    /// target kind, like the stock editor. The action's count/duration is separate.
    pub fn initial_fields(self) -> [(usize, &'static str); 6] {
        [(CLICK_X, "0"), (CLICK_Y, "0"),
         (CLICK_PROCESS, if self == Self::Pixel { "0" } else { "" }),
         (CLICK_TITLE, ""), (CLICK_REGEX, ""), (CLICK_CLASS, "")]
    }

    fn of(target: &MkCoordinateTarget) -> Self {
        match target {
            MkCoordinateTarget::CurrentPosition => Self::CurrentPosition,
            MkCoordinateTarget::Screen { .. } => Self::Screen,
            MkCoordinateTarget::ActiveWindow { .. } => Self::ActiveWindow,
            MkCoordinateTarget::WindowClient { .. } => Self::MatchedWindow,
            MkCoordinateTarget::Variable { .. } => Self::Variable,
            MkCoordinateTarget::Image { .. } => Self::Image,
            MkCoordinateTarget::Pixel { .. } => Self::Pixel,
        }
    }
}

pub(super) const CLICK_X: usize = 0;
pub(super) const CLICK_Y: usize = 1;
pub(super) const CLICK_COUNT: usize = 2;
pub(super) const CLICK_PROCESS: usize = 3;
pub(super) const CLICK_TITLE: usize = 4;
pub(super) const CLICK_REGEX: usize = 5;
pub(super) const CLICK_CLASS: usize = 6;

struct CoordinateDraft {
    original_target: MkCoordinateTarget,
    target: ClickTarget,
}

impl CoordinateDraft {
    fn new(original_target: &MkCoordinateTarget) -> Self {
        let target = ClickTarget::of(original_target);
        Self {
            original_target: original_target.clone(),
            target,
        }
    }

    fn target(&self) -> ClickTarget {
        self.target
    }

    fn select_target(&mut self, target: ClickTarget, allow_current_position: bool) {
        if !allow_current_position && target == ClickTarget::CurrentPosition {
            return;
        }
        self.target = target;
    }

    fn original_fields(&self) -> (MkPoint, MkWindowMatcher) {
        match &self.original_target {
            MkCoordinateTarget::WindowClient { point, matcher } => (*point, matcher.clone()),
            MkCoordinateTarget::ActiveWindow { point } | MkCoordinateTarget::Screen { point } => {
                (*point, MkWindowMatcher::default())
            }
            MkCoordinateTarget::Image { offset, .. } | MkCoordinateTarget::Pixel { offset, .. } => {
                (*offset, MkWindowMatcher::default())
            }
            _ => (MkPoint::default(), MkWindowMatcher::default()),
        }
    }

    fn values(&self, third: String) -> Vec<String> {
        let (point, matcher) = self.original_fields();
        let reference = match &self.original_target {
            MkCoordinateTarget::Variable { name } => Some(name.clone()),
            MkCoordinateTarget::Image { image, .. } => Some(image.filename().to_owned()),
            MkCoordinateTarget::Pixel { search_id, .. } => Some(search_id.to_string()),
            _ => None,
        };
        vec![
            point.x.to_string(),
            point.y.to_string(),
            third,
            reference.unwrap_or_else(|| matcher.process.unwrap_or_default()),
            matcher.title.unwrap_or_default(),
            matcher.title_regex.unwrap_or_default(),
            matcher.class.unwrap_or_default(),
        ]
    }

    fn compose_target(
        &self,
        fields: &[&str],
        fields_error: &'static str,
    ) -> Result<MkCoordinateTarget, &'static str> {
        if fields.len() != CLICK_CLASS + 1 {
            return Err(fields_error);
        }
        let point = || -> Result<MkPoint, &'static str> {
            let coordinate = |index: usize| {
                fields[index]
                    .trim()
                    .parse::<i32>()
                    .map_err(|_| "Enter signed whole numbers for X and Y.")
            };
            Ok(MkPoint {
                x: coordinate(CLICK_X)?,
                y: coordinate(CLICK_Y)?,
            })
        };
        // Preserve historical references exactly when untouched, including
        // missing assets that the document validator can report.
        if matches!(self.target, ClickTarget::Variable | ClickTarget::Image | ClickTarget::Pixel)
            && self.target == ClickTarget::of(&self.original_target)
        {
            let original = self.values(fields[CLICK_COUNT].to_owned());
            if [CLICK_X, CLICK_Y, CLICK_PROCESS].into_iter().all(|index| original[index] == fields[index]) {
                return Ok(self.original_target.clone());
            }
        }
        Ok(match self.target {
            ClickTarget::CurrentPosition => MkCoordinateTarget::CurrentPosition,
            ClickTarget::Screen => MkCoordinateTarget::Screen { point: point()? },
            ClickTarget::ActiveWindow => MkCoordinateTarget::ActiveWindow { point: point()? },
            ClickTarget::MatchedWindow => {
                let (_, original) = self.original_fields();
                let matcher = compose_window_matcher(&original, &fields[CLICK_PROCESS..=CLICK_CLASS])?;
                MkCoordinateTarget::WindowClient {
                    matcher,
                    point: point()?,
                }
            }
            ClickTarget::Variable => {
                validate_variable_name(fields[CLICK_PROCESS])
                    .map_err(|_| "Enter a valid point variable name.")?;
                MkCoordinateTarget::Variable { name: fields[CLICK_PROCESS].to_owned() }
            }
            ClickTarget::Image => MkCoordinateTarget::Image {
                image: MkImageRef::new(fields[CLICK_PROCESS])
                    .map_err(|_| "Choose a valid reference image.")?,
                offset: point()?,
            },
            ClickTarget::Pixel => MkCoordinateTarget::Pixel {
                search_id: fields[CLICK_PROCESS].trim().parse::<u64>().ok().filter(|id| *id != 0)
                    .ok_or("Enter a non-zero Find Pixel Color search ID.")?,
                offset: point()?,
            },
        })
    }
}

pub(super) struct MouseClickDraft {
    coordinate: CoordinateDraft,
    pub button: MkMouseButton,
}

impl MouseClickDraft {
    fn new(payload: &MkMousePayload) -> Self {
        Self {
            coordinate: CoordinateDraft::new(&payload.target),
            button: payload.button.clone(),
        }
    }

    pub fn target(&self) -> ClickTarget {
        self.coordinate.target()
    }

    pub fn select_target(&mut self, target: ClickTarget) {
        self.coordinate.select_target(target, true);
    }

    fn values(&self, clicks: u32) -> Vec<String> {
        self.coordinate.values(clicks.to_string())
    }

    fn compose(&self, fields: &[&str]) -> Result<MkAction, &'static str> {
        if fields.len() != CLICK_CLASS + 1 {
            return Err("Mouse Click fields changed.");
        }
        let clicks = fields[CLICK_COUNT]
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|count| (1..=1_000_000).contains(count))
            .ok_or("Enter a click count from 1 to 1,000,000.")?;
        let target = self
            .coordinate
            .compose_target(fields, "Mouse Click fields changed.")?;
        Ok(MkAction::MouseClick(MkMousePayload {
            target,
            button: self.button.clone(),
            clicks,
        }))
    }
}

pub(super) struct MouseMoveDraft {
    coordinate: CoordinateDraft,
    mode: MoveMode,
    duration_ms: u64,
}

impl MouseMoveDraft {
    fn new(payload: &MkMouseMovePayload) -> Self {
        Self {
            coordinate: CoordinateDraft::new(&payload.target),
            mode: if payload.duration_ms == 0 {
                MoveMode::Instant
            } else {
                MoveMode::Smooth
            },
            duration_ms: payload.duration_ms,
        }
    }

    fn values(&self) -> Vec<String> {
        self.coordinate.values(self.duration_ms.to_string())
    }

    pub fn target(&self) -> ClickTarget {
        self.coordinate.target()
    }

    pub fn select_target(&mut self, target: ClickTarget) {
        self.coordinate.select_target(target, false);
    }

    pub fn mode(&self) -> MoveMode {
        self.mode
    }

    pub fn select_mode(&mut self, mode: MoveMode) {
        self.mode = mode;
    }

    fn compose(&self, fields: &[&str]) -> Result<MkAction, &'static str> {
        let target = self
            .coordinate
            .compose_target(fields, "Mouse Move fields changed.")?;
        if matches!(target, MkCoordinateTarget::CurrentPosition) {
            return Err("Choose Screen, Active Window, or Matched Window for Mouse Move.");
        }
        let duration_ms = match self.mode {
            MoveMode::Instant => 0,
            MoveMode::Smooth => fields[CLICK_COUNT]
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|duration| (1..=MAX_MOVE_DURATION_MS).contains(duration))
                .ok_or("Enter a smooth duration from 1 to 86400000 milliseconds.")?,
        };
        Ok(MkAction::MouseMove(MkMouseMovePayload {
            target,
            duration_ms,
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MouseButtonEdge {
    Down,
    Up,
}

pub(super) const COORDINATE_FIELD_COUNT: usize = CLICK_CLASS + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DragEndpoint {
    Start,
    Destination,
}

impl DragEndpoint {
    pub fn fields_start(self) -> usize {
        match self {
            Self::Start => 0,
            Self::Destination => COORDINATE_FIELD_COUNT,
        }
    }
}

pub(super) struct MouseDragDraft {
    start: CoordinateDraft,
    destination: CoordinateDraft,
    pub button: MkMouseButton,
    duration_ms: u64,
}

impl MouseDragDraft {
    fn new(payload: &MkMouseDragPayload) -> Self {
        Self {
            start: CoordinateDraft::new(&payload.from),
            destination: CoordinateDraft::new(&payload.to),
            button: payload.button.clone(),
            duration_ms: payload.duration_ms,
        }
    }

    fn values(&self) -> Vec<String> {
        let mut fields = self.start.values(self.duration_ms.to_string());
        fields.extend(self.destination.values(String::new()));
        fields
    }

    pub fn target(&self, endpoint: DragEndpoint) -> ClickTarget {
        self.coordinate(endpoint).target()
    }

    fn coordinate(&self, endpoint: DragEndpoint) -> &CoordinateDraft {
        match endpoint {
            DragEndpoint::Start => &self.start,
            DragEndpoint::Destination => &self.destination,
        }
    }

    pub fn select_target(&mut self, endpoint: DragEndpoint, target: ClickTarget) {
        match endpoint {
            DragEndpoint::Start => &mut self.start,
            DragEndpoint::Destination => &mut self.destination,
        }.select_target(target, false);
    }

    fn compose(&self, fields: &[&str]) -> Result<MkAction, &'static str> {
        if fields.len() != 2 * COORDINATE_FIELD_COUNT {
            return Err("Mouse Drag fields changed.");
        }
        let (start, destination) = fields.split_at(COORDINATE_FIELD_COUNT);
        let from = self.start.compose_target(start, "Mouse Drag start fields changed.")?;
        let to = self.destination.compose_target(destination, "Mouse Drag destination fields changed.")?;
        if matches!(from, MkCoordinateTarget::CurrentPosition)
            || matches!(to, MkCoordinateTarget::CurrentPosition)
        {
            return Err("Choose a supported Start and Destination for Mouse Drag.");
        }
        let duration_ms = start[CLICK_COUNT].trim().parse::<u64>()
            .map_err(|_| "Enter a whole Mouse Drag duration in milliseconds.")?;
        Ok(MkAction::MouseDrag(MkMouseDragPayload {
            from, to, button: self.button.clone(), duration_ms,
        }))
    }
}

pub(super) fn play_sound_supported(sound: &str) -> bool {
    sound != "None" && multi_launcher::sound::SOUND_NAMES.contains(&sound)
}

pub(super) enum Payload {
    PixelFind(multi_launcher::mkmacro::MkPixelSearchPayload),
    PixelCheck(pixel_draft::PixelCheckDraft),
    Image { kind: Kind, payload: MkImagePayload },
    Ocr { kind: Kind, action: MkAction },
    Screenshot(MkScreenshotPayload),
    VisualWait(WaitForVisualChange),
    /// Kept byte-for-byte for annotation editing when the action editor has no
    /// supported editor for the saved action (including Else / End If rows).
    Legacy(MkAction),
    Delay {
        original: MkDelayPayload,
        mode: MkDelayMode,
    },
    Key {
        kind: Kind,
        key: MkKey,
        picker: bool,
        extended: bool,
    },
    Hotkey {
        keys: Vec<MkKey>,
        picker: bool,
        extended: bool,
    },
    MouseScroll {
        axis: MkMouseScrollAxis,
        i32_delta: i32,
    },
    Text(MkTextPayload),
    Notify(MkNotifyPayload),
    PlaySound(MkPlaySoundPayload),
    OpenFolder(MkOpenFolderPayload),
    OpenUrl(MkOpenUrlPayload),
    Process {
        payload: MkProcessPayload,
        /// Retained across child-window transfers because joined arguments are
        /// ambiguous and edit intent cannot be inferred from displayed text.
        arguments_edited: bool,
    },
    LauncherCommand(MkLauncherCommandPayload),
    CallMacro(MkCallMacroPayload),
    Return(MkReturnPayload),
    MouseClick {
        draft: MouseClickDraft,
        clicks: u32,
    },
    MouseMove(MouseMoveDraft),
    MouseDrag(MouseDragDraft),
    ClickWithinRegion(MkClickWithinRegionPayload),
    Repeat(u32),
    If(multi_launcher::mkmacro::MkCondition),
    While(multi_launcher::mkmacro::MkCondition),
    LoopControl(Kind),
    DesktopGoTo(u32),
    DesktopDirect(Kind),
    WaitUntil { condition: MkCondition, wait: MkWaitOptions },
    Window { kind: Kind, matcher: MkWindowMatcher, wait: Option<MkWaitOptions> },
    WindowMoveResize(MkWindowMoveResizePayload),
    WindowState { kind: Kind, matcher: MkWindowMatcher, state: MkWindowState },
    MouseButton {
        edge: MouseButtonEdge,
        button: MkMouseButton,
    },
    SetVariable { name: String, value: MkValue },
    UnsetVariable { name: String },
    PromptInput(MkPromptInputPayload),
    ReadClipboardText { variable: String },
    WriteClipboardText(MkWriteClipboardTextPayload),
}

// Keep two input slots per source so changing its type never shifts another
// binding's unfinished text or the common step fields during host transfers.
fn compose_source(source: &mut MkValueSource, pair: &[&str]) -> Result<(), &'static str> {
    match source {
        MkValueSource::Variable { name } => *name = pair[0].to_owned(),
        MkValueSource::Literal(value) => match value {
            MkValue::String(text) => *text = pair[0].to_owned(),
            MkValue::Number(number) => {
                *number = pair[0].trim().parse::<f64>().ok()
                    .filter(|n| n.is_finite()).ok_or("Enter a finite number.")?;
            }
            MkValue::Point(point) => {
                point.x = pair[0].trim().parse().map_err(|_| "Enter a whole X coordinate.")?;
                point.y = pair[1].trim().parse().map_err(|_| "Enter a whole Y coordinate.")?;
            }
            MkValue::Boolean(_) | MkValue::Null => {}
        },
    }
    Ok(())
}

pub(super) fn source_fields(source: &MkValueSource) -> [String; 2] {
    let first = match source {
        MkValueSource::Variable { name } | MkValueSource::Literal(MkValue::String(name)) => name.clone(),
        MkValueSource::Literal(MkValue::Number(number)) => number.to_string(),
        MkValueSource::Literal(MkValue::Point(point)) => return [point.x.to_string(), point.y.to_string()],
        MkValueSource::Literal(MkValue::Boolean(_) | MkValue::Null) => String::new(),
    };
    [first, String::new()]
}

impl Payload {
    pub fn from_action(action: MkAction) -> Option<Self> {
        let Some(kind) = Kind::of(&action) else {
            return Some(Self::Legacy(action));
        };
        Some(match action {
            MkAction::Delay(original) => Self::Delay {
                mode: original.mode,
                original,
            },
            MkAction::KeyPress(key) | MkAction::KeyDown(key) | MkAction::KeyUp(key) => {
                let extended = matches!(&key, MkKey::RawVirtualKey { extended: true, .. });
                Self::Key {
                    kind,
                    key,
                    picker: false,
                    extended,
                }
            }
            MkAction::Hotkey(keys) => Self::Hotkey {
                keys,
                picker: false,
                extended: false,
            },
            MkAction::MouseScroll { axis, i32_delta } => Self::MouseScroll { axis, i32_delta },
            MkAction::Text(payload) => Self::Text(payload),
            MkAction::Notify(payload) => Self::Notify(payload),
            MkAction::PlaySound(payload) => Self::PlaySound(payload),
            MkAction::OpenFolder(payload) => Self::OpenFolder(payload),
            MkAction::OpenUrl(payload) => Self::OpenUrl(payload),
            MkAction::Process(payload) => Self::Process {
                payload,
                arguments_edited: false,
            },
            MkAction::LauncherCommand(payload) => Self::LauncherCommand(payload),
            MkAction::Return(payload) => Self::Return(payload),
            MkAction::CallMacro(payload) => Self::CallMacro(payload),
            MkAction::MouseClick(payload) => Self::MouseClick {
                clicks: payload.clicks,
                draft: MouseClickDraft::new(&payload),
            },
            MkAction::MouseMove(payload) => Self::MouseMove(MouseMoveDraft::new(&payload)),
            MkAction::MouseDrag(payload) => Self::MouseDrag(MouseDragDraft::new(&payload)),
            MkAction::ClickWithinRegion(payload) => Self::ClickWithinRegion(payload),
            MkAction::FindPixel(payload) => Self::PixelFind(payload),
            MkAction::PixelCheck { target, color, tolerance } =>
                Self::PixelCheck(pixel_draft::PixelCheckDraft::new(target, color, tolerance)),
            MkAction::ImageFind(payload) => Self::Image { kind: Kind::ImageFind, payload },
            MkAction::ImageClick(payload) => Self::Image { kind: Kind::ImageClick, payload },
            action @ MkAction::OcrFindText(_) => Self::Ocr { kind: Kind::OcrFind, action },
            action @ MkAction::OcrClickText(_) => Self::Ocr { kind: Kind::OcrClick, action },
            action @ MkAction::OcrReadText(_) => Self::Ocr { kind: Kind::OcrRead, action },
            MkAction::CaptureScreenshot(payload) => Self::Screenshot(payload),
            MkAction::WaitForVisualChange(payload) => Self::VisualWait(payload),
            MkAction::RepeatStart { count } => Self::Repeat(count),
            MkAction::If(condition) => Self::If(condition),
            MkAction::WhileStart { condition } => Self::While(condition),
            MkAction::Break | MkAction::Continue => Self::LoopControl(kind),
            MkAction::VirtualDesktop(multi_launcher::mkmacro::MkVirtualDesktopAction::GoTo { desktop }) => Self::DesktopGoTo(desktop.max(1)),
            MkAction::VirtualDesktop(_) => Self::DesktopDirect(kind),
            MkAction::WaitUntil { condition, wait } => Self::WaitUntil { condition, wait },
            MkAction::WindowActivate(payload) | MkAction::WindowWait(payload) => Self::Window {
                kind, matcher: payload.matcher, wait: payload.wait,
            },
            MkAction::WindowClose(matcher) => Self::Window { kind, matcher, wait: None },
            MkAction::WindowMoveResize(payload) => Self::WindowMoveResize(payload),
            MkAction::WindowState { matcher, state } => Self::WindowState { kind, matcher, state },
            MkAction::MouseDown(button) => Self::MouseButton { edge: MouseButtonEdge::Down, button },
            MkAction::MouseUp(button) => Self::MouseButton { edge: MouseButtonEdge::Up, button },
            MkAction::SetVariable { name, value } => Self::SetVariable { name, value },
            MkAction::UnsetVariable { name } => Self::UnsetVariable { name },
            MkAction::PromptInput(payload) => Self::PromptInput(payload),
            MkAction::ReadClipboardText { variable } => Self::ReadClipboardText { variable },
            MkAction::WriteClipboardText(payload) => Self::WriteClipboardText(payload),
            _ => return None,
        })
    }

    pub fn values(&self) -> Vec<String> {
        match self {
            Self::Legacy(_) => Vec::new(),
            Self::Delay { original, .. } => vec![
                original.fixed_ms.to_string(),
                original.minimum_ms.to_string(),
                original.maximum_ms.to_string(),
            ],
            Self::Key {
                key: MkKey::RawVirtualKey { vk, scan_code, .. },
                ..
            } => vec![String::new(), format!("{vk:X}"), format!("{scan_code:X}")],
            Self::Key { .. } => vec![String::new(); 3],
            Self::Hotkey { .. } => vec![String::new(); 3],
            Self::MouseScroll { i32_delta, .. } => vec![
                multi_launcher::mkmacro::editor_mutation::mouse_scroll_notches(*i32_delta)
                    .map_or_else(String::new, |notches| notches.to_string()),
                String::new(),
                String::new(),
            ],
            Self::Text(_) => Vec::new(),
            Self::Notify(payload) => vec![payload.title.clone()],
            Self::PlaySound(_) => Vec::new(),
            Self::OpenFolder(payload) => vec![payload.path.clone()],
            Self::OpenUrl(payload) => vec![payload.url.clone()],
            Self::Process { payload, .. } => vec![
                payload.program.clone(),
                editable_arguments(&payload.arguments),
                payload.working_directory.clone().unwrap_or_default(),
            ],
            Self::LauncherCommand(payload) => vec![payload.query.clone()],
            Self::Return(payload) => payload.outputs.iter()
                .flat_map(|binding| source_fields(&binding.source)).collect(),
            Self::CallMacro(payload) => payload.arguments.iter()
                .flat_map(|binding| source_fields(&binding.source))
                .chain(payload.outputs.iter().map(|binding| binding.caller_variable.clone()))
                .collect(),
            Self::MouseClick { draft, clicks } => draft.values(*clicks),
            Self::MouseMove(draft) => draft.values(),
            Self::MouseDrag(draft) => draft.values(),
            Self::Repeat(count) => vec![count.to_string()],
            Self::If(_) | Self::While(_) | Self::LoopControl(_) | Self::DesktopDirect(_) => Vec::new(),
            Self::DesktopGoTo(desktop) => vec![desktop.to_string()],
            Self::WindowMoveResize(payload) => {
                let mut values = window_matcher_values(&payload.matcher);
                values.extend([
                    payload.x.map(|v| v.to_string()).unwrap_or_default(),
                    payload.y.map(|v| v.to_string()).unwrap_or_default(),
                    payload.width.map(|v| v.to_string()).unwrap_or_default(),
                    payload.height.map(|v| v.to_string()).unwrap_or_default(),
                ]);
                values
            }
            Self::WindowState { matcher, .. } => window_matcher_values(matcher),
            Self::Window { matcher, wait, .. } => {
                let mut values = vec![
                    matcher.process.clone().unwrap_or_default(),
                    matcher.title.clone().unwrap_or_default(),
                    matcher.title_regex.clone().unwrap_or_default(),
                    matcher.class.clone().unwrap_or_default(),
                ];
                if let Some(wait) = wait {
                    values.extend([wait.timeout_ms.to_string(), wait.poll_interval_ms.to_string()]);
                }
                values
            }
            Self::WaitUntil { wait, .. } => vec![
                wait.timeout_ms.to_string(),
                wait.poll_interval_ms.to_string(),
            ],
            Self::ClickWithinRegion(payload) => [
                payload.rect.x.to_string(),
                payload.rect.y.to_string(),
                payload.rect.width.to_string(),
                payload.rect.height.to_string(),
                payload.clicks.to_string(),
                payload.edge_padding_px.to_string(),
            ].into(),
            Self::Ocr { action, .. } => ocr_draft::values(action),
            Self::PixelFind(payload) => pixel_draft::find_values(payload),
            Self::PixelCheck(draft) => draft.values(),
            Self::Image { payload, .. } => {
                let mut fields = visual_values(&payload.region, None, None);
                fields.extend([
                    payload.image.filename().to_owned(), payload.wait.timeout_ms.to_string(),
                    payload.wait.poll_interval_ms.to_string(), payload.tolerance.to_string(),
                    match payload.alpha { multi_launcher::mkmacro::AlphaPolicy::Compare => "Compare", multi_launcher::mkmacro::AlphaPolicy::Ignore => "Ignore" }.into(),
                    match payload.return_point { multi_launcher::mkmacro::ReturnPoint::Center => "Center", multi_launcher::mkmacro::ReturnPoint::TopLeft => "Top Left" }.into(),
                    match payload.not_found_policy { MkImageNotFoundPolicy::Continue => "Continue", MkImageNotFoundPolicy::Fail => "Fail" }.into(),
                    payload.outputs.found.clone().unwrap_or_default(), payload.outputs.point.clone().unwrap_or_default(),
                    payload.outputs.x.clone().unwrap_or_default(), payload.outputs.y.clone().unwrap_or_default(),
                ]);
                fields
            }
            Self::Screenshot(payload) => visual_values(&payload.region, Some(payload), None),
            Self::VisualWait(payload) => visual_values(&payload.region, None, Some(payload)),
            Self::MouseButton { .. } => Vec::new(),
            Self::SetVariable { name, value } => {
                let (value, x, y) = match value {
                    MkValue::String(value) => (value.clone(), String::new(), String::new()),
                    MkValue::Number(value) => (value.to_string(), String::new(), String::new()),
                    MkValue::Point(point) => {
                        (String::new(), point.x.to_string(), point.y.to_string())
                    }
                    MkValue::Boolean(_) | MkValue::Null => {
                        (String::new(), String::new(), String::new())
                    }
                };
                vec![name.clone(), value, x, y]
            }
            Self::UnsetVariable { name } => vec![name.clone()],
            Self::PromptInput(payload) => vec![
                payload.title.clone(), payload.prompt.clone(),
                payload.default_value.clone(), payload.variable.clone(),
            ],
            Self::ReadClipboardText { variable } => vec![variable.clone()],
            Self::WriteClipboardText(payload) => vec![match &payload.source {
                MkValueSource::Variable { name } | MkValueSource::Literal(MkValue::String(name)) => name.clone(),
                _ => String::new(),
            }],
        }
    }

    pub fn window_picker_shape(&self) -> Option<(Kind, usize)> {
        match self {
            Self::Window { kind, wait, .. } => Some((*kind, if wait.is_some() { 6 } else { 4 })),
            Self::WindowMoveResize(_) => Some((Kind::WindowMoveResize, 8)),
            Self::WindowState { kind, .. } => Some((*kind, 4)),
            _ => None,
        }
    }

    pub fn window_state(&self) -> Option<MkWindowState> {
        match self { Self::WindowState { state, .. } => Some(*state), _ => None }
    }

    pub fn select_window_state(&mut self, selected: MkWindowState) -> bool {
        match self {
            Self::WindowState { kind, state, .. } if *state != selected => {
                *state = selected;
                *kind = match selected {
                    MkWindowState::Minimize => Kind::WindowMinimize,
                    MkWindowState::Maximize => Kind::WindowMaximize,
                    MkWindowState::Restore => Kind::WindowRestore,
                };
                true
            }
            _ => false,
        }
    }

    pub fn variable_value_kind(&self) -> Option<VariableValueKind> {
        match self {
            Self::SetVariable { value, .. } => Some(VariableValueKind::of(value)),
            _ => None,
        }
    }

    pub fn select_variable_value_kind(&mut self, kind: VariableValueKind) -> bool {
        let Self::SetVariable { value, .. } = self else {
            return false;
        };
        if VariableValueKind::of(value) == kind {
            return false;
        }
        *value = kind.default_value();
        true
    }

    pub fn select_variable_boolean_value(&mut self, expected: bool, selected: bool) -> bool {
        let Self::SetVariable {
            value: MkValue::Boolean(current),
            ..
        } = self
        else {
            return false;
        };
        if *current != expected {
            return false;
        }
        *current = selected;
        true
    }

    pub fn clipboard_observed_field(&self) -> Option<usize> {
        match self {
            Self::PromptInput(_) => Some(3),
            Self::ReadClipboardText { .. } | Self::WriteClipboardText(_) => Some(0),
            _ => None,
        }
    }

    pub fn select_clipboard_source_mode(&mut self, variable: bool) -> bool {
        let Self::WriteClipboardText(payload) = self else { return false };
        if matches!(payload.source, MkValueSource::Variable { .. }) == variable { return false; }
        payload.source = if variable {
            MkValueSource::Variable { name: String::new() }
        } else {
            MkValueSource::Literal(MkValue::String(String::new()))
        };
        true
    }

    pub fn select_prompt_copy_to_clipboard(&mut self, expected: bool, selected: bool) -> bool {
        let Self::PromptInput(payload) = self else { return false; };
        if payload.copy_to_clipboard != expected { return false; }
        payload.copy_to_clipboard = selected;
        true
    }

    pub fn compose_condition(
        &self,
        condition: MkCondition,
        fields: &[&str],
    ) -> Result<MkAction, &'static str> {
        match (self, fields) {
            (Self::If(_), []) => Ok(MkAction::If(condition)),
            (Self::While(_), []) => Ok(MkAction::WhileStart { condition }),
            (Self::WaitUntil { .. }, [timeout, poll]) => {
                let wait = MkWaitOptions {
                    timeout_ms: region_number(
                        timeout, 0..=86_400_000,
                        "Timeout must be a whole number from 0 to 86,400,000 ms.",
                    )?,
                    poll_interval_ms: region_number(
                        poll, 1..=86_400_000,
                        "Poll must be a whole number from 1 to 86,400,000 ms.",
                    )?,
                };
                validate_wait_until(&condition, &wait)?;
                Ok(MkAction::WaitUntil { condition, wait })
            }
            _ => Err("The condition editor fields changed."),
        }
    }

    pub fn compose<'a>(&self, fields: impl AsRef<[&'a str]>) -> Result<MkAction, &'static str> {
        let fields = fields.as_ref();
        match self {
            Self::Legacy(action) if fields.is_empty() => Ok(action.clone()),
            Self::Legacy(_) => Err("Legacy action fields changed."),
            Self::Delay { original, mode } => {
                let fields = fields.try_into().map_err(|_| "Delay fields changed.")?;
                update_delay(original.clone(), *mode, fields).map(MkAction::Delay)
            }
            Self::Key { kind, key, .. } => {
                if let Some(reason) = key_validation_error(key) {
                    return Err(reason);
                }
                Ok(match kind {
                    Kind::Press => MkAction::KeyPress(key.clone()),
                    Kind::Down => MkAction::KeyDown(key.clone()),
                    Kind::Up => MkAction::KeyUp(key.clone()),
                    Kind::Delay
                    | Kind::Hotkey
                    | Kind::Text
                    | Kind::Notify
                    | Kind::PlaySound
                    | Kind::Process
                    | Kind::Return
                    | Kind::CallMacro
                    | Kind::LauncherCommand
                    | Kind::OpenFolder
                    | Kind::OpenUrl
                    | Kind::MouseScroll
                    | Kind::MouseClick
                    | Kind::MouseDown
                    | Kind::MouseUp
                    | Kind::ClickWithinRegion
                    | Kind::Repeat
                    | Kind::If
                    | Kind::While
                    | Kind::Break
                    | Kind::Continue
                    | Kind::DesktopCreate | Kind::DesktopLeft | Kind::DesktopRight | Kind::DesktopClose | Kind::DesktopGoTo
                    | Kind::CaptureScreenshot | Kind::WaitForVisualChange | Kind::ImageFind | Kind::ImageClick | Kind::OcrFind | Kind::OcrClick | Kind::OcrRead | Kind::PixelFind | Kind::PixelCheck
                    | Kind::WaitUntil
                    | Kind::WindowActivate | Kind::WindowClose | Kind::WindowWait | Kind::WindowMoveResize | Kind::WindowMinimize | Kind::WindowMaximize | Kind::WindowRestore
                    | Kind::SetVariable
                    | Kind::UnsetVariable
                    | Kind::PromptInput
                    | Kind::ReadClipboardText
                    | Kind::WriteClipboardText
                    | Kind::MouseMove
                    | Kind::MouseDrag => {
                        return Err("The action type changed.");
                    }
                })
            }
            Self::Hotkey { keys, .. } => Ok(MkAction::Hotkey(keys.clone())),
            Self::MouseScroll { axis, i32_delta } => {
                let mut delta = *i32_delta;
                if multi_launcher::mkmacro::editor_mutation::mouse_scroll_notches(delta).is_some() {
                    let notches = fields
                        .first()
                        .ok_or("Mouse Scroll fields changed.")?
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| "Enter a whole notch count within the supported range.")?;
                    multi_launcher::mkmacro::editor_mutation::apply_mouse_scroll_notches(
                        *axis, &mut delta, notches,
                    )?;
                }
                Ok(MkAction::MouseScroll {
                    axis: *axis,
                    i32_delta: delta,
                })
            }
            Self::Text(_) => Err("The Text editor is unavailable."),
            Self::Notify(payload) => {
                let [title, description] = fields else {
                    return Err("Notify fields changed.");
                };
                if title.trim().is_empty() {
                    return Err(EMPTY_NOTIFY_TITLE);
                }
                Ok(MkAction::Notify(MkNotifyPayload {
                    title: (*title).to_owned(),
                    description: (*description).to_owned(),
                    kind: payload.kind,
                    duration: payload.duration,
                    show_symbol: payload.show_symbol,
                }))
            }
            Self::PlaySound(payload) => {
                if !fields.is_empty() {
                    return Err("Play Sound fields changed.");
                }
                if !play_sound_supported(&payload.sound) {
                    return Err("Choose a supported sound before applying.");
                }
                Ok(MkAction::PlaySound(payload.clone()))
            }
            Self::OpenFolder(_) => {
                let [path] = fields else { return Err("Open Folder fields changed."); };
                use multi_launcher::mkmacro::direct_open::{DirectOpenField, validate_open_folder_template};
                validate_open_folder_template(path).map_err(|error| error.safe_message(DirectOpenField::FolderPath))?;
                Ok(MkAction::OpenFolder(MkOpenFolderPayload { path: (*path).to_owned() }))
            }
            Self::OpenUrl(_) => {
                let [url] = fields else { return Err("Open URL fields changed."); };
                use multi_launcher::mkmacro::direct_open::{DirectOpenField, validate_open_url_template};
                validate_open_url_template(url).map_err(|error| error.safe_message(DirectOpenField::Url))?;
                Ok(MkAction::OpenUrl(MkOpenUrlPayload { url: (*url).to_owned() }))
            }
            Self::Process {
                payload: original,
                arguments_edited,
            } => {
                let [program, arguments, working_directory] = fields else {
                    return Err("Run Program fields changed.");
                };
                let arguments = if *arguments_edited {
                    shlex::split(*arguments).unwrap_or_else(|| vec![(*arguments).to_owned()])
                } else {
                    original.arguments.clone()
                };
                let working_directory = if working_directory.trim().is_empty() {
                    None
                } else {
                    Some((*working_directory).to_owned())
                };
                Ok(MkAction::Process(MkProcessPayload {
                    program: (*program).to_owned(),
                    arguments,
                    working_directory,
                    wait: original.wait,
                }))
            }
            Self::CallMacro(payload) => {
                let count = payload.arguments.len() * 2;
                if fields.len() != count + payload.outputs.len() {
                    return Err("Call Macro fields changed.");
                }
                let mut draft = payload.clone();
                for (binding, pair) in draft.arguments.iter_mut().zip(fields[..count].chunks_exact(2)) {
                    compose_source(&mut binding.source, pair)?;
                }
                for (binding, name) in draft.outputs.iter_mut().zip(&fields[count..]) {
                    binding.caller_variable = (*name).to_owned();
                }
                Ok(MkAction::CallMacro(draft))
            }
            Self::LauncherCommand(original) => {
                let [query] = fields else {
                    return Err("Launcher Command fields changed.");
                };
                let query = *query;
                Ok(MkAction::LauncherCommand(MkLauncherCommandPayload {
                    query: query.to_owned(),
                    legacy_resolved_action: if query == original.query.as_str() {
                        original.legacy_resolved_action.clone()
                    } else {
                        None
                    },
                }))
            }
            Self::Return(payload) => {
                if fields.len() != payload.outputs.len() * 2 {
                    return Err("Return fields changed.");
                }
                let mut draft = payload.clone();
                for (binding, pair) in draft.outputs.iter_mut().zip(fields.chunks_exact(2)) {
                    compose_source(&mut binding.source, pair)?;
                }
                Ok(MkAction::Return(draft))
            }
            Self::MouseClick { draft, .. } => draft.compose(fields),
            Self::MouseMove(draft) => draft.compose(fields),
            Self::MouseDrag(draft) => draft.compose(fields),
            Self::Ocr { action, .. } => ocr_draft::compose(action, fields),
            Self::PixelFind(payload) => pixel_draft::compose_find(payload, fields),
            Self::PixelCheck(draft) => draft.compose(fields),
            Self::Image { kind, payload: original } => {
                if fields.len() != 21 { return Err("Image fields changed."); }
                let mut payload = original.clone();
                payload.region = compose_visual_region(&original.region, fields)?;
                payload.image = MkImageRef::new(fields[10]).map_err(|_| "Choose a valid managed PNG reference.")?;
                payload.wait = MkWaitOptions {
                    timeout_ms: region_number(fields[11], 0..=86_400_000, "Enter a valid timeout.")?,
                    poll_interval_ms: region_number(fields[12], 1..=86_400_000, "Enter a valid polling interval.")?,
                };
                validate_wait_options(&payload.wait).map_err(|_| "Polling must fit within the timeout.")?;
                payload.tolerance = fields[13].trim().parse().map_err(|_| "Enter a tolerance from 0 to 255.")?;
                payload.alpha = match fields[14] {
                    "Compare" => multi_launcher::mkmacro::AlphaPolicy::Compare,
                    "Ignore" => multi_launcher::mkmacro::AlphaPolicy::Ignore,
                    _ => return Err("Choose Compare or Ignore."),
                };
                payload.return_point = match fields[15] {
                    "Center" => multi_launcher::mkmacro::ReturnPoint::Center,
                    "Top Left" => multi_launcher::mkmacro::ReturnPoint::TopLeft,
                    _ => return Err("Choose Center or Top Left."),
                };
                payload.not_found_policy = match (kind, fields[16]) {
                    (Kind::ImageClick, _) => MkImageNotFoundPolicy::Fail,
                    (Kind::ImageFind, "Continue") => MkImageNotFoundPolicy::Continue,
                    (Kind::ImageFind, "Fail") => MkImageNotFoundPolicy::Fail,
                    _ => return Err("Choose Continue or Fail."),
                };
                if *kind == Kind::ImageFind {
                    for (output, value) in [&mut payload.outputs.found, &mut payload.outputs.point, &mut payload.outputs.x, &mut payload.outputs.y].into_iter().zip(&fields[17..]) {
                        if !value.trim().is_empty() { validate_variable_name(value.trim()).map_err(|_| "Enter valid output variable names.")?; }
                        *output = preserve_optional(output, value);
                    }
                }
                match kind {
                    Kind::ImageFind => Ok(MkAction::ImageFind(payload)),
                    Kind::ImageClick => Ok(MkAction::ImageClick(payload)),
                    _ => Err("The image action changed."),
                }
            }
            Self::Screenshot(_) | Self::VisualWait(_) if fields.len() != 20 => Err("Visual action fields changed."),
            Self::Screenshot(original) => compose_visual_region(&original.region, fields).and_then(|region| {
                let mut payload = original.clone();
                payload.region = region;
                payload.destination = match fields[10].trim() {
                    "File" => MkScreenshotDestination::File,
                    "Clipboard" => MkScreenshotDestination::Clipboard,
                    "Both" => MkScreenshotDestination::Both,
                    _ => return Err("Destination must be File, Clipboard or Both."),
                };
                payload.format = match fields[12].trim() {
                    "PNG" => MkScreenshotFormat::Png, "JPEG" => MkScreenshotFormat::Jpeg,
                    "BMP" => MkScreenshotFormat::Bmp,
                    _ => return Err("Format must be PNG, JPEG or BMP."),
                };
                payload.collision = match fields[13].trim() {
                    "Error" => MkFileCollisionPolicy::Error, "Overwrite" => MkFileCollisionPolicy::Overwrite,
                    "Unique" => MkFileCollisionPolicy::Unique,
                    _ => return Err("Collision must be Error, Overwrite or Unique."),
                };
                if payload.destination.produces_file() {
                    if fields[11].trim().is_empty() { return Err("File destination requires a path."); }
                    payload.path = preserve_optional(&original.path, fields[11]);
                    payload.path_output = preserve_optional(&original.path_output, fields[14]);
                    if let Some(name) = &payload.path_output {
                        validate_variable_name(name).map_err(|_| "Enter a valid output variable name.")?;
                    }
                } else {
                    payload.path = None;
                    payload.path_output = None;
                }
                Ok(MkAction::CaptureScreenshot(payload))
            }),
            Self::VisualWait(original) => compose_visual_region(&original.region, fields).and_then(|region| {
                let mut payload = original.clone();
                payload.region = region;
                payload.timeout_ms = fields[15].trim().parse().map_err(|_| "Enter a whole timeout in milliseconds.")?;
                payload.poll_interval_ms = fields[16].trim().parse().map_err(|_| "Enter a whole polling interval.")?;
                payload.change_threshold_percent = fields[17].trim().parse().map_err(|_| "Enter a percentage.")?;
                payload.per_pixel_tolerance = parse_optional_number(fields[18])?;
                payload.consecutive_changed_frames = parse_optional_number(fields[19])?;
                if fields[15] != original.timeout_ms.to_string() && payload.timeout_ms > 86_400_000 {
                    return Err("Timeout must be from 0 to 86400000 milliseconds.");
                }
                if fields[16] != original.poll_interval_ms.to_string() && payload.poll_interval_ms > 86_400_000 {
                    return Err("Polling must be at most 86400000 milliseconds.");
                }
                if fields[17] != original.change_threshold_percent.to_string() && payload.change_threshold_percent < 0.01 {
                    return Err("Threshold must be from 0.01 to 100 percent.");
                }
                if payload.consecutive_changed_frames != original.consecutive_changed_frames
                    && payload.consecutive_changed_frames.is_some_and(|frames| frames > 1000) {
                    return Err("Consecutive frames must be from 1 to 1000.");
                }
                if !payload.change_threshold_percent.is_finite() || !(0.0 < payload.change_threshold_percent && payload.change_threshold_percent <= 100.0) {
                    return Err("Threshold must be greater than 0 and at most 100 percent.");
                }
                if payload.poll_interval_ms == 0 || (payload.timeout_ms > 0 && payload.poll_interval_ms > payload.timeout_ms) {
                    return Err("Polling must be positive and fit within a finite timeout.");
                }
                let frames = payload.consecutive_changed_frames.unwrap_or(1);
                if frames == 0 || (payload.timeout_ms > 0 && u64::from(frames) > (payload.timeout_ms / payload.poll_interval_ms).saturating_add(1)) {
                    return Err("The requested settling frames cannot fit within the timeout.");
                }
                Ok(MkAction::WaitForVisualChange(payload))
            }),
            Self::WindowMoveResize(original) => {
                if fields.len() != 8 { return Err("Window move fields changed."); }
                let matcher = compose_window_matcher(&original.matcher, &fields[..4])?;
                let signed = |s: &str| -> Result<Option<i32>, &'static str> {
                    if s.is_empty() { Ok(None) } else {
                        s.trim().parse().map(Some).map_err(|_| "Enter signed whole numbers for X and Y.")
                    }
                };
                let size = |s: &str| -> Result<Option<u32>, &'static str> {
                    if s.is_empty() { Ok(None) } else {
                        s.trim().parse().map(Some).map_err(|_| "Enter whole numbers for Width and Height.")
                    }
                };
                let payload = MkWindowMoveResizePayload {
                    matcher, x: signed(fields[4])?, y: signed(fields[5])?,
                    width: size(fields[6])?, height: size(fields[7])?,
                };
                if let Some((_, message)) = multi_launcher::mkmacro::validation::window_move_resize_errors(&payload).first() {
                    return Err(*message);
                }
                Ok(MkAction::WindowMoveResize(payload))
            }
            Self::WindowState { matcher, state, .. } => {
                let matcher = compose_window_matcher(matcher, fields)?;
                Ok(MkAction::WindowState { matcher, state: *state })
            }
            Self::Window { kind, matcher, wait } => {
                let expected = if wait.is_some() { 6 } else { 4 };
                if fields.len() != expected { return Err("Window fields changed."); }
                let matcher = compose_window_matcher(matcher, &fields[..4])?;
                let wait = if wait.is_some() {
                    let timeout_ms = fields[4].trim().parse::<u64>().map_err(|_| "Enter a whole timeout in milliseconds.")?;
                    let poll_interval_ms = fields[5].trim().parse::<u64>().map_err(|_| "Enter a whole polling interval in milliseconds.")?;
                    let original = wait.as_ref().ok_or("Window wait fields changed.")?;
                    if fields[4] != original.timeout_ms.to_string() && timeout_ms > 86_400_000 {
                        return Err("Timeout must be from 0 to 86400000 milliseconds.");
                    }
                    if fields[5] != original.poll_interval_ms.to_string() && !(1..=86_400_000).contains(&poll_interval_ms) {
                        return Err("Polling must be from 1 to 86400000 milliseconds.");
                    }
                    let wait = MkWaitOptions { timeout_ms, poll_interval_ms };
                    validate_wait_options(&wait)?;
                    Some(wait)
                } else { None };
                match kind {
                    Kind::WindowActivate => Ok(MkAction::WindowActivate(MkWindowPayload { matcher, wait })),
                    Kind::WindowWait => Ok(MkAction::WindowWait(MkWindowPayload { matcher, wait })),
                    Kind::WindowClose if wait.is_none() => Ok(MkAction::WindowClose(matcher)),
                    _ => Err("The window action type changed."),
                }
            }
            Self::If(_) | Self::While(_) | Self::WaitUntil { .. } => Err("The condition editor is unavailable."),
            Self::LoopControl(kind) if fields.is_empty() => match kind {
                Kind::Break => Ok(MkAction::Break),
                Kind::Continue => Ok(MkAction::Continue),
                _ => Err("The loop control action changed."),
            },
            Self::LoopControl(_) => Err("Loop control fields changed."),
            Self::DesktopDirect(kind) if fields.is_empty() && kind.is_direct_desktop() => Ok(kind.default_action()),
            Self::DesktopDirect(_) => Err("Virtual desktop action changed."),
            Self::DesktopGoTo(_) => {
                let [desktop] = fields else { return Err("Virtual desktop fields changed."); };
                let desktop = desktop.trim().parse::<u32>().ok().filter(|number| *number >= 1)
                    .ok_or("Virtual desktop number must be at least 1 and fit in an unsigned 32-bit number.")?;
                Ok(MkAction::VirtualDesktop(multi_launcher::mkmacro::MkVirtualDesktopAction::GoTo { desktop }))
            }
            Self::Repeat(_) => {
                let [count] = fields else {
                    return Err("Repeat count field changed.");
                };
                let count = region_number(
                    count,
                    1..=multi_launcher::mkmacro::editor_mutation::MAX_REPEAT_BLOCK_COUNT,
                    "Repeat count must be a whole number from 1 to 1,000,000.",
                )?;
                Ok(MkAction::RepeatStart { count })
            }
            Self::ClickWithinRegion(payload) => {
                let [x, y, width, height, clicks, padding] = fields else {
                    return Err("Click Within Region fields changed.");
                };
                let rect = compose_region_rect([x, y, width, height])?;
                let clicks = region_number(clicks, 1..=1_000_000, "Enter a click count from 1 to 1,000,000.")?;
                let edge_padding_px = region_number(padding, 0..=100_000_000, "Enter a valid edge padding.")?;
                multi_launcher::mkmacro::executor::usable_region(rect, edge_padding_px)
                    .map_err(|_| "Edge padding leaves no usable area inside the rectangle.")?;
                Ok(MkAction::ClickWithinRegion(MkClickWithinRegionPayload {
                    rect,
                    button: payload.button.clone(),
                    clicks,
                    edge_padding_px,
                }))
            }
            Self::MouseButton { edge, button } => {
                if !fields.is_empty() {
                    return Err("Mouse button fields changed.");
                }
                Ok(match edge {
                    MouseButtonEdge::Down => MkAction::MouseDown(button.clone()),
                    MouseButtonEdge::Up => MkAction::MouseUp(button.clone()),
                })
            }
            Self::SetVariable { value, .. } => {
                let [name, value_field, x, y] = fields else {
                    return Err("Set Variable fields changed.");
                };
                validate_variable_name(name)?;
                let value = match value {
                    MkValue::String(_) => MkValue::String((*value_field).to_owned()),
                    MkValue::Number(_) => MkValue::Number(
                        value_field
                            .trim()
                            .parse::<f64>()
                            .ok()
                            .filter(|number| number.is_finite())
                            .ok_or("Enter a finite number.")?,
                    ),
                    MkValue::Boolean(value) => MkValue::Boolean(*value),
                    MkValue::Point(_) => {
                        let coordinate = |field: &str| {
                            field.trim().parse::<i32>().map_err(|_| {
                                "Enter a signed whole number for each point coordinate."
                            })
                        };
                        MkValue::Point(MkPoint {
                            x: coordinate(x)?,
                            y: coordinate(y)?,
                        })
                    }
                    MkValue::Null => MkValue::Null,
                };
                Ok(MkAction::SetVariable {
                    name: (*name).to_owned(),
                    value,
                })
            }
            Self::UnsetVariable { .. } => {
                let [name] = fields else {
                    return Err("Unset Variable fields changed.");
                };
                validate_variable_name(name)?;
                Ok(MkAction::UnsetVariable {
                    name: (*name).to_owned(),
                })
            }
            Self::PromptInput(payload) => {
                let [title, prompt, default_value, variable] = fields else {
                    return Err("Prompt for Input fields changed.");
                };
                validate_variable_name(variable)?;
                Ok(MkAction::PromptInput(MkPromptInputPayload {
                    title: (*title).to_owned(),
                    prompt: (*prompt).to_owned(),
                    default_value: (*default_value).to_owned(),
                    variable: (*variable).to_owned(),
                    copy_to_clipboard: payload.copy_to_clipboard,
                }))
            }
            Self::WriteClipboardText(payload) => {
                let [value] = fields else { return Err("Write Clipboard Text fields changed."); };
                let source = match &payload.source {
                    MkValueSource::Literal(MkValue::String(_)) => MkValueSource::Literal(MkValue::String((*value).to_owned())),
                    MkValueSource::Literal(_) => return Err("Replace the source with a String value."),
                    MkValueSource::Variable { .. } => {
                        multi_launcher::mkmacro::variables::validate_variable_reference(value)?;
                        MkValueSource::Variable { name: (*value).to_owned() }
                    }
                };
                Ok(MkAction::WriteClipboardText(MkWriteClipboardTextPayload { source }))
            }
            Self::ReadClipboardText { .. } => {
                let [variable] = fields else {
                    return Err("Read Clipboard Text fields changed.");
                };
                validate_variable_name(variable)?;
                Ok(MkAction::ReadClipboardText { variable: (*variable).to_owned() })
            }
        }
    }

    pub fn mark_launcher_query_edited(&mut self) -> bool {
        match self {
            Self::LauncherCommand(payload) => payload.legacy_resolved_action.take().is_some(),
            _ => false,
        }
    }

    pub fn mark_process_arguments_edited(&mut self) -> bool {
        match self {
            Self::Process {
                arguments_edited, ..
            } if !*arguments_edited => {
                *arguments_edited = true;
                true
            }
            _ => false,
        }
    }

    pub fn convert_process_to_launcher_query(&mut self, query: String) -> bool {
        if !matches!(self, Self::Process { .. }) {
            return false;
        }
        *self = Self::LauncherCommand(MkLauncherCommandPayload {
            query,
            legacy_resolved_action: None,
        });
        true
    }

    pub fn compose_text(&self, value: &str) -> Result<MkAction, &'static str> {
        let Self::Text(original) = self else {
            return Err("The action type changed.");
        };
        Ok(MkAction::Text(MkTextPayload {
            text: value.to_owned(),
            mode: original.mode.clone(),
        }))
    }

    pub fn coordinate_target_at(&self, fields_start: usize) -> Option<ClickTarget> {
        match self {
            Self::PixelCheck(draft) if fields_start == 0 => Some(draft.target()),
            Self::MouseClick { draft, .. } if fields_start == 0 => Some(draft.target()),
            Self::MouseMove(draft) if fields_start == 0 => Some(draft.target()),
            Self::MouseDrag(draft) if fields_start == 0 => Some(draft.target(DragEndpoint::Start)),
            Self::MouseDrag(draft) if fields_start == COORDINATE_FIELD_COUNT =>
                Some(draft.target(DragEndpoint::Destination)),
            _ => None,
        }
    }

    pub fn mouse_button_mut(&mut self) -> Option<&mut MkMouseButton> {
        match self {
            Self::MouseClick { draft, .. } => Some(&mut draft.button),
            Self::MouseDrag(draft) => Some(&mut draft.button),
            Self::ClickWithinRegion(payload) => Some(&mut payload.button),
            Self::MouseButton { button, .. } => Some(button),
            _ => None,
        }
    }
}

fn region_number<T: std::str::FromStr + PartialOrd>(
    field: &str,
    range: std::ops::RangeInclusive<T>,
    error: &'static str,
) -> Result<T, &'static str> {
    field.trim().parse::<T>().ok().filter(|value| range.contains(value)).ok_or(error)
}

pub(super) fn compose_region_rect([x, y, width, height]: [&str; 4]) -> Result<ScreenRect, &'static str> {
    let coordinate = |field| region_number(field, -10_000_000..=10_000_000, "Enter a valid screen coordinate.");
    let dimension = |field| region_number(field, 1..=100_000_000, "Enter a positive rectangle dimension.");
    let rect = ScreenRect::new(coordinate(x)?, coordinate(y)?, dimension(width)?, dimension(height)?);
    rect.validate_capture().map_err(|_| "The screen rectangle is invalid.")?;
    Ok(rect)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn visual_rectangles_keep_full_coordinates_without_relaxing_click_or_capture_checks() {
    let region = SearchRegion::Rectangle { rect: ScreenRect::new(10_000_001, -10_000_001, 12, 12) };
    let mut fields = visual_values(&region, None, None);
    let compose = |values: &[String]| compose_visual_region(&region, &values.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(compose(&fields), Ok(region.clone()));
    assert!(compose_region_rect(["10000001", "-10000001", "12", "12"]).is_err());
    fields[0] = i32::MAX.to_string();
    assert!(compose(&fields).is_err());
    fields[2] = "1".into();
    assert!(compose(&fields).is_ok());
    fields[3] = "0".into();
    assert!(compose(&fields).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_virtual_desktop_catalog_and_drafts() {
    use multi_launcher::mkmacro::MkVirtualDesktopAction as Desktop;
    for (kind, operation) in [
        (Kind::DesktopCreate, Desktop::Create),
        (Kind::DesktopLeft, Desktop::SwitchLeft),
        (Kind::DesktopRight, Desktop::SwitchRight),
        (Kind::DesktopClose, Desktop::CloseCurrent),
    ] {
        let action = MkAction::VirtualDesktop(operation);
        assert!(Kind::ALL.contains(&kind));
        assert!(kind.is_direct_desktop());
        assert!(kind.matches_query("workspace"));
        assert_eq!(kind.category(), "Windows");
        assert_eq!(kind.default_action(), action);
        assert_eq!(Kind::of(&action), Some(kind));
        let draft = Payload::from_action(action.clone()).unwrap();
        assert_eq!(draft.compose([]), Ok(action));
        assert!(draft.compose(["unexpected"]).is_err());
    }
    let default = MkAction::VirtualDesktop(Desktop::GoTo { desktop: 1 });
    assert_eq!(Kind::DesktopGoTo.default_action(), default);
    assert!(!Kind::DesktopGoTo.is_direct_desktop());
    for (kind, alias) in [
        (Kind::DesktopCreate, "new"),
        (Kind::DesktopLeft, "previous"),
        (Kind::DesktopRight, "next"),
        (Kind::DesktopGoTo, "goto"),
        (Kind::DesktopGoTo, "number"),
    ] {
        assert!(kind.matches_query(alias));
    }
    let legacy = MkAction::VirtualDesktop(Desktop::GoTo { desktop: 0 });
    let clamped = Payload::from_action(legacy.clone()).unwrap();
    assert_eq!(clamped.values(), ["1"]);
    assert_eq!(legacy, MkAction::VirtualDesktop(Desktop::GoTo { desktop: 0 }));
    assert_eq!(clamped.compose(["1"]), Ok(MkAction::VirtualDesktop(Desktop::GoTo { desktop: 1 })));
    let existing = MkAction::VirtualDesktop(Desktop::GoTo { desktop: 42 });
    let draft = Payload::from_action(existing.clone()).unwrap();
    assert_eq!(draft.values(), ["42"]);
    assert_eq!(draft.compose(["42"]), Ok(existing));
    assert_eq!(draft.compose(["4294967295"]), Ok(MkAction::VirtualDesktop(Desktop::GoTo { desktop: u32::MAX })));
    for invalid in ["", "0", "-1", "4294967296", "1.5"] {
        assert!(draft.compose([invalid]).is_err());
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_loop_control_catalog_and_drafts_roundtrip() {
    for (kind, action) in [(Kind::Break, MkAction::Break), (Kind::Continue, MkAction::Continue)] {
        assert!(Kind::ALL.contains(&kind));
        assert_eq!(kind.category(), "Logic");
        assert!(kind.matches_query("loop"));
        assert_eq!(kind.default_action(), action);
        assert_eq!(Kind::of(&action), Some(kind));
        let draft = Payload::from_action(action.clone()).unwrap();
        assert!(matches!(draft, Payload::LoopControl(_)));
        assert!(draft.values().is_empty());
        assert_eq!(draft.compose([]), Ok(action));
        assert!(draft.compose(["unexpected"]).is_err());
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_repeat_action_draft_keeps_count_defaults_and_bounds() {
    assert_eq!(Kind::Repeat.category(), "Logic");
    assert!(Kind::Repeat.matches_query("repeat"));
    let default = Kind::Repeat.default_action();
    assert_eq!(default, MkAction::RepeatStart { count: 5 });
    let draft = Payload::from_action(default.clone()).unwrap();
    assert_eq!(draft.values(), ["5"]);
    assert_eq!(draft.compose(["5"]), Ok(default));
    assert_eq!(draft.compose(["1000000"]), Ok(MkAction::RepeatStart { count: 1_000_000 }));
    for invalid in ["", "0", "-1", "1000001", "2.5"] {
        assert!(draft.compose([invalid]).is_err());
    }
    assert!(Kind::of(&MkAction::RepeatEnd).is_none());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_annotation_editor_roundtrips_else_and_end_if_payloads_exactly() {
    for action in [MkAction::Else, MkAction::EndIf] {
        assert!(Kind::of(&action).is_none());
        let draft = Payload::from_action(action.clone()).unwrap();
        assert!(matches!(&draft, Payload::Legacy(saved) if saved == &action));
        assert!(draft.values().is_empty());
        assert_eq!(draft.compose(&[] as &[&str]), Ok(action));
        assert!(draft.compose(["unexpected"]).is_err());
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn clipboard_read_and_prompt_are_typed_drafts_with_stock_defaults() {
    let read = MkAction::ReadClipboardText { variable: "clipboard_text".into() };
    let prompt = MkAction::PromptInput(MkPromptInputPayload::default());
    for (kind, action, fields) in [
        (Kind::ReadClipboardText, read, vec!["clipboard_text"]),
        (Kind::PromptInput, prompt, vec!["Input Required", "", "", "input"]),
    ] {
        assert_eq!(kind.category(), "Variables");
        assert_eq!(kind.default_action(), action);
        assert_eq!(Kind::of(&action), Some(kind));
        let draft = Payload::from_action(action.clone()).unwrap();
        assert!(!matches!(draft, Payload::Legacy(_)));
        assert_eq!(draft.values(), fields);
        assert_eq!(draft.compose(&fields), Ok(action));
    }
    assert!(Kind::PromptInput.matches_query("ask for text"));
    assert!(Kind::ReadClipboardText.matches_query("clipboard"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn prompt_and_clipboard_edits_preserve_fields_and_reject_invalid_destinations() {
    let original = MkAction::PromptInput(MkPromptInputPayload {
        title: "  Title ${name}  ".into(),
        prompt: "first\nsecond ${name}".into(),
        default_value: "  raw value  ".into(),
        variable: "invalid name".into(),
        copy_to_clipboard: true,
    });
    let mut draft = Payload::from_action(original.clone()).unwrap();
    let fields = draft.values();
    assert_eq!(fields, ["  Title ${name}  ", "first\nsecond ${name}", "  raw value  ", "invalid name"]);
    let error = draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).unwrap_err();
    assert!(!error.contains("invalid name"));
    assert!(draft.select_prompt_copy_to_clipboard(true, false));
    assert!(!draft.select_prompt_copy_to_clipboard(true, true));
    let edited = draft.compose(["  edited  ", "one\ntwo", "  ${raw}  ", "answer"]).unwrap();
    assert_eq!(edited, MkAction::PromptInput(MkPromptInputPayload {
        title: "  edited  ".into(),
        prompt: "one\ntwo".into(),
        default_value: "  ${raw}  ".into(),
        variable: "answer".into(),
        copy_to_clipboard: false,
    }));
    assert!(action_edit_matches(&original, &edited));
    let reopened = Payload::from_action(edited.clone()).unwrap();
    assert_eq!(reopened.compose(reopened.values().iter().map(String::as_str).collect::<Vec<_>>()), Ok(edited));
    assert!(draft.compose(["title", "prompt", "default"]).is_err());

    let read = MkAction::ReadClipboardText { variable: "bad name".into() };
    let draft = Payload::from_action(read.clone()).unwrap();
    assert_eq!(draft.values(), ["bad name"]);
    assert!(draft.compose(["bad name"]).is_err());
    assert!(draft.compose(["last_action_success"]).is_err());
    let edited = draft.compose(["result"]).unwrap();
    assert_eq!(edited, MkAction::ReadClipboardText { variable: "result".into() });
    assert!(action_edit_matches(&read, &edited));
    assert!(!action_edit_matches(&original, &edited));
    assert!(draft.compose(["result", "extra"]).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn click_within_region_draft_validates_geometry_clicks_and_padding() {
    let default = Kind::ClickWithinRegion.default_action();
    let draft = Payload::from_action(default.clone()).unwrap();
    assert_eq!(draft.compose(["0", "0", "100", "100", "1", "0"]), Ok(default));
    let selected = draft.compose(["-120", "740", "110", "95", "2", "3"]).unwrap();
    let MkAction::ClickWithinRegion(selected) = selected else { panic!("expected a region action") };
    assert_eq!(selected.rect, ScreenRect::new(-120, 740, 110, 95));
    assert_eq!(selected.clicks, 2);
    assert_eq!(selected.edge_padding_px, 3);
    assert!(draft.compose(["0", "0", "100", "100", "0", "0"]).is_err());
    assert!(draft.compose(["0", "0", "0", "100", "1", "0"]).is_err());
    assert!(draft.compose(["0", "0", "100", "100", "1", "50"]).is_err());
}

pub(super) fn toggle_hotkey_key(keys: &mut Vec<MkKey>, key: MkKey) {
    if let Some(index) = keys.iter().position(|current| current == &key) {
        if keys.len() > 1 {
            keys.remove(index);
        }
    } else {
        keys.push(key);
    }
}

pub(super) fn captured_key(key: &str, modifiers: gpui_kit::Modifiers) -> Option<Vec<MkKey>> {
    let primary = match key {
        "enter" => MkKey::Enter,
        "tab" => MkKey::Tab,
        "space" => MkKey::Space,
        "backspace" => MkKey::Backspace,
        "delete" => MkKey::Delete,
        "insert" => MkKey::Insert,
        "up" => MkKey::Up,
        "down" => MkKey::Down,
        "left" => MkKey::Left,
        "right" => MkKey::Right,
        "home" => MkKey::Home,
        "end" => MkKey::End,
        "pageup" => MkKey::PageUp,
        "pagedown" => MkKey::PageDown,
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => {
            MkKey::Character(key.to_ascii_uppercase())
        }
        _ => {
            let number = key.strip_prefix('f')?.parse::<u8>().ok()?;
            if !(1..=24).contains(&number) {
                return None;
            }
            MkKey::Function(number)
        }
    };
    let mut keys = Vec::with_capacity(5);
    if modifiers.control {
        keys.push(MkKey::Control);
    }
    if modifiers.alt {
        keys.push(MkKey::Alt);
    }
    if modifiers.shift {
        keys.push(MkKey::Shift);
    }
    if modifiers.platform {
        keys.push(MkKey::Meta);
    }
    keys.push(primary);
    Some(keys)
}

impl Payload {
    pub(super) fn apply_captured_keys(&mut self, mut keys: Vec<MkKey>) -> Result<(), &'static str> {
        if keys.is_empty() {
            return Err("Capture at least one key.");
        }
        match self {
            Self::Key { kind: Kind::Down | Kind::Up, .. } if keys.len() != 1 => {
                Err("Key Down and Key Up require exactly one key.")
            }
            Self::Key { kind: Kind::Press, picker, .. } if keys.len() > 1 => {
                *self = Self::Hotkey {
                    keys,
                    picker: *picker,
                    extended: false,
                };
                Ok(())
            }
            Self::Key { key, extended, .. } if keys.len() == 1 => {
                *key = keys.remove(0);
                *extended = false;
                Ok(())
            }
            Self::Hotkey { picker, .. } if keys.len() == 1 => {
                *self = Self::Key {
                    kind: Kind::Press,
                    key: keys.remove(0),
                    picker: *picker,
                    extended: false,
                };
                Ok(())
            }
            Self::Hotkey { keys: current, .. } => {
                *current = keys;
                Ok(())
            }
            _ => Err("The key action changed."),
        }
    }
}

pub(super) fn append_hotkey_key(keys: &mut Vec<MkKey>, key: MkKey) {
    if !keys.contains(&key) {
        keys.push(key);
    }
}

pub(super) fn raw_key(vk: &str, scan: &str, extended: bool) -> Result<MkKey, &'static str> {
    let hex = |text: &str| {
        let text = text.trim();
        let digits = text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(text);
        if digits.is_empty() {
            Ok(0)
        } else {
            u16::from_str_radix(digits, 16)
                .map_err(|_| "Use hexadecimal VK and Scan values from 0 to FFFF.")
        }
    };
    let key = MkKey::RawVirtualKey {
        vk: hex(vk)?,
        scan_code: hex(scan)?,
        extended,
    };
    if let Some(reason) = key_validation_error(&key) {
        return Err(reason);
    }
    Ok(key)
}

pub(super) fn matching_keys(query: &str) -> Vec<(usize, MkKey, String)> {
    let query = query.trim().to_ascii_lowercase();
    key_inventory()
        .into_iter()
        .enumerate()
        .map(|(index, key)| {
            let name = display_name(&key);
            (index, key, name)
        })
        .filter(|(_, _, name)| name.to_ascii_lowercase().contains(&query))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        ErrorChoice, Kind, MkDelayPayload, MkErrorPolicy, MkKey, MkRetry, MkStep,
        MkStepMetadata, MkTextMode, MkTextPayload, Payload, StepSettings, VariableValueKind,
        VARIABLE_FIELD_COUNT, VARIABLE_NAME_FIELD, VARIABLE_POINT_X_FIELD,
        VARIABLE_POINT_Y_FIELD, VARIABLE_VALUE_FIELD, append_hotkey_key, matching_keys, raw_key,
        toggle_hotkey_key,
    };
    use super::super::action_edit_matches;
    use multi_launcher::mkmacro::{
        MkAction, MkCondition, MkLauncherCommandPayload, MkPoint, MkStepAccent, MkValue,
        MkWaitOptions,
    };
    use multi_launcher::actions::Action;

    #[test]
    fn mkmacro_captured_key_orders_modifiers_and_rejects_unsupported_keys() {
        let modifiers = gpui_kit::Modifiers {
            control: true,
            alt: true,
            shift: true,
            platform: true,
            ..Default::default()
        };
        assert_eq!(
            super::captured_key("k", modifiers),
            Some(vec![MkKey::Control, MkKey::Alt, MkKey::Shift, MkKey::Meta, MkKey::Character("K".into())])
        );
        assert_eq!(super::captured_key("f24", Default::default()), Some(vec![MkKey::Function(24)]));
        assert_eq!(super::captured_key("pageup", Default::default()), Some(vec![MkKey::PageUp]));
        assert_eq!(super::captured_key("escape", modifiers), None);
        assert_eq!(super::captured_key("f25", modifiers), None);
    }

    #[test]
    fn mkmacro_captured_chords_preserve_stock_action_rules() {
        let chord = vec![MkKey::Control, MkKey::Character("K".into())];
        let mut press = Payload::from_action(MkAction::KeyPress(MkKey::Enter)).unwrap();
        press.apply_captured_keys(chord.clone()).unwrap();
        assert_eq!(press.compose(&[]).unwrap(), MkAction::Hotkey(chord.clone()));
        press.apply_captured_keys(vec![MkKey::Space]).unwrap();
        assert_eq!(press.compose(&[]).unwrap(), MkAction::KeyPress(MkKey::Space));

        for action in [MkAction::KeyDown(MkKey::Enter), MkAction::KeyUp(MkKey::Enter)] {
            let mut draft = Payload::from_action(action.clone()).unwrap();
            assert!(draft.apply_captured_keys(chord.clone()).is_err());
            assert_eq!(draft.compose(&[]).unwrap(), action);
            draft.apply_captured_keys(vec![MkKey::Space]).unwrap();
            assert_ne!(draft.compose(&[]).unwrap(), action);
        }
    }

    #[test]
    fn mkmacro_launcher_command_catalog_uses_stock_default_and_canonical_payload() {
        let kind = Kind::LauncherCommand;
        assert_eq!(kind.name(), "Launcher Command");
        assert_eq!(kind.category(), "Programs & Launcher");
        assert!(Kind::ALL.contains(&kind));
        for term in ["launcher command", "programs", "run", "launch"] {
            assert!(kind.matches_query(term), "missing catalog match for {term}");
        }

        let expected = MkAction::LauncherCommand(MkLauncherCommandPayload {
            query: "note list".into(),
            legacy_resolved_action: None,
        });
        assert_eq!(kind.default_action(), expected);
        assert_eq!(Kind::of(&expected), Some(kind));

        let draft = Payload::from_action(expected.clone()).unwrap();
        assert_eq!(draft.values(), ["note list"]);
        assert_eq!(draft.compose(["note list"]), Ok(expected.clone()));
        let edited = draft.compose(["note open daily-note"]).unwrap();
        assert!(action_edit_matches(&expected, &edited));
        assert_eq!(
            edited,
            MkAction::LauncherCommand(MkLauncherCommandPayload {
                query: "note open daily-note".into(),
                legacy_resolved_action: None,
            }),
        );
        assert!(draft.compose([]).is_err());
        assert!(draft.compose(["note list", "unexpected"]).is_err());
    }

    #[test]
    fn mkmacro_launcher_command_preserves_only_an_unedited_migrated_action() {
        let original = MkAction::LauncherCommand(MkLauncherCommandPayload {
            query: " old query ".into(),
            legacy_resolved_action: Some(Action {
                label: "Old".into(),
                desc: String::new(),
                action: "old.exe".into(),
                args: Some("--flag".into()),
            }),
        });
        let draft = Payload::from_action(original.clone()).unwrap();
        assert_eq!(draft.values(), [" old query "]);
        assert_eq!(draft.compose([" old query "]), Ok(original.clone()));
        assert_eq!(
            draft.compose(["old query"]),
            Ok(MkAction::LauncherCommand(MkLauncherCommandPayload {
                query: "old query".into(),
                legacy_resolved_action: None,
            })),
        );

        let mut edited_then_restored = Payload::from_action(original).unwrap();
        assert!(edited_then_restored.mark_launcher_query_edited());
        assert!(!edited_then_restored.mark_launcher_query_edited());
        assert_eq!(
            edited_then_restored.compose([" old query "]),
            Ok(MkAction::LauncherCommand(MkLauncherCommandPayload {
                query: " old query ".into(),
                legacy_resolved_action: None,
            })),
        );
    }

    #[test]
    fn mkmacro_wait_until_catalog_uses_stock_timing_defaults() {
        let kind = Kind::WaitUntil;
        assert_eq!(kind.name(), "Wait Until");
        assert_eq!(kind.category(), "Timing");
        assert_eq!(
            Kind::ALL.into_iter().filter(|kind| kind.category() == "Timing").collect::<Vec<_>>(),
            [Kind::Delay, kind],
        );
        for term in ["wait until", "timing", "wait for a condition", "condition"] {
            assert!(kind.matches_query(term));
        }
        let action = kind.default_action();
        assert_eq!(Kind::of(&action), Some(kind));
        assert_eq!(action, MkAction::WaitUntil {
            condition: MkCondition::All { conditions: vec![] },
            wait: MkWaitOptions { timeout_ms: 5_000, poll_interval_ms: 100 },
        });
        assert_eq!(Payload::from_action(action).unwrap().values(), ["5000", "100"]);
    }

    #[test]
    fn mkmacro_wait_until_composes_edited_condition_and_preserves_infinite_wait() {
        let original = Kind::WaitUntil.default_action();
        let draft = Payload::from_action(original.clone()).unwrap();
        let condition = MkCondition::Not {
            condition: Box::new(MkCondition::WindowExists { matcher: Default::default() }),
        };
        let edited = draft.compose_condition(condition.clone(), &["0", "1"]).unwrap();
        assert!(action_edit_matches(&original, &edited));
        assert!(!action_edit_matches(&MkAction::If(condition.clone()), &edited));
        let reopened = Payload::from_action(edited.clone()).unwrap();
        let Payload::WaitUntil { condition: saved, wait } = &reopened else {
            panic!("expected a Wait Until draft");
        };
        assert_eq!(saved, &condition);
        assert_eq!(wait.timeout_duration(), None);
        assert_eq!(reopened.values(), ["0", "1"]);
        assert_eq!(reopened.compose_condition(saved.clone(), &["0", "1"]), Ok(edited));
        assert_eq!(draft.values(), ["5000", "100"]);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_wait_until_rejects_invalid_waits_and_nested_ocr_polling() {
        use multi_launcher::mkmacro::{MkOcrSearchCondition, MkOcrSearchSpec, MkWindowMatcher};

        let draft = Payload::from_action(Kind::WaitUntil.default_action()).unwrap();
        let window = MkCondition::WindowExists { matcher: MkWindowMatcher {
            title: Some("Window".into()), ..Default::default()
        }};
        assert!(draft.compose_condition(window.clone(), &["10", "100"]).is_err());
        assert!(draft.compose_condition(window.clone(), &["1", "1"]).is_ok());
        assert!(draft.compose_condition(window.clone(), &["0", "1"]).is_ok());

        let ocr = MkCondition::Not { condition: Box::new(MkCondition::All {
            conditions: vec![window, MkCondition::Any { conditions: vec![
                MkCondition::OcrTextSearch { search: MkOcrSearchCondition {
                    search: MkOcrSearchSpec { text: "ready".into(), ..Default::default() },
                }, found: true },
            ] }],
        }) };
        assert!(draft.compose_condition(ocr.clone(), &["5000", "99"]).is_err());
        assert!(draft.compose_condition(ocr.clone(), &["0", "99"]).is_err());
        assert!(draft.compose_condition(ocr.clone(), &["5000", "100"]).is_ok());
        assert!(draft.compose_condition(ocr, &["0", "100"]).is_ok());
    }

    #[test]
    fn mkmacro_condition_composition_keeps_if_and_while_openers_distinct() {
        let condition = MkCondition::Any { conditions: vec![] };
        for (kind, expected) in [
            (Kind::If, MkAction::If(condition.clone())),
            (Kind::While, MkAction::WhileStart { condition: condition.clone() }),
        ] {
            let draft = Payload::from_action(kind.default_action()).unwrap();
            assert_eq!(draft.compose_condition(condition.clone(), &[]), Ok(expected));
            assert!(draft.compose_condition(condition.clone(), &["0", "100"]).is_err());
        }
    }

    #[test]
    fn mkmacro_wait_until_checks_both_ranges_and_requires_condition_editor() {
        let draft = Payload::from_action(Kind::WaitUntil.default_action()).unwrap();
        let condition = MkCondition::All { conditions: vec![] };
        assert!(draft.compose(["0", "1"]).is_err());
        assert!(draft.compose_condition(condition.clone(), &["0"]).is_err());
        for fields in [
            ["-1", "1"], ["86400001", "1"], ["", "1"],
            ["0", "0"], ["0", "86400001"], ["0", "1.5"],
        ] {
            assert!(draft.compose_condition(condition.clone(), &fields).is_err());
        }
        assert_eq!(
            draft.compose_condition(condition.clone(), &["86400000", "86400000"]),
            Ok(MkAction::WaitUntil {
                condition,
                wait: MkWaitOptions { timeout_ms: 86_400_000, poll_interval_ms: 86_400_000 },
            }),
        );
    }

    #[test]
    fn mkmacro_mouse_button_edges_round_trip_exact_variants_and_stock_choices() {
        use super::MkMouseButton::{Left, Middle, Right, X1, X2};
        assert_eq!(
            Kind::ALL.into_iter().filter(|kind| kind.category() == "Mouse").collect::<Vec<_>>(),
            [Kind::MouseMove, Kind::MouseDrag, Kind::MouseClick, Kind::ClickWithinRegion, Kind::MouseDown, Kind::MouseUp, Kind::MouseScroll]
        );
        for (kind, action) in [
            (Kind::MouseDown, MkAction::MouseDown as fn(super::MkMouseButton) -> MkAction),
            (Kind::MouseUp, MkAction::MouseUp),
        ] {
            assert_eq!(kind.default_action(), action(Left));
            let mut draft = Payload::from_action(kind.default_action()).unwrap();
            assert!(draft.values().is_empty());
            assert!(draft.compose(["unexpected"]).is_err());
            for button in [Left, Right, Middle, X1, X2] {
                *draft.mouse_button_mut().unwrap() = button.clone();
                let expected = action(button);
                assert_eq!(draft.compose([]).unwrap(), expected);
                let reopened = Payload::from_action(expected.clone()).unwrap();
                assert_eq!(Kind::of(&expected), Some(kind));
                assert_eq!(reopened.compose([]).unwrap(), expected);
            }
        }
    }

    #[test]
    fn mkmacro_mouse_drag_defaults_and_edits_endpoints_independently() {
        use super::{CLICK_COUNT, CLICK_X, CLICK_Y, DragEndpoint, ClickTarget,
            MkCoordinateTarget, MkMouseButton, MkMouseDragPayload, MkPoint};
        let point = MkCoordinateTarget::Screen { point: MkPoint::default() };
        let stock = MkAction::MouseDrag(MkMouseDragPayload {
            from: point.clone(), to: point, button: MkMouseButton::Left, duration_ms: 400,
        });
        assert_eq!(Kind::MouseDrag.default_action(), stock);
        assert_eq!(Kind::of(&stock), Some(Kind::MouseDrag));
        let mut editor = Payload::from_action(stock.clone()).unwrap();
        let mut fields = editor.values();
        let compose = |editor: &Payload, fields: &[String]| {
            editor.compose(fields.iter().map(String::as_str).collect::<Vec<_>>())
        };
        assert_eq!(compose(&editor, &fields), Ok(stock));
        let Payload::MouseDrag(draft) = &mut editor else { panic!("expected Drag"); };
        draft.select_target(DragEndpoint::Destination, ClickTarget::ActiveWindow);
        draft.button = MkMouseButton::Right;
        fields[CLICK_X] = "-12".into();
        fields[DragEndpoint::Destination.fields_start() + CLICK_Y] = "34".into();
        fields[CLICK_COUNT] = "750".into();
        assert_eq!(compose(&editor, &fields), Ok(MkAction::MouseDrag(MkMouseDragPayload {
            from: MkCoordinateTarget::Screen { point: MkPoint { x: -12, y: 0 } },
            to: MkCoordinateTarget::ActiveWindow { point: MkPoint { x: 0, y: 34 } },
            button: MkMouseButton::Right, duration_ms: 750,
        })));
        fields[DragEndpoint::Destination.fields_start() + CLICK_Y] = "invalid".into();
        assert!(compose(&editor, &fields).is_err());
    }

    #[test]
    fn mkmacro_mouse_drag_preserves_targets_and_refuses_legacy_current_position() {
        use super::{DragEndpoint, ClickTarget, MkCoordinateTarget, MkMouseButton,
            MkMouseDragPayload, MkPoint};
        let action = MkAction::MouseDrag(MkMouseDragPayload {
            from: MkCoordinateTarget::Variable { name: "opaque-start".into() },
            to: MkCoordinateTarget::Screen { point: MkPoint { x: 3, y: -5 } },
            button: MkMouseButton::X2, duration_ms: u64::MAX,
        });
        let editor = Payload::from_action(action.clone()).unwrap();
        let Payload::MouseDrag(draft) = &editor else { panic!("expected Drag"); };
        assert_eq!(draft.target(DragEndpoint::Start), ClickTarget::Variable);
        let fields = editor.values();
        assert_eq!(editor.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
        let invalid = Payload::from_action(MkAction::MouseDrag(MkMouseDragPayload {
            from: MkCoordinateTarget::CurrentPosition,
            to: MkCoordinateTarget::Screen { point: MkPoint::default() },
            button: MkMouseButton::Left, duration_ms: 400,
        })).unwrap();
        let fields = invalid.values();
        assert!(invalid.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
    }

    #[test]
    fn mkmacro_mouse_click_round_trips_ordinary_targets_and_all_mouse_buttons() {
        use super::{
            ClickTarget, MkCoordinateTarget as Target, MkMouseButton, MkMousePayload, MkPoint,
            MkWindowMatcher,
        };
        let default = MkAction::MouseClick(MkMousePayload {
            target: Target::Screen {
                point: MkPoint::default(),
            },
            button: MkMouseButton::Left,
            clicks: 1,
        });
        assert_eq!(Kind::MouseClick.default_action(), default);
        assert_eq!(Kind::of(&default), Some(Kind::MouseClick));
        let point = MkPoint {
            x: i32::MIN,
            y: i32::MAX,
        };
        let matcher = MkWindowMatcher {
            process: Some("example.exe".into()),
            title_regex: Some("^Title".into()),
            title: Some("retained compatibility field".into()),
            class: Some("ExampleClass".into()),
        };
        for (choice, target) in [
            (ClickTarget::CurrentPosition, Target::CurrentPosition),
            (ClickTarget::Screen, Target::Screen { point }),
            (ClickTarget::ActiveWindow, Target::ActiveWindow { point }),
            (
                ClickTarget::MatchedWindow,
                Target::WindowClient { matcher, point },
            ),
        ] {
            for button in [
                MkMouseButton::Left,
                MkMouseButton::Right,
                MkMouseButton::Middle,
                MkMouseButton::X1,
                MkMouseButton::X2,
            ] {
                let original = MkAction::MouseClick(MkMousePayload {
                    target: target.clone(),
                    button,
                    clicks: 1_000_000,
                });
                let editor = Payload::from_action(original.clone()).unwrap();
                assert!(
                    matches!(&editor, Payload::MouseClick { draft, .. } if draft.target() == choice)
                );
                let values = editor.values();
                assert_eq!(
                    editor
                        .compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                        .unwrap(),
                    original
                );
            }
        }
    }

    #[::core::prelude::v1::test]
    fn coordinate_title_edit_retires_an_empty_legacy_regex() {
        use super::{CoordinateDraft, CLICK_TITLE};
        use multi_launcher::mkmacro::{MkCoordinateTarget, MkWindowMatcher};
        let target = MkCoordinateTarget::WindowClient {
            matcher: MkWindowMatcher {
                title: Some("Original".into()),
                title_regex: Some(String::new()),
                ..Default::default()
            },
            point: Default::default(),
        };
        let draft = CoordinateDraft::new(&target);
        let mut values = draft.values("1".into());
        let compose = |values: &[String]| {
            draft.compose_target(&values.iter().map(String::as_str).collect::<Vec<_>>(), "fields").unwrap()
        };
        assert_eq!(compose(&values), target);
        values[CLICK_TITLE] = "Replacement".into();
        let MkCoordinateTarget::WindowClient { matcher, .. } = compose(&values) else {
            panic!("lost matched window")
        };
        assert_eq!(matcher.title.as_deref(), Some("Replacement"));
        assert_eq!(matcher.title_regex, None);
    }

    #[test]
    fn mkmacro_mouse_click_rejects_invalid_coordinates_count_and_matcher() {
        use super::{CLICK_CLASS, CLICK_COUNT, CLICK_REGEX, CLICK_TITLE, CLICK_X, ClickTarget};
        let mut editor = Payload::from_action(Kind::MouseClick.default_action()).unwrap();
        let mut values = editor.values();
        let compose = |editor: &Payload, values: &[String]| {
            editor.compose(values.iter().map(String::as_str).collect::<Vec<_>>())
        };
        for count in ["0", "1000001", "-2", "1.5"] {
            values[CLICK_COUNT] = count.into();
            assert!(compose(&editor, &values).is_err());
        }
        values[CLICK_COUNT] = "2".into();
        values[CLICK_X] = "2147483648".into();
        assert!(compose(&editor, &values).is_err());
        values[CLICK_X] = "-12".into();
        let Payload::MouseClick { draft, .. } = &mut editor else {
            panic!("click draft")
        };
        draft.select_target(ClickTarget::MatchedWindow);
        values[CLICK_TITLE] = "  ".into();
        assert!(compose(&editor, &values).is_err());
        values[CLICK_TITLE].clear();
        values[CLICK_REGEX] = "[".into();
        assert!(compose(&editor, &values).is_err());
        values[CLICK_REGEX].clear();
        values[CLICK_CLASS] = "Class".into();
        assert!(compose(&editor, &values).is_ok());
        assert!(editor.compose(["0", "0", "1"]).is_err());
    }

    #[test]
    fn mkmacro_mouse_click_advanced_targets_stay_exact_when_editing_button_and_count() {
        use super::{
            CLICK_COUNT, ClickTarget, MkCoordinateTarget as Target, MkMouseButton,
            MkMousePayload, MkPoint,
        };
        use multi_launcher::mkmacro::MkImageRef;
        for target in [
            Target::Variable {
                name: "destination".into(),
            },
            Target::Image {
                image: MkImageRef::from_filename("target.png"),
                offset: MkPoint { x: -5, y: 62 },
            },
            Target::Pixel {
                search_id: 123,
                offset: MkPoint { x: 7, y: -8 },
            },
        ] {
            let original = MkAction::MouseClick(MkMousePayload {
                target: target.clone(),
                button: MkMouseButton::Left,
                clicks: 1,
            });
            let mut editor = Payload::from_action(original).unwrap();
            let mut values = editor.values();
            let Payload::MouseClick { draft, .. } = &mut editor else {
                panic!("click draft")
            };
            assert_eq!(draft.target(), ClickTarget::of(&target));
            draft.button = MkMouseButton::X2;
            values[CLICK_COUNT] = "12".into();
            assert_eq!(
                editor
                    .compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                    .unwrap(),
                MkAction::MouseClick(MkMousePayload {
                    target,
                    button: MkMouseButton::X2,
                    clicks: 12
                }),
            );
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_coordinate_advanced_targets_can_be_selected_and_edited() {
        use super::{CLICK_PROCESS, CLICK_X, CLICK_Y, ClickTarget, CoordinateDraft,
            MkCoordinateTarget as Target, MkImageRef, MkPoint};

        let mut draft = CoordinateDraft::new(&Target::Screen { point: MkPoint::default() });
        let mut fields = draft.values("7".into());
        let compose = |draft: &CoordinateDraft, fields: &[String]| {
            draft.compose_target(&fields.iter().map(String::as_str).collect::<Vec<_>>(), "invalid fields")
        };
        for (kind, reference, expected) in [
            (ClickTarget::Variable, "destination", Target::Variable { name: "destination".into() }),
            (ClickTarget::Image, "target.png", Target::Image {
                image: MkImageRef::new("target.png").unwrap(), offset: MkPoint { x: -5, y: 62 },
            }),
            (ClickTarget::Pixel, "123", Target::Pixel { search_id: 123, offset: MkPoint { x: -5, y: 62 } }),
        ] {
            draft.select_target(kind, true);
            fields[CLICK_PROCESS] = reference.into();
            fields[CLICK_X] = "-5".into();
            fields[CLICK_Y] = "62".into();
            assert_eq!(compose(&draft, &fields), Ok(expected));
            fields[CLICK_PROCESS] = "".into();
            assert!(compose(&draft, &fields).is_err());
        }
        fields[CLICK_PROCESS] = "0".into();
        assert!(compose(&draft, &fields).is_err());
        fields[CLICK_PROCESS] = "123".into();
        fields[CLICK_X] = "not a coordinate".into();
        assert!(compose(&draft, &fields).is_err());
        assert!(!ClickTarget::Pixel.initial_fields().iter().any(|(index, _)| *index == super::CLICK_COUNT));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_drag_and_pixel_check_edit_advanced_references_independently() {
        use super::{CLICK_COUNT, CLICK_PROCESS, CLICK_X, CLICK_Y, DragEndpoint, MkCoordinateTarget as Target,
            MkMouseButton, MkMouseDragPayload, MkPoint, Payload};
        use multi_launcher::mkmacro::MkImageRef;

        let original = MkAction::MouseDrag(MkMouseDragPayload {
            from: Target::Image { image: MkImageRef::new("old.png").unwrap(), offset: MkPoint { x: -2, y: 3 } },
            to: Target::Pixel { search_id: 17, offset: MkPoint { x: 4, y: -5 } },
            button: MkMouseButton::Right, duration_ms: 400,
        });
        let draft = Payload::from_action(original).unwrap();
        let mut fields = draft.values();
        fields[CLICK_PROCESS] = "new.png".into();
        fields[CLICK_X] = "-12".into();
        let end = DragEndpoint::Destination.fields_start();
        fields[end + CLICK_PROCESS] = "42".into();
        fields[end + CLICK_Y] = "9".into();
        fields[CLICK_COUNT] = "800".into();
        assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(MkAction::MouseDrag(MkMouseDragPayload {
            from: Target::Image { image: MkImageRef::new("new.png").unwrap(), offset: MkPoint { x: -12, y: 3 } },
            to: Target::Pixel { search_id: 42, offset: MkPoint { x: 4, y: 9 } },
            button: MkMouseButton::Right, duration_ms: 800,
        })));

        let draft = Payload::from_action(MkAction::PixelCheck {
            target: Target::Variable { name: "first".into() }, color: "#123456".into(), tolerance: 8,
        }).unwrap();
        let mut fields = draft.values();
        fields[CLICK_PROCESS] = "second".into();
        assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(MkAction::PixelCheck {
            target: Target::Variable { name: "second".into() }, color: "#123456".into(), tolerance: 8,
        }));
    }

    #[test]
    fn mkmacro_mouse_move_defaults_and_preserves_stock_targets_and_duration() {
        use super::{
            CLICK_COUNT, CLICK_PROCESS, CLICK_TITLE, CLICK_X, CLICK_Y, Kind,
            MkCoordinateTarget as Target, MkMouseMovePayload, MkPoint, MoveMode, Payload,
        };
        use multi_launcher::mkmacro::MkWindowMatcher;

        let default = MkAction::MouseMove(MkMouseMovePayload {
            target: Target::Screen {
                point: MkPoint::default(),
            },
            duration_ms: 0,
        });
        assert_eq!(Kind::MouseMove.default_action(), default);
        assert_eq!(Kind::of(&default), Some(Kind::MouseMove));
        assert_eq!(Kind::MouseMove.name(), "Mouse Move");
        assert_eq!(Kind::MouseMove.category(), "Mouse");
        let instant = Payload::from_action(default.clone()).unwrap();
        assert_eq!(instant.values(), ["0", "0", "0", "", "", "", ""]);
        assert_eq!(
            instant
                .compose(
                    instant
                        .values()
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                )
                .unwrap(),
            default
        );

        let stock = MkAction::MouseMove(MkMouseMovePayload {
            target: Target::ActiveWindow {
                point: MkPoint { x: -25, y: 60 },
            },
            duration_ms: 300,
        });
        let mut smooth = Payload::from_action(stock.clone()).unwrap();
        let values = smooth.values();
        assert_eq!(values[CLICK_X], "-25");
        assert_eq!(values[CLICK_Y], "60");
        assert_eq!(values[CLICK_COUNT], "300");
        assert_eq!(
            smooth
                .compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                .unwrap(),
            stock
        );

        let Payload::MouseMove(draft) = &mut smooth else {
            panic!("Mouse Move should use its retained action editor")
        };
        draft.select_mode(MoveMode::Instant);
        let mut values = smooth.values();
        values[CLICK_COUNT] = "ignored".into();
        assert_eq!(
            smooth
                .compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                .unwrap(),
            MkAction::MouseMove(MkMouseMovePayload {
                target: Target::ActiveWindow {
                    point: MkPoint { x: -25, y: 60 },
                },
                duration_ms: 0,
            })
        );

        let Payload::MouseMove(draft) = &mut smooth else {
            panic!("Mouse Move should use its retained action editor")
        };
        draft.select_mode(MoveMode::Smooth);
        let mut values = smooth.values();
        values[CLICK_COUNT] = "86400000".into();
        assert!(
            smooth
                .compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                .is_ok()
        );
        for invalid in ["0", "86400001", "1.5", "nope"] {
            values[CLICK_COUNT] = invalid.into();
            assert!(
                smooth
                    .compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                    .is_err()
            );
        }

        let matched = MkAction::MouseMove(MkMouseMovePayload {
            target: Target::WindowClient {
                matcher: MkWindowMatcher {
                    process: Some("example.exe".into()),
                    title: Some("Editor".into()),
                    title_regex: None,
                    class: None,
                },
                point: MkPoint { x: -25, y: 60 },
            },
            duration_ms: 300,
        });
        let matched_draft = Payload::from_action(matched.clone()).unwrap();
        assert_eq!(matched_draft.values()[CLICK_PROCESS], "example.exe");
        assert_eq!(matched_draft.values()[CLICK_TITLE], "Editor");
        assert_eq!(
            matched_draft
                .compose(
                    matched_draft
                        .values()
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                )
                .unwrap(),
            matched
        );
    }

    #[test]
    fn mkmacro_mouse_move_current_position_requires_replacement_and_advanced_targets_stay_exact() {
        use super::{
            CLICK_COUNT, ClickTarget, MkCoordinateTarget as Target, MkMouseMovePayload, MkPoint,
            MoveMode, Payload,
        };
        use multi_launcher::mkmacro::MkImageRef;

        let legacy = MkAction::MouseMove(MkMouseMovePayload {
            target: Target::CurrentPosition,
            duration_ms: 0,
        });
        let mut legacy_draft = Payload::from_action(legacy).unwrap();
        let mut values = legacy_draft.values();
        assert!(
            legacy_draft
                .compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                .is_err()
        );
        let Payload::MouseMove(draft) = &mut legacy_draft else {
            panic!("Mouse Move should use its retained action editor")
        };
        assert_eq!(draft.target(), ClickTarget::CurrentPosition);
        draft.select_target(ClickTarget::Screen);
        draft.select_mode(MoveMode::Smooth);
        values[CLICK_COUNT] = "250".into();
        assert_eq!(
            legacy_draft
                .compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                .unwrap(),
            MkAction::MouseMove(MkMouseMovePayload {
                target: Target::Screen {
                    point: MkPoint::default(),
                },
                duration_ms: 250,
            })
        );

        for target in [
            Target::Variable {
                name: "destination".into(),
            },
            Target::Image {
                image: MkImageRef::from_filename("target.png"),
                offset: MkPoint { x: -5, y: 62 },
            },
            Target::Pixel {
                search_id: 123,
                offset: MkPoint { x: 7, y: -8 },
            },
        ] {
            let original = MkAction::MouseMove(MkMouseMovePayload {
                target: target.clone(),
                duration_ms: 300,
            });
            let mut editor = Payload::from_action(original).unwrap();
            let mut values = editor.values();
            let Payload::MouseMove(draft) = &mut editor else {
                panic!("Mouse Move should use its retained action editor")
            };
            assert_eq!(draft.target(), ClickTarget::of(&target));
            draft.select_mode(MoveMode::Instant);
            values[CLICK_COUNT] = "ignored".into();
            assert_eq!(
                editor
                    .compose(values.iter().map(String::as_str).collect::<Vec<_>>())
                    .unwrap(),
                MkAction::MouseMove(MkMouseMovePayload {
                    target,
                    duration_ms: 0,
                })
            );
        }
    }

    #[test]
    fn mkmacro_text_draft_keeps_exact_unicode_newlines_and_mode() {
        let default = Payload::from_action(Kind::Text.default_action()).unwrap();
        let text = "Málaga λ\r\nSecond line\nÉlan — paste draft \r\n";
        assert_eq!(
            default.compose_text(text).unwrap(),
            MkAction::Text(MkTextPayload {
                text: text.into(),
                mode: MkTextMode::Type
            })
        );
        let paste = Payload::Text(MkTextPayload {
            text: text.into(),
            mode: MkTextMode::Paste,
        });
        assert_eq!(
            paste.compose_text(text).unwrap(),
            MkAction::Text(MkTextPayload {
                text: text.into(),
                mode: MkTextMode::Paste
            })
        );
    }

    #[test]
    fn mkmacro_single_key_drafts_preserve_variants_and_exact_raw_identity() {
        for kind in [Kind::Press, Kind::Down, Kind::Up] {
            let default = kind.default_action();
            assert_eq!(
                Payload::from_action(default.clone())
                    .unwrap()
                    .compose(["", "", ""])
                    .unwrap(),
                default
            );
            let raw = raw_key("0xA3", "0X1D", true).unwrap();
            let action = match kind {
                Kind::Press => MkAction::KeyPress(raw),
                Kind::Down => MkAction::KeyDown(raw),
                Kind::Up => MkAction::KeyUp(raw),
                Kind::Delay
                | Kind::Hotkey
                | Kind::Text
                | Kind::Notify
                | Kind::PlaySound
                | Kind::Process
                | Kind::Return
                | Kind::CallMacro
                | Kind::LauncherCommand
                | Kind::OpenFolder
                | Kind::OpenUrl
                | Kind::MouseScroll
                | Kind::MouseClick
                | Kind::MouseDown
                | Kind::MouseUp
                    | Kind::ClickWithinRegion
                    | Kind::Repeat
                    | Kind::If
                | Kind::While
                | Kind::Break
                | Kind::Continue
                | Kind::DesktopCreate
                | Kind::DesktopLeft
                | Kind::DesktopRight
                | Kind::DesktopClose
                | Kind::DesktopGoTo
                | Kind::ImageFind | Kind::ImageClick | Kind::OcrFind | Kind::OcrClick | Kind::OcrRead
                | Kind::PixelFind | Kind::PixelCheck
                | Kind::CaptureScreenshot
                | Kind::WaitForVisualChange
                | Kind::WaitUntil
                | Kind::WindowActivate | Kind::WindowClose | Kind::WindowWait | Kind::WindowMoveResize | Kind::WindowMinimize | Kind::WindowMaximize | Kind::WindowRestore
                | Kind::SetVariable
                | Kind::UnsetVariable
                | Kind::PromptInput
                | Kind::ReadClipboardText
                    | Kind::WriteClipboardText
                | Kind::MouseMove
                    | Kind::MouseDrag => {
                    unreachable!()
                }
            };
            let editor = Payload::from_action(action.clone()).unwrap();
            assert_eq!(editor.compose(["", "0", "0"]).unwrap(), action);
        }
        assert!(raw_key("0", "", false).is_err());
        assert!(raw_key("10000", "1", false).is_err());
        assert!(
            matching_keys("NUMPAD")
                .iter()
                .any(|(_, key, _)| *key == MkKey::Numpad(0))
        );
    }

    #[test]
    fn mkmacro_hotkey_draft_preserves_stock_default_order_toggle_and_empty_chord() {
        let default = Kind::Hotkey.default_action();
        assert_eq!(Kind::of(&default), Some(Kind::Hotkey));
        assert_eq!(Kind::ALL[4], Kind::Hotkey);
        assert_eq!(
            default,
            MkAction::Hotkey(vec![MkKey::Control, MkKey::Character("C".into())])
        );
        assert_eq!(
            Payload::from_action(default.clone())
                .unwrap()
                .compose(["", "", ""])
                .unwrap(),
            default
        );
        let Payload::Hotkey { keys, .. } = Payload::from_action(default).unwrap() else {
            panic!("Hotkey should open in the retained Hotkey editor")
        };
        assert_eq!(keys, vec![MkKey::Control, MkKey::Character("C".into())]);

        let mut keys = keys;
        toggle_hotkey_key(&mut keys, MkKey::Character("V".into()));
        assert_eq!(
            keys,
            vec![
                MkKey::Control,
                MkKey::Character("C".into()),
                MkKey::Character("V".into()),
            ]
        );
        toggle_hotkey_key(&mut keys, MkKey::Character("C".into()));
        assert_eq!(keys, vec![MkKey::Control, MkKey::Character("V".into())]);
        toggle_hotkey_key(&mut keys, MkKey::Control);
        assert_eq!(keys, vec![MkKey::Character("V".into())]);
        let raw = raw_key("A3", "1D", true).unwrap();
        append_hotkey_key(&mut keys, raw.clone());
        append_hotkey_key(&mut keys, raw.clone());
        assert_eq!(
            keys,
            vec![MkKey::Character("V".into()), raw]
        );

        let empty = Payload::Hotkey {
            keys: Vec::new(),
            picker: true,
            extended: false,
        };
        assert_eq!(
            empty.compose(["", "", ""]).unwrap(),
            MkAction::Hotkey(Vec::new())
        );
    }

    #[test]
    fn mkmacro_mouse_scroll_draft_roundtrips_direction_notches_and_raw_delta() {
        use multi_launcher::mkmacro::{
            MkMouseScrollAxis::{Horizontal, Vertical},
            editor_mutation::{MouseScrollDirection as Direction, apply_mouse_scroll_direction},
        };

        let default = Kind::MouseScroll.default_action();
        assert_eq!(
            default,
            MkAction::MouseScroll {
                axis: Vertical,
                i32_delta: -120,
            }
        );
        let default_draft = Payload::from_action(default.clone()).unwrap();
        assert_eq!(default_draft.values(), ["1", "", ""]);
        assert_eq!(default_draft.compose(["1", "", ""]).unwrap(), default);

        let mut axis = Vertical;
        let mut delta = -360;
        apply_mouse_scroll_direction(&mut axis, &mut delta, Direction::HorizontalLeft);
        let horizontal = MkAction::MouseScroll {
            axis,
            i32_delta: delta,
        };
        assert_eq!(
            horizontal,
            MkAction::MouseScroll {
                axis: Horizontal,
                i32_delta: -360
            }
        );
        assert_eq!(
            Payload::from_action(horizontal.clone())
                .unwrap()
                .compose(["3", "", ""])
                .unwrap(),
            horizontal
        );

        let raw = MkAction::MouseScroll {
            axis: Horizontal,
            i32_delta: -137,
        };
        let raw_draft = Payload::from_action(raw.clone()).unwrap();
        assert_eq!(raw_draft.values(), ["", "", ""]);
        assert_eq!(raw_draft.compose(["", "", ""]).unwrap(), raw);
        assert_eq!(
            raw_draft.compose(["2", "", ""]).unwrap(),
            raw,
            "an untouched legacy raw value must stay exact"
        );
        assert!(default_draft.compose(["0", "", ""]).is_err());
        assert!(default_draft.compose(["17895698", "", ""]).is_err());
    }

    #[test]
    fn mkmacro_step_settings_apply_exact_annotations_and_preserve_custom_retry() {
        let mut delay = MkDelayPayload::default();
        delay.fixed_ms = 750;
        let custom_retry = MkErrorPolicy::Retry(MkRetry {
            attempts: 9,
            delay_ms: 675,
        });
        let mut step = MkStep {
            id: 74,
            enabled: false,
            breakpoint: true,
            repeat: 6,
            delay_after_ms: 850,
            on_error: custom_retry.clone(),
            metadata: MkStepMetadata {
                label: "Old label".into(),
                comment: "Old comment".into(),
                accent: MkStepAccent::Blue,
                bookmarked: false,
            },
            action: MkAction::Delay(delay.clone()),
        };
        let mut settings = StepSettings::from_step(&step);
        settings.metadata = MkStepMetadata {
            label: "Wait for fixture".into(),
            comment: "First line\nSecond line".into(),
            accent: MkStepAccent::Blue,
            bookmarked: true,
        };
        settings.select_error_policy(ErrorChoice::Retry);
        settings.apply(&mut step);

        assert_eq!(step.metadata.label, "Wait for fixture");
        assert_eq!(step.metadata.comment, "First line\nSecond line");
        assert_eq!(step.metadata.accent, MkStepAccent::Blue);
        assert!(step.metadata.bookmarked);
        assert_eq!(step.on_error, custom_retry);
        assert_eq!(
            (
                step.id,
                step.enabled,
                step.breakpoint,
                step.repeat,
                step.delay_after_ms
            ),
            (74, false, true, 6, 850)
        );
        assert_eq!(step.action, MkAction::Delay(delay));

        settings.select_error_policy(ErrorChoice::Continue);
        settings.select_error_policy(ErrorChoice::Retry);
        assert_eq!(
            settings.on_error,
            MkErrorPolicy::Retry(MkRetry {
                attempts: 3,
                delay_ms: 100,
            })
        );
        let mut new_settings = StepSettings::default();
        new_settings.select_error_policy(ErrorChoice::Retry);
        assert_eq!(new_settings.on_error, settings.on_error);
    }

    fn compose_variable_fields(
        payload: &Payload,
        fields: &[String],
    ) -> Result<MkAction, &'static str> {
        payload.compose(fields.iter().map(String::as_str).collect::<Vec<_>>())
    }

    #[test]
    fn mkmacro_variable_action_catalog_defaults_and_typed_payloads_roundtrip() {
        let set = Kind::SetVariable;
        let unset = Kind::UnsetVariable;
        assert_eq!(set.index(), 19);
        assert_eq!(unset.index(), 20);
        assert_eq!(set.name(), "Set Variable");
        assert_eq!(unset.name(), "Unset Variable");
        assert_eq!(set.category(), "Variables");
        assert_eq!(unset.category(), "Variables");
        assert_eq!(
            Kind::ALL
                .into_iter()
                .filter(|kind| kind.category() == "Variables")
                .collect::<Vec<_>>(),
            [set, unset, Kind::PromptInput, Kind::ReadClipboardText, Kind::WriteClipboardText],
        );
        assert!(set.matches_query("set variable"));
        assert!(unset.matches_query("unset variable"));
        assert!(set.matches_query("variables"));
        assert!(unset.matches_query("variables"));
        assert!(set.matches_query("store a value"));
        assert!(unset.matches_query("remove a value"));
        assert!(!set.matches_query("remove a value"));
        assert!(!unset.matches_query("store a value"));

        let default_set = MkAction::SetVariable {
            name: "value".into(),
            value: MkValue::Null,
        };
        let default_unset = MkAction::UnsetVariable {
            name: "value".into(),
        };
        assert_eq!(set.default_action(), default_set);
        assert_eq!(unset.default_action(), default_unset);

        for (value, value_kind, expected_fields) in [
            (
                MkValue::String("raw ${name}".into()),
                VariableValueKind::String,
                ["value", "raw ${name}", "", ""],
            ),
            (
                MkValue::Number(-12.5),
                VariableValueKind::Number,
                ["value", "-12.5", "", ""],
            ),
            (
                MkValue::Boolean(true),
                VariableValueKind::Boolean,
                ["value", "", "", ""],
            ),
            (
                MkValue::Point(MkPoint { x: -30, y: 82 }),
                VariableValueKind::Point,
                ["value", "", "-30", "82"],
            ),
            (
                MkValue::Null,
                VariableValueKind::Null,
                ["value", "", "", ""],
            ),
        ] {
            let original = MkAction::SetVariable {
                name: "value".into(),
                value,
            };
            assert_eq!(Kind::of(&original), Some(set));
            let draft = Payload::from_action(original.clone()).unwrap();
            assert_eq!(draft.variable_value_kind(), Some(value_kind));
            let fields = draft.values();
            assert_eq!(fields.len(), VARIABLE_FIELD_COUNT);
            assert_eq!(fields, expected_fields);
            assert_eq!(compose_variable_fields(&draft, &fields), Ok(original));
        }

        let unset_draft = Payload::from_action(default_unset.clone()).unwrap();
        assert_eq!(Kind::of(&default_unset), Some(unset));
        assert_eq!(unset_draft.values(), ["value"]);
        assert_eq!(unset_draft.compose(["value"]), Ok(default_unset));
    }

    #[test]
    fn mkmacro_set_variable_type_changes_reset_values_and_boolean_is_checked() {
        let mut draft = Payload::from_action(Kind::SetVariable.default_action()).unwrap();
        assert_eq!(draft.variable_value_kind(), Some(VariableValueKind::Null));

        assert!(draft.select_variable_value_kind(VariableValueKind::String));
        assert_eq!(draft.values(), ["value", "", "", ""]);
        assert!(draft.select_variable_value_kind(VariableValueKind::Number));
        assert_eq!(draft.values(), ["value", "0", "", ""]);
        assert!(!draft.select_variable_value_kind(VariableValueKind::Number));
        assert!(draft.select_variable_value_kind(VariableValueKind::Boolean));
        assert!(draft.select_variable_boolean_value(false, true));
        assert!(!draft.select_variable_boolean_value(false, false));
        let fields = draft.values();
        assert_eq!(
            compose_variable_fields(&draft, &fields),
            Ok(MkAction::SetVariable {
                name: "value".into(),
                value: MkValue::Boolean(true),
            }),
        );

        assert!(draft.select_variable_value_kind(VariableValueKind::Point));
        assert_eq!(draft.values(), ["value", "", "0", "0"]);
        assert!(draft.select_variable_value_kind(VariableValueKind::Null));
        assert_eq!(draft.values(), ["value", "", "", ""]);
    }

    #[test]
    fn mkmacro_variable_action_uses_canonical_name_validation_and_rejects_invalid_values() {
        let unset = Payload::from_action(Kind::UnsetVariable.default_action()).unwrap();
        for invalid in ["", "macro.name", "contains.dot"] {
            assert!(
                unset.compose([invalid]).is_err(),
                "invalid variable name must not apply: {invalid:?}",
            );
        }
        assert_eq!(
            unset.compose(["valid_name2"]),
            Ok(MkAction::UnsetVariable {
                name: "valid_name2".into(),
            }),
        );
        assert!(unset.compose(["value", "unexpected"]).is_err());

        let set = Payload::from_action(Kind::SetVariable.default_action()).unwrap();
        assert!(set.compose([""]).is_err());
        assert!(set.compose(["value", "", ""]).is_err());
        for invalid in ["macro.name", "contains.dot"] {
            assert!(set.compose([invalid, "", "", ""]).is_err());
        }

        let mut number = Payload::from_action(Kind::SetVariable.default_action()).unwrap();
        assert!(number.select_variable_value_kind(VariableValueKind::Number));
        for invalid in ["", "NaN", "inf", "1e999"] {
            assert!(number.compose(["count", invalid, "", ""]).is_err());
        }
        assert_eq!(
            number.compose(["count", "1.25e2", "", ""]),
            Ok(MkAction::SetVariable {
                name: "count".into(),
                value: MkValue::Number(125.),
            }),
        );

        let mut point = Payload::from_action(Kind::SetVariable.default_action()).unwrap();
        assert!(point.select_variable_value_kind(VariableValueKind::Point));
        for (x, y) in [("2147483648", "0"), ("0", "invalid")] {
            assert!(point.compose(["position", "", x, y]).is_err());
        }
        assert_eq!(
            point.compose(["position", "", "-15", "24"]),
            Ok(MkAction::SetVariable {
                name: "position".into(),
                value: MkValue::Point(MkPoint { x: -15, y: 24 }),
            }),
        );
    }

    #[test]
    fn mkmacro_variable_action_payload_helper_composition_keeps_kind_and_baseline() {
        let original = MkAction::SetVariable {
            name: "source".into(),
            value: MkValue::String("before".into()),
        };
        let draft = Payload::from_action(original.clone()).unwrap();
        let mut fields = draft.values();
        fields[VARIABLE_NAME_FIELD] = "target".into();
        fields[VARIABLE_VALUE_FIELD] = "after".into();
        let replacement = compose_variable_fields(&draft, &fields).unwrap();
        assert!(action_edit_matches(&original, &replacement));
        assert!(!action_edit_matches(
            &MkAction::UnsetVariable {
                name: "source".into(),
            },
            &replacement,
        ));
        assert_eq!(
            replacement,
            MkAction::SetVariable {
                name: "target".into(),
                value: MkValue::String("after".into()),
            },
        );
        drop(draft);

        let reopened = Payload::from_action(original.clone()).unwrap();
        let fields = reopened.values();
        assert_eq!(compose_variable_fields(&reopened, &fields), Ok(original));

        let point = Payload::from_action(MkAction::SetVariable {
            name: "position".into(),
            value: MkValue::Point(MkPoint { x: 1, y: 2 }),
        })
        .unwrap();
        let mut fields = point.values();
        fields[VARIABLE_POINT_X_FIELD] = "-100".into();
        fields[VARIABLE_POINT_Y_FIELD] = "200".into();
        assert_eq!(
            compose_variable_fields(&point, &fields),
            Ok(MkAction::SetVariable {
                name: "position".into(),
                value: MkValue::Point(MkPoint { x: -100, y: 200 }),
            }),
        );
    }
}

#[cfg(test)]
mod window_move_state_tests {
    use super::{Kind, Payload};
    use super::super::action_edit_matches;
    use multi_launcher::mkmacro::{MkAction, MkWindowMatcher, MkWindowMoveResizePayload, MkWindowState};

    #[::core::prelude::v1::test]
    fn stock_window_move_state_defaults_and_state_selection() {
        let matcher = MkWindowMatcher { title: Some("Window".into()), ..Default::default() };
        let movement = MkAction::WindowMoveResize(MkWindowMoveResizePayload {
            matcher: matcher.clone(), x: Some(0), y: Some(0), width: None, height: None,
        });
        assert_eq!(Kind::WindowMoveResize.default_action(), movement);
        assert_eq!(Kind::of(&movement), Some(Kind::WindowMoveResize));
        let draft = Payload::from_action(movement.clone()).unwrap();
        assert_eq!(draft.window_picker_shape(), Some((Kind::WindowMoveResize, 8)));
        assert_eq!(draft.compose(draft.values().iter().map(String::as_str).collect::<Vec<_>>()), Ok(movement));
        for (kind, state) in [
            (Kind::WindowMinimize, MkWindowState::Minimize),
            (Kind::WindowMaximize, MkWindowState::Maximize),
            (Kind::WindowRestore, MkWindowState::Restore),
        ] {
            let action = MkAction::WindowState { matcher: matcher.clone(), state };
            assert!(Kind::ALL.contains(&kind));
            assert_eq!(kind.category(), "Windows");
            assert_eq!(kind.default_action(), action);
            assert_eq!(Kind::of(&action), Some(kind));
            let mut draft = Payload::from_action(action.clone()).unwrap();
            assert_eq!(draft.window_picker_shape(), Some((kind, 4)));
            let fields = draft.values();
            assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action.clone()));
            let next = if state == MkWindowState::Restore { MkWindowState::Minimize } else { MkWindowState::Restore };
            assert!(draft.select_window_state(next));
            assert!(!draft.select_window_state(next));
            let edited = draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
            assert_eq!(edited, MkAction::WindowState { matcher: matcher.clone(), state: next });
            assert!(action_edit_matches(&action, &edited));
            assert!(!action_edit_matches(&Kind::WindowClose.default_action(), &edited));
        }
    }

    #[::core::prelude::v1::test]
    fn window_move_resize_roundtrips_optional_pairs_and_preserves_untouched_matcher() {
        let matcher = MkWindowMatcher {
            process: Some(String::new()), title: Some("Example".into()),
            title_regex: Some("^Example$".into()), class: None,
        };
        for moving in [false, true] {
            for resizing in [false, true] {
                if !moving && !resizing { continue; }
                let original = MkAction::WindowMoveResize(MkWindowMoveResizePayload {
                    matcher: matcher.clone(), x: moving.then_some(-120), y: moving.then_some(42),
                    width: resizing.then_some(1920), height: resizing.then_some(1080),
                });
                let draft = Payload::from_action(original.clone()).unwrap();
                let mut fields = draft.values();
                assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(original));
                fields[3] = "Class".into();
                let edited = draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
                assert!(matches!(edited, MkAction::WindowMoveResize(ref p)
                    if p.matcher == (MkWindowMatcher { class: Some("Class".into()), ..matcher.clone() })
                    && p.x == moving.then_some(-120) && p.y == moving.then_some(42)
                    && p.width == resizing.then_some(1920) && p.height == resizing.then_some(1080)));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn window_move_resize_validates_pairs_bounds_and_redacts_matcher_errors() {
        let draft = Payload::from_action(Kind::WindowMoveResize.default_action()).unwrap();
        assert!(draft.compose(["", "Window", "", "", "", "", "", ""]).is_err());
        assert!(draft.compose(["", "Window", "", "", "0", "", "", ""]).is_err());
        assert!(draft.compose(["", "Window", "", "", "", "", "1", ""]).is_err());
        assert!(draft.compose(["", "Window", "", "", "", "", "0", "1"]).is_err());
        assert!(draft.compose(["", "Window", "", "", "2147483648", "0", "", ""]).is_err());
        assert!(draft.compose(["", "Window", "", "", "", "", "4294967296", "1"]).is_err());
        assert!(draft.compose(["", "Window", "", "", "-2147483648", "2147483647", "4294967295", "1"]).is_ok());
        let error = draft.compose(["", "", "private[", "", "0", "0", "", ""]).unwrap_err();
        assert!(!error.contains("private"));
        assert!(draft.compose(["", " ", "", "", "0", "0", "", ""]).is_err());
        assert!(draft.compose(["", "Window"]).is_err());
        let state = Payload::from_action(Kind::WindowRestore.default_action()).unwrap();
        assert!(state.compose(["", "", "private[", ""]).is_err());
        assert!(state.compose(["", "Window", "", ""]).is_ok());
    }
}
