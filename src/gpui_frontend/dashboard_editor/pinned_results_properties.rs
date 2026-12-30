//! Editing a pinned query mutates only the selected draft. It never searches or activates a provider.
mod chooser;
use super::jump::{PinnedResultsBindings, PinnedResultsControl as Control};
use super::tempfiles_properties::{ActiveDrag, Number, refresh_number_capture};
use super::*;
use super::super::dashboard::PinnedStaticEngine;
pub(super) use chooser::ResultsChooser;
use multi_launcher::dashboard::checked_editor::PinnedResultsProperty as Property;
use multi_launcher::dashboard::widgets::{
    ClickBehavior, PinnedQueryResultsConfig as Config, RefreshMode, WidgetSettingsContext,
};

const NUMBERS: [Number; 3] = [Number::Limit, Number::Interval, Number::Throttle];
pub(super) const QUERY: usize = 3;

fn installed_suggestions(
    config: &Config,
    providers: &InstalledLauncherProviders,
    actions: &[Action],
) -> Vec<String> {
    // Stock Dashboard settings read PluginManager::commands() in registration
    // order. Launcher completion instead sorts and filters by enabled plugins.
    let order = multi_launcher::plugin::builtin_plugin_ids();
    let mut installed: Vec<_> = providers.plugins().collect();
    installed.sort_by_cached_key(|plugin| {
        order
            .iter()
            .position(|id| *id == plugin.name())
            .unwrap_or(usize::MAX)
    });
    let commands: Vec<_> = installed
        .into_iter()
        .flat_map(|plugin| plugin.commands())
        .collect();
    let mut context = WidgetSettingsContext::empty();
    context.plugin_commands = Some(&commands);
    context.actions = Some(actions);
    config.suggestions(&context)
}

fn value(number: Number, config: &Config) -> f64 {
    match number {
        Number::Limit => config.limit as f64,
        Number::Interval => config.refresh_interval_secs.into(),
        Number::Throttle => config.refresh_throttle_secs.into(),
    }
}

fn assign(config: &mut Config, number: Number, value: f64) {
    match number {
        Number::Limit => config.limit = (value as usize).clamp(1, 30),
        Number::Interval => config.refresh_interval_secs = value as f32,
        Number::Throttle => config.refresh_throttle_secs = value as f32,
    }
}

fn texts(config: &Config) -> [String; 4] {
    let [limit, interval, throttle] = NUMBERS.map(|n| n.text(value(n, config)));
    [limit, interval, throttle, config.query.clone()]
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    Engine(String),
    Suggestion(String),
    Mode(RefreshMode),
    Click(ClickBehavior),
}

impl Choice {
    fn caption(&self) -> String {
        match self {
            Self::Engine(label) | Self::Suggestion(label) => label.clone(),
            Self::Mode(mode) => mode.to_string(),
            Self::Click(ClickBehavior::RunAction) => "Run action".into(),
            Self::Click(ClickBehavior::FillQuery) => "Fill search box".into(),
        }
    }
}

fn edited(mut config: Config, values: [String; 4], selected: Option<&Choice>) -> Config {
    for number in NUMBERS {
        if number.visible(config.refresh_mode) {
            let number_value = number.parse(&values[number as usize], value(number, &config));
            assign(&mut config, number, number_value);
        }
    }
    config.query = values[QUERY].clone();
    match selected {
        Some(Choice::Engine(name)) => config.engine = name.clone(),
        Some(Choice::Suggestion(text)) => config.query = text.clone(),
        Some(Choice::Mode(mode)) => config.refresh_mode = *mode,
        Some(Choice::Click(behavior)) => config.click_behavior = *behavior,
        None => {}
    }
    config
}

#[derive(Default, Clone, PartialEq, Eq)]
struct Engines {
    choices: Vec<String>,
    fallback: Option<String>,
    warning: Option<String>,
}

