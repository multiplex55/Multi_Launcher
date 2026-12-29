//! Concealed Password Generator body for the typed Password Generator route.
//!
//! One live session retains the concealed result through focus and host changes.
//! True close and shutdown clear it before revoking the mount.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::base::{Radio, RadioGroup};
use multi_launcher::launcher::jump_mode::TargetKind;
use gpui_kit::prelude::FluentBuilder as _;
use multi_launcher::password_generator::{
    self, Capitalization, GeneratorMode, GeneratorPreferences, SecretResult, SecretResultId,
    Separator,
};
use multi_launcher::platform::protected_clipboard::{self, ClipboardError, CopyStatus};
use multi_launcher::plugin::Plugin;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use utility_mount::MountReceipt;
mod host;
mod jump;

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::PasswordGenerator;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 620.,
    height: 580.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 400.,
    height: 360.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

// The stock provider also rolls dice and emits Copy actions. Only delegate
// the bare opener once shared Search has applied global query filters.
#[derive(Default)]
pub(super) struct PasswordOpener(multi_launcher::plugins::random::RandomPlugin);

impl Plugin for PasswordOpener {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn description(&self) -> &str {
        self.0.description()
    }
    fn capabilities(&self) -> &[&str] {
        self.0.capabilities()
    }
    fn search(&self, query: &str) -> Vec<Action> {
        if query.trim().eq_ignore_ascii_case("password") {
            self.0.search(query)
        } else {
            Vec::new()
        }
    }
    fn commands(&self) -> Vec<Action> {
        self.0
            .commands()
            .into_iter()
            .filter(|action| action.action == "query:password")
            .collect()
    }
}

impl PasswordOpener {
    pub(super) fn current_row(
        &self,
        query: &str,
        action: &Action,
        enabled: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        action.args.is_none()
            && matches!(
                parse_action(action),
                Ok(Command::Dialog(DialogCommand::PasswordGenerator))
            )
            && search_providers::search_routed([self as &dyn Plugin], query, enabled, capabilities)
                .into_iter()
                .any(|(name, row)| name == "random" && row == *action)
    }

    pub(super) fn current_activation(
        &self,
        origin: LauncherResultActivationOrigin,
        source: ActivationSource,
        query: &str,
        result: &LauncherSearchResult,
        enabled: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        if !matches!(
            (origin, source),
            (
                LauncherResultActivationOrigin::DeferredSearchEnter,
                ActivationSource::Enter
            ) | (
                LauncherResultActivationOrigin::ResultWidget,
                ActivationSource::Click | ActivationSource::Enter
            )
        ) {
            return false;
        }
        let LauncherResultOrigin::Provider(provider) = &result.origin else {
            return false;
        };
        provider == "random" && self.current_row(query, &result.action, enabled, capabilities)
    }
}

fn gesture_password_row_current(opener: &PasswordOpener, results: &LauncherSearchResults, query: &str,
    expected: &LauncherSearchResult, generation: u64, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    effective.eq_ignore_ascii_case("password")
        && results.resolve_result(generation, 0, query).is_some_and(|row| row == *expected
            && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "random")
            && row.action.action == "password:generator" && row.action.args.is_none()
            && opener.current_row(&effective, &row.action, enabled, caps)
            && multi_launcher::common::query::action_matches_filters(
                &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters))
}

fn gesture_password_dock_matches(view: Option<MountIdentity>, dock: Option<MountIdentity>, owner_current: bool) -> bool {
    view == dock && owner_current
}

pub(super) struct Host {
    owner: utility_mount::MountOwner,
    preferences: GeneratorPreferences,
    active: Option<Arc<Mutex<PasswordSession>>>,
    save_revision: Arc<AtomicU64>,
    pub(super) view: Option<Entity<PasswordGeneratorPresenter>>,
    pub(super) popup: Option<utility_mount::UtilityPopup>,
    pub(super) retiring: Vec<RetiringHashWindow>,
}

impl Host {
    pub(super) fn new(preferences: GeneratorPreferences) -> Self {
        Self {
            owner: utility_mount::MountOwner::default(),
            preferences,
            active: None,
            save_revision: Arc::new(AtomicU64::new(0)),
            view: None,
            popup: None,
            retiring: Vec::new(),
        }
    }

    fn begin_mount(&mut self) -> (Arc<Mutex<PasswordSession>>, MountReceipt) {
        let session = self.active.get_or_insert_with(|| new_session(self.preferences.clone())).clone();
        let mut state = session.lock().unwrap_or_else(|err| err.into_inner());
        let receipt = state.mount.clone().filter(MountReceipt::is_current)
            .unwrap_or_else(|| self.owner.attach());
        state.bind_mount(receipt.clone());
        drop(state);
        (session, receipt)
    }

