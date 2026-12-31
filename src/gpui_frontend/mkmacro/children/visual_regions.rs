use super::*;

/// The stock editor keeps each region kind's unfinished values while switching
/// modes. Only the currently selected kind is composed into the action.
pub(super) struct Drafts {
    rectangle: [String; 4],
    monitor: String,
    window: [String; 4],
    client: [String; 4],
    title_edits: [Option<usize>; 2],
}

impl Drafts {
    pub(super) fn new(values: &[String]) -> Option<Self> {
        let mut drafts = Self {
            rectangle: ["0".into(), "0".into(), "640".into(), "480".into()],
            monitor: "0".into(),
            window: Default::default(),
            client: Default::default(),
            title_edits: [None; 2],
        };
        drafts.remember(
            values
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice(),
        )?;
        Some(drafts)
    }

    fn remember(&mut self, values: &[&str]) -> Option<()> {
        let values = values.get(..10)?;
        let copy = |start: usize| std::array::from_fn(|i| values[start + i].to_owned());
        match values[4] {
            "Rectangle" => self.rectangle = copy(0),
            "Monitor" => self.monitor = values[5].to_owned(),
            "Window" => self.window = copy(6),
            "Client Area" => self.client = copy(6),
            "Desktop" => {}
            _ => return None,
        }
        Some(())
    }

    pub(super) fn switch(
        &mut self,
        values: &[&str],
        mode: &str,
        edited: Option<usize>,
    ) -> Option<([String; 10], Option<usize>)> {
        if !matches!(
            mode,
            "Desktop" | "Monitor" | "Rectangle" | "Window" | "Client Area"
        ) || values.get(4) == Some(&mode)
        {
            return None;
        }
        self.remember(values)?;
        match values[4] {
            "Window" => self.title_edits[0] = edited,
            "Client Area" => self.title_edits[1] = edited,
            _ => {}
        }
        let mut next: [String; 10] = std::array::from_fn(|i| values[i].to_owned());
        next[4] = mode.to_owned();
        match mode {
            "Rectangle" => next[..4].clone_from_slice(&self.rectangle),
            "Monitor" => next[5] = self.monitor.clone(),
            "Window" => next[6..10].clone_from_slice(&self.window),
            "Client Area" => next[6..10].clone_from_slice(&self.client),
            _ => {}
        }
        let edited = match mode {
            "Window" => self.title_edits[0],
            "Client Area" => self.title_edits[1],
            _ => None,
        };
        Some((next, edited))
    }
}