fn resolve_engines(name: &str, installed: bool, enabled: bool, choices: Vec<String>) -> Engines {
    let name = name.trim();
    let mut fallback = None;
    let warning = if name.is_empty() {
        fallback = Some(
            choices
                .first()
                .cloned()
                .unwrap_or_else(|| Config::default().engine),
        );
        None
    } else if !enabled || !installed {
        fallback = choices.first().cloned();
        let issue = if !enabled {
            "disabled in plugin settings"
        } else {
            "not available"
        };
        Some(format!("Engine '{name}' is {issue}."))
    } else if !choices.iter().any(|choice| choice == name) {
        Some(format!(
            "Engine '{name}' is enabled but not yet supported by GPUI pinned results."
        ))
    } else {
        None
    };
    Engines {
        choices,
        fallback,
        warning,
    }
}

fn static_choices(
    enabled: impl Fn(&str) -> bool,
    installed: impl Fn(&str) -> bool,
) -> Vec<String> {
    PinnedStaticEngine::ALL
        .into_iter()
        .map(PinnedStaticEngine::name)
        .filter(|name| enabled(name) && installed(name))
        .map(str::to_owned)
        .collect()
}

impl Engines {
    fn applied_warning(&self, actual: &str) -> Option<String> {
        let fallback = self
            .fallback
            .as_deref()
            .filter(|fallback| *fallback == actual)?;
        Some(format!("{} Using '{fallback}'.", self.warning.as_ref()?))
    }

    fn current_fallback(&self, original: &str, current: &str, live: &Self) -> Option<Choice> {
        if original != current || self != live {
            return None;
        }
        self.fallback
            .as_ref()
            .filter(|next| next.as_str() != current)
            .cloned()
            .map(Choice::Engine)
    }
}

#[derive(Clone)]
struct Receipt {
    token: SlotToken,
    mount: utility_mount::MountReceipt,
    inputs: [EntityId; 4],
    revision: u64,
}

