//! Settings for the Virtual Desktop and Network providers.
use super::*;
use gpui_kit::base::{Checkbox, CheckboxState};
use multi_launcher::plugins::virtual_desktop::VirtualDesktopPluginSettings;
use multi_launcher::settings::{
    NetUnit, ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsError,
};
use multi_launcher::virtual_desktop::{
    VirtualDesktopBinding, VirtualDesktopService, VirtualDesktopSnapshot,
    rules::{VirtualDesktopRule, next_rule_id as next_id, normalize_rule_ids as normalize_ids},
};
use settings_host::{InputControl, InputSlot};

pub(super) const WAIT: &str = "Wait for Virtual Desktop and Network Settings to finish.";
pub(super) const DIRTY: &str = "Save these Settings or cancel Settings before closing.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Virtual,
    Network,
}

#[derive(Clone, Debug, PartialEq)]
enum Draft {
    Virtual(VirtualDesktopPluginSettings),
    Network { refresh: f32, unit: NetUnit },
}

fn virtual_save_may_have_changed_rules(kind: Kind, result: &Result<Draft, ScopedSettingsError>) -> bool {
    kind == Kind::Virtual && (result.is_ok() || matches!(result, Err(ScopedSettingsError::CommittedUnverified(_))))
}

impl RootWindow {
    fn apply_virtual_network_draft(&mut self, draft: Draft, cx: &mut Context<Self>) {
        match draft {
            Draft::Virtual(_) => self.reconcile_virtual_desktop_rules(cx),
            Draft::Network { refresh, unit } => {
                self.search_catalog.providers.network.configure(
                    unit,
                    Some(&serde_json::json!({"refresh_rate": refresh, "unit": unit})),
                );
                self.radial_runtime.invalidate_query_configuration();
                let query = self.query.read(cx).value().to_string();
                if multi_launcher::plugins::network::is_network_query(&multi_launcher::common::query::split_action_filters(&query).0) {
                    self.refresh_launcher_results(query, cx);
                }
                cx.notify();
            }
        }
    }

    fn refresh_virtual_desktop_launch_after_settings(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        if query.split_whitespace().nth(1).is_some_and(|s| s.eq_ignore_ascii_case("launch"))
            && self.project_virtual_desktop(&query) {
            self.refresh_launcher_results_with_viewport(query, false, cx);
        }
    }
    pub(super) fn watch_virtual_desktop_rules(&self, completed: std::sync::mpsc::Receiver<()>, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            loop {
                match completed.try_recv() {
                    Ok(()) | Err(TryRecvError::Disconnected) => break,
                    Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                }
            }
            let _ = weak.update(cx, |root, cx| {
                if let Some(view) = &root.settings_virtual_desktop { view.update(cx, |_, cx| cx.notify()); }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn fence_virtual_desktop_rules(&mut self, cx: &mut Context<Self>) {
        self.search_catalog.providers.virtual_desktop.fence_launch();
        self.virtual_desktop_rules_generation = self.virtual_desktop_rules_generation.wrapping_add(1);
        if let Some(owner) = &self.virtual_desktop_rules {
            let completed = owner.configure(false, None);
            self.watch_virtual_desktop_rules(completed, cx);
        }
    }

    fn invalidate_virtual_desktop_rules(&mut self, cx: &mut Context<Self>) {
        self.search_catalog.providers.virtual_desktop.fence_launch();
        self.virtual_desktop_rules_generation = self.virtual_desktop_rules_generation.wrapping_add(1);
        if let Some(owner) = &self.virtual_desktop_rules {
            let completed = owner.unavailable();
            self.watch_virtual_desktop_rules(completed, cx);
        }
    }

    fn recover_virtual_desktop_rules(
        &mut self,
        generation: u64,
        path: &str,
        settings: &multi_launcher::settings::Settings,
        cx: &mut Context<Self>,
    ) {
        use multi_launcher::virtual_desktop::rules::RuleRuntimeStatus;
        if self.virtual_desktop_rules_generation != generation || self.settings_path != path
            || self.plugin_membership_pending.is_some() || self.plugin_membership_uncertain
            || self.enabled_plugins != settings.enabled_plugins
        { return; }
        self.search_catalog.providers.virtual_desktop.configure_launch(settings.plugin_settings.get("virtual_desktop"));
        self.refresh_virtual_desktop_launch_after_settings(cx);
        let Some(owner) = &self.virtual_desktop_rules else { return; };
        if owner.status() != RuleRuntimeStatus::Unavailable { return; }
        self.virtual_desktop_rules_generation = self.virtual_desktop_rules_generation.wrapping_add(1);
        let enabled = settings.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("virtual_desktop"));
        let completed = owner.configure(enabled, settings.plugin_settings.get("virtual_desktop"));
        self.watch_virtual_desktop_rules(completed, cx);
    }

    pub(super) fn reconcile_virtual_desktop_rules(&mut self, cx: &mut Context<Self>) {
        self.virtual_desktop_rules_generation = self.virtual_desktop_rules_generation.wrapping_add(1);
        let generation = self.virtual_desktop_rules_generation;
        self.search_catalog.providers.virtual_desktop.fence_launch();
        let owner = self.virtual_desktop_rules.clone();
        let enabled = !self.plugin_membership_uncertain
            && self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("virtual_desktop"));
        if !enabled {
            if let Some(owner) = owner {
                let completed = owner.configure(false, None);
                self.watch_virtual_desktop_rules(completed, cx);
            }
            return;
        }
        if let Some(owner) = &owner { owner.suspend(); }
        let path = self.settings_path.clone();
        let receiver = match self.settings_save_workers.begin_scoped_preferences_read(path.clone()) {
            Ok(receiver) => receiver,
            Err(error) => {
                tracing::warn!(%error, "Could not read Virtual Desktop rules");
                if let Some(owner) = &owner {
                    let completed = owner.unavailable();
                    self.watch_virtual_desktop_rules(completed, cx);
                }
                return;
            }
        };
        cx.spawn(async move |weak, cx| {
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => break Err("Settings reader ended".into()),
                    Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                }
            };
            let _ = weak.update(cx, |root, cx| {
                if root.virtual_desktop_rules_generation != generation || root.settings_path != path
                    || root.plugin_membership_uncertain
                    || root.enabled_plugins.as_ref().is_some_and(|plugins| !plugins.contains("virtual_desktop")) { return; }
                let completed = match result {
                    Ok(settings) if settings.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("virtual_desktop")) => {
                        root.search_catalog.providers.virtual_desktop.configure_launch(settings.plugin_settings.get("virtual_desktop"));
                        root.refresh_virtual_desktop_launch_after_settings(cx);
                        owner.as_ref().map(|owner| owner.configure(true, settings.plugin_settings.get("virtual_desktop")))
                    }
                    Ok(_) => owner.as_ref().map(|owner| owner.configure(false, None)),
                    Err(error) => {
                        tracing::warn!(%error, "Could not read committed Virtual Desktop rules");
                        owner.as_ref().map(|owner| owner.unavailable())
                    }
                };
                if let Some(completed) = completed { root.watch_virtual_desktop_rules(completed, cx); }
            });
        }).detach();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JumpGate {
    Edit,
    Refresh,
    Save,
    Discard,
}

