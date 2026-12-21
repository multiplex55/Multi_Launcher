//! Inline Radial Settings mounted in the common Settings window.
use super::*;
use gpui_kit::base::{Checkbox, CheckboxState};
use multi_launcher::radial::model::{InteractionMode, MenuId, RadialSafetyPolicy, SubmenuPresentation, TooltipScope, TriggerScope};
use multi_launcher::radial::model::{RadialDocument, RadialFeatureSettings};
use std::sync::Arc;
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsError, Settings, SettingsBooleanSaveToken, SubmenuMigrationState,
    SubmenuPresentationMigrationReceipt,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Values {
    enabled: bool,
    shared: bool,
    threshold: u64,
    menu: Option<MenuId>,
    interaction: InteractionMode,
    submenu: SubmenuPresentation,
    safety: RadialSafetyPolicy,
    global_inputs: bool,
    input_scope: TriggerScope,
    scope: TooltipScope,
    delay: u64,
    diagnostics: bool,
}
impl Values {
    fn set_global_inputs(&mut self, enabled: bool) {
        let was_enabled = self.global_inputs;
        self.global_inputs = enabled;
        if was_enabled && !enabled { self.input_scope = TriggerScope::MenuLocal; }
    }
    fn radial(&self) -> RadialFeatureSettings {
        RadialFeatureSettings {
            enabled: self.enabled, shared_tap_hold: self.shared, hold_threshold_ms: self.threshold,
            default_menu_id: self.menu.clone(), default_interaction: self.interaction,
            default_submenu_presentation: self.submenu, safety_policy: self.safety,
            global_item_inputs: self.global_inputs, default_item_input_scope: self.input_scope,
            tooltip_scope: self.scope, tooltip_delay_ms: self.delay,
            show_expected_layout_diagnostics: self.diagnostics,
        }
    }
    fn apply_changes(&self, baseline: &Self, radial: &mut RadialFeatureSettings) {
        macro_rules! apply {
            ($member:ident, $field:ident) => {
                if self.$member != baseline.$member { radial.$field = self.$member.clone(); }
            };
        }
        apply!(enabled, enabled);
        apply!(shared, shared_tap_hold);
        apply!(threshold, hold_threshold_ms);
        apply!(menu, default_menu_id);
        apply!(interaction, default_interaction);
        apply!(submenu, default_submenu_presentation);
        apply!(safety, safety_policy);
        apply!(global_inputs, global_item_inputs);
        apply!(input_scope, default_item_input_scope);
        apply!(scope, tooltip_scope);
        apply!(delay, tooltip_delay_ms);
        apply!(diagnostics, show_expected_layout_diagnostics);
    }
    fn from_settings(settings: &Settings) -> Self {
        Self {
            enabled: settings.radial.enabled,
            shared: settings.radial.shared_tap_hold,
            threshold: settings.radial.hold_threshold_ms,
            menu: settings.radial.default_menu_id.clone(),
            interaction: settings.radial.default_interaction,
            submenu: settings.radial.default_submenu_presentation,
            safety: settings.radial.safety_policy,
            global_inputs: settings.radial.global_item_inputs,
            input_scope: settings.radial.default_item_input_scope,
            scope: settings.radial.tooltip_scope,
            delay: settings.radial.tooltip_delay_ms,
            diagnostics: settings.radial.show_expected_layout_diagnostics,
        }
    }
    fn with_delay_text(mut self, text: &str, baseline: &Self) -> Option<Self> {
        self.delay = text.trim().parse().ok()?;
        (self.delay <= multi_launcher::radial::settings::MAX_TOOLTIP_DELAY_MS
            || (!self.enabled && self.delay == baseline.delay))
            .then_some(self)
    }
    fn differs_from(&self, baseline: &Self, delay_text: &str, threshold_text: &str) -> bool {
        let mut comparable = self.clone();
        comparable.delay = baseline.delay;
        comparable.threshold = baseline.threshold;
        comparable != *baseline || delay_text.trim().parse::<u64>().ok() != Some(baseline.delay)
            || threshold_text.trim().parse::<u64>().ok() != Some(baseline.threshold)
    }
    fn changes(&self, desired: &Self) -> Vec<Change> {
        [
            (Field::RadialEnabled, Value::Bool(self.enabled), Value::Bool(desired.enabled)),
            (Field::RadialSharedTapHold, Value::Bool(self.shared), Value::Bool(desired.shared)),
            (Field::RadialHoldThreshold, Value::Milliseconds(self.threshold), Value::Milliseconds(desired.threshold)),
            (Field::RadialDefaultMenu, Value::RadialMenu(self.menu.clone()), Value::RadialMenu(desired.menu.clone())),
            (Field::RadialDefaultInteraction, Value::RadialInteraction(self.interaction), Value::RadialInteraction(desired.interaction)),
            (Field::RadialSubmenuPresentation, Value::RadialSubmenu(self.submenu), Value::RadialSubmenu(desired.submenu)),
            (Field::RadialSafetyPolicy, Value::RadialSafety(self.safety), Value::RadialSafety(desired.safety)),
            (Field::RadialGlobalItemInputs, Value::Bool(self.global_inputs), Value::Bool(desired.global_inputs)),
            (Field::RadialDefaultItemInputScope, Value::RadialInputScope(self.input_scope), Value::RadialInputScope(desired.input_scope)),
            (
                Field::RadialTooltipScope,
                Value::TooltipScope(self.scope),
                Value::TooltipScope(desired.scope),
            ),
            (
                Field::RadialTooltipDelay,
                Value::Milliseconds(self.delay),
                Value::Milliseconds(desired.delay),
            ),
            (
                Field::RadialExpectedLayoutDiagnostics,
                Value::Bool(self.diagnostics),
                Value::Bool(desired.diagnostics),
            ),
        ]
        .into_iter()
        .filter(|(_, baseline, desired)| baseline != desired)
        .map(|(field, baseline, desired)| Change {
            field,
            baseline,
            desired,
        })
        .collect()
    }
}
pub(super) const WAIT: &str = "Wait for Radial Settings to finish.";