impl Receipt {
    fn current(&self, view: &Editor) -> bool {
        view.current_pinned_results_fields().is_some_and(|fields| {
            fields.token == self.token
                && fields.mount.matches(&self.mount)
                && fields.inputs.each_ref().map(|input| input.entity_id()) == self.inputs
                && (view.revision == self.revision
                    || fields.settled == Some((self.revision, view.revision)))
        })
    }
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 4],
    pub(super) valid: bool,
    pub(super) triggers: [FocusHandle; 4],
    popups: [FocusHandle; 4],
    above: [Rc<std::cell::Cell<bool>>; 4],
    drags: [Rc<RefCell<Option<ActiveDrag>>>; 3],
    pub(super) settled: Option<(u64, u64)>,
    _events: Vec<Subscription>,
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor
            .update(cx, |editor, cx| {
                // A widget change can first mount the panel while its chooser owns input.
                // Retry initialization only after the editor has regained authority.
                if editor.current_pinned_results_fields().is_none()
                    && !self.disabled
                    && editor.pinned_results_edit_allowed(window, cx)
                {
                    editor.schedule_recent_notes_fields(window, cx);
                }
                editor.render_pinned_results_properties(self.disabled, window, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    pub(super) fn pinned_results_config(&self, token: SlotToken) -> Option<Config> {
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "pinned_query_results" || !slot.settings.is_object() {
            return None;
        }
        serde_json::from_value(slot.settings).ok()
    }

    pub(super) fn current_pinned_results_fields(&self) -> Option<&Fields> {
        self.pinned_results_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn pinned_results_receipt(
        &self,
        cx: &App,
    ) -> Option<[(Entity<InputState>, SharedString); 4]> {
        Some(
            self.current_pinned_results_fields()?
                .inputs
                .each_ref()
                .map(|input| (input.clone(), input.read(cx).value())),
        )
    }

    pub(super) fn pinned_results_pending(&self, cx: &App) -> bool {
        self.current_pinned_results_fields()
            .filter(|fields| fields.valid)
            .is_some_and(|fields| {
                self.pinned_results_config(fields.token)
                    .is_some_and(|config| {
                        fields.inputs[QUERY].read(cx).value().as_str() != config.query
                            || NUMBERS.into_iter().any(|number| {
                                number.visible(config.refresh_mode)
                                    && fields.inputs[number as usize].read(cx).value().as_str()
                                        != number.text(value(number, &config))
                            })
                    })
            })
    }

    pub(super) fn pinned_results_drag_active(&self) -> bool {
        self.current_pinned_results_fields()
            .is_some_and(|fields| fields.drags.iter().any(|drag| drag.borrow().is_some()))
    }

    pub(super) fn pinned_results_composing(&self, cx: &App) -> bool {
        self.current_pinned_results_fields().is_some_and(|fields| {
            fields
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
        })
    }

    pub(super) fn focused_pinned_results_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_pinned_results_fields()?
            .inputs
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    fn pinned_results_edit_allowed(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.busy
            && !self.unverified
            && !self.rehosting
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
    }

    pub(super) fn sync_pinned_results_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current_pinned_results_fields().is_some() {
            return;
        }
        self.pinned_results_fields = None;
        let Some(token) = self.selected else {
            return;
        };
        if !self
            .slot_metadata(token)
            .is_some_and(|(slot, _)| slot.widget == "pinned_query_results")
            || !self.pinned_results_edit_allowed(window, cx)
        {
            return;
        }
        let original = self.pinned_results_config(token).unwrap_or_default();
        let engines = self.result_engines(&original.engine, cx);
        let config = self.set_pinned_results_property(
            token,
            Property::Materialize {
                fallback: engines.fallback.clone(),
            },
            cx,
        );
        if let Some(warning) = config
            .as_ref()
            .and_then(|cfg| engines.applied_warning(&cfg.engine))
        {
            self.status = Some(warning);
        }
        let valid = config.is_some();
        let config = config.unwrap_or_default();
        let inputs =
            texts(&config).map(|text| cx.new(|cx| InputState::new(window, cx).default_value(text)));
        self.install_pinned_results_fields(token, inputs, valid, window, cx);
    }

    pub(super) fn install_pinned_results_fields(
        &mut self,
        token: SlotToken,
        inputs: [Entity<InputState>; 4],
        valid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let mut events: Vec<_> = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let mount = mount.clone();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, input, event: &InputEvent, window, cx| {
                        if !view.current_pinned_results_fields().is_some_and(|fields| {
                            fields.valid
                                && fields.token == token
                                && fields.mount.matches(&mount)
                                && &fields.inputs[index] == input
                        }) {
                            return;
                        }
                        match event {
                            InputEvent::Change => cx.notify(),
                            InputEvent::PressEnter {
                                secondary: false,
                                shift: false,
                            }
                            | InputEvent::Blur => {
                                if view.settle_pinned_results_fields(window, cx)
                                    && matches!(event, InputEvent::PressEnter { .. })
                                    && input.focus_handle(cx).is_focused(window)
                                {
                                    view.focus.focus(window, cx);
                                }
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        // A detached editor does not inherit launcher repaints. Observe only
        // eligibility changes for this mounted panel, never provider queries.
        if valid && let Some(root) = self.root.upgrade() {
            let mut previous = self
                .pinned_results_config(token)
                .map(|cfg| self.result_engines(&cfg.engine, cx));
            let lease = mount.clone();
            events.push(cx.observe(&root, move |view, _, cx| {
                if !view
                    .current_pinned_results_fields()
                    .is_some_and(|fields| fields.token == token && fields.mount.matches(&lease))
                {
                    return;
                }
                let current = view
                    .pinned_results_config(token)
                    .map(|cfg| view.result_engines(&cfg.engine, cx));
                if previous != current || view.results_options_changed(cx) {
                    previous = current;
                    cx.notify();
                }
            }));
        }
        self.pinned_results_fields = Some(Fields {
            token,
            mount,
            inputs,
            triggers: std::array::from_fn(|_| cx.focus_handle()),
            popups: std::array::from_fn(|_| cx.focus_handle()),
            above: Default::default(),
            valid,
            drags: Default::default(),
            settled: None,
            _events: events,
        });
    }

    pub(super) fn settle_pinned_results_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_pinned_results_fields(None, window, cx)
    }

    fn apply_pinned_results_fields(
        &mut self,
        selected: Option<Choice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self
            .current_pinned_results_fields()
            .filter(|fields| fields.valid)
        else {
            return true;
        };
        if self.pinned_results_composing(cx) {
            self.status =
                Some("Finish composing the Pinned Results field before continuing.".into());
            cx.notify();
            return false;
        }
        let token = fields.token;
        let Some(config) = self.pinned_results_config(token) else {
            return false;
        };
        if selected.is_none() && !self.pinned_results_pending(cx) {
            return true;
        }
        let allowed = match &selected {
            Some(choice) if self.results_chooser.is_some() => {
                self.results_choice_allowed(choice, window, cx)
            }
            _ => self.pinned_results_edit_allowed(window, cx),
        };
        if !allowed {
            return false;
        }
        let inputs = fields.inputs.clone();
        let revision = self.revision;
        let values = inputs
            .each_ref()
            .map(|input| input.read(cx).value().to_string());
        let property = Property::Edit(edited(config, values, selected.as_ref()));
        let Some(updated) = self.set_pinned_results_property(token, property, cx) else {
            return false;
        };
        if selected.is_none()
            && self.revision != revision
            && let Some(fields) = &mut self.pinned_results_fields
            && fields.inputs == inputs
        {
            fields.settled = Some((revision, self.revision));
        }
        for (value, input) in texts(&updated).into_iter().zip(&inputs) {
            if input.read(cx).value().as_str() != value {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        true
    }

    fn set_pinned_results_property(
        &mut self,
        token: SlotToken,
        property: Property,
        cx: &mut Context<Self>,
    ) -> Option<Config> {
        if self.selected != Some(token) {
            return None;
        }
        let (expected, _) = self.slot_metadata(token)?;
        let result = self
            .draft
            .as_ref()?
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_pinned_results_property(token, &expected, property)
                    .map_err(|error| error.to_string())
            });
        let config = match result {
            Ok(edit) => {
                if edit.changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = edit.parse_error;
                }
                Some(edit.config)
            }
            Err(error) => {
                self.status = Some(error);
                None
            }
        };
        cx.notify();
        config
    }

    fn review_pinned_results_reset(
        &mut self,
        token: SlotToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pinned_results_edit_allowed(window, cx)
            || !self.settle_pinned_results_fields(window, cx)
        {
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let receipt = self.pinned_results_receipt(cx);
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
                    || !view.review_is_current(&authority, revision, window, cx)
                    || view.pinned_results_composing(cx)
                    || view.pinned_results_receipt(cx) != receipt
                    || view
                        .set_pinned_results_property(token, Property::Reset, cx)
                        .is_none()
                {
                    return false;
                }
                view.pinned_results_fields = None;
                view.schedule_recent_notes_fields(window, cx);
                true
            })
            .unwrap_or(false)
        });
    }

    fn result_engines(&self, name: &str, cx: &App) -> Engines {
        let Some(root) = self.root.upgrade() else {
            return Engines::default();
        };
        let root = root.read(cx);
        let enabled = plugin_editor::effective_membership(
            root.enabled_plugins.as_ref(),
            root.plugin_membership_pending,
        );
        let enabled = |id: &str| {
            enabled.as_deref().is_none_or(|set| set.contains(id))
                && multi_launcher::settings::provider_search_capability_enabled(
                    root.enabled_capabilities.as_ref(),
                    id,
                )
        };
        let mut choices = Vec::new();
        if enabled("calendar")
            && root.calendar_owner.lock().ok().and_then(|owner| owner.clone()).is_some_and(|owner| owner.is_ok())
        {
            choices.push("calendar".to_owned());
        }
        if enabled("history") && multi_launcher::history::with_history(|_| ()).is_some() {
            choices.push("history".to_owned());
        }
        if enabled("folders") && root.search_catalog.providers.pinned_folders().is_some() {
            choices.push("folders".to_owned());
        }
        if enabled("bookmarks") && root.search_catalog.providers.pinned_bookmarks().is_some() {
            choices.push("bookmarks".to_owned());
        }
        if enabled("notes") && root.search_catalog.providers.pinned_notes().is_some() {
            choices.push("notes".to_owned());
        }
        if enabled("todo") && root.todo_owner.lock().ok().is_some_and(|slot| slot.is_some()) {
            choices.push("todo".to_owned());
        }
        if enabled("omni_search") {
            choices.push("omni_search".to_owned());
        }
        // Keep the existing fallback order for previously supported owners.
        choices.extend(static_choices(enabled, |id| {
            root.search_catalog.providers.plugins().any(|provider| provider.name() == id)
        }));
        let installed = multi_launcher::plugin::builtin_plugin_ids().contains(&name.trim())
            || root
                .search_catalog
                .providers
                .plugins()
                .any(|provider| provider.name() == name.trim());
        let mut result = resolve_engines(name, installed, enabled(name.trim()), choices);
        // Transient removal during a membership write is not a committed disable.
        if root.plugin_membership_pending.is_some() || root.plugin_membership_uncertain {
            result.fallback = None;
        }
        result
    }

    pub(super) fn pinned_results_branches(&self, config: &Config, cx: &App) -> (Vec<String>, bool) {
        // The shared suggestions helper always appends per-engine defaults, even
        // without any matching commands. Check the branch without rebuilding the
        // installed command catalog on every Jump key.
        let engines = self.result_engines(&config.engine, cx).choices;
        let suggestions = self.root.upgrade().is_some()
            && !config
                .suggestions(&WidgetSettingsContext::empty())
                .is_empty();
        (engines, suggestions)
    }

    fn result_options(&self, config: &Config, choice: &Choice, cx: &App) -> Vec<Choice> {
        match choice {
            Choice::Engine(_) => self
                .result_engines(&config.engine, cx)
                .choices
                .into_iter()
                .map(Choice::Engine)
                .collect(),
            Choice::Suggestion(_) => {
                let Some(root) = self.root.upgrade() else {
                    return Vec::new();
                };
                let catalog = &root.read(cx).search_catalog;
                installed_suggestions(config, &catalog.providers, &catalog.actions)
                    .into_iter()
                    .map(Choice::Suggestion)
                    .collect()
            }
            Choice::Mode(_) => vec![
                Choice::Mode(RefreshMode::Auto),
                Choice::Mode(RefreshMode::Manual),
                Choice::Mode(RefreshMode::Throttled),
            ],
            Choice::Click(_) => vec![
                Choice::Click(ClickBehavior::RunAction),
                Choice::Click(ClickBehavior::FillQuery),
            ],
        }
    }

    fn fallback_allowed(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.pinned_results_edit_allowed(window, cx)
            && self.owns_focus(window, cx)
            && !self.pinned_results_composing(cx)
            && !self.pinned_results_drag_active()
            && !self.placement_drag_active()
            && self.preview_pointer.is_none()
            && self.slot_chooser.is_none()
            && self.results_chooser.is_none()
            && self.review_jump.is_none()
            && !window.has_active_prompt()
            && !["Dialog", "AlertDialog", "PopupMenu", "List"]
                .iter()
                .any(|name| context_stack_has_primary(&window.context_stack(), name))
    }

    fn reconcile_result_engine(
        &self,
        receipt: Receipt,
        original: String,
        observed: Engines,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.weak_entity();
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| {
                if view.revision != receipt.revision
                    || !receipt.current(view)
                    || !view.fallback_allowed(window, cx)
                {
                    return;
                }
                let Some(config) = view.pinned_results_config(receipt.token) else {
                    return;
                };
                let live = view.result_engines(&config.engine, cx);
                let Some(choice) = observed.current_fallback(&original, &config.engine, &live)
                else {
                    return;
                };
                if view.apply_pinned_results_fields(Some(choice), window, cx)
                    && let Some(applied) = view.pinned_results_config(receipt.token)
                    && let Some(warning) = live.applied_warning(&applied.engine)
                {
                    view.status = Some(warning);
                    cx.notify();
                }
            });
        });
    }

    fn render_pinned_results_properties(
        &self,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fields = self.current_pinned_results_fields()?;
        let token = fields.token;
        let receipt = Receipt {
            token,
            mount: fields.mount.clone(),
            inputs: fields.inputs.each_ref().map(|input| input.entity_id()),
            revision: self.revision,
        };
        let reset_receipt = receipt.clone();
        let disabled = disabled || self.busy || self.unverified || self.rehosting;
        let reset = Button::new("pinned-results-reset")
            .small()
            .label("Reset to defaults")
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if reset_receipt.current(view) {
                    view.review_pinned_results_reset(token, window, cx);
                }
            }));
        let panel = div()
            .id("pinned-results-settings")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Widget: pinned_query_results"))
                    .child(settings_available(cx))
                    .child(self.jump_reset(token, "pinned_query_results", disabled, reset, cx)),
            );
        if !fields.valid {
            return Some(
                panel
                    .child(Label::new(
                        "Pinned query settings are invalid. Reset to defaults to edit this widget.",
                    ))
                    .into_any_element(),
            );
        }
        let config = self.pinned_results_config(token)?;
        let engines = self.result_engines(&config.engine, cx);
        if !disabled && engines.fallback.is_some() && self.fallback_allowed(window, cx) {
            self.reconcile_result_engine(
                receipt.clone(),
                config.engine.clone(),
                engines.clone(),
                window,
                cx,
            );
        }
        let jump = self.pinned_results_bindings(token, disabled, cx);
        let menu = |selected: Choice, cx: &mut Context<Self>| {
            let options = self.result_options(&config, &selected, cx);
            (!options.is_empty()).then(|| {
                self.result_menu(
                    &jump,
                    fields,
                    receipt.clone(),
                    selected,
                    options.into(),
                    disabled,
                    cx,
                )
            })
        };
        let numeric = |number, cx: &Context<Self>| {
            numeric_row(
                &jump,
                fields,
                number,
                value(number, &config),
                self.revision,
                disabled,
                cx,
            )
        };
        Some(
            panel
                .when(engines.choices.is_empty(), |panel| {
                    panel.child(Label::new("No enabled engines available.").id("pinned-no-engines"))
                })
                .children(menu(Choice::Engine(config.engine.clone()), cx))
                .when_some(engines.warning, |panel, warning| {
                    panel.child(
                        Label::new(warning)
                            .id("pinned-engine-warning")
                            .text_color(gpui::rgb(0xe7b451)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Label::new("Query")
                                .id("pinned-results-query-label")
                                .text_sm(),
                        )
                        .child(
                            div().flex_1().min_w_0().max_w(px(280.)).child(
                                jump.pinned_result_control(
                                    Control::Query,
                                    Input::new(&fields.inputs[QUERY])
                                        .small()
                                        .aria_label("Pinned query")
                                        .readonly(disabled),
                                    cx,
                                ),
                            ),
                        ),
                )
                .children(menu(
                    Choice::Suggestion(fields.inputs[QUERY].read(cx).value().to_string()),
                    cx,
                ))
                .child(numeric(Number::Limit, cx))
                .child(numeric(Number::Interval, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Refresh mode").id("pinned-mode-label").text_sm())
                        .children(menu(Choice::Mode(config.refresh_mode), cx)),
                )
                .when(config.refresh_mode == RefreshMode::Throttled, |panel| {
                    panel.child(numeric(Number::Throttle, cx))
                })
                .children(menu(Choice::Click(config.click_behavior), cx))
                .into_any_element(),
        )
    }
}

fn numeric_row(
    jump: &PinnedResultsBindings<'_>,
    fields: &Fields,
    number: Number,
    initial: f64,
    revision: u64,
    disabled: bool,
    cx: &Context<Editor>,
) -> AnyElement {
    let index = number as usize;
    let token = fields.token;
    let mount = fields.mount.clone();
    let input = fields.inputs[index].clone();
    let origin = input.clone();
    let capture = refresh_number_capture(
        number,
        input.clone(),
        fields.drags[index].clone(),
        initial,
        revision,
        30.,
        disabled,
        move |view, revision, accepted, window, cx| {
            view.revision == revision
                && view.pinned_results_edit_allowed(window, cx)
                && !view.pinned_results_composing(cx)
                && view.current_pinned_results_fields().is_some_and(|fields| {
                    fields.token == token
                        && fields.mount.matches(&mount)
                        && fields.inputs[index] == origin
                })
                && view.pinned_results_config(token).is_some_and(|cfg| {
                    number.visible(cfg.refresh_mode) && value(number, &cfg) == accepted
                })
        },
        move |view, next, cx| {
            let mut cfg = view.pinned_results_config(token)?;
            assign(&mut cfg, number, next);
            view.set_pinned_results_property(token, Property::Edit(cfg), cx)
                .map(|cfg| value(number, &cfg))
        },
        cx,
    );
    let (label, name) = match number {
        Number::Limit => ("Limit", "Pinned result limit"),
        Number::Interval => ("Refresh every", "Refresh interval"),
        Number::Throttle => ("Minimum interval", "Refresh throttle"),
    };
    let field = placement_fields::numeric_input(name, &input, disabled, capture)
        .when(number != Number::Limit, |field| field.w(px(62.)))
        .id(("pinned-results-number", index));
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            Label::new(label)
                .id(("pinned-results-caption", index))
                .text_sm(),
        )
        .child(jump.pinned_result_control(
            match number {
                Number::Limit => Control::Limit,
                Number::Interval => Control::Interval,
                Number::Throttle => Control::Throttle,
            },
            field,
            cx,
        ))
        .when(number != Number::Limit, |row| {
            row.child(
                Label::new("seconds")
                    .id(("pinned-results-unit", index))
                    .text_sm(),
            )
        })
        .into_any_element()
}
#[cfg(test)]
mod tests {
    use super::{Choice, ClickBehavior, Config, RefreshMode, edited, resolve_engines, texts};