impl JumpGate {
    fn available(self, enabled: bool, refreshing: bool, dirty: bool, invalid: bool) -> bool {
        enabled && match self {
            Self::Edit => true,
            Self::Refresh => !refreshing,
            Self::Save => dirty && !invalid,
            Self::Discard => dirty,
        }
    }
}

#[derive(Default)]
struct JumpControls {
    buttons: Vec<FocusHandle>,
    bindings: Vec<(JumpGate, FocusHandle)>,
    slot_base: u16,
}

fn jump_slot(base: u16, index: usize) -> Option<u16> {
    base.checked_add(u16::try_from(index).ok()?)?.checked_add(1)
}

impl JumpControls {
    fn button(&mut self, index: usize, cx: &mut App) -> FocusHandle {
        if index >= self.buttons.len() {
            self.buttons.resize_with(index + 1, || cx.focus_handle());
        }
        self.buttons[index].clone()
    }

    fn invalidate(&mut self) {
        // Rule editors reuse their InputStates. Keep their previous hint IDs
        // out of the replacement rows even when the focus handles are equal.
        if let Some(last) = self.bindings.len().checked_sub(1) {
            self.slot_base = jump_slot(self.slot_base, last).unwrap_or(0);
        }
        self.bindings.clear();
        self.buttons.clear();
    }
}

pub(super) struct Section {
    kind: Kind,
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    baseline: Option<Draft>,
    draft: Option<Draft>,
    reading: bool,
    pending: Option<u64>,
    sync_saved_inputs: bool,
    status: Option<String>,
    inputs: Vec<Entity<InputState>>,
    subscriptions: Vec<Subscription>,
    focus: FocusHandle,
    enabled_focus: FocusHandle,
    target_focus: FocusHandle,
    unit_focus: FocusHandle,
    jump_controls: JumpControls,
    search_rows: settings_navigation::measured::SearchRows,
    selected: Option<usize>,
    desktops: Option<Result<VirtualDesktopSnapshot, String>>,
    invalid: bool,
    refreshing: bool,
}

fn fields(draft: &Draft) -> Vec<(Field, Value)> {
    match draft {
        Draft::Virtual(v) => vec![
            (
                Field::VirtualDesktopTimeout,
                Value::Milliseconds(v.launch_timeout_ms),
            ),
            (
                Field::VirtualDesktopRules,
                Value::VirtualDesktopRules(v.auto_switch_rules.clone()),
            ),
        ],
        Draft::Network { refresh, unit } => vec![
            (Field::NetworkRefresh, Value::Float(*refresh)),
            (Field::NetworkUnit, Value::NetworkUnit(*unit)),
        ],
    }
}

fn changes(baseline: &Draft, draft: &Draft) -> Vec<Change> {
    fields(baseline)
        .into_iter()
        .zip(fields(draft))
        .filter_map(|((field, baseline), (other, desired))| {
            (field == other && baseline != desired).then_some(Change {
                field,
                baseline,
                desired,
            })
        })
        .collect()
}

fn persisted_draft(kind: Kind, settings: &multi_launcher::settings::Settings) -> Draft {
    match kind {
        Kind::Virtual => {
            let Value::Milliseconds(timeout) = Field::VirtualDesktopTimeout.value(settings) else {
                unreachable!()
            };
            let Value::VirtualDesktopRules(rules) = Field::VirtualDesktopRules.value(settings)
            else {
                unreachable!()
            };
            Draft::Virtual(VirtualDesktopPluginSettings {
                launch_timeout_ms: timeout,
                auto_switch_rules: rules,
            })
        }
        Kind::Network => {
            let Value::Float(refresh) = Field::NetworkRefresh.value(settings) else {
                unreachable!()
            };
            let Value::NetworkUnit(unit) = Field::NetworkUnit.value(settings) else {
                unreachable!()
            };
            Draft::Network { refresh, unit }
        }
    }
}

fn verified_draft(
    kind: Kind,
    settings: &multi_launcher::settings::Settings,
    changes: &[Change],
) -> Option<Draft> {
    let draft = persisted_draft(kind, settings);
    let actual = fields(&draft);
    changes
        .iter()
        .all(|change| {
            actual
                .iter()
                .any(|(field, value)| *field == change.field && *value == change.desired)
        })
        .then_some(draft)
}

fn target_status(
    binding: Option<&VirtualDesktopBinding>,
    snapshot: Option<&Result<VirtualDesktopSnapshot, String>>,
) -> Option<String> {
    match (binding, snapshot) {
        (None, _) => Some("No target desktop selected".into()),
        (_, None) => Some("Refresh desktops to check the target".into()),
        (_, Some(Err(error))) => Some(format!("Desktop list unavailable: {error}")),
        (Some(binding), Some(Ok(snapshot))) => snapshot
            .resolve_binding(binding)
            .err()
            .map(|e| format!("Stale target: {e}")),
    }
}