fn read_document(profile: &multi_launcher::platform::app_data::AppDataRoot) -> Result<Arc<RadialDocument>, String> {
    use multi_launcher::radial::store::{CandidateState, RadialStore, StoreError};
    let store = RadialStore::new(profile).map_err(|error| error.to_string())?;
    match store.reload() {
        Ok(document) => Ok(document),
        Err(StoreError::Candidate(CandidateState::Missing | CandidateState::Empty)) => store.snapshot().map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

#[derive(Clone)]
struct RestoreOffer {
    receipt: SubmenuPresentationMigrationReceipt,
    mount: utility_mount::MountReceipt,
    generation: u64,
}

impl RestoreOffer {
    fn current(&self, pending: Option<&Self>, receipt: Option<&SubmenuPresentationMigrationReceipt>, mount: &utility_mount::MountReceipt) -> bool {
        self.mount.is_current() && self.mount.matches(mount)
            && self.receipt.state == SubmenuMigrationState::Applied
            && receipt == Some(&self.receipt)
            && pending.is_some_and(|pending| pending.generation == self.generation
                && pending.mount.matches(&self.mount) && pending.receipt == self.receipt)
    }
}

pub(super) struct RadialSettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    baseline: Option<Values>,
    draft: Option<Values>,
    reading: bool,
    unverified: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
    focus: [FocusHandle; 13],
    threshold_input: Entity<InputState>,
    _threshold_subscription: Subscription,
    menus: Vec<(MenuId, String)>,
    document_default: Option<MenuId>,
    launcher_hotkey: Option<String>,
    validation: Option<(Arc<RadialDocument>, Vec<(String, String)>)>,
    validating: bool,
    migration: Option<SubmenuPresentationMigrationReceipt>,
    restore_confirmation: Option<RestoreOffer>,
    restore_generation: u64,
    restoring: bool,
    delay_input: Entity<InputState>,
    _delay_subscription: Subscription,
}

impl RadialSettings {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let delay_input = cx.new(|cx| InputState::new(window, cx).placeholder("0–5000"));
        let threshold_input = cx.new(|cx| InputState::new(window, cx).placeholder("100–2000"));
        let threshold_subscription = cx.subscribe(&threshold_input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        let subscription = cx.subscribe(&delay_input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            baseline: None,
            draft: None,
            reading: true,
            unverified: false,
            pending: None,
            status: None,
            focus: std::array::from_fn(|_| cx.focus_handle()),
            delay_input,
            _delay_subscription: subscription,
            threshold_input,
            _threshold_subscription: threshold_subscription,
            menus: Vec::new(),
            document_default: None,
            launcher_hotkey: None,
            validation: None,
            validating: false,
            migration: None,
            restore_confirmation: None,
            restore_generation: 0,
            restoring: false,
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.validating || self.restoring || self.pending.is_some()
    }

    pub(super) fn can_focus(&self) -> bool {
        self.mount.is_current() && !self.reading
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.baseline.as_ref()
            .zip(self.draft.as_ref())
            .is_some_and(|(baseline, draft)| {
                draft.differs_from(baseline, &self.delay_input.read(cx).value(), &self.threshold_input.read(cx).value())
            })
    }

    pub(super) fn focus_control(
        &self,
        target: settings_navigation::Target,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !self.can_focus() {
            return false;
        }
        let mut index = match target {
            settings_navigation::Target::RadialScope => 0,
            settings_navigation::Target::RadialDelay => 1,
            settings_navigation::Target::RadialDiagnostics => 2,
            settings_navigation::Target::RadialEnabled => 3,
            settings_navigation::Target::RadialShared => 4,
            settings_navigation::Target::RadialThreshold => 5,
            settings_navigation::Target::RadialMenu => 6,
            settings_navigation::Target::RadialInteraction => 7,
            settings_navigation::Target::RadialSubmenu => 8,
            settings_navigation::Target::RadialSafety => 9,
            settings_navigation::Target::RadialGlobalInputs => 10,
            settings_navigation::Target::RadialInputScope => 11,
            settings_navigation::Target::RadialRestoreSubmenu => 12,
            _ => return false,
        };
        if let Some(draft) = &self.draft {
            if !draft.enabled && index != 3 && index != 12 { index = 3; }
            else if index == 11 && !draft.global_inputs && draft.input_scope == TriggerScope::Global { index = 10; }
            else if index == 6 && self.document_default.is_none() { index = 3; }
        }
        if index == 12 && !self.migration.as_ref().is_some_and(|receipt| receipt.state == SubmenuMigrationState::Applied) {
            index = 3;
        }
        if index == 5 {
            self.threshold_input.focus_handle(cx).focus(window, cx);
        } else if index == 1 {
            self.delay_input.focus_handle(cx).focus(window, cx);
        } else {
            self.focus[index].focus(window, cx);
        }
        true
    }

    pub(super) fn retire(&mut self) {
        self.owner.retire();
    }

    pub(super) fn read(
        &mut self,
        path: String,
        workers: SettingsSaveWorkerRegistry,
        permit: EffectPermit,
        visibility_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = self.host.operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            visibility_revision,
            window.window_handle().window_id(),
        ) else {
            return;
        };
        self.attempt = attempt;
        let receiver = match workers.begin_scoped_preferences_read(path.clone()) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.reading = false;
                self.status = Some(error);
                return;
            }
        };
        self.reading = true;
        self.status = None;
        let host_window = window.window_handle();
        let weak = cx.entity().downgrade();
        let profile = self.root.upgrade().map(|root| root.read(cx).app_data_root.clone());
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err("Radial Settings reader ended without a snapshot.".into());
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            let settings_for_validation = result.as_ref().ok().cloned();
            let menu_result = cx.background_executor().spawn(async move {
                let profile = profile.ok_or_else(|| "Settings profile is unavailable.".to_owned())?;
                let document = read_document(&profile)?;
                let reserved = settings_for_validation.ok_or_else(|| "Settings unavailable.".to_owned())
                    .and_then(|settings| invocation_reconfigure::radial_settings_reserved_hotkeys(&profile, &settings));
                Ok::<_, String>((document, reserved))
            }).await;
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host_window, &entity, cx, |view, window, cx| {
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
                        && root
                            .settings_radial
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(settings) => {
                        view.migration = settings.radial_submenu_migration.clone();
                        view.launcher_hotkey = settings.hotkey.clone();
                        let value = Values::from_settings(&settings);
                        view.baseline = Some(value.clone());
                        view.draft = Some(value.clone());
                        view.delay_input.update(cx, |input, cx| {
                            input.set_value(value.delay.to_string(), window, cx)
                        });
                        view.threshold_input.update(cx, |input, cx| input.set_value(value.threshold.to_string(), window, cx));
                        match menu_result {
                            Ok((document, reserved)) => {
                                view.document_default = Some(document.default_menu_id.clone());
                                view.menus = document.menus.iter().map(|menu| (menu.id.clone(), menu.name.clone())).collect();
                                match reserved {
                                    Ok(reserved) => view.validation = Some((document, reserved)),
                                    Err(error) => view.status = Some(format!("Could not check radial hotkeys: {error}")),
                                }
                            }
                            Err(error) => view.status = Some(format!("Could not read radial menus: {error}")),
                        }
                    }
                    Err(error) => {
                        view.status = Some(format!("Could not read Radial Settings: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn preview(
        &mut self,
        update: impl FnOnce(&mut Values),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.unverified
            || !self.mount.is_current()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        if !state.settings_interaction_current(window, cx)
            || state.restart_admission.is_fenced()
            || state
                .settings_radial
                .as_ref()
                .is_none_or(|current| current.entity_id() != cx.entity_id())
            || !state
                .settings_editor
                .section_expanded(settings_editor::MainSection::Radial)
        {
            return;
        }
        if let Some(draft) = &mut self.draft {
            update(draft);
        }
        self.status = None;
        cx.notify();
    }

    fn desired(&self, cx: &App) -> Option<Values> {
        let baseline = self.baseline.as_ref()?;
        let mut desired = self.draft.clone()?
            .with_delay_text(&self.delay_input.read(cx).value(), baseline)?;
        desired.threshold = self.threshold_input.read(cx).value().trim().parse().ok()?;
        use multi_launcher::radial::settings::{MIN_HOLD_THRESHOLD_MS, MAX_HOLD_THRESHOLD_MS};
        if !(MIN_HOLD_THRESHOLD_MS..=MAX_HOLD_THRESHOLD_MS).contains(&desired.threshold)
            && (desired.enabled || desired.threshold != baseline.threshold) { return None; }
        if desired.enabled && !desired.global_inputs && desired.input_scope == TriggerScope::Global { return None; }
        if desired.enabled && self.document_default.is_some() {
            if let Some(menu) = &desired.menu {
                if !self.menus.iter().any(|(id, _)| id == menu) { return None; }
            }
        }
        Some(desired)
    }

    fn restore_available(&self, cx: &App) -> bool {
        !self.busy() && !self.unverified && self.mount.is_current()
            && self.draft.is_some() && !self.dirty(cx)
            && self.migration.as_ref().is_some_and(|receipt| receipt.state == SubmenuMigrationState::Applied)
    }

    fn request_restore(
        &mut self,
        displayed: SubmenuPresentationMigrationReceipt,
        mount: utility_mount::MountReceipt,
        confirmation: Option<RestoreOffer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.restore_available(cx) || !window.is_window_active() || window.has_active_dialog(cx) {
            return;
        }
        if !mount.is_current() || !mount.matches(&self.mount) || self.migration.as_ref() != Some(&displayed) {
            return;
        }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let window_id = window.window_handle().window_id();
        if !state.settings_editor.open || state.restart_admission.is_fenced()
            || !state.settings_interaction_current(window, cx)
            || !state.settings_editor.shell_receipt().is_some_and(|shell| state.settings_shell_host_current(&shell, window_id, cx))
            || state.settings_radial.as_ref().is_none_or(|view| view.entity_id() != cx.entity_id())
            || !state.settings_editor.section_expanded(settings_editor::MainSection::Radial)
        { return; }
        let Some(confirmation) = confirmation else {
            self.restore_generation = self.restore_generation.wrapping_add(1).max(1);
            self.restore_confirmation = Some(RestoreOffer {
                receipt: displayed,
                mount,
                generation: self.restore_generation,
            });
            cx.notify();
            return;
        };
        if !confirmation.current(self.restore_confirmation.as_ref(), self.migration.as_ref(), &self.mount) { return; }
        let expected = confirmation.receipt;
        let Some(permit) = state.restart_admission.admit() else { return; };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(session) = state.capture_settings_operation(cx.entity_id(), self.mount.clone(), attempt, window_id, cx) else { return; };
        let profile = state.app_data_root.clone();
        let path = state.settings_path.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let result = (|| {
                let store = multi_launcher::radial::store::RadialStore::new(&profile).map_err(|error| error.to_string())?;
                store.reload().map_err(|error| error.to_string())?;
                multi_launcher::radial::submenu_migration::restore_checked(&store, &path, &expected)
            })();
            // A failed operation may have durably prepared or completed part of
            // the undo. Read both owners again before offering another action.
            let current = Settings::read_current(&path).map_err(|error| error.to_string())
                .and_then(|settings| read_document(&profile).map(|document| (settings, document)));
            (result, current)
        });
        self.attempt = attempt;
        self.restoring = true;
        self.restore_confirmation = None;
        self.status = None;
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        let host_window = window.window_handle();
        cx.spawn(async move |_, cx| {
            let (result, current) = task.await;
            let Some(entity) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host_window, &entity, cx, |view, window, cx| {
                if !session.session_current(cx.entity_id(), &view.mount, view.attempt) { return; }
                view.restoring = false;
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(&session, cx.entity_id(), &view.mount, view.attempt)
                        && root.settings_radial.as_ref().is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid { return; }
                match current {
                    Ok((settings, document)) => {
                        view.migration = settings.radial_submenu_migration.clone();
                        let value = Values::from_settings(&settings);
                        view.baseline = Some(value.clone());
                        view.draft = Some(value.clone());
                        view.delay_input.update(cx, |input, cx| input.set_value(value.delay.to_string(), window, cx));
                        view.threshold_input.update(cx, |input, cx| input.set_value(value.threshold.to_string(), window, cx));
                        view.document_default = Some(document.default_menu_id.clone());
                        view.menus = document.menus.iter().map(|menu| (menu.id.clone(), menu.name.clone())).collect();
                        if let Some((_, reserved)) = &view.validation {
                            view.validation = Some((document, reserved.clone()));
                        }
                        view.status = Some(match result {
                            Ok(outcome) => {
                                let notice = outcome.notice.as_deref().unwrap_or("Radial submenu restore finished.");
                                if view.migration.as_ref().is_some_and(|receipt| receipt.state == SubmenuMigrationState::Undone) {
                                    format!("{notice} Restart to apply changes.")
                                } else { notice.to_owned() }
                            }
                            Err(error) => format!("Could not complete radial submenu restore: {error}"),
                        });
                    }
                    Err(error) => {
                        view.unverified = true;
                        view.status = Some(format!("Could not verify radial submenu restore: {error}. Close Settings and restart to recover."));
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.unverified || !self.mount.is_current() || !self.dirty(cx)
            || !window.is_window_active() || window.has_active_dialog(cx) { return; }
        let (Some(baseline), Some(desired)) = (self.baseline.clone(), self.desired(cx)) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let window_id = window.window_handle().window_id();
        if !state.settings_editor.open || state.restart_admission.is_fenced()
            || !state.settings_interaction_current(window, cx)
            || !state.settings_editor.shell_receipt().is_some_and(|shell| state.settings_shell_host_current(&shell, window_id, cx))
            || state.settings_radial.as_ref().is_none_or(|view| view.entity_id() != cx.entity_id()) { return; }
        let Some(permit) = state.restart_admission.admit() else { return; };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = state.capture_settings_operation(cx.entity_id(), self.mount.clone(), attempt, window_id, cx) else { return; };
        let profile = state.app_data_root.clone();
        let path = state.settings_path.clone();
        let requested = desired.clone();
        let task = cx.background_executor().spawn(async move {
            let mut settings = Settings::read_current(&path).map_err(|error| error.to_string())?;
            desired.apply_changes(&baseline, &mut settings.radial);
            let document = if settings.radial.enabled { read_document(&profile)? }
                else { read_document(&profile).unwrap_or_else(|_| Arc::new(RadialDocument::starter())) };
            let reserved = if settings.radial.enabled {
                invocation_reconfigure::radial_settings_reserved_hotkeys(&profile, &settings)?
            } else { Vec::new() };
            let issues = multi_launcher::radial::settings::validate(&settings.radial, &document, &reserved);
            Ok::<_, String>((document, reserved, issues))
        });
        self.attempt = attempt;
        self.validating = true;
        self.status = None;
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        let host_window = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(entity) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host_window, &entity, cx, |view, window, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt) { return; }
                view.validating = false;
                let valid = root.upgrade().is_some_and(|root| root.read(cx)
                    .settings_operation_session_current(&receipt, cx.entity_id(), &view.mount, view.attempt));
                if !valid { return; }
                match result {
                    Ok((document, reserved, issues)) => {
                        view.validation = Some((document, reserved));
                        if let Some(issue) = issues.first() { view.status = Some(issue.message.clone()); }
                        else if view.desired(cx).as_ref() == Some(&requested) { view.save_verified(window, cx); }
                    }
                    Err(error) => view.status = Some(format!("Could not check radial hotkeys: {error}")),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn save_verified(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.unverified
            || !self.mount.is_current()
            || !self.dirty(cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let (Some(baseline), Some(desired)) = (self.baseline.as_ref(), self.desired(cx)) else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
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
            || state
                .settings_radial
                .as_ref()
                .is_none_or(|view| view.entity_id() != cx.entity_id())
        {
            return;
        }
        let Some(permit) = state.restart_admission.admit() else {
            return;
        };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = state.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window_id,
            cx,
        ) else {
            return;
        };
        let workers = state.settings_save_workers.clone();
        let path = state.settings_path.clone();
        let changes = baseline.changes(&desired);
        let (receiver, token) =
            match workers.begin_scoped_preferences_save(path.clone(), changes.clone()) {
                Ok(value) => value,
                Err(error) => {
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
            };
        self.attempt = attempt;
        self.pending = Some(token.clone());
        self.status = None;
        let expected = changes
            .iter()
            .map(|change| (change.field, change.desired.clone()))
            .collect::<Vec<_>>();
        let workers_done = workers.clone();
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        let section = cx.entity_id();
        let host_window = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => break Err(ScopedSettingsError::CommittedUnverified("Settings writer ended without an acknowledgement.".into())),
                    Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                }
            };
            workers_done.acknowledge_boolean_preference_save(token.id());
            #[cfg(windows)]
            if matches!(&result, Ok(ack) if ack.values == expected) {
                if let Some(root) = root.upgrade() {
                    root.update(cx, |root, _| root.radial_runtime.request_radial_settings_reload());
                }
            }
            let Some(entity) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host_window, &entity, cx, |view, window, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || view.pending.as_ref().is_none_or(|pending| pending.id() != token.id()) { return; }
                view.pending = None;
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(&receipt, cx.entity_id(), &view.mount, view.attempt)
                        && root.settings_radial.as_ref().is_some_and(|current| current.entity_id() == section)
                });
                if !valid { return; }
                match result {
                    Ok(ack) if ack.values == expected => {
                        view.baseline = Some(desired.clone());
                        view.delay_input.update(cx, |input, cx| input.set_value(desired.delay.to_string(), window, cx));
                        view.threshold_input.update(cx, |input, cx| input.set_value(desired.threshold.to_string(), window, cx));
                        view.status = Some("Radial Settings saved. Applying to the running launcher.".into());

                    }
                    Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_)) => {
                        view.unverified = true;
                        view.status = Some("Radial Settings may have been written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.".into());
                    }
                    Err(error) => view.status = Some(format!("Could not save Radial Settings: {error}")),
                }
                cx.notify();
            });

        }).detach();
        cx.notify();
    }
}