    fn retire(&mut self) {
        if let Some(session) = self.active.take() {
            // Clear even if a queued callback retains a reference to the presenter.
            let mut state = session.lock().unwrap_or_else(|err| err.into_inner());
            state.clear_result();
            self.owner.retire();
        }
        self.view = None;
        if let Some(popup) = self.popup.take() {
            self.retiring.push(RetiringHashWindow { window: popup.window, native_window: popup.native });
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.retire();
    }
}

impl RootWindow {
    pub(super) fn gesture_password_generator_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "random")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_password_row_current(&self.search_catalog.providers.password_opener, &self.launcher_results, query, row,
                generation, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    fn gesture_password_dock_mount(&self, host: WindowId, owner: EntityId, cx: &App) -> Option<Option<MountIdentity>> {
        let (mount, owner_current) = match (&self.password_generator.view, &self.password_generator.active) {
            (None, None) => (None, true),
            (Some(view), Some(session)) => {
                let presenter = view.read(cx);
                let mount = presenter.mount()?;
                (Some(mount), !presenter.popout && !presenter.rehosting && presenter.host == host
                    && Arc::ptr_eq(&presenter.session, session)
                    && session.lock().is_ok_and(|state| state.accepts_mount(&presenter.mount))
                    && presenter.root.upgrade().is_some_and(|root| root.entity_id() == owner))
            }
            _ => return None,
        };
        gesture_password_dock_matches(mount, self.floating_workspace.mounted_identity(KEY), owner_current).then_some(mount)
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_password_generator(&mut self, receipt: gesture_query::GesturePasswordGeneratorReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let owner = cx.entity().entity_id();
        let host = window.window_handle().window_id();
        if !receipt.current(self, cx) || !self.floating_workspace_host_is_current()
            || self.root_window.is_none_or(|root| root.window_id() != host)
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
        if self.password_generator.popup.is_some() {
            if !self.reveal_gesture_password_popup(receipt, window, cx) {
                self.launcher_search_error = Some("Password Generator is busy. Finish the current operation in its window.".into());
                cx.notify();
            }
            return;
        }
        if self.gesture_password_dock_mount(host, owner, cx).is_none() { return; }
        let Some(_permit) = self.restart_admission.admit() else { return; };
        let claimed = self.restart_admission.claim_if_unfenced(|| self.root_visibility.claim_without_visibility_request(||
            receipt.claim_admitted(&self.root_visibility))).flatten();
        if claimed != Some(true) { return; }
        // Cold restore retains the gesture authority through the host transfer.
        // Generation and copy remain explicit user actions.
        self.open_password_generator_in_root(Some(receipt.clone()), window, cx);
        let Some(mount) = self.gesture_password_dock_mount(host, owner, cx).flatten() else { return; };
        let Some(view) = self.password_generator.view.clone() else { return; };
        let root = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let Some(root) = root.upgrade() else { return; };
            if !receipt.current(root.read(app), app) || !window.is_window_active() || window.has_active_dialog(app)
                || window.has_active_prompt() || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) { return; }
            let root = root.read(app);
            if root.gesture_password_dock_mount(host, owner, app) != Some(Some(mount))
                || !root.password_generator.view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id()) { return; }
            if root.floating_workspace.focused_window() != Some(KEY) || !view.read(app).owns_focus(window, app) {
                tracing::debug!("Gesture Password Generator focus did not settle");
            }
        });
    }

    // Persist the latest valid policy after typing settles. The transaction
    // checks the revision while holding the settings lock.
    fn save_password_generator_preferences(
        &mut self,
        mut preferences: GeneratorPreferences,
        cx: &mut Context<Self>,
    ) {
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        // Keep an inactive invalid draft out of the profile while allowing the
        // valid active policy and mode to be saved.
        if password_generator::password_entropy_bits(&preferences.password).is_err() {
            preferences.password = self.password_generator.preferences.password.clone();
        }
        if password_generator::passphrase_entropy_bits(&preferences.passphrase).is_err() {
            preferences.passphrase = self.password_generator.preferences.passphrase.clone();
        }
        self.password_generator.preferences = preferences.clone();
        let revision = self.password_generator.save_revision.clone();
        let current = revision.fetch_add(1, Ordering::AcqRel) + 1;
        let path = self.settings_path.clone();
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let worker_revision = revision.clone();
            let saved = cx
                .background_executor()
                .spawn(async move {
                    multi_launcher::settings::Settings::update(&path, |settings| {
                        anyhow::ensure!(
                            worker_revision.load(Ordering::Acquire) == current,
                            "Superseded"
                        );
                        settings.password_generator = preferences;
                        Ok(())
                    })
                    .is_ok()
                })
                .await;
            if !saved && revision.load(Ordering::Acquire) == current {
                let _ = root.update(cx, |root, cx| {
                    if let Some(view) = root.password_generator.view.as_ref() {
                        view.update(cx, |view, cx| {
                            if let Ok(mut session) = view.session.lock() {
                                session.notice = Some("Could not save generator preferences.");
                            }
                            cx.notify();
                        });
                    }
                });
            }
        })
        .detach();
    }
    pub(super) fn shutdown_password_generator(&mut self) {
        self.password_generator.retire();
        self.floating_workspace.unmount(KEY);
    }

    pub(super) fn open_password_generator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_password_generator_in_root(None, window, cx);
    }

    fn open_password_generator_in_root(&mut self, gesture: Option<gesture_query::GesturePasswordGeneratorReceipt>,
        window: &mut Window, cx: &mut Context<Self>) {
        if !self.floating_workspace_host_is_current()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        if self.password_generator.popup.is_some() {
            if gesture.is_none() { self.reveal_hosted_popup::<PasswordGeneratorPresenter>(window, cx); }
            return;
        }
        let fresh = self.password_generator.view.is_none();
        let view = if let Some(view) = &self.password_generator.view {
            if view.read(cx).rehosting || view.read(cx).popout { return; }
            view.clone()
        } else {
            let (session, receipt) = self.password_generator.begin_mount();
            let view = attach(session, self.password_generator.owner.clone(), receipt, self.search_jump_mode.fresh(), window, cx);
            self.password_generator.view = Some(view.clone());
            view
        };
        let Some(mount) = view.read(cx).mount() else {
            return;
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace
                .mount_at_initial_position(KEY, mount, Some((16., 16.)));
            self.seed_attached_utility_size(KEY, cx);
        }
        self.floating_workspace.raise(KEY);
        view.update(cx, |view, cx| view.focus_generate(window, cx));
        if fresh && self.password_prefers_popup() {
            let weak = view.downgrade();
            let source = view.read(cx).mount.clone();
            // The attached focus subtree must exist before checking the
            // remembered presentation against the current input owner.
            window.on_next_frame(move |window, app| {
                let _ = weak.update(app, |view, cx| {
                    if view.accepts_mount(&source) && !view.popout && !view.rehosting
                        && gesture.as_ref().is_none_or(|receipt| view.root.upgrade()
                            .is_some_and(|root| receipt.current(root.read(cx), cx))) {
                        view.request_rehost(window, cx);
                        if view.rehosting { view.gesture_transfer = gesture; }
                    }
                });
            });
        }
        cx.notify();
    }

    pub(super) fn focus_password_generator(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.password_generator.view
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            view.update(cx, |view, cx| {
                if resize {
                    view.resize_focus.focus(window, cx);
                } else if !view.owns_focus(window, cx) {
                    view.focus_generate(window, cx);
                }
            });
        }
    }

    fn close_password_generator(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.password_generator.view.as_ref() else {
            return false;
        };
        if window.has_active_dialog(cx) { return false; }
        let presenter = view.read(cx);
        if presenter.rehosting || presenter.composing(cx)
            || !presenter.accepts_mount(receipt)
            || presenter.host != window.window_handle().window_id()
            || !window.is_window_active()
            || window.has_active_prompt()
        {
            return false;
        }
        if presenter.popout {
            if !presenter.popup_current(self)
                || checked_native_window(window).ok().flatten() != presenter.native { return false; }
            let session = presenter.session.clone();
            self.drain_host_geometry::<PasswordGeneratorPresenter>(cx, false);
            if !retire_secret(&session, receipt) { return false; }
            window.remove_window();
            return true;
        }
        if !presenter.mount().is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !self.floating_workspace_host_is_current()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return false; }
        self.shutdown_password_generator();
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_password_generator_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        if window.has_active_dialog(cx) { return false; }
        let Some(view) = self
            .password_generator
            .view
            .as_ref()
            .map(|view| view.read(cx))
        else {
            return false;
        };
        if !view.owns_focus(window, cx)
            || view.composing(cx)
            || view.rehosting
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let receipt = view.mount.clone();
        if !held && !self.pane_escape_latched {
            if !self.close_password_generator(&receipt, window, cx) {
                return false;
            }
            self.pane_escape_latched = true;
        }
        window.prevent_default();
        true
    }
}

const BODY_ID: &str = "password-generator-body";
const MODE_ID: &str = "password-generator-mode";
const PASSWORD_LENGTH_ID: &str = "password-generator-length";
const PASSWORD_UPPERCASE_ID: &str = "password-generator-uppercase";
const PASSWORD_LOWERCASE_ID: &str = "password-generator-lowercase";
const PASSWORD_DIGITS_ID: &str = "password-generator-digits";
const PASSWORD_SYMBOLS_ID: &str = "password-generator-symbols";
const PASSWORD_EXCLUDE_AMBIGUOUS_ID: &str = "password-generator-exclude-ambiguous";
const PASSPHRASE_WORD_COUNT_ID: &str = "password-generator-word-count";
const PASSPHRASE_SEPARATOR_ID: &str = "password-generator-separator";
const PASSPHRASE_CAPITALIZATION_ID: &str = "password-generator-capitalization";
const PASSPHRASE_SUFFIX_DIGIT_ID: &str = "password-generator-suffix-digit";
const PASSPHRASE_SUFFIX_SYMBOL_ID: &str = "password-generator-suffix-symbol";
const GENERATE_ID: &str = "password-generator-generate";
const REVEAL_ID: &str = "password-generator-reveal";
const COPY_ID: &str = "password-generator-copy";
const MASK_ID: &str = "password-generator-result-mask";
const ENTROPY_ID: &str = "password-generator-entropy";
const VALIDATION_ID: &str = "password-generator-validation";
const NOTICE_ID: &str = "password-generator-notice";
const RESULT_MASK: &str = "••••••••••••";
const GENERATION_FAILURE: &str = "Could not generate a result. Check the settings and try again.";
const PASSPHRASE_ATTRIBUTION: &str = "EFF Large Wordlist by Joseph Bonneau for the Electronic Frontier Foundation. Sampling uses its 7,772 alphabetic entries.";
const PASSPHRASE_SOURCE: &str = "https://www.eff.org/files/2016/07/18/eff_large_wordlist.txt";
const PASSPHRASE_LICENSE: &str =
    "Creative Commons Attribution 4.0 · https://creativecommons.org/licenses/by/4.0/";

