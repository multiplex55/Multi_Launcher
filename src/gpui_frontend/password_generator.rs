//! Concealed Password Generator body for the typed Password Generator route.
//!
//! One live attached session retains the concealed result through focus changes.
//! True close and shutdown clear it before revoking the mount.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::prelude::FluentBuilder as _;
use multi_launcher::password_generator::{
    self, Capitalization, GeneratorMode, GeneratorPreferences, SecretResult, Separator,
};
use multi_launcher::plugin::Plugin;
use std::sync::{Arc, Mutex};
use utility_mount::MountReceipt;

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::PasswordGenerator;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 620.,
    height: 580.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 390.,
    height: 300.,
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

pub(super) struct Host {
    owner: utility_mount::MountOwner,
    preferences: GeneratorPreferences,
    active: Option<(Arc<Mutex<PasswordSession>>, MountReceipt)>,
    pub(super) view: Option<Entity<PasswordGeneratorPresenter>>,
}

impl Host {
    pub(super) fn new(preferences: GeneratorPreferences) -> Self {
        Self {
            owner: utility_mount::MountOwner::default(),
            preferences,
            active: None,
            view: None,
        }
    }

    fn begin_mount(&mut self) -> (Arc<Mutex<PasswordSession>>, MountReceipt) {
        self.active
            .get_or_insert_with(|| {
                let receipt = self.owner.attach();
                let session = new_session(self.preferences.clone());
                session
                    .lock()
                    .unwrap_or_else(|err| err.into_inner())
                    .bind_mount(receipt.clone());
                (session, receipt)
            })
            .clone()
    }

    fn retire(&mut self) {
        if let Some((session, receipt)) = self.active.take() {
            // Clear even if a queued callback retains a reference to the presenter.
            retire_secret(&session, &receipt);
            self.owner.retire();
        }
        self.view = None;
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.retire();
    }
}

impl RootWindow {
    pub(super) fn shutdown_password_generator(&mut self) {
        self.password_generator.retire();
        self.floating_workspace.unmount(KEY);
    }

    pub(super) fn open_password_generator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let view = if let Some(view) = &self.password_generator.view {
            view.clone()
        } else {
            let (session, receipt) = self.password_generator.begin_mount();
            let view = attach(session, receipt, window, cx);
            self.password_generator.view = Some(view.clone());
            view
        };
        let Some(mount) = view.read(cx).mount() else {
            return;
        };
        self.floating_workspace
            .mount_at_initial_position(KEY, mount, Some((16., 16.)));
        self.floating_workspace.raise(KEY);
        view.update(cx, |view, cx| view.focus_generate(window, cx));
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
        let presenter = view.read(cx);
        if !presenter.accepts_mount(receipt)
            || presenter.host != window.window_handle().window_id()
            || !presenter
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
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
        let Some(view) = self
            .password_generator
            .view
            .as_ref()
            .map(|view| view.read(cx))
        else {
            return false;
        };
        if !view.owns_focus(window, cx)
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
    result: Option<SecretResult>,
    notice: Option<&'static str>,
    mount: Option<MountReceipt>,
}

impl PasswordSession {
    fn new(preferences: GeneratorPreferences) -> Self {
        let validation = validate_preferences(&preferences);
        Self {
            preferences,
            policy_revision: 0,
            validation,
            result: None,
            notice: None,
            mount: None,
        }
    }

