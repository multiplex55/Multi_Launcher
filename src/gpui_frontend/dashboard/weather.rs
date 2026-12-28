//! Weather projections are layout-owned. They have no saved-action catalog authority.
use super::*;

#[derive(Clone)]
pub(in crate::gpui_frontend) struct WeatherOrigin {
    source: Arc<Source>,
    generation: u64,
    slot: SlotIdentity,
    config: WeatherSiteConfig,
    epoch: u64,
    pub(in crate::gpui_frontend) revision: u64,
    pub(in crate::gpui_frontend) projected: WidgetAction,
}

fn matches_weather(
    snapshot: &Snapshot,
    generation: u64,
    identity: &SlotIdentity,
    config: &WeatherSiteConfig,
    default_location: Option<&str>,
    projected: &WidgetAction,
) -> bool {
    if snapshot.generation != generation
        || !snapshot.slots.iter().any(|slot| {
            &slot.identity == identity
                && matches!(&slot.widget, Widget::Weather(live) if live == config)
        })
    {
        return false;
    }
    let expected = config.widget_action(default_location);
    expected.action == projected.action && expected.query_override == projected.query_override
}

impl WeatherOrigin {
    pub(in crate::gpui_frontend) fn current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
    ) -> bool {
        Arc::ptr_eq(&root.dashboard_source, &self.source)
            && root.dashboard_action_current(
                self.generation,
                &self.slot,
                self.epoch,
                self.revision,
                window,
                cx,
            )
            && self.layout_current()
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.claim(|| true)
    }

    // Serialize the one-shot effect claim with layout publication, never the shell call.
    pub(in crate::gpui_frontend) fn claim(&self, enter: impl FnOnce() -> bool) -> bool {
        self.source.claim(|snapshot| {
            matches_weather(
                snapshot,
                self.generation,
                &self.slot,
                &self.config,
                self.source.default_location().as_deref(),
                &self.projected,
            ) && enter()
        })
    }
}

impl RootWindow {
    pub(super) fn dashboard_weather_tile(
        &self,
        slot: &Slot,
        config: &WeatherSiteConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let metrics = appearance::current(cx).metrics;
        let origin = WeatherOrigin {
            source: self.dashboard_source.clone(),
            generation,
            slot: slot.identity.clone(),
            config: config.clone(),
            epoch,
            revision,
            projected: config
                .widget_action(self.dashboard_source.default_location().as_deref()),
        };
        let label = origin.projected.action.label.clone();
        div()
            .id("dashboard-weather")
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_start()
            .gap_y(px(metrics.item_spacing_y))
            .child(
                Button::new("dashboard-weather-open")
                    .small()
                    .h(px(metrics.row_min_height))
                    .px(px(metrics.button_padding_x))
                    .max_w_full()
                    .label(label.clone())
                    .accessibility_label(label)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if origin.current(root, window, cx) {
                            root.start_dashboard_weather(origin.clone(), window, cx);
                        }
                    })),
            )
            .child(Label::new(WeatherSiteConfig::CAPTION))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DashboardLayout, Snapshot, WeatherSiteConfig, Widget, WidgetRegistry, matches_weather,
        project,
    };

    #[test]
    fn dashboard_weather_requires_current_generation_slot_config_action_and_query() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[{"id":"first","widget":"weather_site","row":0,"col":0},{"id":"second","widget":"weather_site","row":0,"col":1,"settings":{"location":"Paris"}}]}"#).unwrap();
        let layout = DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap();
        let slots = project(&layout);
        let snapshot = Snapshot {
            generation: 3,
            layout,
            slots,
            pinned_favorites: None,
            pinned_favorites_stamp: None,
        };
        let first = &snapshot.slots[0];
        let second = &snapshot.slots[1];
        let Widget::Weather(config) = &first.widget else {
            panic!("weather missing")
        };
        let projected = config.widget_action(Some("London"));
        let valid = |generation, slot, config, default, action| {
            matches_weather(&snapshot, generation, slot, config, default, action)
        };
        assert!(valid(
            3,
            &first.identity,
            config,
            Some("London"),
            &projected
        ));
        assert!(!valid(
            4,
            &first.identity,
            config,
            Some("London"),
            &projected
        ));
        assert!(!valid(
            3,
            &second.identity,
            config,
            Some("London"),
            &projected
        ));
        assert!(!valid(
            3,
            &first.identity,
            config,
            Some("Paris"),
            &projected
        ));
        let Widget::Weather(explicit) = &second.widget else { panic!("weather missing") };
        let fixed = explicit.widget_action(Some("London"));
        assert!(valid(3, &second.identity, explicit, Some("Berlin"), &fixed));
        let same_projection = WeatherSiteConfig {
            location: Some("London".into()),
            url: None,
        };
        assert!(!valid(
            3,
            &first.identity,
            &same_projection,
            Some("London"),
            &projected
        ));
        let mut changed = projected.clone();
        changed.action.action.push('x');
        assert!(!valid(3, &first.identity, config, Some("London"), &changed));
        let mut changed = projected.clone();
        changed.query_override = None;
        assert!(!valid(3, &first.identity, config, Some("London"), &changed));
    }
}