/// Durable preferences and an ephemeral generated result for one live utility.
/// This type deliberately does not implement `Debug`, `Clone`, or persistence.
pub(super) struct PasswordSession {
    preferences: GeneratorPreferences,
    policy_revision: u64,
    validation: Result<u64, String>,
    result: Option<Arc<SecretResult>>,
    revealed: bool,
    copy_authority: Option<Arc<AtomicBool>>,
    notice: Option<&'static str>,
    mount: Option<MountReceipt>,
}

// Bind painted controls to their result, including same-policy regenerations.
#[derive(Clone)]
struct ResultTicket {
    mount: MountReceipt,
    result_id: SecretResultId,
    policy_revision: u64,
}

impl PasswordSession {
    fn new(preferences: GeneratorPreferences) -> Self {
        let validation = validate_preferences(&preferences);
        Self {
            preferences,
            policy_revision: 0,
            validation,
            result: None,
            revealed: false,
            copy_authority: None,
            notice: None,
            mount: None,
        }
    }

    fn bind_mount(&mut self, mount: MountReceipt) {
        if mount.is_current() {
            // A live focus or warm rehost keeps the result. A new receipt only
            // replaces action authority; true close retires it explicitly.
            if self.mount.as_ref().is_some_and(|old| !old.matches(&mount)) {
                self.revoke_copy();
                self.revealed = false;
            }
            self.mount = Some(mount);
        }
    }

    fn accepts_mount(&self, mount: &MountReceipt) -> bool {
        mount.is_current()
            && self
                .mount
                .as_ref()
                .is_some_and(|active| active.matches(mount))
    }

    fn generate(&mut self, mount: &MountReceipt) -> bool {
        self.generate_with(mount, |preferences, revision| match preferences.mode {
            GeneratorMode::Password => {
                password_generator::generate_password(&preferences.password, revision)
            }
            GeneratorMode::Passphrase => {
                password_generator::generate_passphrase(&preferences.passphrase, revision)
            }
        })
    }

    fn generate_with(
        &mut self,
        mount: &MountReceipt,
        generate: impl FnOnce(
            &GeneratorPreferences,
            u64,
        ) -> Result<SecretResult, password_generator::GeneratorError>,
    ) -> bool {
        if !self.accepts_mount(mount) || self.validation.is_err() {
            return false;
        }

        self.notice = None;
        self.revoke_copy();
        self.revealed = false;
        let generated = generate(&self.preferences, self.policy_revision);
        match generated {
            Ok(result) => {
                self.result = Some(Arc::new(result));
                true
            }
            Err(_) => {
                // Match the stock dialog's generic notice. Do not format or log
                // the generated value or any engine-owned secret data.
                self.notice = Some(GENERATION_FAILURE);
                false
            }
        }
    }

    fn revoke_copy(&mut self) {
        if let Some(authority) = self.copy_authority.take() {
            authority.store(false, Ordering::Release);
        }
    }

    fn result_ticket(&self) -> Option<ResultTicket> {
        let mount = self.mount.as_ref()?;
        let result = self.result.as_ref()?;
        if !self.accepts_mount(mount) || result.policy_revision() != self.policy_revision {
            return None;
        }
        Some(ResultTicket {
            mount: mount.clone(),
            result_id: result.id(),
            policy_revision: self.policy_revision,
        })
    }

    fn accepts_ticket(&self, ticket: &ResultTicket) -> bool {
        self.accepts_mount(&ticket.mount)
            && self.policy_revision == ticket.policy_revision
            && self.result.as_ref().is_some_and(|result| {
                result.id() == ticket.result_id
                    && result.policy_revision() == ticket.policy_revision
            })
    }

    fn begin_copy(
        &mut self,
        ticket: &ResultTicket,
    ) -> Option<(Arc<SecretResult>, Arc<AtomicBool>)> {
        if !self.accepts_ticket(ticket) || self.copy_authority.is_some() {
            return None;
        }
        let result = self
            .result
            .as_ref()
            .filter(|result| result.policy_revision() == self.policy_revision)?
            .clone();
        let authority = Arc::new(AtomicBool::new(true));
        self.copy_authority = Some(authority.clone());
        self.notice = None;
        Some((result, authority))
    }

    fn edit(
        &mut self,
        mount: &MountReceipt,
        preferences: GeneratorPreferences,
        numeric_valid: bool,
    ) -> bool {
        if !self.accepts_mount(mount) {
            return false;
        }
        self.revoke_copy();
        self.policy_revision = self
            .policy_revision
            .checked_add(1)
            .expect("policy revision exhausted");
        self.preferences = preferences;
        self.validation = if numeric_valid {
            validate_preferences(&self.preferences)
        } else {
            Err("Enter a valid number.".into())
        };
        self.result = None;
        self.revealed = false;
        self.notice = None;
        true
    }

    fn retire_mount(&mut self, mount: &MountReceipt) -> bool {
        if !mount.is_current()
            || !self
                .mount
                .as_ref()
                .is_some_and(|active| active.matches(mount))
        {
            return false;
        }
        self.clear_result();
        true
    }

    fn clear_result(&mut self) {
        self.revoke_copy();
        self.result = None;
        self.revealed = false;
        self.notice = None;
        self.mount = None;
    }

    fn snapshot(&self) -> PasswordSnapshot {
        let result = self
            .result
            .as_ref()
            .filter(|result| result.policy_revision() == self.policy_revision);
        PasswordSnapshot {
            preferences: self.preferences.clone(),
            validation_error: self.validation.as_ref().err().cloned(),
            can_generate: self.validation.is_ok(),
            result_entropy_bits: result.map(|result| result.entropy_bits()),
            revealed: self.revealed && result.is_some(),
            revealed_len: result
                .filter(|_| self.revealed)
                .map(|result| result.expose().len()),
            copying: self.copy_authority.is_some(),
            ticket: self.result_ticket(),
            notice: self.notice,
        }
    }
}

/// A non-secret render model. Generated text never crosses this boundary.
struct PasswordSnapshot {
    preferences: GeneratorPreferences,
    validation_error: Option<String>,
    can_generate: bool,
    result_entropy_bits: Option<u64>,
    revealed: bool,
    revealed_len: Option<usize>,
    copying: bool,
    ticket: Option<ResultTicket>,
    notice: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct ResultDisplay {
    mask: &'static str,
    entropy_bits: u64,
}

fn result_display(snapshot: &PasswordSnapshot) -> Option<ResultDisplay> {
    snapshot
        .result_entropy_bits
        .map(|entropy_bits| ResultDisplay {
            mask: RESULT_MASK,
            entropy_bits,
        })
}

/// Create a retained session from the profile's canonical generator preference.
pub(super) fn new_session(preferences: GeneratorPreferences) -> Arc<Mutex<PasswordSession>> {
    Arc::new(Mutex::new(PasswordSession::new(preferences)))
}

fn attach(
    session: Arc<Mutex<PasswordSession>>,
    owner: utility_mount::MountOwner,
    mount: MountReceipt,
    controller: JumpModeController,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) -> Entity<PasswordGeneratorPresenter> {
    let root = cx.weak_entity();
    let native = checked_native_window(window).ok().flatten();
    cx.new(|cx| PasswordGeneratorPresenter::new(root, session, owner, mount, controller, None, native, window, cx))
}

/// Retire the ephemeral result when the root confirms a true utility close.
/// A stale receipt cannot retire a result belonging to a replacement mount.
pub(super) fn retire_secret(session: &Arc<Mutex<PasswordSession>>, mount: &MountReceipt) -> bool {
    session
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .retire_mount(mount)
}

pub(super) struct PasswordGeneratorPresenter {
    root: WeakEntity<RootWindow>,
    pub(super) host: WindowId,
    native: Option<NativeWindow>,
    owner: utility_mount::MountOwner,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    transfer_source: Option<(WindowId, hash_dock::Gesture, bool)>,
    gesture_transfer: Option<gesture_query::GesturePasswordGeneratorReceipt>,
    jump: jump::Jump,
    focus: FocusHandle,
    generate_focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    session: Arc<Mutex<PasswordSession>>,
    mount: MountReceipt,
    length: Entity<InputState>,
    word_count: Entity<InputState>,
    _input_subscriptions: Vec<Subscription>,
    copy_focus_guard: Option<Subscription>,
    copy_activation_guard: Option<Subscription>,
    copy_workspace_guard: Option<Subscription>,
}

impl PasswordGeneratorPresenter {
    fn new(
        root: WeakEntity<RootWindow>,
        session: Arc<Mutex<PasswordSession>>,
        owner: utility_mount::MountOwner,
        mount: MountReceipt,
        controller: JumpModeController,
        draft: Option<(String, String)>,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let preferences = session
            .lock()
            .ok()
            .map(|session| session.preferences.clone())
            .unwrap_or_default();
        let (length_value, word_value) = draft.unwrap_or_else(||
            (preferences.password.length.to_string(), preferences.passphrase.words.to_string()));
        let length = cx.new(|cx| InputState::new(window, cx).default_value(length_value));
        let word_count = cx.new(|cx| InputState::new(window, cx).default_value(word_value));
        let length_subscription = cx.subscribe(&length, |view, input, event: &InputEvent, cx| {
            if view.length == input && matches!(event, InputEvent::Change) {
                view.edit_preferences(|_| {}, cx);
            }
        });
        let words_subscription = cx.subscribe(&word_count, |view, input, event: &InputEvent, cx| {
            if view.word_count == input && matches!(event, InputEvent::Change) {
                view.edit_preferences(|_| {}, cx);
            }
        });
        let focus = cx.focus_handle();
        let jump = jump::Jump::new(controller, &focus, window, cx);
        Self {
            root,
            host: window.window_handle().window_id(),
            native,
            owner,
            popout: false,
            rehosting: false,
            transfer_source: None,
            gesture_transfer: None,
            focus,
            jump,
            generate_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            session,
            mount,
            length,
            word_count,
            _input_subscriptions: vec![length_subscription, words_subscription],
            copy_focus_guard: None,
            copy_activation_guard: None,
            copy_workspace_guard: None,
        }
    }