impl Section {
    pub(super) fn new(
        kind: Kind,
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let inputs = (0..if kind == Kind::Virtual { 5 } else { 1 })
            .map(|_| cx.new(|cx| InputState::new(window, cx)))
            .collect();
        let mut view = Self {
            kind,
            root,
            host,
            owner,
            mount,
            attempt: 0,
            baseline: None,
            draft: None,
            reading: true,
            pending: None,
            sync_saved_inputs: false,
            status: None,
            inputs,
            subscriptions: Vec::new(),
            focus: cx.focus_handle(),
            enabled_focus: cx.focus_handle(),
            target_focus: cx.focus_handle(),
            unit_focus: cx.focus_handle(),
            jump_controls: JumpControls::default(),
            search_rows: Default::default(),
            selected: None,
            desktops: None,
            invalid: false,
            refreshing: false,
        };
        view.subscribe(cx);
        view
    }
    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some()
    }
    pub(super) fn can_focus(&self) -> bool {
        self.mount.is_current() && !self.reading
    }
    pub(super) fn dirty(&self) -> bool {
        self.invalid || self.baseline != self.draft
    }
    // The rule fields are mounted only after selection. Let navigation wait
    // for that layout before transferring focus and measuring the target.
    pub(super) fn prepare_search_row(
        &mut self,
        target: settings_navigation::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_focus() || self.busy() {
            return false;
        }
        use settings_navigation::Target;
        if matches!(
            target,
            Target::VirtualEnabled
                | Target::VirtualExecutable
                | Target::VirtualPath
                | Target::VirtualTitle
                | Target::VirtualClass
                | Target::VirtualTarget
        ) && self.selected.is_none()
        {
            if matches!(&self.draft, Some(Draft::Virtual(v)) if !v.auto_switch_rules.is_empty()) {
                self.select_rule(0, window, cx);
                return true;
            }
        }
        false
    }

    fn search_focus(&self, target: settings_navigation::Target, cx: &App) -> Option<FocusHandle> {
        use settings_navigation::Target::*;
        if !self.can_focus() || self.busy() || self.draft.is_none() {
            return None;
        }
        Some(match (self.kind, target) {
            (Kind::Network, NetworkRefresh) | (Kind::Virtual, VirtualTimeout) => self.inputs[0].focus_handle(cx),
            (Kind::Network, NetworkUnit) => self.unit_focus.clone(),
            (Kind::Virtual, VirtualEnabled) if self.selected.is_some() => self.enabled_focus.clone(),
            (Kind::Virtual, VirtualTarget) if self.selected.is_some()
                && matches!(&self.desktops, Some(Ok(snapshot)) if !snapshot.desktops.is_empty()) => self.target_focus.clone(),
            (Kind::Virtual, VirtualExecutable) if self.selected.is_some() => self.inputs[1].focus_handle(cx),
            (Kind::Virtual, VirtualPath) if self.selected.is_some() => self.inputs[2].focus_handle(cx),
            (Kind::Virtual, VirtualTitle) if self.selected.is_some() => self.inputs[3].focus_handle(cx),
            (Kind::Virtual, VirtualClass) if self.selected.is_some() => self.inputs[4].focus_handle(cx),
            (Kind::Virtual, VirtualEnabled | VirtualExecutable | VirtualPath | VirtualTitle | VirtualClass | VirtualTarget) =>
                self.focus.clone(),
            _ => return None,
        })
    }

    pub(super) fn focused_search_row(
        &self,
        target: settings_navigation::Target,
        window: &Window,
        cx: &App,
    ) -> Option<Bounds<Pixels>> {
        self.search_rows.focused(&self.search_focus(target, cx)?, window)
    }

    pub(super) fn focus_control(
        &mut self,
        target: settings_navigation::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(handle) = self.search_focus(target, cx) else { return false; };
        handle.focus(window, cx);
        true
    }
    pub(super) fn retire(&mut self) {
        self.owner.retire();
    }
    fn current(&self, root: &RootWindow, id: gpui::EntityId) -> bool {
        let section = match self.kind {
            Kind::Virtual => &root.settings_virtual_desktop,
            Kind::Network => &root.settings_network,
        };
        section.as_ref().is_some_and(|view| view.entity_id() == id)
    }
    fn title(&self) -> &'static str {
        match self.kind {
            Kind::Virtual => "Virtual Desktop",
            Kind::Network => "Network",
        }
    }
    fn slot(&self, index: usize) -> InputSlot {
        InputSlot::VirtualNetwork(if self.kind == Kind::Virtual {
            index as u8
        } else {
            5
        })
    }
    fn subscribe(&mut self, cx: &mut Context<Self>) {
        self.subscriptions = self
            .inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                cx.subscribe(
                    input,
                    move |view: &mut Self, input, event: &InputEvent, cx| {
                        if !matches!(event, InputEvent::Change)
                            || view.busy()
                            || !view.mount.is_current()
                            || view.inputs[index].entity_id() != input.entity_id()
                        {
                            return;
                        }
                        let text = input.read(cx).value().to_string();
                        match view.draft.as_mut() {
                            Some(Draft::Virtual(v)) if index == 0 => {
                                let value = text
                                    .trim()
                                    .parse::<u64>()
                                    .ok()
                                    .filter(|v| (1_000..=30_000).contains(v));
                                view.invalid = value.is_none();
                                if let Some(value) = value {
                                    v.launch_timeout_ms = value;
                                }
                            }
                            Some(Draft::Virtual(v)) => {
                                let unchanged = view
                                    .selected
                                    .and_then(|i| v.auto_switch_rules.get(i))
                                    .is_some_and(|rule| match index {
                                        1 => rule.executable == text,
                                        2 => rule.process_path == text,
                                        3 => rule.title == text,
                                        4 => rule.class_name == text,
                                        _ => true,
                                    });
                                if unchanged || view.selected.is_none() {
                                    return;
                                }
                                normalize_ids(&mut v.auto_switch_rules);
                                if let Some(rule) =
                                    view.selected.and_then(|i| v.auto_switch_rules.get_mut(i))
                                {
                                    match index {
                                        1 => rule.executable = text,
                                        2 => rule.process_path = text,
                                        3 => rule.title = text,
                                        4 => rule.class_name = text,
                                        _ => {}
                                    }
                                }
                            }
                            Some(Draft::Network { refresh, .. }) if index == 0 => {
                                let value = text
                                    .trim()
                                    .parse::<f32>()
                                    .ok()
                                    .filter(|v| v.is_finite() && (0.1..=60.0).contains(v));
                                view.invalid = value.is_none();
                                if let Some(value) = value {
                                    *refresh = value;
                                }
                            }
                            _ => {}
                        }
                        view.status = None;
                        cx.notify();
                    },
                )
            })
            .collect();
    }
    fn sync_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text: Vec<String> = match &self.draft {
            Some(Draft::Virtual(v)) => {
                let rule = self.selected.and_then(|i| v.auto_switch_rules.get(i));
                vec![
                    v.launch_timeout_ms.to_string(),
                    rule.map_or(String::new(), |r| r.executable.clone()),
                    rule.map_or(String::new(), |r| r.process_path.clone()),
                    rule.map_or(String::new(), |r| r.title.clone()),
                    rule.map_or(String::new(), |r| r.class_name.clone()),
                ]
            }
            Some(Draft::Network { refresh, .. }) => vec![refresh.to_string()],
            None => return,
        };
        for (input, value) in self.inputs.iter().zip(text) {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.inputs
            .iter()
            .any(|input| input.focus_handle(cx).is_focused(window))
            || self.focus.is_focused(window)
            || self.enabled_focus.is_focused(window)
            || self.target_focus.is_focused(window)
            || self.unit_focus.is_focused(window)
            || self.jump_controls.buttons.iter().any(|focus| focus.is_focused(window))
    }
    pub(super) fn jump_field_current(&self, slot: u16, focus: &FocusHandle, _: &App) -> bool {
        let Some(index) = slot.checked_sub(self.jump_controls.slot_base).and_then(|n| n.checked_sub(1)) else { return false };
        self.jump_controls.bindings.get(usize::from(index)).is_some_and(|(gate, handle)| {
            handle == focus && gate.available(
                !self.busy() && self.mount.is_current() && self.draft.is_some(),
                self.refreshing, self.dirty(), self.invalid,
            )
        })
    }
    pub(super) fn transfer_controls(&self, cx: &App) -> Vec<InputControl> {
        self.inputs
            .iter()
            .enumerate()
            .map(|(i, input)| InputControl {
                slot: self.slot(i),
                input: input.clone(),
                readonly: input.read(cx).presentation().is_readonly(),
            })
            .collect()
    }
    pub(super) fn stage_controls(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<InputControl> {
        let mut controls = self.transfer_controls(cx);
        for control in &mut controls {
            let text = control.input.read(cx).value().to_string();
            control.input = cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                input.set_value(text, window, cx);
                input.set_readonly(true, cx);
                input
            });
        }
        controls
    }
    pub(super) fn install_controls(&mut self, controls: &[InputControl], cx: &mut Context<Self>) {
        self.jump_controls.invalidate();
        self.inputs = controls.iter().map(|c| c.input.clone()).collect();
        self.subscribe(cx);
    }
}