    fn bind_mount(&mut self, mount: MountReceipt) {
        if mount.is_current() {
            // A live focus or warm rehost keeps the result. A new receipt only
            // replaces action authority; true close retires it explicitly.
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
        if !self.accepts_mount(mount) || self.validation.is_err() {
            return false;
        }

        self.notice = None;
        let generated = match self.preferences.mode {
            GeneratorMode::Password => password_generator::generate_password(
                &self.preferences.password,
                self.policy_revision,
            ),
            GeneratorMode::Passphrase => password_generator::generate_passphrase(
                &self.preferences.passphrase,
                self.policy_revision,
            ),
        };
        match generated {
            Ok(result) => {
                self.result = Some(result);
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

    fn retire_mount(&mut self, mount: &MountReceipt) -> bool {
        if !mount.is_current()
            || !self
                .mount
                .as_ref()
                .is_some_and(|active| active.matches(mount))
        {
            return false;
        }
        self.result = None;
        self.notice = None;
        self.mount = None;
        true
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
            result_entropy_bits: result.map(SecretResult::entropy_bits),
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
    mount: MountReceipt,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) -> Entity<PasswordGeneratorPresenter> {
    let root = cx.weak_entity();
    cx.new(|cx| PasswordGeneratorPresenter::new(root, session, mount, window, cx))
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
    host: WindowId,
    focus: FocusHandle,
    generate_focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    session: Arc<Mutex<PasswordSession>>,
    mount: MountReceipt,
    length: Entity<InputState>,
    word_count: Entity<InputState>,
}

impl PasswordGeneratorPresenter {
    fn new(
        root: WeakEntity<RootWindow>,
        session: Arc<Mutex<PasswordSession>>,
        mount: MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let preferences = session
            .lock()
            .ok()
            .map(|session| session.preferences.clone())
            .unwrap_or_default();
        let length = cx.new(|cx| {
            InputState::new(window, cx).default_value(preferences.password.length.to_string())
        });
        let word_count = cx.new(|cx| {
            InputState::new(window, cx).default_value(preferences.passphrase.words.to_string())
        });
        Self {
            root,
            host: window.window_handle().window_id(),
            focus: cx.focus_handle(),
            generate_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            session,
            mount,
            length,
            word_count,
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
        self.mount.is_current()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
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
        let Some(mount) = self.mount() else {
            return false;
        };
        self.host == window.window_handle().window_id()
            && self.owns_focus(window, cx)
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window
                    .is_some_and(|host| host.window_id() == self.host)
                    && root
                        .password_generator
                        .view
                        .as_ref()
                        .is_some_and(|view| view.entity_id() == cx.entity_id())
                    && root.floating_workspace.is_mounted(KEY, mount)
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.floating_workspace_host_is_current()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(snapshot) = self.current_snapshot() else {
            return Empty.into_any_element();
        };
        let password_mode = snapshot.preferences.mode == GeneratorMode::Password;
        let display = result_display(&snapshot);
        let generate_label = if display.is_some() {
            "Regenerate"
        } else {
            "Generate"
        };

        let mode = RadioGroup::horizontal(MODE_ID)
            .selected_index(Some(usize::from(!password_mode)))
            .children([
                Radio::from("Password").gap(px(4.0)),
                Radio::from("Passphrase").gap(px(4.0)),
            ])
            .disabled(true);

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
            .child(mode);

        if password_mode {
            body = body
                .child(policy_input_row(PASSWORD_LENGTH_ID, "Length", &self.length))
                .child(readonly_checkbox(
                    PASSWORD_UPPERCASE_ID,
                    "Uppercase",
                    snapshot.preferences.password.uppercase,
                    cx,
                ))
                .child(readonly_checkbox(
                    PASSWORD_LOWERCASE_ID,
                    "Lowercase",
                    snapshot.preferences.password.lowercase,
                    cx,
                ))
                .child(readonly_checkbox(
                    PASSWORD_DIGITS_ID,
                    "Digits",
                    snapshot.preferences.password.digits,
                    cx,
                ))
                .child(readonly_checkbox(
                    PASSWORD_SYMBOLS_ID,
                    "Symbols",
                    snapshot.preferences.password.symbols,
                    cx,
                ))
                .child(readonly_checkbox(
                    PASSWORD_EXCLUDE_AMBIGUOUS_ID,
                    "Exclude ambiguous characters",
                    snapshot.preferences.password.exclude_ambiguous,
                    cx,
                ));
        } else {
            let separator = separator_index(snapshot.preferences.passphrase.separator);
            let capitalization =
                capitalization_index(snapshot.preferences.passphrase.capitalization);
            body = body
                .child(policy_input_row(
                    PASSPHRASE_WORD_COUNT_ID,
                    "Words",
                    &self.word_count,
                ))
                .child(Label::new("Separator"))
                .child(
                    RadioGroup::horizontal(PASSPHRASE_SEPARATOR_ID)
                        .selected_index(Some(separator))
                        .children([
                            Radio::from("Hyphen").gap(px(4.0)),
                            Radio::from("Space").gap(px(4.0)),
                            Radio::from("Underscore").gap(px(4.0)),
                            Radio::from("Dot").gap(px(4.0)),
                        ])
                        .disabled(true),
                )
                .child(Label::new("Capitalization"))
                .child(
                    RadioGroup::horizontal(PASSPHRASE_CAPITALIZATION_ID)
                        .selected_index(Some(capitalization))
                        .children([
                            Radio::from("Lowercase").gap(px(4.0)),
                            Radio::from("Initial capitals").gap(px(4.0)),
                            Radio::from("Uppercase").gap(px(4.0)),
                        ])
                        .disabled(true),
                )
                .child(readonly_checkbox(
                    PASSPHRASE_SUFFIX_DIGIT_ID,
                    "Add random digit",
                    snapshot.preferences.passphrase.suffix_digit,
                    cx,
                ))
                .child(readonly_checkbox(
                    PASSPHRASE_SUFFIX_SYMBOL_ID,
                    "Add random symbol",
                    snapshot.preferences.passphrase.suffix_symbol,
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
                cx.notify();
            }));

        let separator = div()
            .id("password-generator-policy-separator")
            .w_full()
            .h(px(1.0))
            .bg(appearance::to_hsla(
                appearance::current(cx).palette.control_border,
            ));
        let action_row = div()
            .id("password-generator-actions")
            .flex()
            .items_center()
            .gap_1()
            .child(generate)
            // Reveal and Copy remain deferred in this bounded body. No callback
            // or secret-bearing label exists for either action.
            .child(
                Button::new(REVEAL_ID)
                    .label("Reveal")
                    .small()
                    .compact()
                    .disabled(true),
            )
            .child(
                Button::new(COPY_ID)
                    .label("Copy")
                    .small()
                    .compact()
                    .disabled(true),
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
            body = body.child(Label::new(display.mask).id(MASK_ID)).child(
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
        body.into_any_element()
    }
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
            div().w(px(120.0)).max_w_full().child(
                Input::new(input)
                    .small()
                    .h(px(24.0))
                    .readonly(true)
                    .aria_label(label),
            ),
        )
}

fn readonly_checkbox(id: &'static str, label: &'static str, checked: bool, cx: &App) -> Checkbox {
    let palette = appearance::current(cx).palette;
    Checkbox::new(id)
        .checked(checked)
        .disabled(true)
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
        )
}

fn separator_index(separator: Separator) -> usize {
    match separator {
        Separator::Hyphen => 0,
        Separator::Space => 1,
        Separator::Underscore => 2,
        Separator::Dot => 3,
    }
}

fn capitalization_index(capitalization: Capitalization) -> usize {
    match capitalization {
        Capitalization::Lowercase => 0,
        Capitalization::InitialUppercase => 1,
        Capitalization::Uppercase => 2,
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
            fitted,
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
}