    fn edit_preferences(
        &mut self,
        edit: impl FnOnce(&mut GeneratorPreferences),
        cx: &mut Context<Self>,
    ) {
        let Some(root_entity) = self.root.upgrade() else {
            return;
        };
        let root = root_entity.read(cx);
        if root.restart_admission.is_fenced()
            || !self.policy_host_current(root)
            || !root
                .password_generator
                .view
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
        {
            return;
        }
        let Some(_permit) = root.restart_admission.admit() else {
            return;
        };
        let Ok(mut session) = self.session.lock() else {
            return;
        };
        if !session.accepts_mount(&self.mount) {
            return;
        }
        let mut preferences = session.preferences.clone();
        let length = self.length.read(cx).value().parse::<usize>().ok();
        let words = self.word_count.read(cx).value().parse::<usize>().ok();
        if let Some(length) = length {
            preferences.password.length = length;
        }
        if let Some(words) = words {
            preferences.passphrase.words = words;
        }
        edit(&mut preferences);
        let numeric_valid = match preferences.mode {
            GeneratorMode::Password => length.is_some(),
            GeneratorMode::Passphrase => words.is_some(),
        };
        if !session.edit(&self.mount, preferences.clone(), numeric_valid) {
            return;
        }
        let save = session.validation.is_ok();
        drop(session);
        self.clear_copy_guards();
        if save && let Some(root) = self.root.upgrade() {
            root.update(cx, |root, cx| {
                root.save_password_generator_preferences(preferences, cx)
            });
        }
        cx.notify();
    }

    fn clear_copy_guards(&mut self) {
        self.copy_focus_guard = None;
        self.copy_activation_guard = None;
        self.copy_workspace_guard = None;
    }

    fn start_copy(&mut self, ticket: &ResultTicket, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current_host(window, cx) {
            return;
        }
        let Some(root_entity) = self.root.upgrade() else {
            return;
        };
        let root = root_entity.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let native = self.native;
        let popout = self.popout;
        if !window.is_window_active()
            || checked_native_window(window).ok().flatten() != native
            || !native.is_some_and(|native| current_foreground_identity() == Some(native.identity))
        {
            return;
        }
        let admission = root.restart_admission.clone();
        let Some((result, authority)) = self
            .session
            .lock()
            .ok()
            .and_then(|mut session| session.begin_copy(ticket))
        else {
            return;
        };
        let blur = authority.clone();
        self.copy_focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release);
        }));
        let activation = authority.clone();
        self.copy_activation_guard =
            Some(cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    activation.store(false, Ordering::Release);
                }
            }));
        let workspace = authority.clone();
        let mount = self.mount.clone();
        let workspace_window = window.window_handle();
        self.copy_workspace_guard = Some(cx.observe(&root_entity, move |view, root, cx| {
            let root = root.read(cx);
            if !view.policy_host_current(root)
                || !view.mount.matches(&mount)
                || !view.mount.is_current()
                || root.restart_admission.is_fenced()
                || workspace_window
                    .update(cx, |_, window, cx| {
                        window.has_active_dialog(cx) || window.has_active_prompt()
                    })
                    .unwrap_or(true)
            {
                workspace.store(false, Ordering::Release);
            }
        }));
        let worker_authority = authority.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let current = || {
                worker_authority.load(Ordering::Acquire)
                    && !admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, native, popout)
                    && native.is_some_and(|native| {
                        current_foreground_identity() == Some(native.identity)
                    })
            };
            perform_copy(&result, &current, protected_clipboard::copy_secret_if)
        });
        let host = window.window_handle();
        let view = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let copied = task.await;
            if let Some(view) = view.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    let current_host = view.current_host(window, cx);
                    if let Ok(mut session) = view.session.lock() {
                        if !session
                            .copy_authority
                            .as_ref()
                            .is_some_and(|live| Arc::ptr_eq(live, &authority))
                        {
                            return;
                        }
                        let current = authority.load(Ordering::Acquire)
                            && current_host
                            && session.accepts_mount(&view.mount);
                        session.revoke_copy();
                        if current && let Some(copied) = copied {
                            session.notice = Some(copy_notice(copied));
                        }
                    }
                    view.clear_copy_guards();
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn edit_current(
        &mut self,
        edit: impl FnOnce(&mut GeneratorPreferences),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current_host(window, cx) {
            self.edit_preferences(edit, cx);
        }
    }

    pub(super) fn accepts_mount(&self, mount: &utility_mount::MountReceipt) -> bool {
        self.mount.is_current() && self.mount.matches(mount)
    }

    pub(super) fn mount(&self) -> Option<MountIdentity> {
        self.mount.is_current().then(|| MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current() && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx)
                || self.generate_focus.is_focused(window)
                || self.resize_focus.is_focused(window))
    }

    fn focus_generate(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            if self
                .current_snapshot()
                .is_some_and(|snapshot| snapshot.can_generate)
            {
                self.generate_focus.focus(window, cx);
            } else {
                self.focus.focus(window, cx);
            }
        }
    }

    // Only input delivery can read RootWindow. The host can already hold a
    // mutable root lease while attaching, focusing or rendering this presenter.
    fn current_host(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.host == window.window_handle().window_id()
            && self.owns_focus(window, cx)
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                self.policy_host_current(root)
                    && !root.restart_admission.is_fenced()
                    && root
                        .password_generator
                        .view
                        .as_ref()
                        .is_some_and(|view| view.entity_id() == cx.entity_id())
                    && (if self.popout { checked_native_window(window).ok().flatten() == self.native }
                        else { root.external_owner_is_current(window.focused(cx).as_ref(), window, cx) })
            })
    }

    fn current_snapshot(&self) -> Option<PasswordSnapshot> {
        if !self.mount.is_current() {
            return None;
        }
        self.session
            .lock()
            .ok()
            .filter(|session| session.accepts_mount(&self.mount))
            .map(|session| session.snapshot())
    }
}