impl Section {
    fn refresh_desktops(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.refreshing || !self.mount.is_current() {
            return;
        }
        self.refreshing = true;
        let task = cx
            .background_executor()
            .spawn(async { VirtualDesktopService.snapshot() });
        let mount = self.mount.clone();
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(|error| error.to_string());
            let _ = view.update(cx, |view, cx| {
                if !mount.is_current() {
                    return;
                }
                view.refreshing = false;
                view.jump_controls.invalidate();
                view.desktops = Some(result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn select_rule(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() {
            return;
        }
        self.jump_controls.invalidate();
        self.selected = Some(index);
        self.sync_inputs(window, cx);
        cx.notify();
    }
    fn add_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() {
            return;
        }
        if let Some(Draft::Virtual(v)) = self.draft.as_mut() {
            normalize_ids(&mut v.auto_switch_rules);
            let target = self
                .desktops
                .as_ref()
                .and_then(|s| s.as_ref().ok())
                .and_then(|s| s.current().ok())
                .map(|d| VirtualDesktopBinding {
                    id: d.id.clone(),
                    cached_name: d.name.clone(),
                });
            // Do not reuse a deleted baseline ID while this draft is open.
            let mut reserved = v.auto_switch_rules.clone();
            if let Some(Draft::Virtual(baseline)) = &self.baseline {
                let mut original = baseline.auto_switch_rules.clone();
                normalize_ids(&mut original);
                reserved.extend(original);
            }
            let id = next_id(&reserved);
            v.auto_switch_rules.push(VirtualDesktopRule {
                id,
                target,
                ..Default::default()
            });
            self.jump_controls.invalidate();
            self.selected = Some(v.auto_switch_rules.len() - 1);
            self.sync_inputs(window, cx);
            self.status = None;
            cx.notify();
        }
    }
    fn remove_rule(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() {
            return;
        }
        if let Some(Draft::Virtual(v)) = self.draft.as_mut() {
            if index >= v.auto_switch_rules.len() {
                return;
            }
            normalize_ids(&mut v.auto_switch_rules);
            v.auto_switch_rules.remove(index);
            self.jump_controls.invalidate();
            self.selected = None;
            self.sync_inputs(window, cx);
            self.status = None;
            cx.notify();
        }
    }
    fn set_target(&mut self, target: VirtualDesktopBinding, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() {
            return;
        }
        if let Some(Draft::Virtual(v)) = self.draft.as_mut() {
            normalize_ids(&mut v.auto_switch_rules);
            if let Some(rule) = self.selected.and_then(|i| v.auto_switch_rules.get_mut(i)) {
                rule.target = Some(target);
                self.status = None;
                cx.notify();
            }
        }
    }
    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() {
            return;
        }
        self.draft = self.baseline.clone();
        self.jump_controls.invalidate();
        self.selected = None;
        self.invalid = false;
        self.status = None;
        self.sync_inputs(window, cx);
        cx.notify();
    }
}

impl Render for Section {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Only the input controls need a window. The original popout may have
        // disappeared while the worker was verifying the canonical snapshot.
        if std::mem::take(&mut self.sync_saved_inputs) {
            self.sync_inputs(window, cx);
        }
        let enabled = !self.busy() && self.mount.is_current() && self.draft.is_some();
        let dirty = self.dirty();
        let section = match self.kind {
            Kind::Network => settings_editor::MainSection::Network,
            Kind::Virtual => settings_editor::MainSection::VirtualDesktop,
        };
        let frame = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let title = self.title();
        // Restart the range before a large list could lose its trailing hints.
        let rules = match &self.draft {
            Some(Draft::Virtual(v)) => v.auto_switch_rules.len(),
            _ => 0,
        };
        let desktops = self.desktops.as_ref().and_then(|result| result.as_ref().ok())
            .map_or(0, |snapshot| snapshot.desktops.len());
        if jump_slot(self.jump_controls.slot_base, rules + desktops + 11).is_none() {
            self.jump_controls.slot_base = 0;
        }
        let slot_base = self.jump_controls.slot_base;
        self.jump_controls.bindings.clear();
        let mut button_index = 0;
        let mut button_focus = |cx: &mut App| {
            let focus = self.jump_controls.button(button_index, cx);
            button_index += 1;
            focus
        };
        let mut bindings = Vec::new();
        self.search_rows = Default::default();
        let search_rows = &self.search_rows;
        let inputs: Vec<_> = self.inputs.iter().map(|input| input.focus_handle(cx)).collect();
        let mut field = |gate: JumpGate, kind, focus: FocusHandle, element: AnyElement, app: &App| {
            bindings.push((gate, focus.clone()));
            let element = if let Some(slot) = jump_slot(slot_base, bindings.len() - 1) {
                let available = gate.available(enabled, self.refreshing, dirty, self.invalid);
                settings_editor::jump::field(frame.as_ref().filter(|_| available), section, slot, kind, focus.clone(), element, app)
            } else {
                element
            };
            if inputs.contains(&focus) || focus == self.unit_focus || focus == self.enabled_focus
                || focus == self.target_focus || focus == self.focus
            {
                search_rows.track(focus, element)
            } else {
                element
            }
        };
        let mut panel = div()
            .id(("virtual-network-settings", self.kind as usize))
            .flex()
            .flex_col()
            .min_w_0()
            .gap_2();
        if self.kind == Kind::Virtual {
            use multi_launcher::virtual_desktop::rules::RuleRuntimeStatus;
            let status = self.root.upgrade().and_then(|root| root.read(cx).virtual_desktop_rules.as_ref().map(|owner| owner.status()));
            let label = match status {
                Some(RuleRuntimeStatus::Disabled) => "Auto-switch runtime disabled",
                Some(RuleRuntimeStatus::Running) => "Auto-switch runtime running",
                Some(RuleRuntimeStatus::Unavailable) | None => "Auto-switch runtime unavailable",
            };
            panel = panel.child(Label::new(label));
        }
        match self.draft.as_ref() {
            Some(Draft::Network { unit, .. }) => {
                panel = panel
                    .child(Label::new("Refresh rate (seconds, 0.1–60)"))
                    .child(
                        field(JumpGate::Edit, TargetKind::TextEntry, self.inputs[0].focus_handle(cx), Input::new(&self.inputs[0])
                            .aria_label("Network refresh rate")
                            .disabled(!enabled).into_any_element(), cx),
                    );
                let current = *unit;
                for option in [NetUnit::Auto, NetUnit::B, NetUnit::Kb, NetUnit::Mb] {
                    let focus = if option == NetUnit::Auto { self.unit_focus.clone() } else { button_focus(cx) };
                    let button = Button::new(("network-unit", option as usize))
                        .track_focus(&focus)
                        .label(format!(
                            "{}{}",
                            if current == option { "✓ " } else { "" },
                            option
                        ))
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if !view.busy() && view.mount.is_current() {
                                if let Some(Draft::Network { unit, .. }) = view.draft.as_mut() {
                                    *unit = option;
                                }
                                view.status = None;
                                cx.notify();
                            }
                        }));
                    panel = panel.child(field(JumpGate::Edit, TargetKind::Button, focus, button.into_any_element(), cx));
                }
            }
            Some(Draft::Virtual(v)) => {
                let refresh = button_focus(cx);
                panel = panel.child(Label::new("Launch window discovery timeout (ms, 1000–30000)"))
                    .child(field(JumpGate::Edit, TargetKind::TextEntry, self.inputs[0].focus_handle(cx),
                        Input::new(&self.inputs[0]).aria_label("Launch window discovery timeout").disabled(!enabled).into_any_element(), cx))
                    .child(Label::new("Application auto-switch rules"))
                    .child(Label::new("Rules are opt-in and react when a matching application becomes foreground."))
                    .child(field(JumpGate::Refresh, TargetKind::Button, refresh.clone(),
                        Button::new("vd-refresh").track_focus(&refresh).label("Refresh desktops").disabled(!enabled || self.refreshing)
                        .on_click(cx.listener(|view, _, _, cx| view.refresh_desktops(cx))).into_any_element(), cx));
                if let Some(Err(error)) = &self.desktops {
                    panel = panel.child(Label::new(format!("Desktop list unavailable: {error}")));
                }
                for (index, rule) in v.auto_switch_rules.iter().enumerate() {
                    let focus = button_focus(cx);
                    panel = panel.child(field(JumpGate::Edit, TargetKind::Button, focus.clone(),
                        Button::new(("vd-rule", index))
                            .track_focus(&focus)
                            .label(format!(
                                "{} {} {}",
                                if self.selected == Some(index) {
                                    "•"
                                } else {
                                    ""
                                },
                                if rule.enabled { "Enabled" } else { "Disabled" },
                                if rule.executable.is_empty() {
                                    "New rule"
                                } else {
                                    &rule.executable
                                }
                            ))
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.select_rule(index, window, cx)
                            })).into_any_element(), cx));
                }
                if let Some((index, rule)) = self
                    .selected
                    .and_then(|i| v.auto_switch_rules.get(i).map(|r| (i, r)))
                {
                    let owner = cx.weak_entity();
                    panel = panel.child(field(JumpGate::Edit, TargetKind::Checkbox, self.enabled_focus.clone(),
                        Checkbox::new("vd-rule-enabled")
                            .accessibility_label("Enabled")
                            .checked(rule.enabled)
                            .disabled(!enabled)
                            .track_focus(&self.enabled_focus)
                            .on_change(move |state, _, _, app| {
                                let _ = owner.update(app, |view, cx| {
                                    if view.busy() || !view.mount.is_current() {
                                        return;
                                    }
                                    if let Some(Draft::Virtual(v)) = view.draft.as_mut() {
                                        normalize_ids(&mut v.auto_switch_rules);
                                        if let Some(rule) = view
                                            .selected
                                            .and_then(|i| v.auto_switch_rules.get_mut(i))
                                        {
                                            rule.enabled = state == CheckboxState::Checked;
                                        }
                                    }
                                    view.status = None;
                                    cx.notify();
                                });
                            })
                            .child(settings_editor::checkbox_content("Enabled", rule.enabled, cx).id("vd-enabled-content"))
                            .into_any_element(), cx));
                    for (i, label) in [
                        (1, "Application/process"),
                        (2, "Process path (optional)"),
                        (3, "Window title contains (optional)"),
                        (4, "Window class (optional)"),
                    ] {
                        panel = panel.child(Label::new(label)).child(field(JumpGate::Edit, TargetKind::TextEntry,
                            self.inputs[i].focus_handle(cx),
                            Input::new(&self.inputs[i])
                                .aria_label(label)
                                .disabled(!enabled).into_any_element(), cx));
                    }
                    let selected = rule
                        .target
                        .as_ref()
                        .map(|b| b.cached_name.clone().unwrap_or_else(|| b.id.to_string()))
                        .unwrap_or_else(|| "None".into());
                    panel = panel.child(Label::new(format!("Target desktop: {selected}")));
                    if let Some(status) =
                        target_status(rule.target.as_ref(), self.desktops.as_ref())
                    {
                        panel = panel.child(Label::new(status));
                    }
                    if let Some(Ok(snapshot)) = &self.desktops {
                        for (position, desktop) in snapshot.desktops.iter().enumerate() {
                            let binding = VirtualDesktopBinding {
                                id: desktop.id.clone(),
                                cached_name: desktop.name.clone(),
                            };
                            let focus = if position == 0 { self.target_focus.clone() } else { button_focus(cx) };
                            let button = Button::new(("vd-target", position))
                                .track_focus(&focus)
                                .label(format!(
                                    "Desktop {} — {}",
                                    desktop.index,
                                    desktop.display_name()
                                ))
                                .disabled(!enabled)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.set_target(binding.clone(), cx)
                                }));
                            panel = panel.child(field(JumpGate::Edit, TargetKind::Button, focus, button.into_any_element(), cx));
                        }
                    }
                    let remove = button_focus(cx);
                    panel = panel.child(field(JumpGate::Edit, TargetKind::Button, remove.clone(),
                        Button::new("vd-remove")
                            .track_focus(&remove)
                            .label("Remove rule")
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.remove_rule(index, window, cx)
                            })).into_any_element(), cx));
                }
                panel = panel.child(field(JumpGate::Edit, TargetKind::Button, self.focus.clone(),
                    Button::new("vd-add")
                        .label("Add rule")
                        .disabled(!enabled)
                        .track_focus(&self.focus)
                        .on_click(cx.listener(|view, _, window, cx| view.add_rule(window, cx))).into_any_element(), cx));
            }
            None => {}
        }
        if self.invalid {
            panel = panel.child(Label::new("Enter a value in the indicated range."));
        }
        let save = button_focus(cx);
        let discard = button_focus(cx);
        panel = panel
            .child(field(JumpGate::Save, TargetKind::Button, save.clone(),
                Button::new(("virtual-network-save", self.kind as usize))
                    .track_focus(&save)
                    .label(format!("Save {title} Settings"))
                    .disabled(!enabled || !dirty || self.invalid)
                    .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))).into_any_element(), cx))
            .child(field(JumpGate::Discard, TargetKind::Button, discard.clone(),
                Button::new(("virtual-network-discard", self.kind as usize))
                    .track_focus(&discard)
                    .label("Discard changes")
                    .disabled(!enabled || !dirty)
                    .on_click(cx.listener(|view, _, window, cx| view.discard(window, cx))).into_any_element(), cx));
        self.jump_controls.bindings = bindings;
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        panel
    }
}