impl Render for RadialSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled =
            !self.busy() && !self.unverified && self.mount.is_current() && self.draft.is_some();
        let mut panel = div().id("settings-radial").flex().flex_col().gap_2();
        if let Some(draft) = self.draft.clone() {
            macro_rules! check {
                ($id:literal, $label:literal, $member:ident, $available:expr, $index:literal) => {{
                    let owner = cx.weak_entity();
                    Checkbox::new($id).checked(draft.$member).disabled(!$available)
                        .track_focus(&self.focus[$index])
                        .on_change(move |state, _, window, app| {
                            let _ = owner.update(app, |view, cx| view.preview(|draft| {
                                draft.$member = state == CheckboxState::Checked;
                            }, window, cx));
                        }).child(Label::new($label))
                }};
            }
            macro_rules! choices {
                ($label:literal, $member:ident, $index:literal, $options:expr) => {{
                    panel = panel.child(Label::new($label));
                    for (index, (value, label)) in $options.into_iter().enumerate() {
                        let mut button = Button::new(($label, index)).small()
                            .label(if draft.$member == value { format!("✓ {label}") } else { label.to_owned() })
                            .disabled(!enabled || !draft.enabled)
                            .on_click(cx.listener(move |view, _, window, cx| view.preview(|draft| draft.$member = value, window, cx)));
                        if draft.$member == value { button = button.track_focus(&self.focus[$index]); }
                        panel = panel.child(button);
                    }
                }};
            }
            panel = panel.child(check!("radial-enabled", "Enable radial menus", enabled, enabled, 3));
            panel = panel.child(check!("radial-shared-tap-hold", "Share the launcher hotkey between tap and hold", shared, enabled && draft.enabled, 4));
            panel = panel.child(Label::new(if draft.shared {
                "Release before the threshold to toggle the launcher. Crossing the threshold opens the radial menu; releasing afterward never also toggles the launcher."
            } else {
                "Legacy timing: the launcher hotkey toggles immediately; named radial commands and configured direct triggers remain available."
            }));
            panel = panel.child(Label::new("Hold threshold (ms)"))
                .child(Input::new(&self.threshold_input).disabled(!enabled || !draft.enabled).aria_label("Hold threshold (ms)"));
            panel = panel.child(Label::new("Default menu"));
            let mut menus = vec![(None, format!("Document default ({})", self.document_default.as_ref().map(MenuId::as_str).unwrap_or("unavailable")))];
            menus.extend(self.menus.iter().map(|(id, name)| (Some(id.clone()), format!("{name} ({id})"))));
            if let Some(id) = &draft.menu {
                if !self.menus.iter().any(|(menu, _)| menu == id) {
                    menus.push((Some(id.clone()), format!("Missing menu ({id})")));
                }
            }
            for (index, (value, label)) in menus.into_iter().enumerate() {
                let selected = draft.menu == value;
                let mut button = Button::new(("radial-default-menu", index)).small()
                    .label(if selected { format!("✓ {label}") } else { label })
                    .disabled(!enabled || !draft.enabled || self.document_default.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| view.preview(|draft| draft.menu = value.clone(), window, cx)));
                if selected { button = button.track_focus(&self.focus[6]); }
                panel = panel.child(button);
            }
            choices!("New menu interaction", interaction, 7, [
                (InteractionMode::StickyClick, "Sticky click"), (InteractionMode::ReleaseToSelect, "Release to select"),
                (InteractionMode::HoldAndClick, "Hold and click")]);
            panel = panel.child(Label::new("Sticky click keeps the tree available for repeated choices; release-to-select activates on release, and hold-and-click requires an explicit click."));
            choices!("New-menu default submenu behavior", submenu, 8, [
                (SubmenuPresentation::Cascade, "Cascade"), (SubmenuPresentation::SameCenter, "Same center")]);
            choices!("Destructive action safety", safety, 9, [
                (RadialSafetyPolicy::InheritLauncher, "Use launcher setting"),
                (RadialSafetyPolicy::AlwaysConfirmDestructive, "Always confirm destructive radial actions")]);
            let owner = cx.weak_entity();
            panel = panel.child(Checkbox::new("radial-global-inputs").checked(draft.global_inputs)
                .disabled(!enabled || !draft.enabled).track_focus(&self.focus[10])
                .on_change(move |state, _, window, app| {
                    let _ = owner.update(app, |view, cx| view.preview(|draft| {
                        draft.set_global_inputs(state == CheckboxState::Checked);
                    }, window, cx));
                }).child(Label::new("Allow process-wide radial item shortcuts and hotstrings")));
            panel = panel.child(Label::new("New item input scope"));
            for (index, (value, label)) in [(TriggerScope::MenuLocal, "Current menu only"), (TriggerScope::Global, "Process-wide")].into_iter().enumerate() {
                let mut button = Button::new(("radial-input-scope", index)).small()
                    .label(if draft.input_scope == value { format!("✓ {label}") } else { label.to_owned() })
                    .disabled(!enabled || !draft.enabled || (value == TriggerScope::Global && !draft.global_inputs))
                    .on_click(cx.listener(move |view, _, window, cx| view.preview(|draft| draft.input_scope = value, window, cx)));
                if draft.input_scope == value { button = button.track_focus(&self.focus[11]); }
                panel = panel.child(button);
            }
            panel = panel.child(Label::new(format!("Current shared trigger: {} ({})", self.launcher_hotkey.as_deref().unwrap_or("Unconfigured"),
                if draft.shared { "tap launcher / hold radial" } else { "legacy launcher timing" })));
            panel = panel.child(Label::new("Full-label tooltip scope"));
            for (index, (scope, label)) in [
                (TooltipScope::Off, "Off"),
                (TooltipScope::TruncatedOnly, "Truncated labels only"),
                (TooltipScope::AllCells, "All cells"),
            ]
            .into_iter()
            .enumerate()
            {
                let mut button = Button::new(("radial-tooltip-scope", index))
                    .small()
                    .label(if draft.scope == scope {
                        format!("✓ {label}")
                    } else {
                        label.to_owned()
                    })
                    .disabled(!enabled || !draft.enabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.preview(|draft| draft.scope = scope, window, cx)
                    }));
                if scope == draft.scope {
                    button = button.track_focus(&self.focus[0]);
                }
                panel = panel.child(button);
            }
            panel = panel.child(Label::new("Tooltip delay (ms)"))
                .child(Input::new(&self.delay_input).disabled(!enabled || !draft.enabled).aria_label("Tooltip delay (ms)"))
                .child(Label::new("Tooltip delay is independent of the launcher hold threshold and item dwell delay."));
            let owner = cx.weak_entity();
            panel = panel.child(
                Checkbox::new("radial-expected-diagnostics")
                    .checked(draft.diagnostics)
                    .disabled(!enabled || !draft.enabled)
                    .track_focus(&self.focus[2])
                    .on_change(move |state, _, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            view.preview(
                                |draft| draft.diagnostics = state == CheckboxState::Checked,
                                window,
                                cx,
                            )
                        });
                    })
                    .child(Label::new("Show expected label-layout diagnostics")),
            );
        }
        panel = panel.child(
            Button::new("radial-settings-save")
                .label("Save Radial Settings")
                .disabled(!enabled || !self.dirty(cx) || self.desired(cx).is_none())
                .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
        );
        if let Some(receipt) = &self.migration {
            match receipt.state {
                SubmenuMigrationState::Applied => {
                    panel = panel.child(Label::new("Existing submenu presentations were converted to Same center."));
                    let available = self.restore_available(cx);
                    let displayed = receipt.clone();
                    let mount = self.mount.clone();
                    panel = panel.child(Button::new("radial-restore-submenu")
                        .label("Restore previous submenu presentation")
                        .track_focus(&self.focus[12])
                        .disabled(!available)
                        .on_click(cx.listener(move |view, _, window, cx| view.request_restore(
                            displayed.clone(), mount.clone(), None, window, cx
                        ))));
                    if let Some(offer) = self.restore_confirmation.as_ref()
                        .filter(|offer| offer.current(self.restore_confirmation.as_ref(), Some(receipt), &self.mount))
                        .cloned()
                    {
                        panel = panel.child(Label::new("Restore the previous presentation for unchanged menus and the default where applicable? Later menu changes will be kept."));
                        let confirm = offer.clone();
                        panel = panel.child(Button::new("radial-confirm-restore-submenu")
                            .label("Confirm restore").disabled(!available)
                            .on_click(cx.listener(move |view, _, window, cx| view.request_restore(
                                confirm.receipt.clone(), confirm.mount.clone(), Some(confirm.clone()), window, cx
                            ))));
                        panel = panel.child(Button::new("radial-cancel-restore-submenu")
                            .label("Cancel")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if offer.current(view.restore_confirmation.as_ref(), view.migration.as_ref(), &view.mount) {
                                    view.restore_confirmation = None;
                                    cx.notify();
                                }
                            })));
                    }
                    if self.dirty(cx) {
                        panel = panel.child(Label::new("Save or discard Radial Settings changes before restoring."));
                    }
                }
                SubmenuMigrationState::Prepared | SubmenuMigrationState::UndoPrepared => {
                    panel = panel.child(Label::new("Radial submenu migration recovery is pending."));
                }
                SubmenuMigrationState::Undone => {
                    panel = panel.child(Label::new("The one-time radial submenu migration has been restored."));
                }
                SubmenuMigrationState::Failed => {
                    panel = panel.child(Label::new(receipt.failure.as_deref().unwrap_or("Radial migration failed.").to_owned()));
                }
            }
        }
        if self.restoring {
            panel = panel.child(Label::new("Restoring radial submenu presentation…"));
        }
        if self.draft.is_some() && self.desired(cx).is_none() {
            panel = panel.child(Label::new("Check the hold threshold (100–2000 ms), tooltip delay (0–5000 ms), default menu and item input scope."));
        }
        if let (Some(desired), Some((document, reserved))) = (self.desired(cx), &self.validation) {
            for issue in multi_launcher::radial::settings::validate(&desired.radial(), document, reserved) {
                panel = panel.child(Label::new(issue.message));
            }
        }
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        panel
    }
}