impl Render for PasswordGeneratorPresenter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(snapshot) = self.current_snapshot() else {
            self.jump.invalidate();
            return Empty.into_any_element();
        };
        let publisher = self.begin_jump(window, cx);
        let password_mode = snapshot.preferences.mode == GeneratorMode::Password;
        let display = result_display(&snapshot);
        let generate_label = if display.is_some() {
            "Regenerate"
        } else {
            "Generate"
        };

        let mode = self.policy_choices(
            MODE_ID,
            "Mode",
            snapshot.preferences.mode,
            [
                ("mode-password", "Password", GeneratorMode::Password),
                ("mode-passphrase", "Passphrase", GeneratorMode::Passphrase),
            ],
            |preferences, value| preferences.mode = value,
            cx,
        );

        let mut body = div()
            .id(BODY_ID)
            .role(Role::Group)
            .aria_label("Password Generator")
            .key_context("PasswordGenerator")
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .size_full()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .p_2()
            .overflow_y_scroll()
            .track_scroll(&self.jump.scroll)
            .child(mode);

        if password_mode {
            body = body
                .child(self.jump.input(
                    PASSWORD_LENGTH_ID,
                    "Password length",
                    &self.length,
                    policy_input_row(PASSWORD_LENGTH_ID, "Length", &self.length),
                    cx,
                ))
                .child(self.policy_checkbox(
                    PASSWORD_UPPERCASE_ID,
                    "Uppercase",
                    snapshot.preferences.password.uppercase,
                    |p, value| p.password.uppercase = value,
                    cx,
                ))
                .child(self.policy_checkbox(
                    PASSWORD_LOWERCASE_ID,
                    "Lowercase",
                    snapshot.preferences.password.lowercase,
                    |p, value| p.password.lowercase = value,
                    cx,
                ))
                .child(self.policy_checkbox(
                    PASSWORD_DIGITS_ID,
                    "Digits",
                    snapshot.preferences.password.digits,
                    |p, value| p.password.digits = value,
                    cx,
                ))
                .child(self.policy_checkbox(
                    PASSWORD_SYMBOLS_ID,
                    "Symbols",
                    snapshot.preferences.password.symbols,
                    |p, value| p.password.symbols = value,
                    cx,
                ))
                .child(self.policy_checkbox(
                    PASSWORD_EXCLUDE_AMBIGUOUS_ID,
                    "Exclude ambiguous characters",
                    snapshot.preferences.password.exclude_ambiguous,
                    |p, value| p.password.exclude_ambiguous = value,
                    cx,
                ));
        } else {
            body = body
                .child(self.jump.input(
                    PASSPHRASE_WORD_COUNT_ID,
                    "Word count",
                    &self.word_count,
                    policy_input_row(PASSPHRASE_WORD_COUNT_ID, "Words", &self.word_count),
                    cx,
                ))
                .child(Label::new("Separator"))
                .child(self.policy_choices(
                    PASSPHRASE_SEPARATOR_ID,
                    "Separator",
                    snapshot.preferences.passphrase.separator,
                    [
                        ("separator-hyphen", "Hyphen", Separator::Hyphen),
                        ("separator-space", "Space", Separator::Space),
                        ("separator-underscore", "Underscore", Separator::Underscore),
                        ("separator-dot", "Dot", Separator::Dot),
                    ],
                    |p, value| p.passphrase.separator = value,
                    cx,
                ))
                .child(Label::new("Capitalization"))
                .child(self.policy_choices(
                    PASSPHRASE_CAPITALIZATION_ID,
                    "Capitalization",
                    snapshot.preferences.passphrase.capitalization,
                    [
                        ("case-lower", "Lowercase", Capitalization::Lowercase),
                        (
                            "case-initial",
                            "Initial capitals",
                            Capitalization::InitialUppercase,
                        ),
                        ("case-upper", "Uppercase", Capitalization::Uppercase),
                    ],
                    |p, value| p.passphrase.capitalization = value,
                    cx,
                ))
                .child(self.policy_checkbox(
                    PASSPHRASE_SUFFIX_DIGIT_ID,
                    "Add random digit",
                    snapshot.preferences.passphrase.suffix_digit,
                    |p, value| p.passphrase.suffix_digit = value,
                    cx,
                ))
                .child(self.policy_checkbox(
                    PASSPHRASE_SUFFIX_SYMBOL_ID,
                    "Add random symbol",
                    snapshot.preferences.passphrase.suffix_symbol,
                    |p, value| p.passphrase.suffix_symbol = value,
                    cx,
                ))
                .child(
                    Label::new(PASSPHRASE_ATTRIBUTION)
                        .id("password-generator-wordlist-attribution")
                        .text_color(cx.theme().muted_foreground),
                )
                .child(
                    Label::new(PASSPHRASE_SOURCE)
                        .id("password-generator-wordlist-source")
                        .text_color(cx.theme().muted_foreground),
                )
                .child(
                    Label::new(PASSPHRASE_LICENSE)
                        .id("password-generator-wordlist-license")
                        .text_color(cx.theme().muted_foreground),
                );
        }

        if let Some(error) = snapshot.validation_error {
            body = body.child(
                Label::new(error)
                    .id(VALIDATION_ID)
                    .text_color(cx.theme().danger),
            );
        }

        let mount = self.mount.clone();
        let generate = Button::new(GENERATE_ID)
            .label(generate_label)
            .track_focus(&self.generate_focus)
            .small()
            .compact()
            .disabled(!snapshot.can_generate)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.mount.matches(&mount) || !view.current_host(window, cx) {
                    return;
                }
                let Some(_permit) = view
                    .root
                    .upgrade()
                    .and_then(|root| root.read(cx).restart_admission.admit())
                else {
                    return;
                };
                if !view.current_host(window, cx) {
                    return;
                }
                if let Ok(mut session) = view.session.lock() {
                    session.generate(&mount);
                }
                view.clear_copy_guards();
                cx.notify();
            }));

        let separator = div()
            .id("password-generator-policy-separator")
            .w_full()
            .h(px(1.0))
            .bg(appearance::to_hsla(
                appearance::current(cx).palette.control_border,
            ));
        let reveal_ticket = snapshot.ticket.clone();
        let copy_ticket = snapshot.ticket.clone();
        let reveal = !snapshot.revealed;
        let action_row = div()
            .id("password-generator-actions")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(self.jump.button(
                GENERATE_ID,
                generate_label,
                generate,
                Some(&self.generate_focus),
                snapshot.can_generate,
                cx,
            ))
            .child(
                self.jump.button(
                    REVEAL_ID,
                    if reveal { "Reveal" } else { "Conceal" },
                    Button::new(REVEAL_ID)
                        .label(if snapshot.revealed {
                            "Conceal"
                        } else {
                            "Reveal"
                        })
                        .small()
                        .compact()
                        .disabled(display.is_none())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            let Some(ticket) = reveal_ticket.as_ref() else {
                                return;
                            };
                            if !view.current_host(window, cx) {
                                return;
                            }
                            let Some(_permit) = view
                                .root
                                .upgrade()
                                .and_then(|root| root.read(cx).restart_admission.admit())
                            else {
                                return;
                            };
                            if let Ok(mut session) = view.session.lock()
                                && session.accepts_ticket(ticket)
                            {
                                session.revealed = reveal;
                            }
                            cx.notify();
                        })),
                    None,
                    display.is_some(),
                    cx,
                ),
            )
            .child(
                self.jump.button(
                    COPY_ID,
                    "Copy result",
                    Button::new(COPY_ID)
                        .label("Copy")
                        .small()
                        .compact()
                        .disabled(display.is_none() || snapshot.copying)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(ticket) = copy_ticket.as_ref() {
                                view.start_copy(ticket, window, cx);
                            }
                        })),
                    None,
                    display.is_some() && !snapshot.copying,
                    cx,
                ),
            );
        body = body.child(separator).child(action_row);

        if let Some(notice) = snapshot.notice {
            body = body.child(
                Label::new(notice)
                    .id(NOTICE_ID)
                    .text_color(cx.theme().danger),
            );
        }
        if let Some(display) = display {
            let result = if snapshot.revealed {
                let session = self.session.clone();
                let ticket = snapshot.ticket.clone();
                let color = appearance::to_hsla(appearance::current(cx).palette.primary_text);
                div()
                    .id(MASK_ID)
                    .w_full()
                    .h(px(20.0
                        * snapshot.revealed_len.unwrap_or(0).div_ceil(32) as f32
                        + 4.0))
                    .child(
                        gpui::canvas(
                            |_, _, _| (),
                            move |bounds, _, window, app| {
                                let Ok(session) = session.lock() else {
                                    return;
                                };
                                if !ticket
                                    .as_ref()
                                    .is_some_and(|ticket| session.accepts_ticket(ticket))
                                    || !session.revealed
                                {
                                    return;
                                }
                                let Some(result) = session.result.as_ref().filter(|result| {
                                    result.policy_revision() == session.policy_revision
                                }) else {
                                    return;
                                };
                                let text = result.expose();
                                let size = px(14.0);
                                // The generator emits ASCII. Wrap long results without
                                // placing the secret in a label or accessibility tree.
                                for (index, start) in (0..text.len()).step_by(32).enumerate() {
                                    let Some(line) = text.get(start..(start + 32).min(text.len()))
                                    else {
                                        break;
                                    };
                                    let run = gpui::TextRun {
                                        len: line.len(),
                                        font: gpui::font("Consolas"),
                                        color: color.into(),
                                        background_color: None,
                                        underline: None,
                                        strikethrough: None,
                                    };
                                    let shaped = window.text_system().shape_line(
                                        line.to_owned().into(),
                                        size,
                                        &[run],
                                        None,
                                    );
                                    let origin = gpui::point(
                                        bounds.origin.x,
                                        bounds.origin.y + px(20.0 * index as f32),
                                    );
                                    let _ = shaped.paint(
                                        origin,
                                        size,
                                        gpui::TextAlign::Left,
                                        None,
                                        window,
                                        app,
                                    );
                                }
                            },
                        )
                        .w_full()
                        .h_full(),
                    )
                    .into_any_element()
            } else {
                Label::new(display.mask).id(MASK_ID).into_any_element()
            };
            body = body.child(result).child(
                Label::new(format!("Estimated entropy {} bits", display.entropy_bits))
                    .id(ENTROPY_ID),
            );
            if !password_mode {
                body = body.child(
                    Label::new("Fixed capitalization and separators contribute zero bits.")
                        .id("password-generator-fixed-entropy-note")
                        .text_color(cx.theme().muted_foreground),
                );
            }
        }
        self.with_host_controls(body, publisher, cx)
    }
}