pub(super) fn switch_fields(
    drafts: &mut Drafts,
    fields: &[Entity<InputState>],
    mode: &str,
    edited: Option<usize>,
    window: &mut Window,
    cx: &mut Context<Pane>,
) -> Option<Option<usize>> {
    let values: Vec<_> = fields
        .iter()
        .take(10)
        .map(|field| field.read(cx).value().to_string())
        .collect();
    if fields
        .iter()
        .take(10)
        .any(|field| field.read(cx).has_active_composition())
    {
        return None;
    }
    let Some((next, edited)) = drafts.switch(
        &values.iter().map(String::as_str).collect::<Vec<_>>(),
        mode,
        edited,
    ) else {
        return None;
    };
    for (index, value) in next.into_iter().enumerate() {
        if values[index] != value {
            fields[index].update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }
    Some(edited)
}

pub(super) fn finish_condition_title(
    condition: &mut multi_launcher::mkmacro::MkCondition,
    values: &[&str],
    edited: usize,
) {
    use multi_launcher::mkmacro::{MkCondition, SearchRegion};
    if values.len() < 10
        || !matches!(values[4], "Window" | "Client Area")
        || !matches!(edited, 7 | 8)
    {
        return;
    }
    let region = match condition {
        MkCondition::ImageSearch { search, .. } => &mut search.region,
        MkCondition::OcrTextSearch { search, .. } => &mut search.search.region,
        _ => return,
    };
    if let SearchRegion::Window { matcher } | SearchRegion::ClientArea { matcher } = region {
        let optional = |index: usize| (!values[index].is_empty()).then(|| values[index].to_owned());
        matcher.title = optional(7);
        matcher.title_regex = optional(8);
        if !values[edited].is_empty() {
            if edited == 7 {
                matcher.title_regex = None;
            } else {
                matcher.title = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Drafts;

    #[test]
    fn regions_retain_independent_matchers_and_invalid_rectangle_drafts() {
        let mut values: Vec<String> =
            ["0", "0", "640", "480", "Window", "0", "", "outer90", "", ""]
                .into_iter()
                .map(str::to_owned)
                .collect();
        let mut drafts = Drafts::new(&values).unwrap();
        let switch = |drafts: &mut Drafts, values: &mut Vec<String>, mode| {
            let (next, _) = drafts
                .switch(
                    &values.iter().map(String::as_str).collect::<Vec<_>>(),
                    mode,
                    None,
                )
                .unwrap();
            values.clone_from_slice(&next);
        };
        switch(&mut drafts, &mut values, "Client Area");
        assert_eq!(values[7], "");
        values[7] = "inner90".into();
        switch(&mut drafts, &mut values, "Window");
        assert_eq!(values[7], "outer90");
        switch(&mut drafts, &mut values, "Rectangle");
        assert_eq!((&*values[2], &*values[3]), ("640", "480"));
        values[2] = "-".into();
        switch(&mut drafts, &mut values, "Client Area");
        assert_eq!(values[7], "inner90");
        switch(&mut drafts, &mut values, "Rectangle");
        assert_eq!(values[2], "-");
    }

    #[test]
    fn title_edit_follows_each_window_mode_across_switches() {
        let mut values: Vec<String> =
            ["0", "0", "640", "480", "Window", "0", "app.exe", "", "", ""]
                .into_iter()
                .map(str::to_owned)
                .collect();
        let mut drafts = Drafts::new(&values).unwrap();
        let (next, edit) = drafts
            .switch(
                &values.iter().map(String::as_str).collect::<Vec<_>>(),
                "Client Area",
                Some(7),
            )
            .unwrap();
        values.clone_from_slice(&next);
        assert_eq!(edit, None);
        values[8] = "inner.*".into();
        let (next, edit) = drafts
            .switch(
                &values.iter().map(String::as_str).collect::<Vec<_>>(),
                "Window",
                Some(8),
            )
            .unwrap();
        values.clone_from_slice(&next);
        assert_eq!(edit, Some(7));
        let (next, edit) = drafts
            .switch(
                &values.iter().map(String::as_str).collect::<Vec<_>>(),
                "Client Area",
                edit,
            )
            .unwrap();
        assert_eq!(edit, Some(8));
        assert_eq!(next[8], "inner.*");
    }

    #[test]
    fn explicit_title_clear_removes_legacy_empty_regex() {
        use multi_launcher::mkmacro::{
            MkCondition, MkImageSearchCondition, MkWindowMatcher, SearchRegion,
        };
        let mut condition = MkCondition::ImageSearch {
            search: MkImageSearchCondition {
                region: SearchRegion::Window {
                    matcher: MkWindowMatcher {
                        process: Some("app.exe".into()),
                        title: Some("old".into()),
                        title_regex: Some(String::new()),
                        ..Default::default()
                    },
                },
                image: Default::default(),
                tolerance: 0,
                alpha: Default::default(),
                return_point: Default::default(),
            },
            found: true,
        };
        let values = ["0", "0", "640", "480", "Window", "0", "app.exe", "", "", ""];
        super::finish_condition_title(&mut condition, &values, 7);
        assert!(matches!(condition, MkCondition::ImageSearch {
            search: MkImageSearchCondition { region: SearchRegion::Window { matcher }, .. }, ..
        } if matcher.title.is_none() && matcher.title_regex.is_none()));
    }
}