impl RootWindow {
    pub(super) fn open_settings_radial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_radial.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| RadialSettings::new(root, host, window, cx));
        self.settings_radial = Some(view.clone());
        let path = self.settings_path.clone();
        let workers = self.settings_save_workers.clone();
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        view.update(cx, |view, cx| {
            view.read(path, workers, permit, revision, window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn restore_requires_confirmation_of_the_current_applied_receipt() {
        let receipt = SubmenuPresentationMigrationReceipt {
            migration_id: multi_launcher::radial::submenu_migration::MIGRATION_ID.into(),
            version: multi_launcher::radial::submenu_migration::MIGRATION_VERSION,
            state: SubmenuMigrationState::Applied,
            source_settings_sha256: "settings".into(),
            source_radial_sha256: "radial".into(),
            settings_backup_path: "settings-backup".into(),
            settings_backup_sha256: "settings".into(),
            settings_source_existed: true,
            radial_backup_path: "radial-backup".into(),
            radial_backup_sha256: "radial".into(),
            settings_default_before: SubmenuPresentation::Cascade,
            settings_default_target: SubmenuPresentation::SameCenter,
            changed_menus: Vec::new(),
            target_radial_revision: 1,
            target_radial_sha256: "target".into(),
            target_settings_content_sha256: "target-settings".into(),
            undo_restored_menu_ids: Vec::new(),
            undo_source_radial_sha256: None,
            undo_target_radial_revision: None,
            undo_target_radial_sha256: None,
            undo_source_settings_content_sha256: None,
            undo_target_settings_content_sha256: None,
            undo_settings_default_source: None,
            undo_restores_settings_default: false,
            failure: None,
        };
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let offer = RestoreOffer { receipt: receipt.clone(), mount: mount.clone(), generation: 1 };
        assert!(!offer.current(None, Some(&receipt), &mount));
        assert!(offer.current(Some(&offer), Some(&receipt), &mount));
        let replacement = RestoreOffer { generation: 2, ..offer.clone() };
        assert!(!offer.current(Some(&replacement), Some(&receipt), &mount));
        let other_mount = utility_mount::MountOwner::default().attach();
        assert!(!offer.current(Some(&offer), Some(&receipt), &other_mount));
        let mut changed = receipt.clone();
        changed.target_radial_revision += 1;
        assert!(!offer.current(Some(&offer), Some(&changed), &mount));
        changed.state = SubmenuMigrationState::UndoPrepared;
        assert!(!offer.current(Some(&offer), Some(&changed), &mount));
        owner.retire();
        assert!(!offer.current(Some(&offer), Some(&receipt), &mount));
    }

    #[::core::prelude::v1::test]
    fn delay_text_compares_semantically_and_preserves_disabled_legacy_values() {
        let baseline = Values { enabled: false, delay: 7000, ..Values::from_settings(&Settings::default()) };
        assert!(!baseline.differs_from(&baseline, " 07000 ", "0350"));
        assert!(baseline.differs_from(&baseline, "invalid", "350"));
        let draft = Values {
            diagnostics: true,
            ..baseline.clone()
        };
        let desired = draft.clone().with_delay_text("07000", &baseline).unwrap();
        assert_eq!(desired.delay, 7000);
        assert_eq!(baseline.changes(&desired).len(), 1);
        assert!(
            Values {
                enabled: true,
                ..draft.clone()
            }
            .with_delay_text("7000", &baseline)
            .is_none()
        );
        assert!(draft.with_delay_text("7001", &baseline).is_none());
        let normal = Values {
            enabled: true,
            delay: 300,
            ..baseline
        };
        assert!(!normal.differs_from(&normal, "00300", "350"));
        assert!(normal.clone().with_delay_text("5000", &normal).is_some());
        assert!(normal.clone().with_delay_text("5001", &normal).is_none());
    }

    #[::core::prelude::v1::test]
    fn preferences_emit_only_changed_typed_leaves() {
        let baseline = Values::from_settings(&Settings::default());
        let desired = Values { shared: !baseline.shared, threshold: 2000,
            menu: Some(MenuId::new("chosen")), interaction: InteractionMode::ReleaseToSelect,
            submenu: SubmenuPresentation::Cascade, safety: RadialSafetyPolicy::AlwaysConfirmDestructive,
            global_inputs: true, input_scope: TriggerScope::Global, ..baseline.clone() };
        let changes = baseline.changes(&desired);
        assert!(changes.iter().any(|change| change.field == Field::RadialDefaultMenu && change.desired == Value::RadialMenu(Some(MenuId::new("chosen")))));
        assert!(changes.iter().any(|change| change.field == Field::RadialHoldThreshold && change.desired == Value::Milliseconds(2000)));
        assert!(changes.iter().any(|change| change.field == Field::RadialDefaultItemInputScope && change.desired == Value::RadialInputScope(TriggerScope::Global)));
        assert!(!changes.iter().any(|change| change.field == Field::RadialTooltipDelay));
    }

    #[::core::prelude::v1::test]
    fn unrelated_edits_preserve_legacy_global_scope() {
        let baseline = Values { global_inputs: false, input_scope: TriggerScope::Global,
            ..Values::from_settings(&Settings::default()) };
        let mut draft = baseline.clone();
        draft.enabled = false;
        draft.diagnostics = !draft.diagnostics;
        assert_eq!(draft.input_scope, TriggerScope::Global);
        assert!(!baseline.changes(&draft).iter().any(|change| change.field == Field::RadialDefaultItemInputScope));
        draft.set_global_inputs(true);
        draft.set_global_inputs(false);
        assert_eq!(draft.input_scope, TriggerScope::MenuLocal);
    }
}