fn copy_notice(result: Result<CopyStatus, ClipboardError>) -> &'static str {
    match result {
        Ok(CopyStatus::AcceptedAndPersisted) => "Copied privately.",
        Ok(CopyStatus::AcceptedButNotPersisted) => {
            "Windows accepted the copy. Clipboard persistence could not be confirmed."
        }
        Err(error) if error.is_busy() => "The clipboard is busy. Try copying again.",
        Err(_) => "Copy failed. The result remains available.",
    }
}

fn perform_copy(
    result: &SecretResult,
    current: &dyn Fn() -> bool,
    writer: impl FnOnce(&SecretResult, &dyn Fn() -> bool) -> Result<CopyStatus, ClipboardError>,
) -> Option<Result<CopyStatus, ClipboardError>> {
    if !current() {
        return None;
    }
    let copied = writer(result, current);
    current().then_some(copied)
}

fn validate_preferences(preferences: &GeneratorPreferences) -> Result<u64, String> {
    match preferences.mode {
        GeneratorMode::Password => password_generator::password_entropy_bits(&preferences.password),
        GeneratorMode::Passphrase => {
            password_generator::passphrase_entropy_bits(&preferences.passphrase)
        }
    }
    .map_err(|error| error.to_string())
}

fn policy_input_row(
    id: &'static str,
    label: &'static str,
    input: &Entity<InputState>,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(64.0))
                .child(Label::new(label).id(format!("{id}-label"))),
        )
        .child(
            div()
                .w(px(120.0))
                .max_w_full()
                .child(Input::new(input).small().h(px(24.0)).aria_label(label)),
        )
}