    #[test]
    fn pinned_results_suggestions_include_disabled_installed_commands_before_defaults() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled =
            std::collections::HashSet::from(["folders".to_owned(), "omni_search".to_owned()]);
        assert!(
            !providers
                .cached_commands(Some(&enabled))
                .iter()
                .any(|action| action.label == "foldersize")
        );
        let config = Config {
            engine: "folders".into(),
            ..Config::default()
        };
        // The trailing space belongs to the editable query even though the menu
        // renders it as "folders".
        assert_eq!(
            super::installed_suggestions(&config, &providers, &[]),
            ["foldersize", "folders list", "folders "]
        );
    }

    #[test]
    fn pinned_results_static_choices_require_enabled_and_installed_owners() {
        let all = super::static_choices(|_| true, |_| true);
        assert_eq!(all, ["text_case", "unit_convert", "base_convert", "timestamp", "emoji", "asciiart", "date_arithmetic"]);
        let choices = super::static_choices(|id| id != "unit_convert", |_| true);
        assert_eq!(choices, ["text_case", "base_convert", "timestamp", "emoji", "asciiart", "date_arithmetic"]);
        let choices = super::static_choices(|_| true, |id| id != "text_case");
        assert_eq!(choices, ["unit_convert", "base_convert", "timestamp", "emoji", "asciiart", "date_arithmetic"]);
        assert!(super::static_choices(|_| false, |_| true).is_empty());
        assert!(super::static_choices(|_| true, |_| false).is_empty());
        for name in all {
            let available = resolve_engines(&name, true, true, vec![name.clone()]);
            assert_eq!(available.fallback, None);
            assert_eq!(available.warning, None);
            let disabled = resolve_engines(&name, true, false, vec![]);
            assert!(disabled.warning.unwrap().contains("disabled"));
        }
    }

    #[test]
    fn pinned_results_live_fallback_rechecks_availability_and_settles_current_fields() {
        let folders = vec!["folders".to_owned()];
        let disabled = resolve_engines("omni_search", true, false, folders.clone());
        assert!(!disabled.warning.as_ref().unwrap().contains("Using"));
        assert_eq!(disabled.applied_warning("omni_search"), None);
        let enabled = resolve_engines(
            "omni_search",
            true,
            true,
            vec!["folders".into(), "omni_search".into()],
        );
        assert!(
            disabled
                .current_fallback("omni_search", "omni_search", &enabled)
                .is_none()
        );
        assert!(
            disabled
                .current_fallback("omni_search", "emoji", &disabled)
                .is_none()
        );
        let unsupported = resolve_engines("emoji", true, true, folders);
        assert!(
            unsupported
                .current_fallback("emoji", "emoji", &unsupported)
                .is_none()
        );
        let choice = disabled
            .current_fallback("omni_search", "omni_search", &disabled)
            .unwrap();
        let config = Config {
            refresh_mode: RefreshMode::Throttled,
            ..Config::default()
        };
        let pending = ["13", "21.5", "8.5", "  retained query  "].map(str::to_owned);
        let next = edited(config, pending.clone(), Some(&choice));
        assert_eq!(next.engine, "folders");
        assert_eq!(texts(&next), pending);
        assert!(
            disabled
                .applied_warning(&next.engine)
                .unwrap()
                .contains("Using 'folders'")
        );
    }

    #[test]
    fn pinned_results_settle_visible_numbers_and_preserve_literal_query_across_choices() {
        let config = Config {
            refresh_mode: RefreshMode::Throttled,
            ..Config::default()
        };
        let fields = ["44", "12.5", "7.5", "  f list MuxPinnedWitness  "].map(str::to_owned);
        let next = edited(config, fields, Some(&Choice::Mode(RefreshMode::Auto)));
        assert_eq!(
            texts(&next),
            ["30", "12.5", "7.5", "  f list MuxPinnedWitness  "].map(str::to_owned)
        );
        let mut fields = texts(&next);
        fields[2] = "15".into();
        let next = edited(next, fields, Some(&Choice::Engine("folders".into())));
        assert_eq!(next.refresh_throttle_secs, 7.5);
        assert_eq!(next.query, "  f list MuxPinnedWitness  ");
        let fields = texts(&next);
        let next = edited(
            next,
            fields,
            Some(&Choice::Suggestion("folders list".into())),
        );
        assert_eq!(next.query, "folders list");
        let fields = texts(&next);
        let next = edited(next, fields, Some(&Choice::Click(ClickBehavior::FillQuery)));
        assert_eq!(next.click_behavior, ClickBehavior::FillQuery);
        assert_eq!(next.engine, "folders");
    }

    #[test]
    fn pinned_results_preserve_installed_unsupported_and_only_fallback_for_missing_or_disabled() {
        let choices = vec!["folders".to_owned(), "omni_search".to_owned()];
        let enabled = resolve_engines("emoji", true, true, choices.clone());
        assert_eq!(enabled.fallback, None);
        assert!(enabled.warning.unwrap().contains("not yet supported"));
        let missing = resolve_engines("absent", false, true, choices.clone());
        assert_eq!(missing.fallback.as_deref(), Some("folders"));
        assert!(missing.warning.unwrap().contains("not available"));
        let disabled = resolve_engines("absent", false, false, choices);
        assert!(disabled.warning.unwrap().contains("disabled"));
        assert_eq!(
            resolve_engines("absent", false, false, vec![]).fallback,
            None
        );
        assert_eq!(
            resolve_engines("", false, true, vec![]).fallback.as_deref(),
            Some("omni_search")
        );
    }
}
