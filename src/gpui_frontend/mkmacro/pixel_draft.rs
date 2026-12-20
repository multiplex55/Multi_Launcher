use super::{compose_visual_region, visual_values, ClickTarget, CoordinateDraft, Kind};
use multi_launcher::mkmacro::{
    screen::{format_rgb, parse_rgb}, validate_wait_options, variables::validate_variable_name,
    MkAction, MkCoordinateTarget, MkImageNotFoundPolicy, MkPixelSearchPayload, MkWaitOptions,
};

pub(crate) fn unused_search_id(steps: &[multi_launcher::mkmacro::MkStep], except: Option<u64>) -> Option<u64> {
    let used: std::collections::HashSet<_> = steps.iter().filter(|step| Some(step.id) != except)
        .filter_map(|step| match &step.action {
            MkAction::FindPixel(p) => Some(p.search_id),
            _ => None,
        }).collect();
    (1..=u64::try_from(used.len()).ok()?.checked_add(1)?).find(|id| !used.contains(id))
}

pub(super) fn default_action(kind: Kind) -> MkAction {
    match kind {
        Kind::PixelFind => MkAction::FindPixel(MkPixelSearchPayload {
            search_id: 1, color: "#000000".into(), tolerance: 0, region: Default::default(),
            wait: Default::default(), not_found_policy: MkImageNotFoundPolicy::Continue,
            outputs: Default::default(),
        }),
        Kind::PixelCheck => MkAction::PixelCheck {
            target: MkCoordinateTarget::Screen { point: Default::default() },
            color: "#000000".into(), tolerance: 0,
        },
        _ => unreachable!("Pixel kind required"),
    }
}

fn color(value: &str) -> Result<String, &'static str> {
    parse_rgb(value).map(format_rgb).map_err(|_| "Enter a color as #RRGGBB.")
}

pub(super) fn find_values(p: &MkPixelSearchPayload) -> Vec<String> {
    let mut values = visual_values(&p.region, None, None);
    values.extend([
        p.color.clone(), p.tolerance.to_string(), p.search_id.to_string(),
        p.wait.timeout_ms.to_string(), p.wait.poll_interval_ms.to_string(),
        match p.not_found_policy { MkImageNotFoundPolicy::Continue => "Continue", MkImageNotFoundPolicy::Fail => "Fail" }.into(),
        p.outputs.found.clone().unwrap_or_default(), p.outputs.point.clone().unwrap_or_default(),
        p.outputs.x.clone().unwrap_or_default(), p.outputs.y.clone().unwrap_or_default(),
    ]);
    values
}

pub(super) fn compose_find(original: &MkPixelSearchPayload, fields: &[&str]) -> Result<MkAction, &'static str> {
    if fields.len() != 20 { return Err("Find Pixel fields changed."); }
    let mut p = original.clone();
    p.region = compose_visual_region(&original.region, fields)?;
    p.color = if fields[10] == original.color { original.color.clone() } else { color(fields[10])? };
    parse_rgb(&p.color).map_err(|_| "Enter a color as #RRGGBB.")?;
    p.tolerance = fields[11].trim().parse().map_err(|_| "Tolerance must be from 0 to 255.")?;
    p.search_id = fields[12].trim().parse().map_err(|_| "Enter a non-zero search ID.")?;
    if p.search_id == 0 { return Err("Enter a non-zero search ID."); }
    p.wait = MkWaitOptions {
        timeout_ms: fields[13].trim().parse().map_err(|_| "Enter a timeout in milliseconds.")?,
        poll_interval_ms: fields[14].trim().parse().map_err(|_| "Enter a polling interval in milliseconds.")?,
    };
    if p.wait.poll_interval_ms > 86_400_000 && p.wait.poll_interval_ms != original.wait.poll_interval_ms {
        return Err("Polling must be at most 86400000 ms.");
    }
    validate_wait_options(&p.wait)?;
    p.not_found_policy = match fields[15] {
        "Continue" => MkImageNotFoundPolicy::Continue, "Fail" => MkImageNotFoundPolicy::Fail,
        _ => return Err("Choose Continue or Fail."),
    };
    for (output, value) in [&mut p.outputs.found, &mut p.outputs.point, &mut p.outputs.x, &mut p.outputs.y]
        .into_iter().zip(&fields[16..20])
    {
        if !value.trim().is_empty() && validate_variable_name(value.trim()).is_err() {
            return Err("Enter valid output variable names.");
        }
        if *value != output.as_deref().unwrap_or_default() {
            *output = (!value.trim().is_empty()).then(|| value.trim().to_owned());
        }
    }
    Ok(MkAction::FindPixel(p))
}