impl PasswordGeneratorPresenter {
    fn policy_checkbox(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        edit: impl Fn(&mut GeneratorPreferences, bool) + 'static,
        cx: &Context<PasswordGeneratorPresenter>,
    ) -> AnyElement {
        let palette = appearance::current(cx).palette;
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let focus = self.jump.control(id, cx);
        let checkbox = Checkbox::new(id)
            .track_focus(&focus)
            .tab_stop(true)
            .min_h(self.jump.row_height(cx))
            .pr(self.jump.gutter(cx))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |style| style.border_color(appearance::to_hsla(palette.focus)))
            .checked(checked)
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !view.accepts_mount(&mount) {
                        return;
                    }
                    view.edit_current(
                        |preferences| edit(preferences, state == CheckboxState::Checked),
                        window,
                        cx,
                    );
                });
            })
            .accessibility_label(label)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        CheckboxIndicator::new()
                            .checked(checked)
                            .size(px(16.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(appearance::to_hsla(palette.control_border))
                            .when(checked, |indicator| {
                                indicator
                                    .bg(appearance::to_hsla(palette.accent))
                                    .text_color(appearance::to_hsla(palette.primary_text))
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if checked { "✓" } else { "" }),
                    )
                    .child(Label::new(label).id(format!("{id}-label"))),
            );
        self.jump
            .wrap(id, label, TargetKind::Checkbox, focus, checkbox, cx)
    }

    // The styled RadioGroup replaces each child's focus handle. Keep individual
    // base radios so Jump and keyboard activation share the same control.
    fn policy_choices<T: Copy + Eq + 'static, const N: usize>(
        &self,
        id: &'static str,
        group: &'static str,
        selected: T,
        choices: [(&'static str, &'static str, T); N],
        edit: fn(&mut GeneratorPreferences, T),
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = appearance::current(cx).palette;
        RadioGroup::new(id)
            .axis(gpui::Axis::Horizontal)
            .aria_label(group)
            .flex()
            .flex_wrap()
            .gap_2()
            .flex_shrink_0()
            .max_w_full()
            .children(
                choices
                    .into_iter()
                    .enumerate()
                    .map(|(index, (key, label, value))| {
                        let checked = value == selected;
                        let focus = self.jump.control(key, cx);
                        let owner = cx.weak_entity();
                        let mount = self.mount.clone();
                        let radio = Radio::new(key)
                            .checked(checked)
                            .track_focus(&focus)
                            .set_position(index + 1, N)
                            .accessibility_label(label)
                            .min_h(self.jump.row_height(cx))
                            .pr(self.jump.gutter(cx))
                            .flex()
                            .items_center()
                            .gap_1()
                            .border_1()
                            .rounded_sm()
                            .border_color(gpui::transparent_black())
                            .focus_visible(move |style| {
                                style.border_color(appearance::to_hsla(palette.focus))
                            })
                            .child(
                                div()
                                    .size(px(15.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(appearance::to_hsla(palette.control_border))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(checked, |ring| {
                                        ring.child(
                                            div()
                                                .size(px(9.))
                                                .rounded_full()
                                                .bg(appearance::to_hsla(palette.accent)),
                                        )
                                    }),
                            )
                            .child(Label::new(label))
                            .on_change(move |_, _, window, app| {
                                let _ = owner.update(app, |view, cx| {
                                    if view.accepts_mount(&mount) {
                                        view.edit_current(
                                            |preferences| edit(preferences, value),
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            });
                        self.jump
                            .wrap(key, label, TargetKind::Selectable, focus, radio, cx)
                    }),
            )
            .into_any_element()
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let view = root.password_generator.view.as_ref()?;
    let state = view.read(cx);
    if state.popout { return None; }
    let receipt = state.mount.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "Password Generator";
    let focus = state.focus.clone();
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("password-generator-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("password-generator-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("password-generator-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_password_generator(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("password-generator-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("PasswordGeneratorResize")
        .child(Label::new("↘"))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "password-generator-frame".into(),
            title_text,
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&focus)
        .key_context("PasswordGeneratorPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        PasswordSession, RESULT_MASK, new_session, result_display, retire_secret,
        validate_preferences,
    };
    use crate::gpui_frontend::utility_mount::MountOwner;
    use multi_launcher::password_generator::{
        Capitalization, GeneratorMode, GeneratorPreferences, PassphraseSettings, PasswordSettings,
        Separator,
    };
    use multi_launcher::platform::protected_clipboard::{ClipboardError, CopyStatus};
    use std::sync::atomic::Ordering;

    #[::core::prelude::v1::test]
    fn gesture_password_requires_exact_stock_rank_and_provider() {
        use super::{gesture_password_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults, PasswordOpener};
        use multi_launcher::plugin::Plugin as _;
        use std::collections::{HashMap, HashSet};
        // A deterministic provider is sufficient for the constant opener row.
        let opener = PasswordOpener(multi_launcher::plugins::random::RandomPlugin::from_seed(0));
        for query in ["password", "  PaSsWoRd\t", "kind:password password"] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let row = LauncherSearchResult { action: opener.search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("random".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 9;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_password_row_current(&opener, &results, query, &row, 9, None, None));
            assert!(!gesture_password_row_current(&opener, &results, query, &row, 8, None, None));
            assert!(!gesture_password_row_current(&opener, &results, query, &row, 9, Some(&HashSet::new()), None));
            let caps = HashMap::from([("random".into(), Vec::new())]);
            assert!(!gesture_password_row_current(&opener, &results, query, &row, 9, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_password_row_current(&opener, &results, query, &forged, 9, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_password_row_current(&opener, &results, query, &forged, 9, None, None));
            forged = row.clone();
            forged.action.args = Some("unexpected".into());
            results.actions[0] = forged.clone();
            assert!(!gesture_password_row_current(&opener, &results, query, &forged, 9, None, None));
            results.actions = vec![forged, row];
            let second = &results.actions[1];
            assert!(!gesture_password_row_current(&opener, &results, query, second, 9, None, None));
        }
        let row = LauncherSearchResult { action: opener.search("password").remove(0),
            origin: LauncherResultOrigin::Provider("random".into()), display_label: None, hide_description: false };
        for query in ["password extra", "password 20", "rand number 10", "random dice", "random password 20", "password !id:password:generator"] {
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 9;
            results.actions.push(row.clone());
            assert!(!gesture_password_row_current(&opener, &results, query, &row, 9, None, None));
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_password_requires_exact_dock_owner() {
        use super::{gesture_password_dock_matches, MountIdentity};
        let first = MountIdentity { generation: 1, session_epoch: 4 };
        let replacement = MountIdentity { generation: 2, session_epoch: 4 };
        assert!(gesture_password_dock_matches(None, None, true));
        assert!(gesture_password_dock_matches(Some(first), Some(first), true));
        assert!(!gesture_password_dock_matches(Some(first), Some(replacement), true));
        assert!(!gesture_password_dock_matches(Some(first), None, true));
        assert!(!gesture_password_dock_matches(None, Some(first), true));
        assert!(!gesture_password_dock_matches(Some(first), Some(first), false));
    }

    #[test]
    fn attached_password_generator_focus_preserves_and_close_revokes_the_secret() {
        let mut host = super::Host::new(GeneratorPreferences::default());
        let (first, receipt) = host.begin_mount();
        assert!(first.lock().unwrap().generate(&receipt));
        let (focused, same) = host.begin_mount();
        assert!(same.matches(&receipt));
        assert!(std::sync::Arc::ptr_eq(&first, &focused));
        assert!(focused.lock().unwrap().result.is_some());
        host.retire();
        assert!(!receipt.is_current());
        assert!(first.lock().unwrap().result.is_none());
        let (next, current) = host.begin_mount();
        assert!(current.is_current());
        assert!(!current.matches(&receipt));
        assert!(next.lock().unwrap().result.is_none());
        assert!(!next.lock().unwrap().generate(&receipt));
        assert!(next.lock().unwrap().generate(&current));
        drop(host);
        assert!(!current.is_current());
        assert!(next.lock().unwrap().result.is_none());
    }

    #[test]
    fn password_gesture_reveal_requires_concealed_idle_current_session() {
        let owner = MountOwner::default();
        let source = owner.attach();
        let mut state = PasswordSession::new(GeneratorPreferences::default());
        state.bind_mount(source.clone());
        assert!(state.gesture_reveal_allowed(&source));
        assert!(state.generate(&source));
        state.revealed = true;
        assert!(!state.gesture_reveal_allowed(&source));
        state.revealed = false;
        let ticket = state.result_ticket().unwrap();
        let _pending = state.begin_copy(&ticket).unwrap();
        assert!(!state.gesture_reveal_allowed(&source));
        state.revoke_copy();
        let popup = owner.attach();
        state.bind_mount(popup.clone());
        assert!(!state.gesture_reveal_allowed(&source));
        assert!(state.gesture_reveal_allowed(&popup));
        assert!(state.retire_mount(&popup));
        assert!(!state.gesture_reveal_allowed(&popup));
    }

    #[test]
    fn password_host_transfer_conceals_and_revokes_writer_before_mount_replacement() {
        let mut host = super::Host::new(GeneratorPreferences::default());
        let (retained, source) = host.begin_mount();
        let mut state = retained.lock().unwrap();
        assert!(state.generate(&source));
        let ticket = state.result_ticket().unwrap();
        let (result, authority) = state.begin_copy(&ticket).unwrap();
        state.revealed = true;
        let mut published = false;
        let outcome = super::perform_copy(&result, &|| authority.load(Ordering::Acquire), |_, current| {
            assert!(state.prepare_transfer(&source));
            published = current();
            Err(ClipboardError::NotAccepted)
        });
        assert!(outcome.is_none());
        assert!(!published);
        assert!(!state.snapshot().revealed);
        assert!(!state.snapshot().copying);
        let popup = host.owner.attach();
        state.bind_mount(popup.clone());
        assert!(!state.accepts_ticket(&ticket));
        assert!(state.begin_copy(&ticket).is_none());
        assert_eq!(state.result_ticket().unwrap().result_id, ticket.result_id);
        assert_eq!(result_display(&state.snapshot()).unwrap().mask, RESULT_MASK);
        let popup_ticket = state.result_ticket().unwrap();
        let (_, popup_authority) = state.begin_copy(&popup_ticket).unwrap();
        assert!(!state.prepare_transfer(&source));
        assert!(popup_authority.load(Ordering::Acquire));
        assert!(state.prepare_transfer(&popup));
        let dock = host.owner.attach();
        state.bind_mount(dock.clone());
        assert!(!popup_authority.load(Ordering::Acquire));
        assert!(!state.accepts_ticket(&popup_ticket));
        assert!(!state.retire_mount(&popup));
        assert_eq!(state.result_ticket().unwrap().result_id, ticket.result_id);
        drop(state);
        let (same_session, current) = host.begin_mount();
        assert!(std::sync::Arc::ptr_eq(&retained, &same_session));
        assert!(current.matches(&dock));
        host.retire();
        assert!(!dock.is_current());
        assert!(retained.lock().unwrap().result.is_none());
    }

    #[test]
    fn password_host_recovery_keeps_invalid_policy_and_rejects_retired_owner() {
        let mut host = super::Host::new(GeneratorPreferences::default());
        let (session, source) = host.begin_mount();
        let mut state = session.lock().unwrap();
        assert!(state.edit(&source, GeneratorPreferences::default(), false));
        assert!(state.prepare_transfer(&source));
        let destination = host.owner.attach();
        state.bind_mount(destination.clone());
        let rollback = host.owner.attach();
        state.bind_mount(rollback.clone());
        assert!(!state.prepare_transfer(&destination));
        assert!(!state.generate(&rollback));
        assert!(!state.snapshot().can_generate);
        assert!(state.snapshot().validation_error.is_some());
        drop(state);
        host.retire();
        let (new_session, fresh) = host.begin_mount();
        assert!(!std::sync::Arc::ptr_eq(&session, &new_session));
        assert!(!new_session.lock().unwrap().prepare_transfer(&rollback));
        assert!(new_session.lock().unwrap().accepts_mount(&fresh));
    }

    #[test]
    fn configured_password_and_passphrase_policies_use_canonical_validation_and_entropy() {
        let password = validate_preferences(&GeneratorPreferences::default()).unwrap();
        assert_eq!(password, 128);

        let passphrase = GeneratorPreferences {
            mode: GeneratorMode::Passphrase,
            passphrase: PassphraseSettings {
                separator: Separator::Dot,
                capitalization: Capitalization::Uppercase,
                ..PassphraseSettings::default()
            },
            ..GeneratorPreferences::default()
        };
        assert_eq!(validate_preferences(&passphrase).unwrap(), 77);

        let invalid = GeneratorPreferences {
            password: PasswordSettings {
                uppercase: false,
                lowercase: false,
                digits: false,
                symbols: false,
                ..PasswordSettings::default()
            },
            ..GeneratorPreferences::default()
        };
        assert_eq!(
            validate_preferences(&invalid).unwrap_err(),
            "Select at least one character class."
        );
    }

    #[test]
    fn generated_result_stays_masked_until_true_current_mount_retirement() {
        let owner = MountOwner::default();
        let first_mount = owner.attach();
        let retained = new_session(GeneratorPreferences::default());
        let mut session = retained.lock().unwrap();
        session.bind_mount(first_mount.clone());
        assert!(session.generate(&first_mount));
        let first_id = session.result.as_ref().map(|result| result.id());
        let first_snapshot = session.snapshot();
        assert_eq!(first_snapshot.result_entropy_bits, Some(128));
        let displayed = result_display(&first_snapshot).unwrap();
        assert_eq!(displayed.mask, RESULT_MASK);
        assert_eq!(displayed.mask.chars().count(), 12);
        assert_eq!(displayed.entropy_bits, 128);

        // Repeated presentation and a same-mount focus retain the same result.
        let second_snapshot = session.snapshot();
        assert_eq!(
            second_snapshot.result_entropy_bits,
            first_snapshot.result_entropy_bits
        );
        assert_eq!(session.result.as_ref().map(|result| result.id()), first_id);

        assert!(session.generate(&first_mount));
        let regenerated_id = session.result.as_ref().map(|result| result.id());
        assert_ne!(regenerated_id, first_id);

        // A replacement mount invalidates old actions but keeps the live result.
        let replacement_mount = owner.attach();
        session.bind_mount(replacement_mount.clone());
        assert!(!session.generate(&first_mount));
        assert_eq!(
            session.result.as_ref().map(|result| result.id()),
            regenerated_id
        );
        assert!(!session.retire_mount(&first_mount));
        assert!(session.result.is_some());

        // Only the current receipt can retire the ephemeral SecretResult.
        assert!(session.result.is_some());
        drop(session);
        assert!(retire_secret(&retained, &replacement_mount));
        assert!(retained.lock().unwrap().result.is_none());
        assert!(!retire_secret(&retained, &first_mount));
    }

    #[test]
    fn passphrase_generation_uses_profile_mode_and_nonsecret_projection() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let preferences = GeneratorPreferences {
            mode: GeneratorMode::Passphrase,
            ..GeneratorPreferences::default()
        };
        let mut session = PasswordSession::new(preferences);
        session.bind_mount(mount.clone());
        assert!(session.generate(&mount));

        let snapshot = session.snapshot();
        let display = result_display(&snapshot).unwrap();
        assert_eq!(display.mask, RESULT_MASK);
        assert_eq!(display.entropy_bits, 77);
    }

    #[test]
    fn invalid_configured_policy_cannot_generate_a_result() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let preferences = GeneratorPreferences {
            password: PasswordSettings {
                uppercase: false,
                lowercase: false,
                digits: false,
                symbols: false,
                ..PasswordSettings::default()
            },
            ..GeneratorPreferences::default()
        };
        let mut session = PasswordSession::new(preferences);
        session.bind_mount(mount.clone());
        assert!(!session.generate(&mount));
        assert!(session.result.is_none());
        assert_eq!(
            session.snapshot().validation_error.as_deref(),
            Some("Select at least one character class.")
        );
    }

    #[test]
    fn editing_and_regenerating_revoke_copy_and_conceal() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut session = PasswordSession::new(GeneratorPreferences::default());
        session.bind_mount(mount.clone());
        assert!(session.generate(&mount));
        session.revealed = true;
        let first_ticket = session.result_ticket().unwrap();
        let (_, first) = session.begin_copy(&first_ticket).unwrap();
        assert!(session.begin_copy(&first_ticket).is_none());
        assert!(session.generate(&mount));
        assert!(!first.load(Ordering::Acquire));
        assert!(!session.snapshot().revealed);
        assert!(!session.accepts_ticket(&first_ticket));
        assert!(session.begin_copy(&first_ticket).is_none());
        let second_ticket = session.result_ticket().unwrap();
        let (_, second) = session.begin_copy(&second_ticket).unwrap();
        session.revealed = true;
        assert!(session.edit(&mount, GeneratorPreferences::default(), false));
        assert!(!second.load(Ordering::Acquire));
        assert!(!session.snapshot().can_generate);
        assert!(!session.snapshot().revealed);
        assert!(session.result.is_none());
        assert!(!session.generate(&mount));
    }

    #[test]
    fn failed_regeneration_retains_result_and_reports_generic_failure() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut session = PasswordSession::new(GeneratorPreferences::default());
        session.bind_mount(mount.clone());
        assert!(session.generate(&mount));
        let id = session.result.as_ref().map(|result| result.id());
        session.revealed = true;
        let ticket = session.result_ticket().unwrap();
        let (_, authority) = session.begin_copy(&ticket).unwrap();
        assert!(!session.generate_with(&mount, |_, _| Err(
            multi_launcher::password_generator::GeneratorError::RandomUnavailable
        )));
        assert_eq!(session.result.as_ref().map(|result| result.id()), id);
        assert!(!authority.load(Ordering::Acquire));
        assert!(!session.snapshot().revealed);
        assert_eq!(session.notice, Some(super::GENERATION_FAILURE));
    }

    #[test]
    fn acquired_writer_rechecks_authority_and_preserves_copy_feedback() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut session = PasswordSession::new(GeneratorPreferences::default());
        session.bind_mount(mount.clone());
        assert!(session.generate(&mount));
        let ticket = session.result_ticket().unwrap();
        let (result, authority) = session.begin_copy(&ticket).unwrap();
        let current = || authority.load(Ordering::Acquire);
        let mut published = false;
        let outcome = super::perform_copy(&result, &current, |_, current| {
            authority.store(false, Ordering::Release);
            if current() {
                published = true;
            }
            Err(ClipboardError::NotAccepted)
        });
        assert!(outcome.is_none());
        assert!(!published);
        assert_eq!(
            super::copy_notice(Err(ClipboardError::Busy)),
            "The clipboard is busy. Try copying again."
        );
        assert_eq!(
            super::copy_notice(Err(ClipboardError::Unavailable)),
            "Copy failed. The result remains available."
        );
        assert_eq!(
            super::copy_notice(Ok(CopyStatus::AcceptedButNotPersisted)),
            "Windows accepted the copy. Clipboard persistence could not be confirmed."
        );
    }
}