impl RootWindow {
    pub(super) fn open_virtual_network_settings(
        &mut self,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if match kind {
            Kind::Virtual => self.settings_virtual_desktop.is_some(),
            Kind::Network => self.settings_network.is_some(),
        } {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| Section::new(kind, root, host, window, cx));
        match kind {
            Kind::Virtual => self.settings_virtual_desktop = Some(view.clone()),
            Kind::Network => self.settings_network = Some(view.clone()),
        }
        let path = self.settings_path.clone();
        let workers = self.settings_save_workers.clone();
        let rule_generation = self.virtual_desktop_rules_generation;
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        view.update(cx, |view, cx| {
            view.read(path, workers, permit, revision, rule_generation, window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn virtual_network_jump_skips_disabled_controls_and_allows_invalid_discard() {
        use super::JumpGate::*;
        for gate in [Edit, Refresh, Save, Discard] {
            assert!(!gate.available(false, false, true, false));
            assert!(gate.available(true, false, true, false));
        }
        assert!(!Refresh.available(true, true, true, false));
        assert!(!Save.available(true, false, false, false));
        assert!(!Discard.available(true, false, false, false));
        assert!(!Save.available(true, false, true, true));
        assert!(Discard.available(true, false, true, true));
        assert!(Edit.available(true, true, false, true));
    }

    #[test]
    fn virtual_network_jump_replacement_rows_do_not_reuse_prior_slots() {
        use super::jump_slot;
        let original: Vec<_> = (0..15).map(|i| jump_slot(0, i).unwrap()).collect();
        let base = *original.last().unwrap();
        for index in 0..17 {
            let slot = jump_slot(base, index).unwrap();
            assert!(!original.contains(&slot));
            assert_eq!(usize::from(slot - base - 1), index);
        }
        assert_eq!(jump_slot(u16::MAX, 0), None);
        assert_eq!(jump_slot(0, usize::MAX), None);
    }

    #[test]
    fn virtual_runtime_invalidation_distinguishes_uncertain_and_failed_saves() {
        use super::{virtual_save_may_have_changed_rules, Draft, Kind, ScopedSettingsError};
        let uncertain = Err(ScopedSettingsError::CommittedUnverified("readback failed".into()));
        let failed = Err(ScopedSettingsError::Store("write failed".into()));
        let verified = Ok(Draft::Virtual(Default::default()));
        assert!(virtual_save_may_have_changed_rules(Kind::Virtual, &uncertain));
        assert!(virtual_save_may_have_changed_rules(Kind::Virtual, &verified));
        assert!(!virtual_save_may_have_changed_rules(Kind::Virtual, &failed));
        assert!(!virtual_save_may_have_changed_rules(Kind::Network, &uncertain));
    }
    use super::{Draft, Field, Kind, changes, normalize_ids, target_status, verified_draft};
    use multi_launcher::plugins::virtual_desktop::VirtualDesktopPluginSettings;
    use multi_launcher::settings::{
        NetUnit, ScopedSettingChange as Change, ScopedSettingValue as Value, Settings,
    };
    use multi_launcher::virtual_desktop::{
        VirtualDesktopBinding, VirtualDesktopCapabilities, VirtualDesktopId, VirtualDesktopInfo,
        VirtualDesktopSnapshot, rules::VirtualDesktopRule,
    };

    fn id(n: u32) -> VirtualDesktopId {
        VirtualDesktopId::parse(&format!("{n:08x}-0000-0000-0000-000000000000")).unwrap()
    }

    #[::core::prelude::v1::test]
    fn desktop_target_uses_identity_and_reports_removed_or_unavailable() {
        let binding = VirtualDesktopBinding {
            id: id(1),
            cached_name: Some("Work".into()),
        };
        let mut snapshot = VirtualDesktopSnapshot {
            desktops: vec![VirtualDesktopInfo {
                id: id(1),
                index: 2,
                name: Some("Renamed".into()),
                is_current: true,
            }],
            capabilities: VirtualDesktopCapabilities {
                enumeration: true,
                ..Default::default()
            },
        };
        assert_eq!(
            target_status(Some(&binding), Some(&Ok(snapshot.clone()))),
            None
        );
        snapshot.desktops.clear();
        assert!(
            target_status(Some(&binding), Some(&Ok(snapshot)))
                .unwrap()
                .contains("Stale target")
        );
        assert!(
            target_status(Some(&binding), Some(&Err("unavailable".into())))
                .unwrap()
                .contains("unavailable")
        );
        assert!(
            target_status(Some(&binding), None)
                .unwrap()
                .contains("Refresh")
        );
    }

    #[::core::prelude::v1::test]
    fn rules_keep_distinct_ids_and_drafts_emit_only_changed_fields() {
        let mut rules = vec![
            VirtualDesktopRule {
                id: "vd-rule-1".into(),
                ..Default::default()
            },
            VirtualDesktopRule {
                id: "vd-rule-1".into(),
                ..Default::default()
            },
            VirtualDesktopRule::default(),
        ];
        normalize_ids(&mut rules);
        let ids: std::collections::HashSet<_> = rules.iter().map(|r| r.id.clone()).collect();
        assert_eq!(ids.len(), 3);
        assert!(!ids.contains(""));
        let original = Draft::Virtual(VirtualDesktopPluginSettings {
            auto_switch_rules: rules.clone(),
            ..Default::default()
        });
        rules[1].enabled = true;
        let edited = Draft::Virtual(VirtualDesktopPluginSettings {
            auto_switch_rules: rules,
            ..Default::default()
        });
        let changes = changes(&original, &edited);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].field, Field::VirtualDesktopRules);
        assert!(super::changes(&original, &original).is_empty());
        let network = Draft::Network {
            refresh: 1.0,
            unit: NetUnit::Auto,
        };
        let edited = Draft::Network {
            refresh: 1.0,
            unit: NetUnit::Mb,
        };
        assert_eq!(
            super::changes(&network, &edited)[0].field,
            Field::NetworkUnit
        );
    }

    #[::core::prelude::v1::test]
    fn settings_footer_lost_host_releases_only_its_save_and_keeps_unverified_edits() {
        let original = Draft::Network { refresh: 1.0, unit: NetUnit::Auto };
        let edited = Draft::Network { refresh: 2.0, unit: NetUnit::Auto };
        let mut baseline = Some(original.clone());
        let mut draft = Some(edited.clone());
        let mut pending = Some(7);
        let failed = Err(super::ScopedSettingsError::CommittedUnverified("Host lost".into()));
        assert!(!super::finish_save_draft(&mut pending, 6, &mut baseline, &mut draft, &failed));
        assert_eq!(pending, Some(7));
        assert!(super::finish_save_draft(&mut pending, 7, &mut baseline, &mut draft, &failed));
        assert_eq!(pending, None);
        assert_eq!(baseline, Some(original));
        assert_eq!(draft, Some(edited));

        pending = Some(8);
        let canonical = Draft::Network { refresh: 2.0, unit: NetUnit::Mb };
        assert!(super::finish_save_draft(&mut pending, 8, &mut baseline, &mut draft, &Ok(canonical.clone())));
        assert_eq!(pending, None);
        assert_eq!(baseline, Some(canonical.clone()));
        assert_eq!(draft, Some(canonical));
    }

    #[::core::prelude::v1::test]
    fn settings_footer_virtual_readback_checks_every_changed_rule_and_timeout() {
        let mut settings = Settings::default();
        let before = Draft::Virtual(VirtualDesktopPluginSettings {
            launch_timeout_ms: 1000,
            auto_switch_rules: Vec::new(),
        });
        let mut desired = VirtualDesktopPluginSettings {
            launch_timeout_ms: 5000,
            auto_switch_rules: vec![VirtualDesktopRule {
                executable: "footer-fixture.exe".into(),
                ..Default::default()
            }],
        };
        normalize_ids(&mut desired.auto_switch_rules);
        let draft = Draft::Virtual(desired.clone());
        let pending = changes(&before, &draft);
        assert_eq!(pending.len(), 2);
        settings.plugin_settings.insert("virtual_desktop".into(), serde_json::json!(desired));
        assert_eq!(verified_draft(Kind::Virtual, &settings, &pending), Some(draft));
        desired.auto_switch_rules.clear();
        settings.plugin_settings.insert("virtual_desktop".into(), serde_json::json!(desired));
        assert_eq!(verified_draft(Kind::Virtual, &settings, &pending), None);
    }

    #[::core::prelude::v1::test]
    fn verified_network_uses_concurrent_sibling_for_editor_and_live_owner() {
        let mut settings = Settings::default();
        settings.plugin_settings.insert(
            "network".into(),
            serde_json::json!({"refresh_rate": 4.0, "unit": "mb"}),
        );
        let change = Change {
            field: Field::NetworkRefresh,
            baseline: Value::Float(1.0),
            desired: Value::Float(4.0),
        };
        assert_eq!(
            verified_draft(Kind::Network, &settings, &[change.clone()]),
            Some(Draft::Network {
                refresh: 4.0,
                unit: NetUnit::Mb
            })
        );
        settings.plugin_settings.insert(
            "network".into(),
            serde_json::json!({"refresh_rate": 5.0, "unit": "mb"}),
        );
        assert_eq!(verified_draft(Kind::Network, &settings, &[change]), None);
    }
}

// Lost-host recovery waits for the section to become idle. Retire the exact
// request on the entity before the recovered shell can display its controls.
fn finish_save_draft(
    pending: &mut Option<u64>,
    id: u64,
    baseline: &mut Option<Draft>,
    draft: &mut Option<Draft>,
    result: &Result<Draft, ScopedSettingsError>,
) -> bool {
    if *pending != Some(id) { return false; }
    *pending = None;
    if let Ok(saved) = result {
        *baseline = Some(saved.clone());
        *draft = Some(saved.clone());
    }
    true
}

impl Section {
    fn read(
        &mut self,
        path: String,
        workers: SettingsSaveWorkerRegistry,
        permit: EffectPermit,
        revision: u64,
        rule_generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = self.host.operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            revision,
            window.window_handle().window_id(),
        ) else {
            return;
        };
        self.attempt = attempt;
        let root = self.root.clone();
        let receiver = match workers.begin_scoped_preferences_read(path.clone()) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.reading = false;
                self.status = Some(error);
                return;
            }
        };
        let weak = cx.entity().downgrade();
        let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err("Settings reader ended without a snapshot.".into());
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let mut recovered_settings = None;
            let _ = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || !view.reading
                {
                    return;
                }
                let valid = view.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(
                        &receipt,
                        cx.entity_id(),
                        &view.mount,
                        view.attempt,
                    ) && root
                        .root_window
                        .is_some_and(|host| host.window_id() == window.window_handle().window_id())
                        && root.settings_path == path
                        && view.current(root, cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(settings) => {
                        let draft = persisted_draft(view.kind, &settings);
                        view.baseline = Some(draft.clone());
                        view.draft = Some(draft);
                        view.sync_inputs(window, cx);
                        if view.kind == Kind::Virtual { recovered_settings = Some(settings); }
                    }
                    Err(error) => {
                        view.status =
                            Some(format!("Could not read {} Settings: {error}", view.title()))
                    }
                }
                cx.notify();
            });
            if let (Some(root), Some(settings)) = (root.upgrade(), recovered_settings) {
                let _ = root.update(cx, |root, cx| root.recover_virtual_desktop_rules(rule_generation, &path, &settings, cx));
            }
        })
        .detach();
    }

    fn prepare_save(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Vec<Change>, u64, settings_editor::SettingsOperationReceipt)> {
        if self.busy()
            || self.invalid
            || !self.mount.is_current()
            || !self.dirty()
            || window.has_active_dialog(cx)
        {
            return None;
        }
        let changes = changes(self.baseline.as_ref()?, self.draft.as_ref()?);
        if changes.is_empty() {
            return None;
        }
        let root = self.root.upgrade()?;
        let state = root.read(cx);
        let window_id = window.window_handle().window_id();
        if !state.settings_editor.open
            || state.restart_admission.is_fenced()
            || !window.is_window_active()
            || !state.settings_interaction_current(window, cx)
            || !state
                .settings_editor
                .shell_receipt()
                .is_some_and(|shell| state.settings_shell_host_current(&shell, window_id, cx))
            || !self.current(state, cx.entity_id())
        {
            return None;
        }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = state.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window_id,
            cx,
        )?;
        Some((changes, attempt, receipt))
    }

    fn settle_save(
        &mut self,
        id: u64,
        result: Result<Draft, ScopedSettingsError>,
        cx: &mut Context<Self>,
    ) -> Option<Draft> {
        if !finish_save_draft(&mut self.pending, id, &mut self.baseline, &mut self.draft, &result) {
            return None;
        }
        self.status = Some(match &result {
            Ok(_) => {
                self.jump_controls.invalidate();
                self.sync_saved_inputs = true;
                format!("{} Settings saved.", self.title())
            }
            Err(ScopedSettingsError::CommittedUnverified(_)) => "Settings were written but could not be verified. Cancel Settings and reload before retrying.".into(),
            Err(error) => format!("Could not save {} Settings: {error}", self.title()),
        });
        cx.notify();
        result.ok()
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::Participant>, String> {
        if self.invalid {
            return Err(match self.kind {
                Kind::Virtual => "Virtual Desktop launch timeout must be 1000 to 30000 milliseconds.",
                Kind::Network => "Network refresh rate must be 0.1 to 60 seconds.",
            }.into());
        }
        if !self.dirty() { return Ok(None); }
        let (changes, attempt, receipt) = self.prepare_save(window, cx).ok_or(WAIT)?;
        let kind = self.kind;
        let root = self.root.clone();
        let path = root.upgrade().ok_or(WAIT)?.read(cx).settings_path.clone();
        let request = std::rc::Rc::new(std::cell::Cell::new(None));
        let frozen_request = request.clone();
        let freeze = cx.entity();
        let current = freeze.clone();
        let settle = freeze.clone();
        let checking = receipt.clone();
        let expected = changes.clone();
        let canonical = std::rc::Rc::new(std::cell::Cell::new(None));
        let readback = canonical.clone();
        Ok(Some(settings_footer::Participant {
            changes: changes.clone(),
            readback: Some(Box::new(move |settings| {
                let draft = verified_draft(kind, settings, &expected)
                    .ok_or("Virtual Desktop or Network Settings changed after saving.")?;
                readback.set(Some(draft));
                Ok(())
            })),
            freeze: Box::new(move |token, cx| {
                frozen_request.set(Some(token.id()));
                freeze.update(cx, |view, cx| {
                    view.attempt = attempt;
                    view.pending = Some(token.id());
                    view.status = None;
                    cx.notify();
                });
            }),
            current: Box::new(move |id, cx| {
                let view = current.read(cx);
                view.pending == Some(id)
                    && view.root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        root.settings_operation_session_current(&checking, current.entity_id(), &view.mount, view.attempt)
                            && view.current(root, current.entity_id())
                    })
            }),
            settle: Box::new(move |result, cx, _| {
                let result = result.and_then(|ack| {
                    canonical.take().filter(|_| settings_actions::ack_matches(&changes, &ack))
                        .ok_or_else(|| ScopedSettingsError::CommittedUnverified("Unexpected acknowledgement.".into()))
                });
                let invalidate = virtual_save_may_have_changed_rules(kind, &result);
                let saved = settle.update(cx, |view, cx| {
                    if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt) {
                        return None;
                    }
                    view.settle_save(request.get()?, result, cx)
                });
                let _ = root.update(cx, |root, cx| {
                    if root.settings_path != path { return; }
                    if let Some(draft) = saved {
                        root.apply_virtual_network_draft(draft, cx);
                    } else if invalidate {
                        root.invalidate_virtual_desktop_rules(cx);
                    }
                });
            }),
            abort: Box::new(|_| {}),
        }))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((changes, attempt, receipt)) = self.prepare_save(window, cx) else { return; };
        let kind = self.kind;
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let Some(permit) = state.restart_admission.admit() else { return; };
        let workers = state.settings_save_workers.clone();
        let path = state.settings_path.clone();
        let (receiver, token) =
            match workers.begin_scoped_preferences_save(path.clone(), changes.clone()) {
                Ok(result) => result,
                Err(error) => {
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
            };
        self.attempt = attempt;
        self.pending = Some(token.id());
        self.status = None;
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        let section = cx.entity_id();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => break Err(ScopedSettingsError::CommittedUnverified("Settings writer ended without an acknowledgement.".into())),
                    Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                }
            };
            // A sparse save can merge a concurrently changed sibling. Read the
            // canonical pair before updating either the editor or live owner.
            let result = match result {
                Ok(ack) if settings_actions::ack_matches(&changes, &ack) => {
                    match workers.begin_scoped_preferences_read(path.clone()) {
                        Ok(receiver) => {
                            let snapshot = loop {
                                match receiver.try_recv() {
                                    Ok(result) => break result,
                                    Err(TryRecvError::Disconnected) => break Err("Settings reader ended without a snapshot.".into()),
                                    Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                                }
                            };
                            match snapshot {
                                Ok(settings) => verified_draft(kind, &settings, &changes)
                                    .ok_or_else(|| ScopedSettingsError::CommittedUnverified("Settings changed after saving.".into())),
                                Err(error) => Err(ScopedSettingsError::CommittedUnverified(error)),
                            }
                        }
                        Err(error) => Err(ScopedSettingsError::CommittedUnverified(error)),
                    }
                }
                Ok(_) => Err(ScopedSettingsError::CommittedUnverified("Unexpected acknowledgement.".into())),
                Err(error) => Err(error),
            };
            workers.acknowledge_boolean_preference_save(token.id());
            let may_have_changed_rules = virtual_save_may_have_changed_rules(kind, &result);
            let uncertain_virtual = kind == Kind::Virtual && matches!(&result, Err(ScopedSettingsError::CommittedUnverified(_)));
            let verified_virtual = kind == Kind::Virtual && result.is_ok();
            let Some(entity) = weak.upgrade() else {
                if uncertain_virtual || verified_virtual {
                    if let Some(root) = root.upgrade() {
                        let _ = root.update(cx, |root, cx| {
                            if root.settings_path == path { root.invalidate_virtual_desktop_rules(cx); }
                        });
                    }
                }
                return;
            };
            let mut saved = None;
            let _ = entity.update(cx, |view, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || view.pending != Some(token.id()) { return; }
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(&receipt, cx.entity_id(), &view.mount, view.attempt)
                        && view.current(root, section)
                });
                if !valid {
                    view.pending = None;
                    cx.notify();
                    return;
                }
                saved = view.settle_save(token.id(), result, cx);
            });
            if may_have_changed_rules && (uncertain_virtual || (verified_virtual && saved.is_none())) {
                if let Some(root) = root.upgrade() {
                    let _ = root.update(cx, |root, cx| {
                        if root.settings_path == path { root.invalidate_virtual_desktop_rules(cx); }
                    });
                }
            }
            if let (Some(draft), Some(root)) = (saved, root.upgrade()) {
                let _ = root.update(cx, |root, cx| root.apply_virtual_network_draft(draft, cx));
            }
        }).detach();
        cx.notify();
    }
}