pub(crate) struct PixelCheckDraft {
    coordinate: CoordinateDraft,
    color: String,
    tolerance: u8,
}

impl PixelCheckDraft {
    pub(crate) fn new(target: MkCoordinateTarget, color: String, tolerance: u8) -> Self {
        Self { coordinate: CoordinateDraft::new(&target), color, tolerance }
    }
    pub(crate) fn target(&self) -> ClickTarget { self.coordinate.target() }
    pub(crate) fn select_target(&mut self, target: ClickTarget) { self.coordinate.select_target(target, false); }
    pub(crate) fn retained_target_label(&self) -> Option<&'static str> { self.coordinate.retained_target_label() }
    pub(crate) fn values(&self) -> Vec<String> {
        let mut fields = self.coordinate.values(String::new());
        fields.extend([self.color.clone(), self.tolerance.to_string()]);
        fields
    }
    pub(crate) fn compose(&self, fields: &[&str]) -> Result<MkAction, &'static str> {
        if fields.len() != 9 { return Err("Check Pixel fields changed."); }
        let target = self.coordinate.compose_target(&fields[..7], "Check Pixel fields changed.")?;
        let color = if fields[7] == self.color { self.color.clone() } else { color(fields[7])? };
        parse_rgb(&color).map_err(|_| "Enter a color as #RRGGBB.")?;
        let tolerance = fields[8].trim().parse().map_err(|_| "Tolerance must be from 0 to 255.")?;
        Ok(MkAction::PixelCheck { target, color, tolerance })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Payload;
    use multi_launcher::mkmacro::{MkPoint, SearchRegion};

    #[::core::prelude::v1::test]
    fn pixel_catalog_roundtrip_and_validation() {
        for kind in [Kind::PixelFind, Kind::PixelCheck] {
            let action = default_action(kind);
            assert_eq!(Kind::of(&action), Some(kind));
            assert!(Kind::ALL.contains(&kind));
            let draft = Payload::from_action(action.clone()).unwrap();
            let fields = draft.values();
            assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
        }
        let draft = Payload::from_action(default_action(Kind::PixelFind)).unwrap();
        let mut fields = draft.values();
        fields[16] = "found".into();
        fields[17] = "point".into();
        fields[18] = "x".into();
        fields[19] = "y".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_ok());
        fields[11] = "256".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[11] = "0".into();
        fields[14] = "0".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
    }

    #[::core::prelude::v1::test]
    fn legacy_targets_and_regions_survive_unchanged_apply() {
        let action = MkAction::PixelCheck {
            target: MkCoordinateTarget::Pixel { search_id: 42, offset: MkPoint { x: -4, y: 3 } },
            color: "#aBcD12".into(), tolerance: 255,
        };
        let draft = Payload::from_action(action.clone()).unwrap();
        assert_eq!(draft.compose(draft.values().iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
        let mut action = default_action(Kind::PixelFind);
        if let MkAction::FindPixel(p) = &mut action { p.region = SearchRegion::Monitor { index: 3 }; }
        let draft = Payload::from_action(action.clone()).unwrap();
        assert_eq!(draft.compose(draft.values().iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
    }

    #[::core::prelude::v1::test]
    fn output_aliases_and_legacy_policy_are_preserved() {
        let mut action = default_action(Kind::PixelFind);
        let MkAction::FindPixel(p) = &mut action else { unreachable!() };
        p.search_id = u64::MAX;
        p.not_found_policy = MkImageNotFoundPolicy::Fail;
        p.outputs.found = Some("shared".into());
        p.outputs.x = Some("shared".into());
        let draft = Payload::from_action(action.clone()).unwrap();
        let mut fields = draft.values();
        assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
        fields[19] = "bad name".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[19].clear();
        fields[4] = "Rectangle".into();
        fields[2] = "0".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
    }

    #[::core::prelude::v1::test]
    fn edited_poll_is_bounded_and_untouched_legacy_poll_is_preserved() {
        let MkAction::FindPixel(mut payload) = default_action(Kind::PixelFind) else { unreachable!() };
        payload.wait.timeout_ms = 0;
        payload.wait.poll_interval_ms = 90_000_000;
        let action = MkAction::FindPixel(payload);
        let draft = Payload::from_action(action.clone()).unwrap();
        let mut fields = draft.values();
        assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(action));
        fields[14] = "86400001".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
        fields[14] = "86400000".into();
        assert!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).is_ok());
    }
}
