//! Single-flight ownership for ordinary external launcher actions.
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering}};

use gpui_kit::{AnyWindowHandle, AppContext as _, Context, FocusHandle, Focusable as _, WeakEntity, Window, WindowId};
use multi_launcher::actions::Action;
use multi_launcher::commands::{
    ActivationSource, CommandBus, CommandError, CommandOutcome, ExternalCommand,
    ExternalCommandHost, HistoryPolicy,
};
use multi_launcher::history::HistoryEntry;
use multi_launcher::universal_actions::RootLauncherPolicy;

use super::{RootWindow, ForegroundIdentity, calendar_view, current_foreground_identity, utility_mount, window_search};
use crate::gpui_restart::{EffectPermit, RestartAdmission};
use gpui_kit::component::{
    WindowExt as _,
    input::InputEvent,
    notification::{Notification, NotificationDelivery},
};

pub(super) fn copy_if_current(backend: &dyn multi_launcher::clipboard_modify::clipboard::ClipboardBackend,
    payload: &str, current: &dyn Fn() -> bool) -> Result<(), String> {
    if payload.contains('\0') { return Err("Cannot copy text containing a NUL character.".into()); }
    if !current() { return Err("Action was superseded.".into()); }
    copy_at_write_boundary(backend, payload, current)
}

// The provider's predicate claims the one-shot effect at the writer boundary.
// Its caller performs the separate, non-claiming preflight.
fn copy_at_write_boundary(backend: &dyn multi_launcher::clipboard_modify::clipboard::ClipboardBackend,
    payload: &str, current: &dyn Fn() -> bool) -> Result<(), String> {
    if payload.contains('\0') { return Err("Cannot copy text containing a NUL character.".into()); }
    #[cfg(windows)]
    let result = backend.write_text_acquired_if(payload, current);
    #[cfg(not(windows))]
    let result = backend.write_text_if(payload, current);
    match result { Ok(true) => Ok(()), Ok(false) => Err("Action was superseded.".into()),
        Err(error) => Err(format!("Could not copy: {error}")) }
}

fn copy_at_stamped_write_boundary(backend: &dyn multi_launcher::clipboard_modify::clipboard::ClipboardBackend,
    payload: &str, current: &dyn Fn() -> bool) -> Result<(), String> {
    if payload.contains('\0') { return Err("Cannot copy text containing a NUL character.".into()); }
    // The backend checks the clipboard sequence after acquiring the writer and
    // before invoking the claim. Unsupported stamped access fails closed.
    match backend.write_text_stamped_acquired_if(payload, current) {
        Ok(true) => Ok(()),
        Ok(false) => Err("Action was superseded.".into()),
        Err(error) => Err(format!("Could not copy: {error}")),
    }
}

pub(super) fn gesture_copy_visibility_current(visibility: &super::RootVisibility) -> bool {
    #[cfg(windows)]
    { !visibility.has_current_visibility_request() }
    #[cfg(not(windows))]
    { let _ = visibility; false }
}

fn gesture_copy_rejects_hide_prompt(provider: &str) -> bool {
    matches!(provider, "calculator" | "unit_convert" | "base_convert" | "text_case" | "date_arithmetic")
}

pub(super) fn claim_gesture_copy_without_visibility_request(visibility: &super::RootVisibility, claim: impl FnOnce() -> bool) -> bool {
    #[cfg(windows)]
    { visibility.claim_without_visibility_request(claim) == Some(true) }
    #[cfg(not(windows))]
    { let _ = (visibility, claim); false }
}

fn checked_provider_copy_with(
    action: &Action, source: ActivationSource, text: &str,
    current: impl Fn() -> bool,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    if source == ActivationSource::Dashboard {
        anyhow::ensure!(action.args.is_none() && action.action.strip_prefix("clipboard:") == Some(text)
            && !text.contains('\0') && current(), "Invalid Dashboard provider copy.");
        return copy(text, &current).map_err(anyhow::Error::msg);
    }
    anyhow::ensure!(matches!(source, ActivationSource::Click | ActivationSource::Enter),
        "Invalid provider copy activation.");
    checked_copy_payload_with(action, text, current, copy)
}

fn checked_timestamp_gesture_copy_with(
    action: &Action, source: ActivationSource, text: &str,
    current: impl Fn() -> bool,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    anyhow::ensure!(source == ActivationSource::Gesture
        && super::timestamp_search::classify("timestamp", action).as_deref() == Some(text),
        "Invalid timestamp gesture copy.");
    checked_copy_payload_with(action, text, current, copy)
}

fn checked_date_gesture_copy_with(
    action: &Action, source: ActivationSource, text: &str,
    current: impl Fn() -> bool,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    anyhow::ensure!(source == ActivationSource::Gesture
        && matches!(super::date_search::classify("date_arithmetic", action),
            Some(super::date_search::DateRoute::Copy(ref value)) if value == text),
        "Invalid Date Arithmetic gesture copy.");
    checked_copy_payload_with(action, text, current, copy)
}

fn checked_ip_gesture_copy_with(
    action: &Action, source: ActivationSource, text: &str,
    current: impl Fn() -> bool,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    anyhow::ensure!(source == ActivationSource::Gesture
        && super::ip_search::gesture_copy_payload(action) == Some(text), "Invalid IP gesture copy.");
    checked_copy_payload_with(action, text, current, copy)
}

fn checked_unit_gesture_copy_with(
    action: &Action, source: ActivationSource, text: &str,
    current: impl Fn() -> bool,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    anyhow::ensure!(source == ActivationSource::Gesture
        && matches!(super::unit_convert_search::classify("unit_convert", action),
            Some(super::unit_convert_search::UnitRoute::Copy(ref value)) if value == text),
        "Invalid Unit Convert gesture copy.");
    checked_copy_payload_with(action, text, current, copy)
}

fn checked_base_gesture_copy_with(
    action: &Action, source: ActivationSource, text: &str,
    current: impl Fn() -> bool,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    anyhow::ensure!(source == ActivationSource::Gesture
        && super::base_convert_search::classify("base_convert", action).as_deref() == Some(text),
        "Invalid Base Convert gesture copy.");
    checked_copy_payload_with(action, text, current, copy)
}

fn checked_text_case_gesture_copy_with(
    action: &Action, source: ActivationSource, text: &str,
    current: impl Fn() -> bool,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    // Text Case generates literal text. Clipboard command parsing can reinterpret
    // values such as "clear" or "copy:0" and must not determine this effect.
    anyhow::ensure!(source == ActivationSource::Gesture && !text.contains('\0')
        && super::text_emoji_search::classify("text_case", action) == Some(text),
        "Invalid Text Case gesture copy.");
    anyhow::ensure!(current(), "The Search result was superseded.");
    copy(text, &current).map_err(anyhow::Error::msg)
}

fn checked_calculator_gesture_copy_with(
    action: &Action, query: &str, source: ActivationSource, text: &str,
    current: impl Fn() -> bool, claim_history: impl FnOnce() -> bool,
    append: impl FnOnce(&str, &str) -> anyhow::Result<()>,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    let scalar = super::calculator_search::classify("calculator", query, action)
        .ok_or_else(|| anyhow::anyhow!("Invalid Calculator gesture copy."))?;
    anyhow::ensure!(source == ActivationSource::Gesture && scalar.result == text && !text.contains('\0'),
        "Invalid Calculator gesture copy.");
    anyhow::ensure!(current(), "The Calculator result was superseded.");
    if let Some(expression) = scalar.expression.as_deref() {
        // Save on Enter uses the stock best-effort history-before-copy order.
        anyhow::ensure!(claim_history(), "The Calculator result was superseded.");
        let _ = append(expression, text);
    }
    anyhow::ensure!(current(), "The Calculator result was superseded.");
    copy(text, &current).map_err(anyhow::Error::msg)
}

fn checked_dashboard_calculator_copy_with(
    scalar: &super::calculator_search::DashboardScalar,
    action: &Action, source: ActivationSource, text: &str,
    current: impl Fn() -> bool, claim_history: impl FnOnce() -> bool,
    append: impl FnOnce(&str, &str) -> anyhow::Result<()>,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    anyhow::ensure!(source == ActivationSource::Dashboard && scalar.action == *action
        && scalar.result == text && !text.contains('\0'), "Invalid Dashboard Calculator result.");
    anyhow::ensure!(current(), "The Calculator result was superseded.");
    if scalar.save_on_enter {
        // Claim before the best-effort history write, then recheck before copy.
        anyhow::ensure!(claim_history(), "The Calculator result was superseded.");
        let _ = append(&scalar.expression, text);
    }
    anyhow::ensure!(current(), "The Calculator result was superseded.");
    copy(text, &current).map_err(anyhow::Error::msg)
}

fn checked_copy_payload_with(
    action: &Action, text: &str, current: impl Fn() -> bool,
    copy: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<(), String>,
) -> anyhow::Result<()> {
    anyhow::ensure!(action.args.is_none()
        && action.action.strip_prefix("clipboard:") == Some(text)
        && matches!(multi_launcher::commands::parse_action(action),
            Ok(multi_launcher::commands::Command::Clipboard(
                multi_launcher::commands::ClipboardCommand::SetText { text: parsed }
            )) if parsed == text)
        && !text.contains('\0'), "Invalid provider copy payload.");
    anyhow::ensure!(current(), "The Search result was superseded.");
    copy(text, &current).map_err(anyhow::Error::msg)
}

fn generated_password_matches(action: &Action, source: ActivationSource, length: usize) -> bool {
    matches!(source, ActivationSource::Click | ActivationSource::Enter)
        && multi_launcher::plugins::random::password_copy_action(length).as_ref() == Some(action)
        && matches!(multi_launcher::commands::parse_action(action),
            Ok(multi_launcher::commands::Command::Clipboard(
                multi_launcher::commands::ClipboardCommand::CopyGeneratedPassword { length: actual }
            )) if actual == length)
}

// The protected writer checks more than once. Claim once and recheck the
// live authority on every invocation, including at the publication boundary.
fn password_write_current(gate: &EffectGate, entered: &AtomicBool, live: impl Fn() -> bool) -> bool {
    if !live() { return false; }
    if !entered.load(Ordering::Acquire) {
        if !gate.claim(&live) { return false; }
        entered.store(true, Ordering::Release);
    }
    live()
}

#[cfg(test)]
mod generated_password_copy_tests {
    use super::{generated_password_matches, password_write_current, ActivationSource, EffectGate};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn copy_requires_the_exact_stock_action_and_explicit_activation() {
        let action = multi_launcher::plugins::random::password_copy_action(20).unwrap();
        assert!(generated_password_matches(&action, ActivationSource::Enter, 20));
        assert!(generated_password_matches(&action, ActivationSource::Click, 20));
        assert!(!generated_password_matches(&action, ActivationSource::Gesture, 20));
        assert!(!generated_password_matches(&action, ActivationSource::Enter, 21));
        let mut forged = action;
        forged.label.push('!');
        assert!(!generated_password_matches(&forged, ActivationSource::Enter, 20));
    }

    #[test]
    fn protected_writer_rechecks_after_its_first_claim() {
        let gate = EffectGate::default();
        let entered = AtomicBool::new(false);
        let live = AtomicBool::new(true);
        let current = || live.load(Ordering::Acquire);
        assert!(password_write_current(&gate, &entered, current));
        assert!(gate.is_entered());
        assert!(password_write_current(&gate, &entered, current));
        live.store(false, Ordering::Release);
        assert!(!password_write_current(&gate, &entered, current));

        let revoked = EffectGate::default();
        assert!(revoked.revoke_pending());
        assert!(!password_write_current(&revoked, &AtomicBool::new(false), || true));
    }
}

fn provider_copy_surface_current(provider: &str, dashboard: bool, ordinary: impl FnOnce() -> bool) -> bool {
    if matches!(provider, "dashboard_favorite" | "dashboard_query") { dashboard } else { !dashboard && ordinary() }
}

fn dashboard_copy_origin_current(
    provider: &str, receipt: Option<&(String, super::dashboard::PinnedResultOrigin)>,
    root: &RootWindow, window: &Window, cx: &gpui_kit::App, action: &Action, text: &str,
) -> bool {
    provider != "dashboard_query" || receipt.is_some_and(|(query, origin)|
        origin.action() == action && origin.static_copy_text() == Some(text)
            && (origin.calculator_scalar().is_none() || origin.calculator_query_matches(query))
            && origin.current(root, window, cx))
}

#[cfg(test)]
mod provider_copy_surface_tests {
    use super::{gesture_copy_rejects_hide_prompt, provider_copy_surface_current};

    #[test]
    fn favorite_copy_requires_dashboard_and_ordinary_copy_requires_search() {
        assert!(provider_copy_surface_current("dashboard_favorite", true, || panic!("search gate")));
        assert!(!provider_copy_surface_current("dashboard_favorite", false, || true));
        assert!(provider_copy_surface_current("dashboard_query", true, || panic!("search gate")));
        assert!(!provider_copy_surface_current("dashboard_query", false, || true));
        assert!(!provider_copy_surface_current("timestamp", true, || panic!("search gate")));
        assert!(!provider_copy_surface_current("timestamp", false, || false));
        assert!(provider_copy_surface_current("timestamp", false, || true));
    }

    #[test]
    fn literal_and_conversion_gesture_copy_use_strict_hide_prompt_policy() {
        assert!(gesture_copy_rejects_hide_prompt("calculator"));
        assert!(gesture_copy_rejects_hide_prompt("unit_convert"));
        assert!(gesture_copy_rejects_hide_prompt("base_convert"));
        assert!(gesture_copy_rejects_hide_prompt("text_case"));
        assert!(gesture_copy_rejects_hide_prompt("date_arithmetic"));
        assert!(!gesture_copy_rejects_hide_prompt("emoji"));
        assert!(!gesture_copy_rejects_hide_prompt("timestamp"));
        assert!(!gesture_copy_rejects_hide_prompt("ip"));
    }
}

pub(super) fn saved_external(action: &Action) -> Option<ExternalCommand> {
    ordinary_external(&multi_launcher::commands::parse_action(action).ok()?).cloned()
}

/// Pure classifier shared by saved-action owners. File and owner checks belong at launch.
pub(super) fn saved_local_application(action: &Action) -> Option<ExternalCommand> {
    #[cfg(windows)]
    {
        let command = saved_external(action)?;
        let target = std::path::Path::new(&command.target);
        (command.target == action.action && command.args == action.args
            && multi_launcher::actions::exec::ordinary_local_path_is_admissible(target))
            .then_some(command)
    }
    #[cfg(not(windows))]
    { let _ = action; None }
}

#[cfg(windows)]
pub(super) fn saved_shortcut(action: &Action) -> Option<ExternalCommand> {
    let command = multi_launcher::commands::parse_action(action).ok()?;
    shortcut_external(action, &command).cloned()
}

#[cfg(windows)]
pub(super) fn shortcut_external<'a>(
    action: &Action,
    command: &'a multi_launcher::commands::Command,
) -> Option<&'a ExternalCommand> {
    if action
        .args
        .as_deref()
        .is_some_and(|args| !args.trim().is_empty())
    {
        return None;
    }
    let multi_launcher::commands::Command::External(command) = command else {
        return None;
    };
    (command.namespace.is_none()
        && command.target == action.action
        && command
            .args
            .as_deref()
            .is_none_or(|args| args.trim().is_empty())
        && multi_launcher::actions::exec::shortcut_path_is_admissible(&command.target))
    .then_some(command)
}

pub(super) fn saved_url(action: &Action) -> Option<ExternalCommand> {
    let command = multi_launcher::commands::parse_action(action).ok()?;
    url_external(action, &command).cloned()
}

pub(super) fn url_external<'a>(
    action: &Action,
    command: &'a multi_launcher::commands::Command,
) -> Option<&'a ExternalCommand> {
    let multi_launcher::commands::Command::External(command) = command else {
        return None;
    };
    (action.args.as_deref().is_none_or(|args| args.trim().is_empty())
        && command.namespace.is_none()
        && command.target == action.action
        && command.args.as_deref().is_none_or(|args| args.trim().is_empty())
        && parse_http_target(&command.target, true).is_some())
        .then_some(command)
}

fn parse_http_target(raw: &str, strict: bool) -> Option<url::Url> {
    let authority = raw
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
        .then(|| &raw[7..])
        .or_else(|| {
            raw.get(..8)
                .filter(|prefix| prefix.eq_ignore_ascii_case("https://"))
                .map(|_| &raw[8..])
        });
    if raw.trim() != raw
        || raw.chars().any(char::is_control)
        || !authority.is_some_and(|rest| {
            !rest.is_empty() && !rest.starts_with('/') && !rest.starts_with('\\')
        })
    {
        return None;
    }
    if strict {
        if raw.chars().any(|ch| ch.is_whitespace() || ch == '\\') {
            return None;
        }
        let bytes = raw.as_bytes();
        for (index, byte) in bytes.iter().enumerate() {
            if *byte == b'%'
                && !(index + 2 < bytes.len()
                    && bytes[index + 1].is_ascii_hexdigit()
                    && bytes[index + 2].is_ascii_hexdigit())
            {
                return None;
            }
        }
    }
    let violation = std::cell::Cell::new(false);
    let mark_violation = |_| violation.set(true);
    let parsed = url::Url::options()
        .syntax_violation_callback(strict.then_some(&mark_violation as &dyn Fn(_)))
        .parse(raw)
        .ok()?;
    if violation.get()
        || !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
    {
        return None;
    }
    Some(parsed)
}

fn document_leaf_extension(target: &str) -> Option<&str> {
    target.rsplit(['\\', '/']).next()?.rsplit_once('.').map(|(_, extension)| extension)
}

/// Match the established document final-leaf extension rule.
pub(super) fn document_extension_supported(target: &str) -> bool {
    document_leaf_extension(target)
        .is_some_and(|extension| {
            ["txt", "rtf", "pdf", "docx", "xlsx", "pptx"]
                .iter().any(|allowed| extension.eq_ignore_ascii_case(allowed))
        })
}

fn argument_free_saved_document_extension(target: &str) -> bool {
    document_leaf_extension(target).is_some_and(|extension| {
        ["csv", "tsv", "md", "markdown"]
            .iter().any(|allowed| extension.eq_ignore_ascii_case(allowed))
    })
}

/// Admit saved document targets with their original arguments.
pub(super) fn saved_document(action: &Action) -> Option<ExternalCommand> {
    let command = multi_launcher::commands::parse_action(action).ok()?;
    document_external(action, &command).cloned()
}

pub(super) fn document_external<'a>(
    action: &Action,
    command: &'a multi_launcher::commands::Command,
) -> Option<&'a ExternalCommand> {
    let multi_launcher::commands::Command::External(command) = command else {
        return None;
    };
    if command.namespace.is_some()
        || command.target != action.action
        || command.args != action.args
        || !ordinary_path(&command.target, false)
    {
        return None;
    }
    document_extension_supported(&command.target).then_some(command)
}

/// Saved Search admits additional local documents after its owner verifies the file.
/// Other saved-action and indexed classifiers retain their existing extension rules.
pub(super) fn saved_search_document(action: &Action) -> Option<ExternalCommand> {
    let command = multi_launcher::commands::parse_action(action).ok()?;
    search_document_external(action, &command).cloned()
}

pub(super) fn search_document_external<'a>(
    action: &Action,
    command: &'a multi_launcher::commands::Command,
) -> Option<&'a ExternalCommand> {
    if let Some(document) = document_external(action, command) {
        return Some(document);
    }
    let multi_launcher::commands::Command::External(command) = command else {
        return None;
    };
    (action.args.is_none() && command.args.is_none() && command.namespace.is_none()
        && command.target == action.action && ordinary_path(&command.target, false)
        && !command.target.starts_with("\\\\") && !command.target.starts_with("//")
        && argument_free_saved_document_extension(&command.target))
        .then_some(command)
}

pub(super) fn ordinary_external(
    command: &multi_launcher::commands::Command,
) -> Option<&ExternalCommand> {
    let multi_launcher::commands::Command::External(command) = command else {
        return None;
    };
    (command.namespace.is_none() && ordinary_executable(&command.target)).then_some(command)
}

fn ordinary_executable(target: &str) -> bool {
    ordinary_path(target, true)
}

fn ordinary_path(target: &str, executable: bool) -> bool {
    if target.is_empty()
        || target.trim() != target
        || target.starts_with("\\\\?\\")
        || target.starts_with("\\\\.\\")
        || target.starts_with("//?/")
        || target.starts_with("//./")
        || target
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '<' | '>' | '|' | '?' | '*'))
    {
        return false;
    }
    let bytes = target.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if target
        .bytes()
        .enumerate()
        .any(|(i, b)| b == b':' && !(drive && i == 1))
    {
        return false;
    }
    let path = if drive { &target[2..] } else { target };
    if path.is_empty() {
        return false;
    }
    let unc = path.starts_with("\\\\") || path.starts_with("//");
    let parts: Vec<_> = path
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .collect();
    let drive_root = drive && path.chars().all(|c| c == '\\' || c == '/');
    let current_drive_root = !drive && (path == "\\" || path == "/");
    if (parts.is_empty() && (executable || !(drive_root || current_drive_root)))
        || (unc && parts.len() < if executable { 3 } else { 2 })
        || (executable
            && !std::path::Path::new(parts[parts.len() - 1])
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
    {
        return false;
    }
    parts.iter().all(|part| {
        if *part == "." || *part == ".." {
            return true;
        }
        if part.ends_with(' ') || part.ends_with('.') {
            return false;
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        !matches!(
            stem.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    })
}

fn presentation_owner_matches<T: PartialEq>(
    origin: Option<&T>,
    current: Option<&T>,
    blocked: bool,
) -> bool {
    !blocked && origin.is_some() && origin == current
}

fn deferred_inline_is_current(
    expected_generation: u64,
    generation: u64,
    expected_query: &str,
    results_query: &str,
    live_query: &str,
    owner_current: bool,
) -> bool {
    owner_current
        && generation == expected_generation
        && results_query == expected_query
        && live_query == expected_query
}

fn checked_task_manager_effect(
    current: impl Fn() -> bool,
    gate: &EffectGate,
    execute: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(current() && gate.claim(&current) && current(), "The Task Manager action was superseded.");
    execute()
}

fn checked_task_manager_gesture_effect(current: impl Fn() -> bool, claim: impl FnOnce() -> bool,
    execute: impl FnOnce() -> anyhow::Result<()>) -> anyhow::Result<()> {
    anyhow::ensure!(current() && claim() && current(), "The Task Manager Gesture was superseded.");
    execute()
}

fn task_manager_gesture_may_hide(active: bool, foreground: Option<ForegroundIdentity>, native: ForegroundIdentity) -> bool {
    active && foreground == Some(native)
}

// An entered launch can transfer focus to another process. A different
// window in this process, or an unknown foreground, is not a handoff.
fn task_manager_foreground_departure(
    foreground: Option<ForegroundIdentity>,
    native: ForegroundIdentity,
) -> bool {
    foreground.is_some_and(|identity| identity.process_id != native.process_id)
}

fn task_manager_handoff_current(
    succeeded: bool,
    entered: bool,
    lease_current: bool,
    window_active: bool,
    foreground: Option<ForegroundIdentity>,
    native: ForegroundIdentity,
) -> bool {
    succeeded && entered && lease_current && !window_active
        && task_manager_foreground_departure(foreground, native)
}

#[cfg(test)]
mod task_manager_effect_tests {
    use super::{checked_task_manager_effect, checked_task_manager_gesture_effect, task_manager_gesture_may_hide,
        task_manager_handoff_current, EffectGate, ForegroundIdentity};
    use std::cell::Cell;

    #[test]
    fn gesture_task_manager_effect_and_hide_require_current_owned_authority() {
        let current = Cell::new(false);
        let claimed = Cell::new(false);
        let calls = Cell::new(0);
        let execute = || checked_task_manager_gesture_effect(|| current.get(), || !claimed.replace(true), || {
            calls.set(calls.get() + 1);
            Ok(())
        });
        assert!(execute().is_err());
        assert!(!claimed.get());
        current.set(true);
        assert!(execute().is_ok());
        assert!(execute().is_err());
        assert_eq!(calls.get(), 1);
        assert!(checked_task_manager_gesture_effect(|| current.get(), || { current.set(false); true }, || panic!("revoked")).is_err());
        let native = ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 };
        let unrelated = ForegroundIdentity { hwnd: 4, process_id: 5, thread_id: 6 };
        assert!(task_manager_gesture_may_hide(true, Some(native), native));
        assert!(!task_manager_gesture_may_hide(false, Some(native), native));
        assert!(!task_manager_gesture_may_hide(true, Some(unrelated), native));
        assert!(!task_manager_gesture_may_hide(true, None, native));
    }

    #[test]
    fn task_manager_effect_rejects_stale_and_never_retries_a_failed_launch() {
        let gate = EffectGate::default();
        let current = Cell::new(false);
        let calls = Cell::new(0);
        let execute = || {
            calls.set(calls.get() + 1);
            anyhow::bail!("launch failed")
        };
        assert!(checked_task_manager_effect(|| current.get(), &gate, execute).is_err());
        current.set(true);
        assert!(checked_task_manager_effect(|| current.get(), &gate, execute).unwrap_err().to_string().contains("launch failed"));
        assert!(checked_task_manager_effect(|| current.get(), &gate, execute).is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn task_manager_receipt_requires_entered_success_and_external_departure() {
        let native = ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 };
        let local = ForegroundIdentity { hwnd: 4, ..native };
        let external = ForegroundIdentity { hwnd: 5, process_id: 6, thread_id: 7 };
        assert!(task_manager_handoff_current(true, true, true, false, Some(external), native));
        assert!(!task_manager_handoff_current(false, true, true, false, Some(external), native));
        assert!(!task_manager_handoff_current(true, false, true, false, Some(external), native));
        assert!(!task_manager_handoff_current(true, true, false, false, Some(external), native));
        assert!(!task_manager_handoff_current(true, true, true, true, Some(external), native));
        for foreground in [None, Some(native), Some(local)] {
            assert!(!task_manager_handoff_current(true, true, true, false, foreground, native));
        }
    }
}

pub(super) const CLOSE_STATUS: &str =
    "Wait for the application launch to finish before closing Multi Launcher.";

#[derive(Clone)]
pub(crate) struct Settings {
    pub(crate) preserve_command: bool,
    pub(crate) clear_query_after_run: bool,
    pub(crate) hide_after_run: bool,
    pub(crate) history_limit: usize,
    pub(crate) enable_toasts: bool,
    pub(crate) show_error_toasts: bool,
    pub(crate) show_inline_errors: bool,
    pub(crate) toast_duration: f32,
    pub(crate) clipboard_modify_hide_after_apply: bool,
}

pub(super) struct Stamp {
    pub root: WindowId,
    pub generation: u64,
    pub visibility_revision: u64,
    pub query: String,
    pub focus: Option<FocusHandle>,
}

impl Stamp {
    pub fn presentation_is_current(
        &self,
        root: WindowId,
        generation: u64,
        revision: u64,
        query: &str,
        visible: bool,
    ) -> bool {
        visible
            && self.root == root
            && self.generation == generation
            && self.visibility_revision == revision
            && self.query == query
    }

    pub fn may_refocus(&self, root: WindowId, active: bool) -> bool {
        active && self.root == root
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AssociationKind {
    Folder,
    Bookmark,
    SavedDocument,
    SavedFolder,
    SavedUrl,
    #[cfg(windows)]
    SavedShortcut,
    Web(super::search_providers::WebProvider),
}

impl AssociationKind {
    pub(super) fn from_provider_name(name: &str) -> Option<Self> {
        match name {
            "folders" => Some(Self::Folder),
            "bookmarks" => Some(Self::Bookmark),
            _ => super::search_providers::WebProvider::from_name(name).map(Self::Web),
        }
    }
}

pub(super) fn provider_association(
    origin: &super::LauncherResultOrigin,
    action: &Action,
) -> Option<(AssociationKind, ExternalCommand)> {
    match origin {
        super::LauncherResultOrigin::Provider(name) => provider_association_by_name(name, action),
        _ => None,
    }
}

pub(super) fn provider_association_by_name(
    name: &str,
    action: &Action,
) -> Option<(AssociationKind, ExternalCommand)> {
    let kind = AssociationKind::from_provider_name(name)?;
    association_command(kind, action).map(|command| (kind, command))
}

fn association_command(kind: AssociationKind, action: &Action) -> Option<ExternalCommand> {
    if action.args.is_some() {
        return None;
    }
    let multi_launcher::commands::Command::External(command) =
        multi_launcher::commands::parse_action(action).ok()?
    else {
        return None;
    };
    if command.namespace.is_some() || command.args.is_some() || command.target != action.action {
        return None;
    }
    let valid = match kind {
        AssociationKind::Folder => ordinary_path(&command.target, false),
        AssociationKind::SavedDocument | AssociationKind::SavedFolder => false,
        #[cfg(windows)]
        AssociationKind::SavedShortcut => false,
        AssociationKind::SavedUrl => false,
        AssociationKind::Bookmark | AssociationKind::Web(_) => {
            parse_http_target(&command.target, false).is_some_and(|url| {
                !matches!(kind, AssociationKind::Web(_)) || url.scheme() == "https"
            })
        }
    };
    valid.then_some(command)
}

fn checked_association(
    kind: AssociationKind,
    action: &Action,
    command: &ExternalCommand,
    query: &str,
) -> anyhow::Result<()> {
    #[cfg(windows)]
    if kind == AssociationKind::SavedShortcut {
        anyhow::ensure!(
            saved_shortcut(action).as_ref() == Some(command),
            "Invalid saved shortcut target"
        );
        return multi_launcher::actions::exec::launch_shortcut(&command.target);
    }
    if kind == AssociationKind::SavedFolder {
        return super::saved_folder::checked_association_with(action, command, |target| {
            multi_launcher::actions::exec::launch_association(target)
        });
    }
    if kind == AssociationKind::SavedUrl {
        return checked_saved_url_with(action, command, |target| {
            multi_launcher::actions::exec::launch_association(target)
        });
    }
    if kind == AssociationKind::SavedDocument {
        return checked_document_association_with(action, command, |target| {
            launch_saved_document_if_current(target, command.args.as_deref(), || true)
        });
    }
    if let AssociationKind::Web(provider) = kind {
        return checked_web_association_with(provider, action, command, query, |target| {
            multi_launcher::actions::exec::launch_association(target)
        });
    }
    checked_association_with(
        kind,
        action,
        command,
        multi_launcher::plugins::folders::FOLDERS_FILE,
        multi_launcher::plugins::bookmarks::BOOKMARKS_FILE,
        |target| multi_launcher::actions::exec::launch_association(target),
    )
}

fn checked_association_with(
    kind: AssociationKind,
    action: &Action,
    command: &ExternalCommand,
    folder_path: &str,
    bookmark_path: &str,
    launch: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        association_command(kind, action).as_ref() == Some(command),
        "Invalid provider target"
    );
    let current = match kind {
        AssociationKind::Folder => {
            multi_launcher::plugins::folders::folder_search_result_is_current(folder_path, action)?
        }
        AssociationKind::Bookmark => {
            multi_launcher::plugins::bookmarks::bookmark_search_result_is_current(
                bookmark_path,
                action,
            )?
        }
        AssociationKind::Web(_) | AssociationKind::SavedDocument | AssociationKind::SavedFolder | AssociationKind::SavedUrl => false,
        #[cfg(windows)]
        AssociationKind::SavedShortcut => false,
    };
    anyhow::ensure!(current, "The Search result is stale; refresh and try again");
    if kind == AssociationKind::Folder {
        anyhow::ensure!(
            std::path::Path::new(&command.target).is_dir(),
            "The folder is unavailable"
        );
    }
    launch(&command.target)
}

#[derive(Clone, Debug)]
pub(super) struct SavedFileCatalog {
    pub path: std::path::PathBuf,
    pub rows: Arc<[Action]>,
    pub revision: u64,
    pub epoch: Arc<AtomicU64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SavedFileKind { Document, Application, Directory }

#[derive(Clone, Debug)]
pub(super) struct GuardedSavedFile {
    competing_folder_store: Option<String>,
    catalog: SavedFileCatalog,
    row: Action,
    kind: SavedFileKind,
    command: ExternalCommand,
    original: Arc<std::fs::File>,
}

impl GuardedSavedFile {
    pub(super) fn prepare(catalog: &SavedFileCatalog, step: &Action) -> anyhow::Result<Self> {
        Self::prepare_target(catalog, step, false, None)
    }

    pub(super) fn prepare_directory(catalog: &SavedFileCatalog, step: &Action, folder_store: Option<&str>) -> anyhow::Result<Self> {
        Self::prepare_target(catalog, step, true, folder_store)
    }

    fn prepare_target(catalog: &SavedFileCatalog, step: &Action, directory: bool, folder_store: Option<&str>) -> anyhow::Result<Self> {
        anyhow::ensure!(step.args.as_ref().is_none_or(|args| !args.trim().is_empty() && !args.contains('\0')),
            "Invalid saved file arguments");
        let mut candidates = catalog.rows.iter().filter(|row| {
            row.label == step.label && row.action == step.action && row.args == step.args
        });
        let row = candidates.next().ok_or_else(|| {
            anyhow::anyhow!("No saved action matches this step’s label, path and arguments.")
        })?;
        anyhow::ensure!(candidates.next().is_none(), "Saved file is ambiguous");
        let (kind, command) = if directory {
            anyhow::ensure!(row.args.is_none(), "Saved directories cannot have arguments");
            let command = super::saved_folder::candidate(row)
                .ok_or_else(|| anyhow::anyhow!("Invalid saved directory"))?;
            (SavedFileKind::Directory, command)
        } else if let Some(command) = saved_local_application(row) {
            (SavedFileKind::Application, command)
        } else if row.args.is_none() && let Some(command) = saved_document(row) {
            (SavedFileKind::Document, command)
        } else {
            anyhow::bail!("Unsupported saved file");
        };
        anyhow::ensure!(catalog.epoch.load(Ordering::Acquire) == catalog.revision
            && saved_catalog_matches(&catalog.path, &catalog.rows, row), "Saved files changed");
        let original = Arc::new(Self::open_local(row, kind, &command)?);
        let receipt = Self { catalog: catalog.clone(), row: row.clone(), kind, command, original,
            competing_folder_store: folder_store.map(str::to_owned) };
        receipt.check_assignment()?;
        Ok(receipt)
    }

    fn check_assignment(&self) -> anyhow::Result<()> {
        if let Some(store) = &self.competing_folder_store {
            let folder = Action { desc: self.row.action.clone(), ..self.row.clone() };
            anyhow::ensure!(!multi_launcher::plugins::folders::folder_search_result_is_current(store, &folder)?,
                "The directory is assigned to both Apps and Folders");
        }
        Ok(())
    }

    fn open_local(row: &Action, kind: SavedFileKind, command: &ExternalCommand) -> anyhow::Result<std::fs::File> {
        let path = std::path::Path::new(&command.target);
        anyhow::ensure!(path.is_absolute() && !command.target.starts_with("//"), "Expected a local file");
        if kind == SavedFileKind::Directory {
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT};
                super::saved_folder::checked_association_with(row, command, |_| Ok(()))?;
                let handle = std::fs::OpenOptions::new().read(true)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
                    .open(path)?;
                anyhow::ensure!(handle.metadata()?.is_dir(), "Saved directory changed");
                multi_launcher::actions::exec::checked_local_directory(path)?;
                return Ok(handle);
            }
            #[cfg(not(windows))]
            anyhow::bail!("Saved directories require Windows");
        }
        #[cfg(windows)]
        multi_launcher::actions::exec::checked_local_file(path)?;
        match kind {
            SavedFileKind::Directory => unreachable!(),
            SavedFileKind::Document => checked_document_association_with(row, command, |_| Ok(()))?,
            SavedFileKind::Application => anyhow::ensure!(saved_local_application(row).as_ref() == Some(command)
                && multi_launcher::actions::exec::launch_uses_process(&command.target, command.args.as_deref()),
                "Invalid saved application"),
        }
        Ok(std::fs::File::open(path)?)
    }

    fn same_file(&self) -> anyhow::Result<bool> {
        let file = Self::open_local(&self.row, self.kind, &self.command)?;
        #[cfg(windows)]
        { Ok(multi_launcher::file_operations::same_open_file(&self.original, &file)?) }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let (a, b) = (self.original.metadata()?, file.metadata()?);
            Ok(a.dev() == b.dev() && a.ino() == b.ino())
        }
        #[cfg(not(any(windows, unix)))]
        { Ok(false) }
    }

    pub(super) fn projection_current(&self) -> bool {
        self.catalog.epoch.load(Ordering::Acquire) == self.catalog.revision
    }

    pub(super) fn run(&self, guard: &OmniGuard, canonical: impl Fn() -> bool, live: impl Fn() -> bool) -> anyhow::Result<()> {
        self.run_with(|| guard.current() && live(), canonical,
            || guard.effect_current_while(|| live() && self.projection_current()),
            |kind, command, verify| match kind {
                SavedFileKind::Directory => super::saved_folder::checked_association_with(&self.row, command, |target| {
                    multi_launcher::actions::exec::launch_association_if_current(target, verify)
                }),
                SavedFileKind::Document => launch_saved_document_if_current(&command.target, None, verify),
                SavedFileKind::Application => multi_launcher::actions::exec::launch_with_identity_if_current(
                    &command.target, command.args.as_deref(), verify,
                ).map(|_| ()),
            })
    }

    fn run_with(
        &self, current: impl Fn() -> bool, canonical: impl Fn() -> bool, claim: impl Fn() -> bool,
        launch: impl FnOnce(SavedFileKind, &ExternalCommand, &mut dyn FnMut() -> bool) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(current() && self.projection_current() && self.same_file()?, "Saved file changed");
        let mut attempted = false;
        let mut accepted = false;
        let result = launch(self.kind, &self.command, &mut || {
            if std::mem::replace(&mut attempted, true) { return false; }
            accepted = current() && self.projection_current()
                && canonical()
                && saved_catalog_matches(&self.catalog.path, &self.catalog.rows, &self.row)
                && self.check_assignment().is_ok()
                && self.same_file().unwrap_or(false)
                && self.projection_current() && current() && claim();
            accepted
        });
        result?;
        anyhow::ensure!(accepted, "Saved file launch is no longer current");
        Ok(())
    }
}

/// An exact stock Folder row and its typed literal association destination.
#[derive(Clone, Debug)]
pub(super) struct GuardedFolder {
    row: Action,
    command: ExternalCommand,
    store_path: String,
    competing_apps: Option<std::path::PathBuf>,
    named_directory: Option<Arc<std::fs::File>>,
}

impl GuardedFolder {
    pub(super) fn prepare(store_path: &str, row: Action) -> anyhow::Result<Self> {
        let Some((AssociationKind::Folder, command)) = provider_association_by_name("folders", &row) else {
            anyhow::bail!("Invalid saved Folder target");
        };
        checked_association_with(
            AssociationKind::Folder, &row, &command, store_path, "", |_| Ok(()),
        )?;
        Ok(Self { row, command, store_path: store_path.to_owned(), competing_apps: None, named_directory: None })
    }

    pub(super) fn prepare_named(
        store_path: &str,
        row: Action,
        catalog: Option<&SavedFileCatalog>,
    ) -> anyhow::Result<Self> {
        let mut folder = Self::prepare(store_path, row)?;
        // An ordinary directory can be assigned in either picker. File-shaped
        // names excluded by the App directory picker keep their Folder owner.
        if super::saved_folder::candidate(&folder.row).is_some() {
            folder.competing_apps = Some(catalog.map(|catalog| catalog.path.clone())
                .unwrap_or_else(|| std::path::Path::new(store_path).with_file_name(super::add_action::ACTIONS_FILE)));
            anyhow::ensure!(folder.assignment_current(), "The saved Folder's App assignment is ambiguous or unavailable");
        }
        Ok(folder)
    }

    pub(super) fn pin_for_sequence(mut self) -> anyhow::Result<Self> {
        self.named_directory = Some(Arc::new(self.open_named_directory()?));
        Ok(self)
    }

    // A named step can wait behind other launches and delays. Keep the original
    // directory open so replacing it under the same spelling cannot reuse its ID.
    fn open_named_directory(&self) -> anyhow::Result<std::fs::File> {
        let path = std::path::Path::new(&self.command.target);
        #[cfg(windows)]
        {
            use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
            use windows::Win32::Storage::FileSystem::{
                FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            };
            multi_launcher::actions::exec::checked_local_directory(path)?;
            let file = std::fs::OpenOptions::new().read(true)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(path)?;
            let metadata = file.metadata()?;
            anyhow::ensure!(metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
                "The saved Folder is no longer an ordinary directory");
            multi_launcher::actions::exec::checked_local_directory(path)?;
            Ok(file)
        }
        #[cfg(unix)]
        {
            anyhow::ensure!(path.is_absolute() && !self.command.target.starts_with("//"),
                "Expected a local directory");
            for parent in path.ancestors() {
                anyhow::ensure!(std::fs::symlink_metadata(parent)?.is_dir(), "Invalid saved Folder path");
            }
            let file = std::fs::File::open(path)?;
            anyhow::ensure!(file.metadata()?.is_dir(), "The saved Folder changed");
            Ok(file)
        }
        #[cfg(not(any(windows, unix)))]
        anyhow::bail!("Saved Folder identity checks are unavailable")
    }

    fn named_directory_current(&self) -> bool {
        let Some(original) = &self.named_directory else { return true; };
        let Ok(current) = self.open_named_directory() else { return false; };
        #[cfg(windows)]
        { multi_launcher::file_operations::same_open_file(original, &current).unwrap_or(false) }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            matches!((original.metadata(), current.metadata()), (Ok(a), Ok(b))
                if a.dev() == b.dev() && a.ino() == b.ino())
        }
        #[cfg(not(any(windows, unix)))]
        { false }
    }

    fn claim_current(&self, claim: impl FnOnce() -> bool) -> bool {
        self.assignment_current() && self.named_directory_current() && claim()
    }

    fn assignment_current(&self) -> bool {
        use multi_launcher::common::persistence::LoadState;
        let Some(path) = &self.competing_apps else { return true; };
        match multi_launcher::actions::load_actions_typed(path) {
            Ok(LoadState::Missing | LoadState::Empty) => true,
            Ok(LoadState::Loaded(rows)) => !rows.iter().any(|row| {
                row.label == self.row.label && row.action == self.row.action && row.args.is_none()
            }),
            Err(_) => false,
        }
    }

    pub(super) fn run(&self, guard: &OmniGuard, canonical: impl Fn() -> bool, live: impl Fn() -> bool) -> anyhow::Result<()> {
        checked_folder_effect_with(
            &self.row, &self.command, &self.store_path,
            || guard.current() && live(), canonical,
            || self.claim_current(|| guard.effect_current_while(&live)),
            |target, verify| multi_launcher::actions::exec::launch_association_if_current(target, verify),
        )
    }
}

fn checked_folder_effect_with(
    row: &Action,
    command: &ExternalCommand,
    store_path: &str,
    current: impl Fn() -> bool,
    canonical: impl Fn() -> bool,
    claim: impl Fn() -> bool,
    launch: impl FnOnce(&str, &mut dyn FnMut() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(current(), "Saved Folder launch is no longer current");
    checked_association_with(AssociationKind::Folder, row, command, store_path, "", |target| {
        let mut refused = false;
        // Called by the platform association immediately before opening the literal path.
        let result = launch(target, &mut || {
            let admitted = current()
                && multi_launcher::plugins::folders::folder_search_result_is_current(store_path, row).unwrap_or(false)
                && canonical()
                && std::path::Path::new(target).is_dir()
                && current() && claim();
            refused |= !admitted;
            admitted
        });
        anyhow::ensure!(!refused, "Saved Folder launch is no longer current");
        result
    })
}

fn checked_document_association_with(
    action: &Action,
    command: &ExternalCommand,
    launch: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        saved_search_document(action).as_ref() == Some(command),
        "Invalid saved document target"
    );
    let path = std::path::absolute(&command.target)
        .map_err(|error| anyhow::anyhow!("Document path is unavailable: {error}"))?;
    #[cfg(windows)]
    if argument_free_saved_document_extension(&command.target) {
        multi_launcher::actions::exec::checked_local_file(&path)?;
    }
    for ancestor in path.ancestors().filter(|path| !path.as_os_str().is_empty()) {
        let metadata = std::fs::symlink_metadata(ancestor)
            .map_err(|error| anyhow::anyhow!("Document path is unavailable: {error}"))?;
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt;
            use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        };
        #[cfg(not(windows))]
        let reparse = metadata.file_type().is_symlink();
        anyhow::ensure!(!reparse, "Document path contains a reparse point");
        if ancestor == path.as_path() {
            anyhow::ensure!(metadata.is_file(), "Document target is not a file");
        }
    }
    launch(&command.target)
}

fn launch_saved_document_if_current(
    target: &str,
    args: Option<&str>,
    current: impl FnOnce() -> bool,
) -> anyhow::Result<()> {
    if args.is_some_and(|args| !args.trim().is_empty()) {
        multi_launcher::actions::exec::launch_with_identity_if_current(target, args, current)
            .map(|_| ())
    } else {
        multi_launcher::actions::exec::launch_association_if_current(target, current)
    }
}

fn checked_saved_url_with(
    action: &Action,
    command: &ExternalCommand,
    launch: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(saved_url(action).as_ref() == Some(command), "Invalid saved URL");
    launch(&command.target)
}

fn checked_saved_association_with(
    kind: AssociationKind, action: &Action, command: &ExternalCommand,
    launch: impl FnOnce(&str) -> anyhow::Result<()>,
    shortcut: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    match kind {
        AssociationKind::SavedFolder => super::saved_folder::checked_association_with(action, command, launch),
        AssociationKind::SavedDocument => checked_document_association_with(action, command, launch),
        AssociationKind::SavedUrl => checked_saved_url_with(action, command, launch),
        #[cfg(windows)]
        AssociationKind::SavedShortcut => {
            anyhow::ensure!(saved_shortcut(action).as_ref() == Some(command), "Invalid saved shortcut");
            shortcut(&command.target)
        }
        _ => { let _ = shortcut; anyhow::bail!("Unsupported saved association") }
    }
}

fn checked_web_association_with(
    provider: super::search_providers::WebProvider,
    action: &Action,
    command: &ExternalCommand,
    query: &str,
    launch: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        association_command(AssociationKind::Web(provider), action).as_ref() == Some(command),
        "Invalid provider target"
    );
    anyhow::ensure!(
        provider.is_current(query, action, None, None),
        "The Search result is stale; refresh and try again"
    );
    launch(&command.target)
}

#[derive(Clone, Copy)]
pub(super) enum DiagnosticKind {
    Date,
    Unit,
}

/// Dashboard associations share launcher admission and completion. Each
/// variant validates its own catalog, provider page or layout provenance.
#[derive(Clone)]
pub(super) enum DashboardAssociation {
    Document(super::dashboard::DocumentOrigin),
    SavedPin(super::dashboard::SavedPinOrigin),
    FrequentSaved(super::dashboard::FrequentSavedOrigin),
    PinnedResult(super::dashboard::PinnedResultOrigin),
    Weather(super::dashboard::WeatherOrigin),
    WebHome(super::dashboard::plugin_home::WebHomeOrigin),
    WebQuery(super::dashboard::plugin_home::WebQueryOrigin),
}

#[derive(Clone)]
pub(super) enum DashboardHistoryOrigin {
    Recent(super::dashboard::RecentCommandOrigin),
    Pinned(super::dashboard::PinnedResultOrigin),
}

impl DashboardHistoryOrigin {
    fn layout_current(&self) -> bool {
        match self {
            Self::Recent(origin) => origin.layout_current(),
            Self::Pinned(origin) => origin.layout_current(),
        }
    }

    fn effect_current(&self) -> bool {
        self.layout_current() && match self {
            Self::Recent(_) => true,
            Self::Pinned(origin) => origin.history_snapshot_current(),
        }
    }

    fn current(&self, root: &RootWindow, window: &Window, cx: &gpui_kit::App) -> bool {
        match self {
            Self::Recent(origin) => root.dashboard_recent_command_origin_current(origin, window, cx),
            Self::Pinned(origin) => origin.current(root, window, cx),
        }
    }
}

impl DashboardAssociation {
    fn revision(&self) -> u64 {
        match self {
            Self::Document(origin) => origin.revision(),
            Self::SavedPin(origin) => origin.revision(),
            Self::FrequentSaved(origin) => origin.revision(),
            Self::PinnedResult(origin) => origin.revision(),
            Self::Weather(origin) => origin.revision,
            Self::WebHome(origin) => origin.revision(),
            Self::WebQuery(origin) => origin.revision(),
        }
    }

    fn action(&self) -> &Action {
        match self {
            Self::Document(origin) => origin.action(),
            Self::SavedPin(origin) => origin.action(),
            Self::FrequentSaved(origin) => origin.action(),
            Self::PinnedResult(origin) => origin.action(),
            Self::Weather(origin) => &origin.projected.action,
            Self::WebHome(origin) => origin.action(),
            Self::WebQuery(origin) => origin.action(),
        }
    }

    fn query_override(&self) -> Option<&str> {
        match self {
            Self::Document(origin) => Some(&origin.action().label),
            Self::SavedPin(origin) => Some(&origin.action().label),
            Self::FrequentSaved(origin) => Some(&origin.action().label),
            Self::PinnedResult(origin) => Some(&origin.action().label),
            Self::Weather(origin) => origin.projected.query_override.as_deref(),
            Self::WebHome(origin) => Some(&origin.action().label),
            Self::WebQuery(origin) => Some(&origin.action().label),
        }
    }

    fn current(&self, root: &RootWindow, window: &Window, cx: &gpui_kit::App) -> bool {
        match self {
            Self::Document(origin) => origin.current(root, window, cx),
            Self::SavedPin(origin) => origin.current(root, window, cx),
            Self::FrequentSaved(origin) => origin.current(root, window, cx),
            Self::PinnedResult(origin) => (origin.folder_command().is_some() || origin.bookmark_command().is_some()) && origin.current(root, window, cx),
            Self::Weather(origin) => origin.current(root, window, cx),
            Self::WebHome(origin) => origin.current(root, window, cx),
            Self::WebQuery(origin) => origin.current(root, window, cx),
        }
    }

    fn handoff_current(&self, root: &RootWindow, window: &Window) -> bool {
        match self {
            Self::Document(origin) => origin.handoff_current(root, window),
            Self::SavedPin(origin) => origin.handoff_current(root, window),
            Self::FrequentSaved(origin) => origin.handoff_current(root, window),
            Self::PinnedResult(origin) => origin.folder_handoff_current(root, window) || origin.bookmark_handoff_current(root, window),
            Self::Weather(origin) => origin.layout_current(),
            Self::WebHome(origin) => origin.handoff_current(root, window),
            Self::WebQuery(origin) => origin.handoff_current(root, window),
        }
    }
}

fn sheet_stopwatch_copy(choice: &multi_launcher::universal_actions::UniversalAction) -> bool {
    matches!(&choice.operation, multi_launcher::universal_actions::UniversalActionOperation::UiIntent(
        multi_launcher::universal_actions::UniversalUiIntent::CopyStopwatchTime { .. }))
}

fn clipboard_request(command: &RunCommand) -> bool {
    matches!(command, RunCommand::GeneratedPasswordCopy { .. } | RunCommand::CheckedProviderCopy { .. } | RunCommand::ClipboardUndo(..)
        | RunCommand::ClipboardExecute { .. } | RunCommand::SnippetRun { .. } | RunCommand::DashboardClipboardCopy { .. })
        || matches!(command, RunCommand::SheetTimerWatch { choice, .. } if sheet_stopwatch_copy(choice))
}

#[derive(Clone)]
pub(super) enum RunCommand {
    GeneratedPasswordCopy {
        length: usize,
        guard: OmniGuard,
        generation: u64,
        generation_signal: Arc<AtomicU64>,
        input_epoch: u64,
        input_epoch_signal: Arc<AtomicU64>,
        settings_epoch: u64,
        settings_signal: Arc<AtomicU64>,
    },
    CheckedProviderCopy {
        provider: &'static str,
        dashboard_query: Option<(String, super::dashboard::PinnedResultOrigin)>,
        text: String,
        authority: Arc<dyn Fn() -> bool + Send + Sync>,
        guard: OmniGuard,
        generation: u64,
        generation_signal: Arc<AtomicU64>,
        input_epoch: u64,
        input_epoch_signal: Arc<AtomicU64>,
        gesture: Option<super::gesture_query::GestureClipboardReceipt>,
    },
    KeysSearch {
        target: super::keys_search::Target,
        guard: OmniGuard,
        generation: u64,
        generation_signal: Arc<AtomicU64>,
        input_epoch: u64,
        input_epoch_signal: Arc<AtomicU64>,
    },
    MediaSearch {
        guard: OmniGuard,
        generation: u64,
        generation_signal: Arc<AtomicU64>,
        input_epoch: u64,
        input_epoch_signal: Arc<AtomicU64>,
        gesture: Option<super::gesture_query::GestureMediaReceipt>,
    },
    DashboardMedia { origin: super::dashboard::DashboardMediaOrigin, guard: OmniGuard },
    DashboardSystem { origin: super::dashboard::DashboardSystemOrigin, guard: OmniGuard },
    DashboardLayout { origin: super::dashboard::DashboardLayoutOrigin, guard: OmniGuard, _flight: super::layout_preview::EffectFlight },
    TaskManagerSearch {
        guard: OmniGuard,
        generation: u64,
        generation_signal: Arc<AtomicU64>,
        input_epoch: u64,
        input_epoch_signal: Arc<AtomicU64>,
        gesture: Option<super::gesture_query::GestureTaskManagerReceipt>,
    },
    VirtualDesktop { authority: super::virtual_desktop_search::Authority, guard: OmniGuard, switched: Arc<AtomicBool> },
    ProcessSwitch { delivery: ProcessDelivery, guard: OmniGuard },
    SystemSearch { command: multi_launcher::commands::SystemCommand, guard: OmniGuard, generation: u64, generation_signal: Arc<AtomicU64>, activation_epoch: u64, activation_signal: Arc<AtomicU64> },
    ProcessKill { authority: super::process_search::KillAuthority, guard: OmniGuard, generation: u64, generation_signal: Arc<AtomicU64>, activation_epoch: u64, activation_signal: Arc<AtomicU64>, dashboard: Option<super::dashboard::DashboardProcessOrigin> },
    GestureExternal { command: ExternalCommand, guard: super::gesture_query::Request, visibility: super::RootVisibility, admission: Arc<RestartAdmission>, gate: Arc<EffectGate> },
    GestureSaved { command: ExternalCommand, guard: OmniGuard, receipt: GestureSavedReceipt },
    TimerCreate { session: Arc<multi_launcher::plugins::timer_session::TimerSession>, command: multi_launcher::commands::TimerCommand, guard: OmniGuard, lane: Arc<super::timer_view::TypedTimerLane>, gesture: Option<super::gesture_query::GestureTimerReceipt> },
    DashboardTimer {
        session: Arc<multi_launcher::plugins::timer_session::TimerSession>,
        operation: multi_launcher::plugins::timer_session::DashboardTimerAction,
        generation: u64,
        kind: multi_launcher::plugins::timer_session::TimerKind,
        origin: super::dashboard::TimerActionOrigin,
        guard: OmniGuard,
        _lane: Arc<super::timer_view::TypedTimerLane>,
    },
    TimerSearchMutation {
        session: Arc<multi_launcher::plugins::timer_session::TimerSession>,
        entry: super::timer_search::SearchRow,
        generation: u64,
        index: usize,
        input_epoch: u64,
        input_epoch_signal: Arc<AtomicU64>,
        guard: OmniGuard,
        _lane: Arc<super::timer_view::TypedTimerLane>,
        gesture: Option<super::gesture_query::GestureTimerMutationReceipt>,
    },
    SheetTimerWatch {
        target: super::action_sheet::SheetTimerWatch,
        choice: multi_launcher::universal_actions::UniversalAction,
        generation: u64,
        index: usize,
        input_epoch: u64,
        input_epoch_signal: Arc<AtomicU64>,
        guard: OmniGuard,
        _lane: Option<Arc<super::timer_view::TypedTimerLane>>,
    },
    StopwatchSearch {
        entry: super::stopwatch_search::SearchRow,
        command: multi_launcher::commands::TimerCommand,
        generation: u64,
        index: usize,
        input_epoch: u64,
        input_epoch_signal: Arc<AtomicU64>,
        guard: OmniGuard,
        gesture: Option<super::gesture_query::GestureStopwatchReceipt>,
    },
    HistoryClear { snapshot: Arc<std::collections::VecDeque<HistoryEntry>>, guard: OmniGuard },
    HistoryReplay {
        receipt: Arc<super::history_search::Receipt>,
        epoch: Arc<AtomicU64>,
        guard: OmniGuard,
        dashboard: Option<DashboardHistoryOrigin>,
    },
    DashboardDocument {
        command: ExternalCommand,
        origin: DashboardAssociation,
        guard: OmniGuard,
    },
    External { command: ExternalCommand, association: Option<AssociationKind>, root_policy: RootLauncherPolicy },
    Omni { command: ExternalCommand, target: OmniTarget, guard: OmniGuard },
    Indexed { command: ExternalCommand, authority: super::indexed_applications::LaunchAuthority, root_policy: RootLauncherPolicy },
    Favorite(ExternalCommand),
    FavoriteAssociation { command: ExternalCommand, origin: super::favorite_search::AssociationOrigin, guard: OmniGuard },
    TempfileCreate { command: multi_launcher::commands::StorageCommand, guard: OmniGuard,
        gesture: Option<super::gesture_query::GestureTempfileReceipt> },
    TempfileOpen {
        guard: OmniGuard,
        dashboard: Option<(multi_launcher::actions::tempfiles::ListedTempFile, super::dashboard::TempfilesOrigin)>,
        gesture: Option<super::gesture_query::GestureTempfileReceipt>,
    },
    TempfileMutation {
        command: multi_launcher::commands::StorageCommand,
        row: multi_launcher::actions::tempfiles::ListedTempFile,
        guard: OmniGuard,
        dashboard: Option<super::dashboard::TempfilesMutationOrigin>,
        context: Option<(Arc<AtomicU64>, u64)>,
    },
    TempfileClear {
        receipt: Arc<std::sync::Mutex<Option<multi_launcher::actions::tempfiles::CheckedTempClear>>>,
        guard: OmniGuard,
        serial: u64,
        origin: super::tempfile_clear::Origin,
    },
    RecycleClean { delivery: super::recycle_clean::Delivery, guard: OmniGuard },
    BrowserSwitch { delivery: super::browser_tabs::Delivery, guard: OmniGuard },
    Todo { owner: Arc<multi_launcher::plugins::todo::CheckedTodoOwner>, receipt: multi_launcher::plugins::todo::CheckedTodoReceipt, scope: Arc<AtomicU64>, revision: u64, guard: OmniGuard, membership: Arc<dyn Fn() -> bool + Send + Sync>, gesture: Option<GestureTodoCompletion> },
    TodoAdd { receipt: Arc<super::todo_add::Receipt>, guard: OmniGuard, input_epoch: u64, input_epoch_signal: Arc<AtomicU64> },
    TodoMutation { receipt: Arc<super::todo_add::MutationReceipt>, guard: OmniGuard, input_epoch: u64, input_epoch_signal: Arc<AtomicU64> },
    CalendarJump { direct: Option<calendar_view::OpenAuthority>, owner: Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>, snapshot: Arc<multi_launcher::plugins::calendar::CheckedCalendarSnapshot>, scope: Arc<AtomicU64>, revision: u64, guard: OmniGuard, day: chrono::NaiveDate },
    Copy(String),
    WindowSwitch(multi_launcher::window_activation::CheckedWindowSwitch, window_search::WindowInvocation),
    GestureWindowSwitch { checked: multi_launcher::window_activation::CheckedWindowSwitch, delivery: GestureWindowDelivery },
    DashboardWindowSwitch { checked: multi_launcher::window_activation::CheckedWindowSwitch, delivery: DashboardWindowDelivery },
    DashboardWindowClose { checked: multi_launcher::window_close::CheckedWindowClose, origin: super::dashboard::DashboardWindowOrigin, guard: OmniGuard },
    WindowClose(multi_launcher::window_close::CheckedWindowClose, window_search::WindowInvocation),
    Calculator(super::calculator_search::ScalarResult),
    CalculatorHistory(super::calculator_search::HistoryResult),
    DashboardClipboardCopy { origin: super::dashboard::ClipboardHistoryCopyOrigin, guard: OmniGuard },
    ClipboardUndo(Arc<dyn Fn() -> bool + Send + Sync>, Arc<std::sync::atomic::AtomicBool>,
        Option<(multi_launcher::clipboard_modify::clipboard::UndoWitness, super::gesture_query::GestureClipboardReceipt,
            Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>)>),
    ClipboardExecute {
        intent: multi_launcher::clipboard_modify::parser::ClipboardModifyIntent,
        catalog: Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>,
        canonical: String,
        hide: bool,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
        lease: Arc<std::sync::atomic::AtomicBool>,
        gesture: Option<super::gesture_query::GestureClipboardReceipt>,
    },
    SnippetRun {
        radial: bool,
        gesture: Option<super::gesture_query::GestureClipboardReceipt>,
        entry: multi_launcher::plugins::snippets::SnippetEntry,
        dashboard: Option<super::dashboard::DashboardSnippetOrigin>,
        path: std::path::PathBuf,
        history_query: String,
        timestamp: chrono::DateTime<chrono::FixedOffset>,
        origin: Option<multi_launcher::active_window::ExternalForegroundWindow>,
        owner: Arc<multi_launcher::plugins::snippets::SnippetSearchOwner>,
        snapshot: multi_launcher::plugins::snippets::SnippetSearchSnapshot,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
        lease: Arc<std::sync::atomic::AtomicBool>,
    },
    SnippetUpsert {
        alias: String,
        text: String,
        owner: Arc<multi_launcher::plugins::snippets::SnippetSearchOwner>,
        snapshot: multi_launcher::plugins::snippets::SnippetSearchSnapshot,
        epoch: u64,
        authority_epoch: Arc<AtomicU64>,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
        receipt_current: Arc<dyn Fn() -> bool + Send + Sync>,
        lease: Arc<AtomicBool>,
    },
    Diagnostic { kind: DiagnosticKind, message: String },
}

#[derive(Clone)]
pub(super) struct ProcessDelivery {
    authority: super::process_search::Authority,
    generation: u64,
    generation_signal: Arc<AtomicU64>,
    activation_epoch: u64,
    activation_signal: Arc<AtomicU64>,
    gesture: Option<(super::gesture_query::Request, super::invocation::Turn)>,
    dashboard: Option<super::dashboard::DashboardProcessOrigin>,
    selected: Arc<Mutex<Option<multi_launcher::window_catalog::WindowSwitchIdentity>>>,
}

#[derive(Clone)]
pub(super) struct DashboardWindowDelivery {
    origin: super::dashboard::DashboardWindowOrigin,
    guard: OmniGuard,
    target: ForegroundIdentity,
}

#[derive(Clone)]
pub(super) struct GestureWindowDelivery {
    authority: super::window_search::SwitchAuthority,
    receipt: super::gesture_query::GestureWindowReceipt,
    guard: OmniGuard,
    target: ForegroundIdentity,
}

impl GestureWindowDelivery {
    fn current(&self) -> bool {
        self.guard.current() && !self.guard.visibility.has_current_visibility_request()
            && self.receipt.current() && self.authority.live()
    }
    fn handoff_current(&self) -> bool {
        process_dashboard_handoff_current(self.guard.effect_gate.is_entered(), current_foreground_identity(), Some(self.target),
            || self.guard.receipt_current() && !self.guard.visibility.has_current_visibility_request() && self.receipt.current(),
            || self.authority.target_current())
    }
    fn checked_current(&self) -> bool {
        self.authority.target_current() && (self.current() || self.handoff_current())
    }
}

impl DashboardWindowDelivery {
    fn current(&self) -> bool { self.guard.current() && self.origin.current() }
    fn handoff_current(&self) -> bool {
        process_dashboard_handoff_current(self.guard.effect_gate.is_entered(), current_foreground_identity(), Some(self.target),
            || self.guard.receipt_current() && !self.guard.visibility.has_current_visibility_request(),
            || self.origin.settlement_current() && self.origin.birth_current())
    }
    fn checked_current(&self) -> bool { self.origin.birth_current() && (self.current() || self.handoff_current()) }
}

impl ProcessDelivery {
    fn live(&self, guard: &OmniGuard) -> bool {
        guard.receipt_current() && !guard.visibility.has_current_visibility_request() && self.authority.live()
            && self.dashboard.as_ref().is_none_or(|origin| origin.current()
                || self.dashboard_handoff_current(guard, current_foreground_identity()))
            && self.generation_signal.load(Ordering::Acquire) == self.generation
            && self.activation_signal.load(Ordering::Acquire) == self.activation_epoch
            && self.gesture.as_ref().is_none_or(|(request, turn)| request.owner.is_current(&request.release)
                && !turn.pending() && !turn.help_pending())
    }

    fn current(&self, guard: &OmniGuard) -> bool {
        self.live(guard) && self.authority.process_current() && self.live(guard)
    }

    fn dashboard_handoff_current(&self, guard: &OmniGuard, foreground: Option<ForegroundIdentity>) -> bool {
        process_dashboard_handoff_current(
            guard.effect_gate.is_entered(), foreground, self.target(),
            || guard.receipt_current() && !guard.visibility.has_current_visibility_request()
                && self.authority.live()
                && self.generation_signal.load(Ordering::Acquire) == self.generation
                && self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            || self.dashboard.as_ref().is_some_and(|origin| origin.settlement_current()),
        )
    }

    fn target(&self) -> Option<ForegroundIdentity> {
        let selected = self.selected.lock().ok()?.clone()?;
        Some(ForegroundIdentity { hwnd: selected.native.hwnd, process_id: selected.native.pid, thread_id: selected.native.tid })
    }
}

fn process_focus_handoff(entered: bool, foreground: Option<ForegroundIdentity>, target: Option<ForegroundIdentity>) -> bool {
    entered && target.is_some() && foreground == target
}

fn revoke_on_deactivation(shell_handoff: bool, gate_revoked: bool, exact_dashboard_handoff: bool) -> bool {
    gate_revoked || (!shell_handoff && !exact_dashboard_handoff)
}

fn checked_native_switch_handoff(success: bool, checked_current: bool,
    foreground: Option<ForegroundIdentity>, target: Option<ForegroundIdentity>) -> bool {
    success && checked_current && target.is_some() && foreground == target
}

fn dashboard_system_settlement_current(
    entered_success: bool, native_current: bool, source_current: bool,
    presentation_current: bool, blocked: bool,
) -> bool {
    entered_success && native_current && source_current && presentation_current && !blocked
}

fn process_dashboard_handoff_current(
    entered: bool, foreground: Option<ForegroundIdentity>, target: Option<ForegroundIdentity>,
    current: impl FnOnce() -> bool, settlement_current: impl FnOnce() -> bool,
) -> bool {
    process_focus_handoff(entered, foreground, target) && current() && settlement_current()
}

#[derive(Clone)]
pub(super) enum OmniTarget {
    Saved(Option<AssociationKind>),
    Indexed(super::indexed_applications::LaunchAuthority),
    Folder,
    Bookmark,
    Tempfile(multi_launcher::actions::tempfiles::ListedTempFile),
    #[cfg(windows)]
    Gesture(Box<OmniTarget>, Box<super::gesture_query::GestureOmniReceipt>),
    #[cfg(windows)]
    GestureProvider(Box<super::gesture_query::GestureProviderReceipt>),
}

impl OmniTarget {
    fn gesture_provider(&self) -> bool {
        #[cfg(windows)]
        if matches!(self, Self::GestureProvider(_)) { return true; }
        false
    }
}

#[derive(Clone)]
pub(super) struct GestureTodoCompletion {
    gesture: super::gesture_query::GestureOmniReceipt,
    acknowledged: Arc<std::sync::Mutex<Option<Arc<multi_launcher::plugins::todo::CheckedTodoSnapshot>>>>,
}

impl GestureTodoCompletion {
    fn current(&self, owner: &Arc<multi_launcher::plugins::todo::CheckedTodoOwner>) -> bool {
        let acknowledged = self.acknowledged.lock().ok().and_then(|value| value.clone());
        self.gesture.signals_current() && match acknowledged {
            Some(snapshot) => self.gesture.provider.todo_settlement_current(
                &self.gesture.action, &self.gesture.projection, owner, &snapshot),
            None => self.gesture.identity_current(),
        }
    }
}

#[derive(Clone)]
pub(super) struct OmniGuard {
    pub catalog: Arc<AtomicBool>,
    pub lease: Arc<AtomicBool>,
    pub effect_gate: Arc<EffectGate>,
    pub visibility: super::RootVisibility,
    pub revision: u64,
    pub native: super::NativeWindow,
    pub admission: Arc<super::RestartAdmission>,
}

#[derive(Clone)]
pub(super) struct GestureSavedReceipt {
    pub request: super::gesture_query::Request,
    pub turn: super::invocation::Turn,
    pub generation: u64,
    pub activation_epoch: u64,
    pub generation_signal: Arc<AtomicU64>,
    pub activation_signal: Arc<AtomicU64>,
    pub canonical: Arc<[Action]>,
    pub canonical_revision: u64,
    pub canonical_epoch: Arc<AtomicU64>,
    pub indexed: Option<super::indexed_applications::LaunchAuthority>,
    pub association: Option<AssociationKind>,
}

impl GestureSavedReceipt {
    fn current(&self, guard: &OmniGuard) -> bool {
        #[cfg(windows)]
        {
            guard.current() && self.generation_signal.load(Ordering::Acquire) == self.generation
                && self.activation_signal.load(Ordering::Acquire) == self.activation_epoch
                && self.indexed.as_ref().map_or_else(
                    || self.canonical_epoch.load(Ordering::Acquire) == self.canonical_revision,
                    |authority| authority.is_current(),
                )
                && self.request.owner.is_current(&self.request.release)
                && !guard.visibility.has_current_visibility_request()
                && !self.turn.pending() && !self.turn.help_pending()
        }
        #[cfg(not(windows))]
        { let _ = guard; false }
    }

    fn saved_on_disk(&self, action: &Action) -> bool {
        saved_catalog_matches(
            std::path::Path::new(super::add_action::ACTIONS_FILE), &self.canonical, action,
        )
    }
}

fn saved_catalog_matches(path: &std::path::Path, canonical: &[Action], action: &Action) -> bool {
    use multi_launcher::common::persistence::LoadState;
    matches!(multi_launcher::actions::load_actions_typed(path),
        Ok(LoadState::Loaded(rows)) if rows.as_slice() == canonical
            && rows.iter().filter(|row| *row == action).take(2).count() == 1)
}
impl OmniGuard {
    pub(super) fn current(&self) -> bool {
        self.catalog.load(Ordering::Acquire) && self.lease.load(Ordering::Acquire)
            && !self.admission.is_fenced()
            && super::current_foreground_identity() == Some(self.native.identity)
            && super::json_utility::native_host_current(&self.visibility, self.revision, Some(self.native), false)
    }
    pub(super) fn effect_current(&self) -> bool {
        self.effect_current_while(|| true)
    }
    fn effect_current_while(&self, live: impl Fn() -> bool) -> bool {
        claim_omni_effect(&self.effect_gate, || self.current() && live()) && self.current() && live()
    }
    pub(super) fn receipt_current(&self) -> bool {
        self.catalog.load(Ordering::Acquire) && self.visible_lease_current()
    }
    fn visible_lease_current(&self) -> bool {
        self.lease.load(Ordering::Acquire)
            && !self.admission.is_fenced()
            && super::json_utility::native_host_current(&self.visibility, self.revision, Some(self.native), false)
    }
}

#[derive(Default)]
pub(super) struct EffectGate(AtomicU8);
const EFFECT_PENDING: u8 = 0;
const EFFECT_ENTERED: u8 = 1;
const EFFECT_REVOKED: u8 = 2;
impl EffectGate {
    pub(super) fn is_entered(&self) -> bool {
        self.0.load(Ordering::Acquire) == EFFECT_ENTERED
    }

    pub(super) fn revoke_pending(&self) -> bool {
        self.0.compare_exchange(EFFECT_PENDING, EFFECT_REVOKED, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
    pub(super) fn claim(&self, current: impl FnOnce() -> bool) -> bool {
        claim_omni_effect(self, current)
    }
}
fn claim_omni_effect(gate: &EffectGate, current: impl FnOnce() -> bool) -> bool {
    if !current() { return false; }
    gate.0.compare_exchange(EFFECT_PENDING, EFFECT_ENTERED, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

// The first check precedes the source reread; later checks run immediately
// before each native replace attempt. A successful claim is retained across
// sharing-violation retries, but current authority is checked every time.
fn todo_effect_current(checked: &AtomicBool, entered: &AtomicBool, current: impl Fn() -> bool, claim: impl FnOnce() -> bool) -> bool {
    if !current() { return false; }
    if !checked.swap(true, Ordering::AcqRel) { return current(); }
    if !entered.load(Ordering::Acquire) {
        if !claim() { return false; }
        entered.store(true, Ordering::Release);
    }
    current()
}

#[derive(Clone)]
pub(super) struct Request {
    pub action: Action,
    pub history_label: Option<String>,
    pub command: RunCommand,
    pub query: String,
    pub source: ActivationSource,
    pub settings: Settings,
}

impl Request {
    fn root_policy(&self) -> RootLauncherPolicy {
        match &self.command {
            RunCommand::External { root_policy, .. } | RunCommand::Indexed { root_policy, .. } => *root_policy,
            RunCommand::SnippetRun { radial: true, .. } | RunCommand::TempfileClear { origin: super::tempfile_clear::Origin::Radial { .. }, .. } => RootLauncherPolicy::PreserveOrdinaryState,
            _ => RootLauncherPolicy::Legacy,
        }
    }

    fn dashboard_query_override(&self) -> Option<&str> {
        let from_dashboard_card = match &self.command {
            RunCommand::DashboardTimer { operation, .. } => return Some(operation.query()),
            RunCommand::DashboardClipboardCopy { .. } => return Some("cb list"),
            RunCommand::CheckedProviderCopy { provider: "dashboard_favorite", .. } => return Some("fav"),
            RunCommand::CheckedProviderCopy { provider: "dashboard_query", dashboard_query, .. } =>
                return dashboard_query.as_ref().map(|(query, _)| query.as_str()),
            RunCommand::SnippetRun { dashboard: Some(_), history_query, .. } => return Some(history_query),
            RunCommand::HistoryReplay { receipt, dashboard: Some(_), .. } => return Some(&receipt.entry.query),
            RunCommand::DashboardDocument { origin, .. } => return origin.query_override(),
            RunCommand::TempfileOpen { dashboard, .. } => dashboard.is_some(),
            RunCommand::TempfileClear { origin, .. } => matches!(origin, super::tempfile_clear::Origin::Dashboard { .. }),
            RunCommand::TempfileMutation { dashboard, .. } => dashboard.is_some(),
            _ => false,
        };
        from_dashboard_card.then_some(self.action.label.as_str())
    }
}

fn clipboard_modify_hide(intent: &multi_launcher::clipboard_modify::parser::ClipboardModifyIntent, named_hide: bool) -> bool {
    matches!(intent, multi_launcher::clipboard_modify::parser::ClipboardModifyIntent::Stages(_)) || named_hide
}

pub(super) struct WorkerResult {
    pub outcome: Result<CommandOutcome, CommandError>,
    pub history_error: Option<String>,
    pub usage_result: Option<Result<u32, String>>,
}

pub(super) struct Receipt {
    pub stamp: Stamp,
    pub request: Request,
    pub result: WorkerResult,
    // The restart fence remains held until the caller consumes this receipt.
    _permit: EffectPermit,
}

#[derive(Clone)]
struct SheetSwitch {
    gate: Arc<EffectGate>,
    target: ForegroundIdentity,
}

impl SheetSwitch {
    // The native switch revalidates the launcher after SetForegroundWindow.
    // Only a switch already issued to this exact target can survive that loss.
    fn accepts_deactivation(&self, foreground: Option<ForegroundIdentity>) -> bool {
        !self.gate.revoke_pending() && self.gate.is_entered() && foreground == Some(self.target)
    }

    fn accepts_blur(&self, active: bool, retained_focus: bool, foreground: Option<ForegroundIdentity>) -> bool {
        !active && retained_focus && self.accepts_deactivation(foreground)
    }
}

struct Pending {
    ticket: u64,
    stamp: Stamp,
    permit: EffectPermit,
    window_catalog: bool,
    dashboard_window_effect: bool,
    process_switch: bool,
    dashboard_process_handoff: Option<(ProcessDelivery, OmniGuard)>,
    dashboard_window_handoff: Option<DashboardWindowDelivery>,
    gesture_window_handoff: Option<GestureWindowDelivery>,
    sheet_switch: Option<SheetSwitch>,
    process_kill: bool,
    dashboard_layout_effect: bool,
    system_search_effect: bool,
    virtual_desktop_effect: bool,
    keys_effect: bool,
    media_effect: bool,
    dashboard_media_effect: bool,
    task_manager_effect: bool,
    provider_copy: bool,
    timestamp_copy: bool,
    clipboard_effect: bool,
    clipboard_lease: Option<Arc<std::sync::atomic::AtomicBool>>,
    focus_guard: Option<gpui_kit::Subscription>,
    query_guard: Option<gpui_kit::Subscription>,
    snippet_effect: bool,
    omni_lease: Option<Arc<AtomicBool>>,
    guard_catalog: Option<Arc<AtomicBool>>,
    omni_gate: Option<Arc<EffectGate>>,
    omni_category_effect: bool,
    query_retire_lease: bool,
    shell_handoff: bool,
    history_effect: bool,
}

#[derive(Default)]
pub(super) struct ExternalLaunch {
    pending: Option<Pending>,
    password_copy: Arc<Mutex<multi_launcher::password_generator::LegacyPasswordCopy>>,
    next_ticket: u64,
    notes_wake_deferred: bool,
    preview_lease: Option<Arc<std::sync::atomic::AtomicBool>>,
    auxiliary_effect: Option<(Arc<std::sync::atomic::AtomicBool>, bool)>,
    usage_repair_gate: Option<u64>,
    usage_repair_serial: u64,
}

impl ExternalLaunch {
    pub(super) fn dashboard_window_handoff_current(&self) -> bool {
        self.pending.as_ref().and_then(|pending| pending.dashboard_window_handoff.as_ref())
            .is_some_and(DashboardWindowDelivery::handoff_current)
    }
    pub(super) fn dashboard_process_handoff_current(&self) -> bool {
        self.pending.as_ref().and_then(|pending| pending.dashboard_process_handoff.as_ref())
            .is_some_and(|(delivery, guard)| delivery.dashboard_handoff_current(guard, current_foreground_identity()))
    }

    pub(super) fn defer_notes_wake_for_omni(&mut self) -> bool {
        if self.pending.as_ref().is_some_and(|pending| pending.omni_lease.is_some() && !pending.query_retire_lease) {
            self.notes_wake_deferred = true;
            true
        } else { false }
    }

    fn take_deferred_notes_wake(&mut self) -> bool {
        if self.pending.is_some() { false } else { std::mem::take(&mut self.notes_wake_deferred) }
    }

    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Reserve `usage.json` for a whole-file repair transaction.
    ///
    /// Every admitted external command eventually records Usage, including
    /// typed folder/bookmark actions. Wait until its receipt has been consumed,
    /// then prevent all new commands from entering until the repair settles.
    pub(super) fn begin_usage_repair(&mut self) -> Option<u64> {
        if self.usage_repair_gate.is_some() || self.pending.is_some() {
            return None;
        }
        self.usage_repair_serial = self.usage_repair_serial.wrapping_add(1).max(1);
        let serial = self.usage_repair_serial;
        self.usage_repair_gate = Some(serial);
        Some(serial)
    }

    pub(super) fn usage_repair_pending(&self) -> bool {
        self.usage_repair_gate.is_some()
    }

    pub(super) fn finish_usage_repair(&mut self, serial: u64) {
        if self.usage_repair_gate == Some(serial) {
            self.usage_repair_gate = None;
        }
    }

    pub fn window_catalog_pending(&self) -> bool {
        self.pending.as_ref().is_some_and(|pending| pending.window_catalog || pending.virtual_desktop_effect)
    }
    pub fn clipboard_effect_pending(&self) -> bool {
        self.pending.as_ref().is_some_and(|pending| pending.clipboard_effect)
            || self.auxiliary_effect.as_ref().is_some_and(|(_, clipboard)| *clipboard)
    }
    pub fn retire_clipboard_effect(&self) {
        if let Some((lease, true)) = &self.auxiliary_effect { lease.store(false, Ordering::Release); }
        if let Some(lease) = self.pending.as_ref().and_then(|pending| pending.clipboard_lease.as_ref()) { lease.store(false, Ordering::Release); }
    }
    pub fn retire_focus_bound_effects(&self) {
        self.retire_timer_before_effect();
        self.retire_other_focus_effects();
    }

    pub fn retire_on_os_deactivation(&self) {
        if let Some(pending) = &self.pending && pending.query_retire_lease {
            let exact_window_handoff = pending.sheet_switch.as_ref().is_some_and(|switch| switch.accepts_deactivation(current_foreground_identity()))
                || pending.dashboard_window_handoff.as_ref().is_some_and(DashboardWindowDelivery::handoff_current)
                || pending.gesture_window_handoff.as_ref().is_some_and(GestureWindowDelivery::handoff_current)
                || pending.dashboard_process_handoff.as_ref().is_some_and(|(delivery, guard)|
                    delivery.dashboard_handoff_current(guard, current_foreground_identity()));
            let revoked = pending.omni_gate.as_ref().is_some_and(|gate| gate.revoke_pending());
            if revoke_on_deactivation(pending.shell_handoff, revoked, exact_window_handoff) && let Some(lease) = &pending.omni_lease {
                lease.store(false, Ordering::Release);
            }
        }
        self.retire_other_focus_effects();
    }

    fn retire_other_focus_effects(&self) {
        if let Some((lease, _)) = &self.auxiliary_effect { lease.store(false, Ordering::Release); }
        if let Some(lease) = &self.preview_lease { lease.store(false, Ordering::Release); }
        if let Some(pending) = self.pending.as_ref().filter(|pending| pending.snippet_effect) {
            if let Some(lease) = &pending.clipboard_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn retire_omni(&self) {
        if let Some(pending) = self.pending.as_ref() {
            if let Some(gate) = &pending.omni_gate { gate.revoke_pending(); }
            if let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn retire_omni_before_effect(&self) {
        if let Some(pending) = &self.pending
            && pending.omni_gate.as_ref().is_some_and(|gate| gate.revoke_pending())
            && let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
    }

    pub(super) fn retire_omni_catalog_before_effect(&self, catalog: &Arc<AtomicBool>) {
        if let Some(pending) = &self.pending
            && pending.guard_catalog.as_ref().is_some_and(|issued| Arc::ptr_eq(issued, catalog))
            && pending.omni_gate.as_ref().is_some_and(|gate| gate.revoke_pending())
            && let Some(lease) = &pending.omni_lease
        {
            lease.store(false, Ordering::Release);
        }
    }

    pub(super) fn retire_history_before_effect(&self) {
        if let Some(pending) = &self.pending && pending.history_effect
            && pending.omni_gate.as_ref().is_some_and(|gate| gate.revoke_pending())
            && let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
    }

    pub(super) fn retire_omni_categories_before_effect(&self) {
        if let Some(pending) = &self.pending
            && pending.omni_category_effect
            && pending.omni_gate.as_ref().is_some_and(|gate| gate.revoke_pending())
            && let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
    }

    pub(super) fn retire_timer_before_effect(&self) {
        if let Some(pending) = &self.pending
            && pending.query_retire_lease
        {
            if let Some(gate) = &pending.omni_gate { gate.revoke_pending(); }
            if let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn retire_process_if_blocked(&self, blocked: bool) {
        if let Some(pending) = &self.pending && (pending.dashboard_window_effect || pending.dashboard_layout_effect || pending.process_switch || pending.process_kill || pending.virtual_desktop_effect || pending.keys_effect || pending.media_effect || pending.dashboard_media_effect || pending.task_manager_effect || pending.provider_copy) && blocked {
            if let Some(gate) = &pending.omni_gate { gate.revoke_pending(); }
            if let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn retire_keys(&self) {
        if let Some(pending) = &self.pending && pending.keys_effect {
            if let Some(gate) = &pending.omni_gate { gate.revoke_pending(); }
            if let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn retire_media(&self) {
        if let Some(pending) = &self.pending && pending.media_effect {
            if let Some(gate) = &pending.omni_gate { gate.revoke_pending(); }
            if let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn retire_system_search(&self) {
        if let Some(pending) = &self.pending && pending.system_search_effect {
            if let Some(gate) = &pending.omni_gate { gate.revoke_pending(); }
            if let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn retire_task_manager(&self) {
        if let Some(pending) = &self.pending && pending.task_manager_effect {
            if let Some(gate) = &pending.omni_gate { gate.revoke_pending(); }
            if let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn retire_provider_copy(&self) {
        if let Some(pending) = &self.pending && pending.provider_copy {
            if let Some(gate) = &pending.omni_gate { gate.revoke_pending(); }
            if let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn retire_timestamp_copy(&self) {
        if let Some(pending) = &self.pending && pending.timestamp_copy {
            if let Some(gate) = &pending.omni_gate { gate.revoke_pending(); }
            if let Some(lease) = &pending.omni_lease { lease.store(false, Ordering::Release); }
        }
    }

    pub(super) fn set_snippet_preview_lease(&mut self, lease: Arc<std::sync::atomic::AtomicBool>) {
        if let Some(previous) = self.preview_lease.replace(lease) { previous.store(false, Ordering::Release); }
    }
    pub(super) fn clear_snippet_preview_lease(&mut self, lease: &Arc<std::sync::atomic::AtomicBool>) {
        if self.preview_lease.as_ref().is_some_and(|current| Arc::ptr_eq(current, lease)) { self.preview_lease = None; }
    }

    pub(super) fn operation_pending(&self) -> bool { self.pending.is_some() || self.auxiliary_effect.is_some() }

    pub(super) fn auxiliary_effect_pending(&self) -> bool { self.auxiliary_effect.is_some() }

    pub(super) fn begin_auxiliary_effect(&mut self, lease: Arc<std::sync::atomic::AtomicBool>, clipboard: bool) -> bool {
        if self.auxiliary_effect.is_some() || (clipboard && self.clipboard_effect_pending()) { return false; }
        self.auxiliary_effect = Some((lease, clipboard));
        true
    }

    pub(super) fn finish_auxiliary_effect(&mut self, lease: &Arc<std::sync::atomic::AtomicBool>) {
        if self.auxiliary_effect.as_ref().is_some_and(|(current, _)| Arc::ptr_eq(current, lease)) {
            self.auxiliary_effect = None;
        }
    }

    pub fn begin(
        &mut self,
        admission: &Arc<RestartAdmission>,
        stamp: Stamp,
        request: &Request,
    ) -> Option<u64> {
        let clipboard = clipboard_request(&request.command);
        if self.pending.is_some()
            || request.query != stamp.query
            || (clipboard && self.clipboard_effect_pending())
            || self.usage_repair_gate.is_some()
        {
            return None;
        }
        let permit = admission.admit()?;
        self.next_ticket = self.next_ticket.wrapping_add(1).max(1);
        let ticket = self.next_ticket;
        self.pending = Some(Pending {
            ticket,
            stamp,
            permit,
            window_catalog: matches!(&request.command, RunCommand::WindowSwitch(..) | RunCommand::DashboardWindowSwitch { .. } | RunCommand::GestureWindowSwitch { .. } | RunCommand::DashboardWindowClose { .. } | RunCommand::WindowClose(..)),
            dashboard_window_effect: matches!(&request.command, RunCommand::DashboardWindowSwitch { .. } | RunCommand::DashboardWindowClose { .. }),
            process_switch: matches!(&request.command, RunCommand::ProcessSwitch { .. }),
            dashboard_process_handoff: match &request.command {
                RunCommand::ProcessSwitch { delivery, guard } if delivery.dashboard.is_some() => Some((delivery.clone(), guard.clone())),
                _ => None,
            },
            dashboard_window_handoff: match &request.command {
                RunCommand::DashboardWindowSwitch { delivery, .. } => Some(delivery.clone()),
                _ => None,
            },
            gesture_window_handoff: match &request.command {
                RunCommand::GestureWindowSwitch { delivery, .. } => Some(delivery.clone()),
                _ => None,
            },
            sheet_switch: match &request.command {
                RunCommand::WindowSwitch(checked, window_search::WindowInvocation::ActionSheet(_, _, gate)) => {
                    let target = checked.selected.native;
                    Some(SheetSwitch {
                        gate: gate.clone(),
                        target: ForegroundIdentity { hwnd: target.hwnd, process_id: target.pid, thread_id: target.tid },
                    })
                }
                _ => None,
            },
            process_kill: matches!(&request.command, RunCommand::ProcessKill { .. } | RunCommand::SystemSearch { .. } | RunCommand::DashboardSystem { .. }),
            dashboard_layout_effect: matches!(&request.command, RunCommand::DashboardLayout { .. }),
            system_search_effect: matches!(&request.command, RunCommand::SystemSearch { .. } | RunCommand::DashboardSystem { .. }),
            virtual_desktop_effect: matches!(&request.command, RunCommand::VirtualDesktop { .. }),
            keys_effect: matches!(&request.command, RunCommand::KeysSearch { .. }),
            media_effect: matches!(&request.command, RunCommand::MediaSearch { .. }), dashboard_media_effect: matches!(&request.command, RunCommand::DashboardMedia { .. }), task_manager_effect: matches!(&request.command, RunCommand::TaskManagerSearch { .. }), provider_copy: matches!(&request.command, RunCommand::GeneratedPasswordCopy { .. } | RunCommand::CheckedProviderCopy { .. }), timestamp_copy: matches!(&request.command, RunCommand::CheckedProviderCopy { provider: "timestamp", .. }),
            clipboard_effect: clipboard,
            clipboard_lease: match &request.command { RunCommand::SheetTimerWatch { choice, guard, .. } if matches!(&choice.operation, multi_launcher::universal_actions::UniversalActionOperation::UiIntent(multi_launcher::universal_actions::UniversalUiIntent::CopyStopwatchTime { .. })) => Some(guard.lease.clone()), RunCommand::GeneratedPasswordCopy { guard, .. } | RunCommand::CheckedProviderCopy { guard, .. } => Some(guard.lease.clone()), RunCommand::ClipboardUndo(_, lease, _) | RunCommand::ClipboardExecute { lease, .. } | RunCommand::SnippetRun { lease, .. } => Some(lease.clone()), RunCommand::DashboardClipboardCopy { guard, .. } => Some(guard.lease.clone()), _ => None },
            focus_guard: None,
            query_guard: None,
            snippet_effect: matches!(&request.command, RunCommand::SnippetRun { .. }),
            omni_lease: match &request.command {
                RunCommand::WindowSwitch(_, invocation) | RunCommand::WindowClose(_, invocation) => invocation.focus_lease().cloned(),
                RunCommand::GeneratedPasswordCopy { guard, .. } | RunCommand::VirtualDesktop { guard, .. } | RunCommand::SystemSearch { guard, .. } | RunCommand::DashboardSystem { guard, .. } | RunCommand::DashboardLayout { guard, .. } | RunCommand::ProcessKill { guard, .. } | RunCommand::ProcessSwitch { guard, .. } | RunCommand::DashboardWindowSwitch { delivery: DashboardWindowDelivery { guard, .. }, .. } | RunCommand::GestureWindowSwitch { delivery: GestureWindowDelivery { guard, .. }, .. } | RunCommand::DashboardWindowClose { guard, .. } | RunCommand::GestureSaved { guard, .. } | RunCommand::TimerCreate { guard, .. } | RunCommand::DashboardTimer { guard, .. } | RunCommand::SheetTimerWatch { guard, .. } | RunCommand::TimerSearchMutation { guard, .. } | RunCommand::CheckedProviderCopy { guard, .. } | RunCommand::KeysSearch { guard, .. } | RunCommand::MediaSearch { guard, .. } | RunCommand::DashboardMedia { guard, .. } | RunCommand::TaskManagerSearch { guard, .. } | RunCommand::StopwatchSearch { guard, .. } | RunCommand::DashboardClipboardCopy { guard, .. } | RunCommand::HistoryReplay { guard, .. } | RunCommand::FavoriteAssociation { guard, .. } | RunCommand::DashboardDocument { guard, .. } | RunCommand::HistoryClear { guard, .. } | RunCommand::Omni { guard, .. } | RunCommand::TempfileCreate { guard, .. } | RunCommand::TempfileOpen { guard, .. } | RunCommand::TempfileMutation { guard, .. } | RunCommand::TempfileClear { guard, .. } | RunCommand::BrowserSwitch { guard, .. } | RunCommand::RecycleClean { guard, .. } | RunCommand::TodoAdd { guard, .. } | RunCommand::TodoMutation { guard, .. } | RunCommand::Todo { guard, .. } | RunCommand::CalendarJump { guard, .. } => Some(guard.lease.clone()), _ => None },
            omni_category_effect: match &request.command { RunCommand::Omni { target, .. } => !matches!(target, OmniTarget::Tempfile(_)) && !target.gesture_provider(), RunCommand::TodoAdd { .. } | RunCommand::TodoMutation { .. } | RunCommand::Todo { .. } | RunCommand::CalendarJump { direct: None, .. } => true, _ => false },
            guard_catalog: match &request.command { RunCommand::GeneratedPasswordCopy { guard, .. } |  RunCommand::VirtualDesktop { guard, .. } | RunCommand::SystemSearch { guard, .. } | RunCommand::DashboardSystem { guard, .. } | RunCommand::DashboardLayout { guard, .. } | RunCommand::ProcessKill { guard, .. } | RunCommand::ProcessSwitch { guard, .. } | RunCommand::DashboardWindowSwitch { delivery: DashboardWindowDelivery { guard, .. }, .. } | RunCommand::GestureWindowSwitch { delivery: GestureWindowDelivery { guard, .. }, .. } | RunCommand::DashboardWindowClose { guard, .. } | RunCommand::GestureSaved { guard, .. } | RunCommand::TimerCreate { guard, .. } | RunCommand::DashboardTimer { guard, .. } | RunCommand::SheetTimerWatch { guard, .. } | RunCommand::TimerSearchMutation { guard, .. } | RunCommand::CheckedProviderCopy { guard, .. } | RunCommand::KeysSearch { guard, .. } | RunCommand::MediaSearch { guard, .. } | RunCommand::DashboardMedia { guard, .. } | RunCommand::TaskManagerSearch { guard, .. } | RunCommand::StopwatchSearch { guard, .. } | RunCommand::DashboardClipboardCopy { guard, .. } | RunCommand::HistoryReplay { guard, .. } | RunCommand::FavoriteAssociation { guard, .. } | RunCommand::DashboardDocument { guard, .. } | RunCommand::HistoryClear { guard, .. } | RunCommand::Omni { guard, .. } | RunCommand::TempfileCreate { guard, .. } | RunCommand::TempfileOpen { guard, .. } | RunCommand::TempfileMutation { guard, .. } | RunCommand::TempfileClear { guard, .. } | RunCommand::BrowserSwitch { guard, .. } | RunCommand::RecycleClean { guard, .. } | RunCommand::TodoAdd { guard, .. } | RunCommand::TodoMutation { guard, .. } | RunCommand::Todo { guard, .. } | RunCommand::CalendarJump { guard, .. } => Some(guard.catalog.clone()), _ => None },
            omni_gate: match &request.command { RunCommand::GeneratedPasswordCopy { guard, .. } |  RunCommand::VirtualDesktop { guard, .. } | RunCommand::SystemSearch { guard, .. } | RunCommand::DashboardSystem { guard, .. } | RunCommand::DashboardLayout { guard, .. } | RunCommand::ProcessKill { guard, .. } | RunCommand::ProcessSwitch { guard, .. } | RunCommand::DashboardWindowSwitch { delivery: DashboardWindowDelivery { guard, .. }, .. } | RunCommand::GestureWindowSwitch { delivery: GestureWindowDelivery { guard, .. }, .. } | RunCommand::DashboardWindowClose { guard, .. } | RunCommand::GestureSaved { guard, .. } | RunCommand::TimerCreate { guard, .. } | RunCommand::DashboardTimer { guard, .. } | RunCommand::SheetTimerWatch { guard, .. } | RunCommand::TimerSearchMutation { guard, .. } | RunCommand::CheckedProviderCopy { guard, .. } | RunCommand::KeysSearch { guard, .. } | RunCommand::MediaSearch { guard, .. } | RunCommand::DashboardMedia { guard, .. } | RunCommand::TaskManagerSearch { guard, .. } | RunCommand::StopwatchSearch { guard, .. } | RunCommand::DashboardClipboardCopy { guard, .. } | RunCommand::HistoryReplay { guard, .. } | RunCommand::FavoriteAssociation { guard, .. } | RunCommand::DashboardDocument { guard, .. } | RunCommand::HistoryClear { guard, .. } | RunCommand::Omni { guard, .. } | RunCommand::TempfileCreate { guard, .. } | RunCommand::TempfileOpen { guard, .. } | RunCommand::TempfileMutation { guard, .. } | RunCommand::TempfileClear { guard, .. } | RunCommand::BrowserSwitch { guard, .. } | RunCommand::RecycleClean { guard, .. } | RunCommand::TodoAdd { guard, .. } | RunCommand::TodoMutation { guard, .. } | RunCommand::Todo { guard, .. } | RunCommand::CalendarJump { guard, .. } => Some(guard.effect_gate.clone()), _ => None },
            query_retire_lease: matches!(&request.command, RunCommand::Omni { target, .. } if target.gesture_provider()) || matches!(&request.command,
                RunCommand::WindowSwitch(_, window_search::WindowInvocation::ActionSheet(..)) | RunCommand::WindowClose(_, window_search::WindowInvocation::ActionSheet(..))
                | RunCommand::GeneratedPasswordCopy { .. } | RunCommand::TodoAdd { .. } | RunCommand::TodoMutation { .. } | RunCommand::VirtualDesktop { .. } | RunCommand::SystemSearch { .. } | RunCommand::ProcessKill { .. } | RunCommand::ProcessSwitch { .. } | RunCommand::DashboardWindowSwitch { .. } | RunCommand::GestureWindowSwitch { .. } | RunCommand::DashboardWindowClose { .. } | RunCommand::GestureSaved { .. } | RunCommand::TimerCreate { .. } | RunCommand::DashboardTimer { .. } | RunCommand::SheetTimerWatch { .. } | RunCommand::TimerSearchMutation { .. } | RunCommand::CheckedProviderCopy { .. } | RunCommand::KeysSearch { .. } | RunCommand::MediaSearch { .. } | RunCommand::DashboardMedia { .. } | RunCommand::DashboardSystem { .. } | RunCommand::DashboardLayout { .. } | RunCommand::TaskManagerSearch { .. } | RunCommand::StopwatchSearch { .. } | RunCommand::DashboardClipboardCopy { .. } | RunCommand::HistoryClear { .. } | RunCommand::FavoriteAssociation { .. } | RunCommand::DashboardDocument { .. } | RunCommand::TempfileCreate { .. } | RunCommand::TempfileOpen { .. } | RunCommand::TempfileClear { .. } | RunCommand::BrowserSwitch { .. } | RunCommand::RecycleClean { .. } | RunCommand::TempfileMutation { dashboard: Some(_), .. }),
            shell_handoff: matches!(&request.command, RunCommand::Omni { target, .. } if target.gesture_provider()) || matches!(&request.command, RunCommand::VirtualDesktop { .. } | RunCommand::KeysSearch { .. } | RunCommand::TaskManagerSearch { .. } | RunCommand::BrowserSwitch { .. } | RunCommand::FavoriteAssociation { .. } | RunCommand::DashboardDocument { .. } | RunCommand::TempfileCreate { .. } | RunCommand::TempfileOpen { .. })
                || matches!(&request.command, RunCommand::TimerSearchMutation { entry, gesture: None, .. } if entry.is_show())
                || matches!(&request.command, RunCommand::HistoryReplay { receipt, .. } if receipt.kind != super::history_search::SavedKind::Executable),
            history_effect: matches!(&request.command, RunCommand::HistoryReplay { .. } | RunCommand::HistoryClear { .. }),
        });
        Some(ticket)
    }

    pub fn finish(
        &mut self,
        ticket: u64,
        request: Request,
        result: WorkerResult,
    ) -> Option<Receipt> {
        if self.pending.as_ref()?.ticket != ticket {
            return None;
        }
        let pending = self.pending.take()?;
        Some(Receipt {
            stamp: pending.stamp,
            request,
            result,
            _permit: pending.permit,
        })
    }
}

struct Host {
    settings: Settings,
    association: Option<AssociationKind>,
    query: String,
}
impl ExternalCommandHost for Host {
    fn execute_external_command(
        &mut self,
        command: &ExternalCommand,
        action: &Action,
    ) -> anyhow::Result<()> {
        if let Some(kind) = self.association {
            return checked_association(kind, action, command, &self.query);
        }
        multi_launcher::actions::exec::launch(&command.target, command.args.as_deref())
    }
    fn external_clear_query_after_run(&self) -> bool {
        self.settings.clear_query_after_run
    }
    fn external_hide_after_run(&self) -> bool {
        self.settings.hide_after_run
    }
    fn external_launcher_should_refocus(&self) -> bool {
        true
    }
}

struct IndexedHost<'a> {
    host: &'a Host,
    authority: &'a super::indexed_applications::LaunchAuthority,
}

fn checked_indexed_effect(action: &Action, authority: &super::indexed_applications::LaunchAuthority,
    current: impl Fn() -> bool, effect_current: impl Fn() -> bool) -> anyhow::Result<()> {
    super::indexed_applications::checked_launch_with(
        action, &authority.roots, || current() && authority.is_current(),
        |target| multi_launcher::actions::exec::launch_with_identity_if_current(target, None, || authority.is_current() && effect_current()).map(|_| ()),
        |path| {
            #[cfg(windows)]
            { multi_launcher::actions::exec::launch_shortcut_if_current(path, || authority.is_current() && effect_current()) }
            #[cfg(not(windows))]
            { let _ = path; anyhow::bail!("Indexed shortcuts require Windows") }
        },
        |path| multi_launcher::actions::exec::launch_association_if_current(path, || authority.is_current() && effect_current()),
    )
}

fn open_listed_tempfile(row: &multi_launcher::actions::tempfiles::ListedTempFile, action: &Action, guard: &OmniGuard) -> anyhow::Result<()> {
    use multi_launcher::actions::tempfiles::{CreateAndOpenOutcome, open_listed_with_effect};
    anyhow::ensure!(row.action == *action, "Temporary file result changed");
    match open_listed_with_effect(row, || guard.current(), || guard.effect_current())? {
        CreateAndOpenOutcome::Opened(_) => Ok(()),
        CreateAndOpenOutcome::Published { reason, .. } => anyhow::bail!("Could not open temporary file: {reason:?}"),
    }
}

struct OmniHost<'a> {
    host: &'a Host, target: &'a OmniTarget, guard: &'a OmniGuard,
    #[cfg(windows)]
    gesture: Option<&'a super::gesture_query::GestureOmniReceipt>,
}
impl OmniHost<'_> {
    fn current(&self) -> bool {
        #[cfg(windows)]
        if let Some(receipt) = self.gesture { return receipt.current(self.guard); }
        self.guard.current()
    }
    fn effect_current(&self) -> bool {
        #[cfg(windows)]
        if let Some(receipt) = self.gesture && let Some(saved) = &receipt.saved
            && !saved_catalog_matches(std::path::Path::new(super::add_action::ACTIONS_FILE), saved, &receipt.action) {
            return false;
        }
        self.guard.effect_gate.claim(|| self.current()) && self.current()
    }
}
impl ExternalCommandHost for OmniHost<'_> {
    fn execute_external_command(&mut self, command: &ExternalCommand, action: &Action) -> anyhow::Result<()> {
        anyhow::ensure!(self.current(), "Omni result is no longer current");
        anyhow::ensure!(command.namespace.is_none() && command.target == action.action && command.args == action.args, "Invalid Omni target");
        #[cfg(windows)]
        if let Some(receipt) = self.gesture {
            anyhow::ensure!(&receipt.action == action, "Gesture Omni action changed.");
        }
        let current = || self.current();
        match self.target {
            #[cfg(windows)]
            OmniTarget::GestureProvider(receipt) => {
                anyhow::ensure!(self.gesture.is_none() && receipt.current(self.guard)
                    && receipt.action == *action && association_command(receipt.kind, action).as_ref() == Some(command),
                    "Gesture provider result changed.");
                let current = || receipt.current(self.guard);
                let claim = || self.guard.effect_gate.claim(current) && current();
                match receipt.kind {
                    AssociationKind::Folder => checked_folder_effect_with(action, command,
                        multi_launcher::plugins::folders::FOLDERS_FILE, current, || true, claim,
                        |target, verify| multi_launcher::actions::exec::launch_association_if_current(target, verify)),
                    AssociationKind::Bookmark => {
                        let path = multi_launcher::plugins::bookmarks::BOOKMARKS_FILE;
                        checked_association_with(AssociationKind::Bookmark, action, command, "", path, |target| {
                            multi_launcher::actions::exec::launch_association_if_current(target, || {
                                current() && multi_launcher::plugins::bookmarks::bookmark_search_result_is_current(path, action).unwrap_or(false)
                                    && claim()
                            })
                        })
                    }
                    AssociationKind::Web(provider) => checked_web_association_with(provider, action, command, &receipt.query, |target| {
                        multi_launcher::actions::exec::launch_association_if_current(target, claim)
                    }),
                    _ => anyhow::bail!("Unsupported Gesture provider association."),
                }
            }
            #[cfg(windows)]
            OmniTarget::Gesture(target, receipt) => {
                use multi_launcher::plugins::omni_search::OmniSource;
                let target_matches = matches!((&receipt.source, target.as_ref()),
                    (OmniSource::App { .. }, OmniTarget::Saved(_) | OmniTarget::Indexed(_))
                    | (OmniSource::Folder, OmniTarget::Folder)
                    | (OmniSource::Bookmark, OmniTarget::Bookmark));
                anyhow::ensure!(self.gesture.is_none() && receipt.current(self.guard)
                    && target_matches,
                    "Invalid Gesture Omni target.");
                OmniHost { host: self.host, target, guard: self.guard, gesture: Some(receipt) }
                    .execute_external_command(command, action)
            }
            OmniTarget::Tempfile(row) => open_listed_tempfile(row, action, self.guard),
            OmniTarget::Folder => checked_folder_effect_with(
                action, command, multi_launcher::plugins::folders::FOLDERS_FILE,
                current, || true, || self.effect_current(),
                |target, verify| multi_launcher::actions::exec::launch_association_if_current(target, verify),
            ),
            OmniTarget::Bookmark => {
                let path = multi_launcher::plugins::bookmarks::BOOKMARKS_FILE;
                checked_association_with(AssociationKind::Bookmark, action, command, "", path,
                    |target| multi_launcher::actions::exec::launch_association_if_current(target, || {
                        current()
                            && multi_launcher::plugins::bookmarks::bookmark_search_result_is_current(path, action).unwrap_or(false)
                            && self.effect_current()
                    }))
            }
            OmniTarget::Indexed(authority) => checked_indexed_effect(action, authority, current, || self.effect_current()),
            OmniTarget::Saved(Some(kind)) => checked_saved_association_with(*kind, action, command,
                |target| {
                    if *kind == AssociationKind::SavedDocument {
                        launch_saved_document_if_current(target, command.args.as_deref(), || self.effect_current())
                    } else {
                        multi_launcher::actions::exec::launch_association_if_current(target, || self.effect_current())
                    }
                },
                |target| {
                    #[cfg(windows)] { multi_launcher::actions::exec::launch_shortcut_if_current(target, || self.effect_current()) }
                    #[cfg(not(windows))] { let _ = target; anyhow::bail!("Shortcuts require Windows") }
                }),
            OmniTarget::Saved(None) => multi_launcher::actions::exec::launch_with_identity_if_current(
                &command.target, command.args.as_deref(), || self.effect_current()).map(|_| ()),
        }
    }
    fn external_clear_query_after_run(&self) -> bool { self.host.external_clear_query_after_run() }
    fn external_hide_after_run(&self) -> bool { self.host.external_hide_after_run() }
    fn external_launcher_should_refocus(&self) -> bool { self.host.external_launcher_should_refocus() }
}

struct FavoriteHost<'a> {
    host: &'a Host,
    association_guard: Option<(&'a OmniGuard, &'a super::favorite_search::AssociationOrigin)>,
}

struct GestureHost<'a> {
    host: &'a Host,
    guard: &'a super::gesture_query::Request,
    visibility: &'a super::RootVisibility,
    admission: &'a RestartAdmission,
    gate: &'a EffectGate,
}

struct SavedGestureHost<'a> {
    host: &'a Host,
    guard: &'a OmniGuard,
    receipt: &'a GestureSavedReceipt,
}

struct DashboardDocumentHost<'a> {
    host: &'a Host,
    guard: &'a OmniGuard,
    origin: &'a DashboardAssociation,
}

fn claim_dashboard_document(
    action: &Action,
    command: &ExternalCommand,
    gate: &EffectGate,
    current: impl Fn() -> bool,
    durable: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(current(), "Dashboard document is no longer current.");
    durable()?;
    checked_document_association_with(action, command, |_| {
        anyhow::ensure!(gate.claim(&current) && current(), "Dashboard document is no longer current.");
        Ok(())
    })
}

fn checked_dashboard_application(
    action: &Action,
    command: &ExternalCommand,
    admit: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(saved_local_application(action).as_ref() == Some(command), "Invalid saved application.");
    #[cfg(windows)]
    multi_launcher::actions::exec::checked_local_file(std::path::Path::new(&command.target))?;
    admit(&command.target)
}

fn claim_dashboard_saved_action(
    kind: super::dashboard::SavedActionKind,
    action: &Action,
    expected: &Action,
    command: &ExternalCommand,
    gate: &EffectGate,
    current: impl Fn() -> bool,
    durable: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(action == expected && current(), "Dashboard saved action is no longer current.");
    durable()?;
    let admit = |_: &str| {
        anyhow::ensure!(gate.claim(&current) && current(), "Dashboard saved action is no longer current.");
        Ok(())
    };
    match kind {
        super::dashboard::SavedActionKind::Application => checked_dashboard_application(action, command, admit),
        super::dashboard::SavedActionKind::Folder => super::saved_folder::checked_association_with(action, command, admit),
        super::dashboard::SavedActionKind::Url => checked_saved_url_with(action, command, admit),
    }
}

fn dashboard_weather_with(
    action: &Action,
    expected: &Action,
    command: &ExternalCommand,
    claim: impl Fn() -> bool,
    launch: impl FnOnce(&str, &dyn Fn() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(action == expected && command.target == action.action
        && command.namespace.is_none() && command.args.is_none() && action.args.is_none(),
        "Dashboard Weather action changed.");
    // The stock Google query includes literal city text. Preserve the action for
    // history and valid authored escapes for the shell, encoding only transport.
    let target = command.target.replace(' ', "%20");
    let parsed = parse_http_target(&target, true)
        .ok_or_else(|| anyhow::anyhow!("Weather requires a valid HTTP or HTTPS URL."))?;
    launch(if target.is_ascii() { &target } else { parsed.as_str() }, &claim)
}

// Validate after shell preparation, immediately before the association handoff.
fn launch_checked_dashboard_association(
    command: &ExternalCommand,
    claim: impl FnMut() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    launch_dashboard_association_with(command, claim, |target, admit| {
        multi_launcher::actions::exec::launch_association_if_current(target, admit)
    })
}

fn launch_dashboard_association_with(
    command: &ExternalCommand,
    mut claim: impl FnMut() -> anyhow::Result<()>,
    launch: impl FnOnce(&str, &mut dyn FnMut() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut admission = Ok(());
    let launched = launch(&command.target, &mut || {
        admission = claim();
        admission.is_ok()
    });
    admission.and(launched)
}

fn spawn_dashboard_application(
    target: &str, args: Option<&str>, admit: &mut dyn FnMut() -> bool,
) -> anyhow::Result<()> {
    multi_launcher::actions::exec::launch_with_identity_if_current(target, args, admit).map(|_| ())
}

fn launch_dashboard_application_with(
    command: &ExternalCommand,
    mut claim: impl FnMut() -> anyhow::Result<()>,
    spawn: impl FnOnce(&str, Option<&str>, &mut dyn FnMut() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    // Command builds argv first. Recheck the literal file and owner in its
    // final pre-spawn callback, preserving a precise denial or spawn error.
    let mut admission = Err(anyhow::anyhow!("Application launch was not admitted."));
    let launched = spawn(&command.target, command.args.as_deref(), &mut || {
        admission = claim();
        admission.is_ok()
    });
    admission.and(launched)
}

fn launch_dashboard_saved_action(
    kind: super::dashboard::SavedActionKind,
    command: &ExternalCommand,
    claim: impl FnMut() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    match kind {
        super::dashboard::SavedActionKind::Application =>
            launch_dashboard_application_with(command, claim, spawn_dashboard_application),
        super::dashboard::SavedActionKind::Folder | super::dashboard::SavedActionKind::Url =>
            launch_checked_dashboard_association(command, claim),
    }
}

impl ExternalCommandHost for DashboardDocumentHost<'_> {
    fn execute_external_command(&mut self, command: &ExternalCommand, action: &Action) -> anyhow::Result<()> {
        match self.origin {
            DashboardAssociation::WebQuery(origin) => {
                anyhow::ensure!(origin.action() == action && origin.layout_current() && self.guard.current(),
                    "Query List web result changed.");
                let seed = origin.query().ok_or_else(|| anyhow::anyhow!("Missing Query List query."))?;
                let (query, _) = multi_launcher::common::query::split_action_filters(seed);
                checked_web_association_with(origin.provider(), action, command, query.trim(), |target| {
                    multi_launcher::actions::exec::launch_association_if_current(target,
                        || origin.durable_claim(command, self.guard))
                })
            }
            DashboardAssociation::WebHome(origin) => {
                anyhow::ensure!(origin.action() == action && origin.layout_current() && self.guard.current(),
                    "Plugin Home web result changed.");
                let seed = origin.query().ok_or_else(|| anyhow::anyhow!("Missing Plugin Home query."))?;
                let (query, _) = multi_launcher::common::query::split_action_filters(seed);
                checked_web_association_with(origin.provider(), action, command, query.trim(), |target| {
                    multi_launcher::actions::exec::launch_association_if_current(target,
                        || origin.durable_claim(command, self.guard))
                })
            }
            DashboardAssociation::Weather(weather) => {
                return dashboard_weather_with(action, &weather.projected.action, command,
                    || weather.claim(|| self.guard.effect_current()),
                    |target, verify| multi_launcher::actions::exec::launch_association_if_current(target, verify));
            }
            DashboardAssociation::PinnedResult(origin) => {
                if origin.bookmark_command() == Some(command) {
                    anyhow::ensure!(origin.action() == action && origin.layout_current() && self.guard.current(), "Pinned Bookmark result changed.");
                    let path = multi_launcher::plugins::bookmarks::BOOKMARKS_FILE;
                    return checked_association_with(AssociationKind::Bookmark, action, command, "", path, |target| {
                        multi_launcher::actions::exec::launch_association_if_current(target, || {
                            self.guard.current()
                                && multi_launcher::plugins::bookmarks::bookmark_search_result_is_current(path, action).unwrap_or(false)
                                && origin.durable_bookmark()
                                && self.guard.effect_current()
                        })
                    });
                }
                anyhow::ensure!(origin.action() == action && origin.folder_command() == Some(command)
                    && origin.layout_current() && self.guard.current(), "Pinned Folder result changed.");
                let folder = GuardedFolder::prepare(
                    multi_launcher::plugins::folders::FOLDERS_FILE, action.clone(),
                )?;
                return folder.run(self.guard, || origin.durable_folder(), || true);
            }
            DashboardAssociation::Document(origin) => {
                let claim = || claim_dashboard_document(
                    action, command, &self.guard.effect_gate,
                    || self.guard.current() && origin.layout_current(),
                    || origin.durable_document(action, command),
                );
                if command.args.as_deref().is_some_and(|args| !args.trim().is_empty()) {
                    launch_dashboard_application_with(command, claim, spawn_dashboard_application)
                } else {
                    launch_checked_dashboard_association(command, claim)
                }
            }
            DashboardAssociation::SavedPin(origin) => launch_dashboard_saved_action(origin.kind, command, || {
                claim_dashboard_saved_action(
                    origin.kind, action, origin.action(), command, &self.guard.effect_gate,
                    || self.guard.current() && origin.layout_current(),
                    || origin.durable_association(command),
                )
            }),
            DashboardAssociation::FrequentSaved(origin) => launch_dashboard_saved_action(origin.kind, command, || {
                claim_dashboard_saved_action(
                    origin.kind, action, origin.action(), command, &self.guard.effect_gate,
                    || self.guard.current() && origin.layout_current(),
                    || origin.durable_association(command),
                )
            }),
        }
    }

    fn external_clear_query_after_run(&self) -> bool { self.host.external_clear_query_after_run() }
    fn external_hide_after_run(&self) -> bool { self.host.external_hide_after_run() }
    fn external_launcher_should_refocus(&self) -> bool { self.host.external_launcher_should_refocus() }
}

impl ExternalCommandHost for SavedGestureHost<'_> {
    fn execute_external_command(&mut self, command: &ExternalCommand, action: &Action) -> anyhow::Result<()> {
        if let Some(authority) = &self.receipt.indexed {
            anyhow::ensure!(command.namespace.is_none() && command.target == action.action
                && command.args == action.args, "Invalid indexed gesture target");
            return checked_indexed_effect(action, authority, || self.receipt.current(self.guard),
                || self.guard.effect_current() && self.receipt.current(self.guard));
        }
        if let Some(kind) = self.receipt.association {
            let current = || self.receipt.current(self.guard);
            anyhow::ensure!(current(), "Gesture Search result is no longer current");
            let admit = || current() && self.receipt.saved_on_disk(action)
                && self.guard.effect_current() && current();
            return checked_saved_association_with(kind, action, command,
                |target| {
                    if kind == AssociationKind::SavedDocument {
                        launch_saved_document_if_current(target, command.args.as_deref(), admit)
                    } else {
                        multi_launcher::actions::exec::launch_association_if_current(target, admit)
                    }
                },
                |target| {
                    #[cfg(windows)]
                    { multi_launcher::actions::exec::launch_shortcut_if_current(target, admit) }
                    #[cfg(not(windows))]
                    { let _ = target; anyhow::bail!("Shortcuts require Windows") }
                });
        }
        anyhow::ensure!(saved_local_application(action).as_ref() == Some(command), "Invalid saved gesture target");
        let current = || self.receipt.current(self.guard);
        anyhow::ensure!(current(), "Gesture Search result is no longer current");
        multi_launcher::actions::exec::launch_with_identity_if_current(&command.target, command.args.as_deref(), || {
            if !current() || !self.receipt.saved_on_disk(action) { return false; }
            #[cfg(windows)]
            if multi_launcher::actions::exec::checked_local_file(std::path::Path::new(&command.target)).is_err() { return false; }
            self.guard.effect_gate.claim(current) && current()
        }).map(|_| ())
    }

    fn external_clear_query_after_run(&self) -> bool { self.host.external_clear_query_after_run() }
    fn external_hide_after_run(&self) -> bool { false }
    fn external_launcher_should_refocus(&self) -> bool { false }
}
impl GestureHost<'_> {
    fn current(&self) -> bool {
        self.visibility.active.load(Ordering::Acquire)
            && !self.visibility.retired.load(Ordering::Acquire)
            && super::native_window_is_valid(self.guard.root)
            && self.guard.current(self.guard.root, current_foreground_identity(),
                self.visibility.request_revision.load(Ordering::Acquire), self.admission.is_fenced())
    }
}
impl ExternalCommandHost for GestureHost<'_> {
    fn execute_external_command(&mut self, command: &ExternalCommand, action: &Action) -> anyhow::Result<()> {
        anyhow::ensure!(command.namespace.is_none() && command.target == action.action && command.args == action.args, "Gesture target changed");
        use multi_launcher::plugins::mouse_gestures::{classify_gesture_target, GestureTargetKind};
        let kind = classify_gesture_target(&action.action, action.args.as_deref())
            .ok_or_else(|| anyhow::anyhow!("Unsupported gesture target"))?;
        if kind != GestureTargetKind::Application {
            let association = match kind {
                GestureTargetKind::Shortcut => {
                    #[cfg(windows)] { AssociationKind::SavedShortcut }
                    #[cfg(not(windows))] { anyhow::bail!("Shortcuts require Windows") }
                }
                GestureTargetKind::Url => AssociationKind::SavedUrl,
                GestureTargetKind::Document => AssociationKind::SavedDocument,
                GestureTargetKind::Folder => AssociationKind::SavedFolder,
                GestureTargetKind::Application => unreachable!(),
            };
            return checked_saved_association_with(association, action, command, |target| {
                if association == AssociationKind::SavedDocument {
                    launch_saved_document_if_current(target, command.args.as_deref(), || self.gate.claim(|| self.current()))
                } else {
                    multi_launcher::actions::exec::launch_association_if_current(target, || self.gate.claim(|| self.current()))
                }
            }, |target| {
                #[cfg(windows)] { multi_launcher::actions::exec::launch_shortcut_if_current(target, || self.gate.claim(|| self.current())) }
                #[cfg(not(windows))] { let _ = target; anyhow::bail!("Shortcuts require Windows") }
            });
        }
        #[cfg(windows)]
        multi_launcher::actions::exec::checked_local_file(std::path::Path::new(&command.target))?;
        multi_launcher::actions::exec::launch_with_identity_if_current(&command.target, command.args.as_deref(), || {
            #[cfg(windows)]
            if multi_launcher::actions::exec::checked_local_file(std::path::Path::new(&command.target)).is_err() { return false; }
            self.gate.claim(|| self.current())
        }).map(|_| ())
    }
    fn external_clear_query_after_run(&self) -> bool { self.host.external_clear_query_after_run() }
    fn external_hide_after_run(&self) -> bool { self.host.external_hide_after_run() }
    fn external_launcher_should_refocus(&self) -> bool { false }
}
impl ExternalCommandHost for FavoriteHost<'_> {
    fn execute_external_command(&mut self, command: &ExternalCommand, action: &Action) -> anyhow::Result<()> {
        anyhow::ensure!(command.namespace.is_none() && command.target == action.action && command.args == action.args, "Invalid favorite command");
        if let Some((guard, origin)) = self.association_guard {
            // Re-read the selected Favorite after shell preparation and before ShellExecuteW.
            let mut admission = Ok(());
            let launched = multi_launcher::actions::exec::launch_association_if_current(&command.target, || {
                admission = super::favorite_search::claim_association(
                    action, command, multi_launcher::plugins::fav::FAV_FILE,
                    &guard.effect_gate, || guard.current() && origin.current(),
                );
                admission.is_ok()
            });
            return admission.and(launched);
        }
        super::favorite_search::checked_launch_with(action, multi_launcher::plugins::fav::FAV_FILE, multi_launcher::actions::exec::launch)
    }
    fn external_clear_query_after_run(&self) -> bool { self.host.external_clear_query_after_run() }
    fn external_hide_after_run(&self) -> bool { self.host.external_hide_after_run() }
    fn external_launcher_should_refocus(&self) -> bool { self.host.external_launcher_should_refocus() }
}
// Only a retained list occurrence may launch stock's timer:show URI.
struct TimerShowHost<'a> {
    host: &'a Host,
    occurrence: super::timer_search::Occurrence,
    claim: &'a dyn Fn() -> bool,
}

impl ExternalCommandHost for TimerShowHost<'_> {
    fn execute_external_command(&mut self, command: &ExternalCommand, action: &Action) -> anyhow::Result<()> {
        let target = format!("timer:show:{}", self.occurrence.id);
        anyhow::ensure!(command.namespace.is_none() && command.args.is_none() && command.target == target
            && action.action == target && action.args.is_none() && action.desc == "Timer", "Invalid Timer list command");
        multi_launcher::actions::exec::launch_with_identity_if_current(&target, None, self.claim).map(|_| ())
    }
    fn external_clear_query_after_run(&self) -> bool { self.host.external_clear_query_after_run() }
    fn external_hide_after_run(&self) -> bool { self.host.external_hide_after_run() }
    fn external_launcher_should_refocus(&self) -> bool { self.host.external_launcher_should_refocus() }
}

impl ExternalCommandHost for IndexedHost<'_> {
    fn execute_external_command(&mut self, command: &ExternalCommand, action: &Action) -> anyhow::Result<()> {
        anyhow::ensure!(command.namespace.is_none() && command.args.is_none() && command.target == action.action, "Invalid indexed application command");
        checked_indexed_effect(action, self.authority, || true, || true)
    }
    fn external_clear_query_after_run(&self) -> bool { self.host.external_clear_query_after_run() }
    fn external_hide_after_run(&self) -> bool { self.host.external_hide_after_run() }
    fn external_launcher_should_refocus(&self) -> bool { self.host.external_launcher_should_refocus() }
}

fn clipboard_undo_outcome(result: Result<bool, multi_launcher::clipboard_modify::clipboard::ClipboardError>) -> Result<CommandOutcome, CommandError> {
    use multi_launcher::clipboard_modify::clipboard::ClipboardError;
    match result {
        Ok(true) => Ok(CommandOutcome { visibility: multi_launcher::commands::VisibilityPolicy::Hide, toasts: vec![multi_launcher::commands::ToastPolicy::Success("Undid Clipboard Modify".into())], ..CommandOutcome::default() }),
        Ok(false) => Err(CommandError::new("clipboard_modify", "Clipboard Undo was superseded. Try again.").with_gui_failure_policy()),
        Err(error) => {
            let message = match error {
                ClipboardError::NoUndo => "Nothing to undo.",
                ClipboardError::ProtectedItem => "This clipboard item was copied privately.",
                ClipboardError::NonText => "Clipboard does not contain text.",
                ClipboardError::TimedOut => "The clipboard did not respond in time.",
                ClipboardError::Busy(_) | ClipboardError::Transient(_) => "The clipboard is busy. Try again.",
                _ => "Clipboard Undo failed. Try again.",
            };
            Err(CommandError::new("clipboard_modify", message).with_gui_failure_policy())
        }
    }
}

fn clipboard_execute_outcome(result: Result<bool, multi_launcher::clipboard_modify::clipboard::ClipboardError>, label: &str, hide: bool) -> Result<CommandOutcome, CommandError> {
    match result {
        Ok(true) => Ok(CommandOutcome {
            history: HistoryPolicy::Record,
            visibility: if hide { multi_launcher::commands::VisibilityPolicy::Hide } else { multi_launcher::commands::VisibilityPolicy::Keep },
            focus: !hide, move_cursor_end: !hide,
            toasts: vec![multi_launcher::commands::ToastPolicy::Success(format!("{label} complete"))],
            ..CommandOutcome::default()
        }),
        Ok(false) => Err(CommandError::new("clipboard_modify", "Clipboard Modify was superseded. Try again.").with_gui_failure_policy()),
        Err(error) => {
            use multi_launcher::clipboard_modify::clipboard::ClipboardError;
            let message = match error {
                ClipboardError::ProtectedItem => "This clipboard item was copied privately.",
                ClipboardError::NonText => "Clipboard does not contain text.",
                ClipboardError::TimedOut => "The clipboard did not respond in time.",
                ClipboardError::Busy(_) | ClipboardError::Transient(_) => "The clipboard is busy. Try again.",
                _ => "Clipboard Modify failed. Try again.",
            };
            Err(CommandError::new("clipboard_modify", message).with_gui_failure_policy())
        }
    }
}

fn window_operation_outcome(
    invocation: &window_search::WindowInvocation,
    outcome: CommandOutcome,
) -> CommandOutcome {
    match invocation {
        window_search::WindowInvocation::Search
        | window_search::WindowInvocation::ActionSheet(window_search::SheetRole::Execute, ..) => outcome,
        // Stock universal secondary commands keep the launcher and skip run bookkeeping.
        window_search::WindowInvocation::ActionSheet(window_search::SheetRole::Secondary, ..) => CommandOutcome {
            toasts: outcome.toasts.into_iter().filter(|toast| {
                !matches!(toast, multi_launcher::commands::ToastPolicy::Launched(_))
            }).collect(),
            ..CommandOutcome::default()
        },
    }
}

fn execute_gesture_tempfile(
    command: &multi_launcher::commands::StorageCommand, guard: &OmniGuard,
    gesture: &super::gesture_query::GestureTempfileReceipt, request: &Request,
    preferences: multi_launcher::commands::LauncherRunPreferences,
) -> Result<CommandOutcome, CommandError> {
    use multi_launcher::{actions::tempfiles::{self, CreateAndOpenOutcome}, commands::{Command, StorageCommand}};
    if request.source != ActivationSource::Gesture || !gesture.matches(&request.query, &request.action)
        || !super::tempfile_search::gesture_stock_action_matches(&request.query, &request.action)
        || multi_launcher::commands::parse_action(&request.action).ok() != Some(Command::Storage(command.clone())) {
        return Err(CommandError::new("tempfile", "Invalid checked Tempfile Gesture"));
    }
    let current = || gesture.current(guard);
    let primary = || claim_gesture_copy_without_visibility_request(&guard.visibility, || {
        gesture.identity_current() && guard.effect_current()
    });
    let secondary = || claim_gesture_copy_without_visibility_request(&guard.visibility, || {
        gesture.secondary().claim(|| gesture.identity_current() && guard.current())
    });
    let settled = || guard.receipt_current() && gesture.identity_current()
        && gesture_copy_visibility_current(&guard.visibility);
    match command {
        StorageCommand::TempfileNew(alias) => {
            let effect = tempfiles::create_scoped_and_open_with_claims(alias.as_deref(), gesture.configured(), &current, &primary, &secondary)
                .and_then(|outcome| match outcome {
                    CreateAndOpenOutcome::Opened(path) if !settled() || !gesture.secondary().is_entered() => {
                        anyhow::bail!("File created and sent to Shell at {}; request superseded", path.display())
                    }
                    CreateAndOpenOutcome::Opened(_) => Ok(()),
                    CreateAndOpenOutcome::Published { path, reason } => {
                        anyhow::bail!("File created at {} but not opened: {reason:?}", path.display())
                    }
                });
            CommandBus.complete_checked_tempfile_new(command.clone(), &request.action, request.source,
                request.settings.preserve_command, preferences, effect)
        }
        StorageCommand::TempfileOpen => {
            let effect = tempfiles::open_directory_scoped(gesture.configured(), &current, &secondary, &primary)
                .and_then(|()| {
                    anyhow::ensure!(settled() && guard.effect_gate.is_entered(), "Temp directory request superseded");
                    Ok(())
                });
            CommandBus.complete_checked_tempfile_open(&request.action, request.source, preferences, effect)
        }
        _ => Err(CommandError::new("tempfile", "Invalid checked Tempfile Gesture")),
    }
}

#[cfg(test)]
fn execute_request(
    request: &Request,
    host: &mut Host,
    copy: impl FnOnce(&str) -> anyhow::Result<()>,
) -> Result<CommandOutcome, CommandError> {
    execute_request_with_password_copy(request, host, copy, None)
}

fn execute_request_with_password_copy(
    request: &Request,
    host: &mut Host,
    copy: impl FnOnce(&str) -> anyhow::Result<()>,
    password_copy: Option<&Mutex<multi_launcher::password_generator::LegacyPasswordCopy>>,
) -> Result<CommandOutcome, CommandError> {
    match &request.command {
        RunCommand::GeneratedPasswordCopy { length, guard, generation, generation_signal, input_epoch, input_epoch_signal, settings_epoch, settings_signal } => {
            use multi_launcher::password_generator::LegacyPasswordCopyError;
            use multi_launcher::platform::protected_clipboard::ClipboardError;
            if !generated_password_matches(&request.action, request.source, *length) {
                return Err(CommandError::new("password", "Invalid password copy request."));
            }
            let live = || guard.current() && generation_signal.load(Ordering::Acquire) == *generation
                && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                && settings_signal.load(Ordering::Acquire) == *settings_epoch;
            let entered = AtomicBool::new(false);
            let current = || password_write_current(&guard.effect_gate, &entered, live);
            let result = match password_copy.and_then(|owner| owner.lock().ok()) {
                Some(mut owner) if live() => owner.copy_if(*length, &current),
                _ => Err(LegacyPasswordCopyError::Clipboard(ClipboardError::Unavailable)),
            };
            CommandBus.complete_checked_generated_password_copy(*length, &request.action, request.source,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
                }, result)
        }
        RunCommand::DashboardLayout { origin, guard, .. } => {
            let result = match origin.receipt() {
                Some(receipt) if request.source == ActivationSource::Dashboard && receipt.is_dashboard_action(&request.action) => {
                    let current = || guard.current() && origin.current();
                    multi_launcher::actions::layout::layout_command_checked(receipt, &current, || {
                        current() && origin.claim() && guard.effect_current() && current()
                    })
                }
                _ => Err(anyhow::anyhow!("Invalid Dashboard layout")),
            };
            let receipt = origin.receipt().ok_or_else(|| CommandError::new("layout", "Invalid Dashboard layout"))?;
            CommandBus.complete_checked_dashboard_layout(receipt, &request.action, request.source,
                multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: false,
                    hide_after_run: request.settings.hide_after_run, refocus: true }, result)
        }
        RunCommand::DashboardSystem { origin, guard } => {
            let current = || guard.current() && !super::system_search::visibility_pending(&guard.visibility)
                && origin.current();
            let effect = match origin.command() {
                Some(command) if request.action == origin.action() && request.source == ActivationSource::Dashboard =>
                    super::system_search::execute(&command, || current() && origin.claim() && guard.effect_current() && current()),
                _ => Err(anyhow::anyhow!("System action changed")),
            };
            CommandBus.complete_checked_system_action(&request.action, request.source,
                multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: false,
                hide_after_run: request.settings.hide_after_run, refocus: true }, effect)
        }
        RunCommand::SystemSearch { command, guard, generation, generation_signal, activation_epoch, activation_signal } => {
            let current = || guard.current() && !super::system_search::visibility_pending(&guard.visibility)
                && generation_signal.load(Ordering::Acquire) == *generation
                && activation_signal.load(Ordering::Acquire) == *activation_epoch;
            let effect = if super::system_search::current_row(&request.query, &request.action, None, None).as_ref() == Some(command) {
                super::system_search::execute(command, || guard.effect_current() && current())
            } else { Err(anyhow::anyhow!("System action changed")) };
            CommandBus.complete_checked_system_action(&request.action, request.source,
                multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: request.settings.clear_query_after_run,
                hide_after_run: request.settings.hide_after_run, refocus: true }, effect)
        }
        RunCommand::ProcessKill { authority, guard, generation, generation_signal, activation_epoch, activation_signal, dashboard } => {
            use multi_launcher::commands::{Command, SystemCommand};
            if !matches!(multi_launcher::commands::parse_action(&request.action),
                Ok(Command::System(SystemCommand::ProcessKill(pid))) if pid == authority.pid()) {
                return Err(CommandError::new("processes", "Invalid process kill"));
            }
            let effect = authority.execute(&|| guard.current() && generation_signal.load(Ordering::Acquire) == *generation
                && activation_signal.load(Ordering::Acquire) == *activation_epoch
                && dashboard.as_ref().is_none_or(|origin| origin.current()), &|| guard.effect_current());
            CommandBus.complete_checked_process_kill(authority.pid(), &request.action, request.source,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: dashboard.is_none() && request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
                }, effect.map_err(anyhow::Error::msg))
        }
        RunCommand::VirtualDesktop { authority, guard, switched } => {
            if !authority.matches_action(&request.action) {
                return Err(CommandError::new("virtual_desktop", "Invalid Virtual Desktop action"));
            }
            let effect = if authority.is_launch() {
                let root = guard.native.identity;
                let initiating = multi_launcher::window_catalog::WindowNativeIdentity {
                    hwnd: root.hwnd, pid: root.process_id, tid: root.thread_id,
                };
                let receipt_guard = guard.clone();
                authority.execute_launch(initiating, &|| guard.current(),
                    Arc::new(move || receipt_guard.receipt_current()), &|| guard.effect_current())
            } else if authority.window_hosted() {
                let root = guard.native.identity;
                let initiating = multi_launcher::window_catalog::WindowNativeIdentity {
                    hwnd: root.hwnd, pid: root.process_id, tid: root.thread_id,
                };
                let receipt_guard = guard.clone();
                authority.execute_window_hosted(initiating,
                    &|| guard.current() && authority.active_origin_is_current(&guard.visibility, guard.revision),
                    Arc::new(move || receipt_guard.receipt_current()),
                    &|| authority.active_origin_is_current(&guard.visibility, guard.revision) && guard.effect_current())
            } else {
                authority.execute_claimed(
                    &|| guard.current() && authority.active_origin_is_current(&guard.visibility, guard.revision),
                    &|| if authority.gesture_receipt().is_some() {
                        claim_gesture_copy_without_visibility_request(&guard.visibility, || guard.effect_current())
                    } else {
                        authority.active_origin_is_current(&guard.visibility, guard.revision) && guard.effect_current()
                    })
            };
            if effect.is_ok() && guard.effect_gate.is_entered()
                && (authority.foreground_target_current() || authority.destination_current()) {
                switched.store(true, Ordering::Release);
            }
            let preferences = multi_launcher::commands::LauncherRunPreferences {
                clear_query_after_run: request.settings.clear_query_after_run,
                hide_after_run: request.settings.hide_after_run, refocus: false,
            };
            if let Some(target) = authority.gesture_target() {
                CommandBus.complete_checked_gesture_desktop_switch(target, &request.action, request.source,
                    preferences, effect.map_err(anyhow::Error::msg))
            } else {
                CommandBus.complete_checked_virtual_desktop_action(&request.action, request.source,
                    preferences, effect.map_err(anyhow::Error::msg))
            }
        }
        RunCommand::ProcessSwitch { delivery, guard } => {
            use multi_launcher::commands::{Command, SystemCommand};
            let pid = delivery.authority.identity().pid();
            if !matches!(multi_launcher::commands::parse_action(&request.action),
                Ok(Command::System(SystemCommand::ProcessSwitch(actual))) if actual == pid) {
                return Err(CommandError::new("processes", "Invalid process switch"));
            }
            let effect = (|| -> anyhow::Result<()> {
                anyhow::ensure!(guard.current() && delivery.current(guard), "Process switch was superseded");
                let selected = delivery.authority.identity().switch_window()
                    .ok_or_else(|| anyhow::anyhow!("The process has no current switchable window"))?;
                anyhow::ensure!(delivery.current(guard) && guard.effect_current(), "Process switch was superseded");
                *delivery.selected.lock().map_err(|_| anyhow::anyhow!("Process switch unavailable"))? = Some(selected.clone());
                let root = guard.native.identity;
                let initiating = multi_launcher::window_catalog::WindowNativeIdentity {
                    hwnd: root.hwnd, pid: root.process_id, tid: root.thread_id,
                };
                let delivery = delivery.clone();
                let current_guard = guard.clone();
                let checked = multi_launcher::window_activation::CheckedWindowSwitch {
                    initiating, selected, is_current: Arc::new(move || delivery.current(&current_guard)),
                };
                multi_launcher::window_activation::activate_checked_window_switch(checked).map_err(anyhow::Error::new)
            })();
            let hwnd = delivery.target().map_or(0, |target| target.hwnd as isize);
            CommandBus.complete_checked_window_switch(hwnd, &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: false,
                })
        }
        RunCommand::GestureSaved { command, guard, receipt } => CommandBus.dispatch_external(
            command, &request.action, request.source, None,
            &mut SavedGestureHost { host, guard, receipt },
        ),
        RunCommand::GestureExternal { command, guard, visibility, admission, gate } => CommandBus.dispatch_external(
            command, &request.action, request.source, None,
            &mut GestureHost { host, guard, visibility, admission, gate },
        ),
        RunCommand::TimerCreate { session, command, guard, gesture, .. } => {
            let current = || gesture.as_ref().map_or_else(|| guard.current(), |gesture| gesture.current(guard));
            let claim = || {
                if let Some(gesture) = gesture {
                    claim_gesture_copy_without_visibility_request(&guard.visibility, || gesture.identity_current() && guard.effect_current())
                        && current()
                } else { guard.effect_current() }
            };
            let effect = match command {
                multi_launcher::commands::TimerCommand::Start { duration, name } =>
                    session.start_typed_timer_if(duration, name, current, claim),
                multi_launcher::commands::TimerCommand::AlarmSet { time, name } =>
                    session.start_typed_alarm_if(time, name, current, claim),
                _ => Err("Invalid Timer request".into()),
            }.map(|_| ()).map_err(anyhow::Error::msg);
            CommandBus.complete_checked_timer_start(
                command.clone(), &request.action, &request.query, request.source,
                request.settings.preserve_command,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                }, effect,
            )
        }
        RunCommand::DashboardTimer { session, operation, generation, kind, origin, guard, .. } => {
            use multi_launcher::plugins::timer_session::DashboardTimerAction;
            if request.action != operation.action() || request.source != ActivationSource::Dashboard {
                return Err(CommandError::new("launcher", "Invalid checked Dashboard Timer action"));
            }
            let current = || guard.current() && origin.layout_current();
            let claim = || guard.effect_current() && origin.layout_current();
            let effect = match *operation {
                DashboardTimerAction::Pause(id) => session.set_timer_paused_if(id, *generation, *kind, false, current, claim),
                DashboardTimerAction::Cancel(id) => session.cancel_if(id, *generation, current, claim),
            }.map_err(anyhow::Error::msg).and_then(|changed| {
                anyhow::ensure!(changed, "Timer changed; try again.");
                Ok(())
            });
            CommandBus.complete_checked_dashboard_timer_action(
                *operation, &request.action,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                }, effect,
            )
        }
        RunCommand::CheckedProviderCopy { provider, dashboard_query, text, authority, guard, generation, generation_signal, input_epoch, input_epoch_signal, gesture } => {
            let live = || guard.current()
                && generation_signal.load(Ordering::Acquire) == *generation
                && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                && gesture.as_ref().is_none_or(|receipt| matches!(*provider, "timestamp" | "ip" | "calculator" | "unit_convert" | "base_convert" | "text_case" | "date_arithmetic")
                    && receipt.matches(&request.query, &request.action))
                && authority();
            let current = || live() && (gesture.is_none() || gesture_copy_visibility_current(&guard.visibility));
            let source = if *provider == "dashboard_favorite" && request.source == ActivationSource::Dashboard {
                ActivationSource::Click
            } else { request.source };
            let dashboard_scalar = if *provider == "dashboard_query" {
                dashboard_query.as_ref().and_then(|(query, origin)|
                    origin.calculator_scalar().map(|scalar| (query, origin, scalar)))
            } else { None };
            // Save on Enter commits the history entry first. Its gate remains owned
            // by this invocation while the independently stamped clipboard is acquired.
            let history_entered = AtomicBool::new(false);
            let copy = |text: &str, current: &dyn Fn() -> bool| {
                let entered = AtomicBool::new(false);
                let claim = || {
                    if !current() { return false; }
                    if !entered.load(Ordering::Acquire) {
                        // The queue lock serializes the gesture claim with visibility
                        // publication. `live` deliberately does not acquire that lock.
                        let claim = || (history_entered.load(Ordering::Acquire) && guard.effect_gate.is_entered()
                            || guard.effect_gate.claim(live))
                            && gesture.as_ref().is_none_or(|receipt| receipt.claim());
                        let claimed = if gesture.is_some() {
                            claim_gesture_copy_without_visibility_request(&guard.visibility, claim)
                        } else { claim() };
                        if !claimed { return false; }
                        entered.store(true, Ordering::Release);
                    }
                    current()
                };
                let backend = &multi_launcher::clipboard_modify::clipboard::ArboardClipboardBackend;
                if gesture.is_some() { copy_at_stamped_write_boundary(backend, text, &claim) }
                else { copy_at_write_boundary(backend, text, &claim) }
            };
            let effect = if let Some((query, origin, scalar)) = dashboard_scalar {
                checked_dashboard_calculator_copy_with(scalar, &request.action, source, text,
                    || current() && origin.calculator_query_matches(query), || {
                        let claimed = guard.effect_gate.claim(|| live() && origin.calculator_query_matches(query));
                        if claimed { history_entered.store(true, Ordering::Release); }
                        claimed
                    }, |expression, result| multi_launcher::plugins::calc_history::append_entry(
                        multi_launcher::plugins::calc_history::CALC_HISTORY_FILE,
                        multi_launcher::plugins::calc_history::CalcHistoryEntry { expr: expression.to_owned(), result: result.to_owned() },
                        multi_launcher::plugins::calc_history::MAX_ENTRIES,
                    ), copy)
            } else if gesture.is_some() {
                match *provider {
                    "timestamp" => checked_timestamp_gesture_copy_with(&request.action, source, text, current, copy),
                    "ip" => checked_ip_gesture_copy_with(&request.action, source, text, current, copy),
                    "unit_convert" => checked_unit_gesture_copy_with(&request.action, source, text, current, copy),
                    "base_convert" => checked_base_gesture_copy_with(&request.action, source, text, current, copy),
                    "text_case" => checked_text_case_gesture_copy_with(&request.action, source, text, current, copy),
                    "date_arithmetic" => checked_date_gesture_copy_with(&request.action, source, text, current, copy),
                    "calculator" => checked_calculator_gesture_copy_with(&request.action, &request.query, source, text, current, || {
                        let claimed = claim_gesture_copy_without_visibility_request(&guard.visibility, || guard.effect_gate.claim(live));
                        if claimed { history_entered.store(true, Ordering::Release); }
                        claimed
                    }, |expression, result| multi_launcher::plugins::calc_history::append_entry(
                        multi_launcher::plugins::calc_history::CALC_HISTORY_FILE,
                        multi_launcher::plugins::calc_history::CalcHistoryEntry { expr: expression.to_owned(), result: result.to_owned() },
                        multi_launcher::plugins::calc_history::MAX_ENTRIES,
                    ), copy),
                    _ => Err(anyhow::anyhow!("Invalid gesture copy provider.")),
                }
            } else {
                checked_provider_copy_with(&request.action, source, text, current, copy)
            };
            let preferences = multi_launcher::commands::LauncherRunPreferences {
                clear_query_after_run: request.settings.clear_query_after_run,
                hide_after_run: request.settings.hide_after_run, refocus: true,
            };
            if let Some((_, _, scalar)) = dashboard_scalar {
                CommandBus.complete_checked_calculator_result(
                    multi_launcher::commands::CalculatorCommand::CopyResult {
                        result: scalar.result.clone(),
                        expression: scalar.save_on_enter.then(|| scalar.expression.clone()),
                    }, &request.action, request.source, effect, preferences,
                )
            } else if *provider == "calculator" && gesture.is_some() {
                let scalar = super::calculator_search::classify("calculator", &request.query, &request.action)
                    .ok_or_else(|| CommandError::new("calculator", "Invalid checked Calculator result"))?;
                CommandBus.complete_checked_calculator_result(
                    multi_launcher::commands::CalculatorCommand::CopyResult { result: scalar.result, expression: scalar.expression },
                    &request.action, request.source, effect, preferences,
                )
            } else {
                CommandBus.complete_checked_clipboard_text(text.clone(), &request.action, request.source, effect, preferences)
            }
        }
        RunCommand::KeysSearch { target, guard, generation, generation_signal, input_epoch, input_epoch_signal } => {
            let command = multi_launcher::commands::parse_action(&request.action)
                .map_err(|error| CommandError::new("keys", error.to_string()))?;
            let invocation = multi_launcher::commands::CommandInvocation {
                command, original_action: request.action.clone(), query_override: None, source: request.source,
            };
            super::keys_search::execute_checked(
                &request.query, &invocation, None, None,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
                },
                |spec, _| {
                    let current = || guard.current()
                        && generation_signal.load(Ordering::Acquire) == *generation
                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                    let admitted = || guard.receipt_current()
                        && generation_signal.load(Ordering::Acquire) == *generation
                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                    anyhow::ensure!(current() && guard.effect_gate.claim(current) && current(),
                        "The Keys action was superseded.");
                    target.handoff(current, admitted)?;
                    anyhow::ensure!(admitted() && target.is_foreground(), "The Keys target changed.");
                    multi_launcher::commands::execute_keys_checked(spec, || admitted() && target.is_foreground())
                },
            )
        }
        RunCommand::DashboardMedia { origin, guard } => {
            let command = origin.command();
            let result = super::media_search::execute_dashboard_checked(command, &request.action, |command| {
                let current = || guard.current() && origin.current();
                anyhow::ensure!(current() && origin.claim() && guard.effect_gate.claim(current) && current(),
                    "The Dashboard Media action was superseded.");
                multi_launcher::commands::execute_media(command)
            });
            CommandBus.complete_checked_dashboard_media_action(command, &request.action, result)
        }
        RunCommand::MediaSearch { guard, generation, generation_signal, input_epoch, input_epoch_signal, gesture } => {
            let command = multi_launcher::commands::parse_action(&request.action)
                .map_err(|error| CommandError::new("media", error.to_string()))?;
            let invocation = multi_launcher::commands::CommandInvocation {
                command, original_action: request.action.clone(), query_override: None, source: request.source,
            };
            let preferences = multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
                };
            if let Some(gesture) = gesture {
                if request.source != ActivationSource::Gesture || !gesture.matches(&request.query, &request.action) {
                    return Err(CommandError::new("media", "Invalid checked Media Gesture"));
                }
                return super::media_search::execute_gesture_checked(&request.query, &invocation, preferences, |command, _| {
                    let current = || guard.current() && gesture.identity_current()
                        && gesture_copy_visibility_current(&guard.visibility)
                        && generation_signal.load(Ordering::Acquire) == *generation
                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                    super::media_search::execute_gesture_effect(|| gesture.current(guard) && current(),
                        || claim_gesture_copy_without_visibility_request(&guard.visibility, || gesture.identity_current() && guard.effect_current()),
                        || multi_launcher::commands::execute_media(command))
                });
            }
            super::media_search::execute_checked(&request.query, &invocation, None, None, preferences, |command, _| {
                    let current = || guard.current()
                        && generation_signal.load(Ordering::Acquire) == *generation
                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                    anyhow::ensure!(current() && guard.effect_gate.claim(current) && current(),
                        "The Media action was superseded.");
                    multi_launcher::commands::execute_media(command)
                })
        }
        RunCommand::TaskManagerSearch { guard, generation, generation_signal, input_epoch, input_epoch_signal, gesture } => {
            let command = multi_launcher::commands::parse_action(&request.action)
                .map_err(|error| CommandError::new("task_manager", error.to_string()))?;
            let invocation = multi_launcher::commands::CommandInvocation {
                command, original_action: request.action.clone(), query_override: None, source: request.source,
            };
            if let Some(gesture) = gesture {
                if request.source != ActivationSource::Gesture || !gesture.matches(&request.query, &request.action) {
                    return Err(CommandError::new("task_manager", "The Task Manager Gesture was superseded."));
                }
                return super::task_manager_search::execute_gesture_checked(&request.query, &invocation,
                    multi_launcher::commands::LauncherRunPreferences {
                        clear_query_after_run: request.settings.clear_query_after_run,
                        hide_after_run: request.settings.hide_after_run, refocus: true,
                    }, || {
                        let current = || gesture.current(guard)
                            && generation_signal.load(Ordering::Acquire) == *generation
                            && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                        checked_task_manager_gesture_effect(current,
                            || claim_gesture_copy_without_visibility_request(&guard.visibility,
                                || gesture.identity_current() && guard.effect_current()),
                            multi_launcher::commands::execute_task_manager)
                    });
            }
            super::task_manager_search::execute_checked(
                &request.query, &invocation, None, None,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
                },
                || {
                    let current = || guard.current()
                        && generation_signal.load(Ordering::Acquire) == *generation
                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                    checked_task_manager_effect(current, &guard.effect_gate, multi_launcher::commands::execute_task_manager)
                },
            )
        }
        RunCommand::SheetTimerWatch { target, choice, input_epoch, input_epoch_signal, guard, .. } => {
            use super::action_sheet::{SheetTimerWatch, SheetTimerWatchOperation};
            use multi_launcher::commands::TimerCommand;
            let operation = target.operation(choice).ok_or_else(|| CommandError::new("launcher", "Invalid Timer or Stopwatch action"))?;
            if !matches!(request.source, ActivationSource::Click | ActivationSource::Enter)
                || target.action(&operation).as_ref() != Some(&request.action)
            {
                return Err(CommandError::new("launcher", "Invalid checked Timer or Stopwatch action"));
            }
            let current = || guard.current() && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
            let claim = || current() && guard.effect_current();
            let preferences = multi_launcher::commands::LauncherRunPreferences {
                clear_query_after_run: request.settings.clear_query_after_run,
                hide_after_run: request.settings.hide_after_run,
                refocus: true,
            };
            match (target, operation) {
                (SheetTimerWatch::Timer(target), SheetTimerWatchOperation::Timer(command)) => {
                    let exact = target.occurrence;
                    let changed = match command {
                        TimerCommand::Cancel(_) => target.session.cancel_typed_if(
                            exact.id, exact.generation, exact.kind, exact.paused, current, claim),
                        TimerCommand::Pause(_) | TimerCommand::Resume(_) => target.session.set_timer_paused_if(
                            exact.id, exact.generation, exact.kind, exact.paused, current, claim),
                        _ => return Err(CommandError::new("launcher", "Invalid Timer action")),
                    }.map_err(anyhow::Error::msg).and_then(|changed| {
                        anyhow::ensure!(changed, "Timer changed; choose the current result again.");
                        Ok(())
                    });
                    CommandBus.complete_checked_timer_search_mutation(command, &request.action, request.source, preferences, changed)
                }
                (SheetTimerWatch::Stopwatch(target), SheetTimerWatchOperation::Stopwatch(command)) => {
                    use multi_launcher::plugins::stopwatch::{self, DashboardStopwatchAction, StopwatchMutation};
                    let action = match command {
                        TimerCommand::StopwatchPause(_) => DashboardStopwatchAction::Pause,
                        TimerCommand::StopwatchResume(_) => DashboardStopwatchAction::Resume,
                        TimerCommand::StopwatchStop(_) => DashboardStopwatchAction::Stop,
                        _ => return Err(CommandError::new("launcher", "Invalid Stopwatch action")),
                    };
                    let watch = target.watch;
                    let effect = match stopwatch::checked_stopwatch_action_if(
                        watch.id, watch.generation, watch.paused, action, current, claim,
                    ) {
                        StopwatchMutation::Updated => Ok(()),
                        _ => Err(anyhow::anyhow!("Stopwatch changed; choose the current result again.")),
                    };
                    CommandBus.complete_checked_stopwatch_search_action(command, &request.action, request.source, preferences, effect)
                }
                (SheetTimerWatch::Stopwatch(target), SheetTimerWatchOperation::CopyStopwatch) => {
                    use multi_launcher::clipboard_modify::clipboard::ArboardClipboardBackend;
                    let text = target.copy_time(&ArboardClipboardBackend, &current, &claim)
                        .map_err(|error| CommandError::new("launcher", error.to_string()))?;
                    Ok(CommandOutcome {
                        toasts: vec![multi_launcher::commands::ToastPolicy::Copied(text)],
                        ..CommandOutcome::default()
                    })
                }
                _ => Err(CommandError::new("launcher", "Timer or Stopwatch target changed")),
            }
        }
        RunCommand::TimerSearchMutation { session, entry, input_epoch, input_epoch_signal, guard, gesture, .. } => {
            if entry.is_show() {
                let Some((occurrence, command)) = entry.show_command().filter(|_| gesture.is_none()
                    && matches!(request.source, ActivationSource::Click | ActivationSource::Enter)
                    && request.action == entry.action) else {
                    return Err(CommandError::new("launcher", "Invalid checked Timer list action"));
                };
                let claim = || input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                    && super::timer_search::current_occurrence(session, occurrence).is_some()
                    && guard.effect_current() && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                // Keep the original action for authority. Toast and history use
                // the countdown the user saw when activating the row.
                let mut displayed = request.action.clone();
                if let Some(label) = &request.history_label { displayed.label.clone_from(label); }
                return CommandBus.dispatch_external(&command, &displayed, request.source, None,
                    &mut TimerShowHost { host, occurrence, claim: &claim });
            }
            let Some(exact) = entry.mutation_occurrence() else {
                return Err(CommandError::new("launcher", "The exact Timer result is no longer available."));
            };
            if request.action != entry.action || !match gesture {
                Some(gesture) => request.source == ActivationSource::Gesture && gesture.matches(&request.query, &request.action)
                    && entry.gesture_occurrence() == Some(exact),
                None => matches!(request.source, ActivationSource::Click | ActivationSource::Enter),
            } {
                return Err(CommandError::new("launcher", "Invalid checked Timer Search action"));
            }
            let effect = if let Some(gesture) = gesture {
                // Session checks the exact occurrence while holding its owner lock.
                // The callbacks only inspect authority and never reacquire that lock.
                let current = || guard.current() && gesture.identity_current()
                    && gesture_copy_visibility_current(&guard.visibility)
                    && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                let claim = || claim_gesture_copy_without_visibility_request(&guard.visibility, ||
                    gesture.identity_current() && guard.effect_current());
                super::timer_search::execute_gesture(entry, &current, &claim, |exact, current, claim|
                    session.set_timer_paused_if(exact.id, exact.generation, exact.kind, exact.paused, current, claim)
                        .map_err(anyhow::Error::msg))
            } else {
                let current = || guard.current() && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                let claim = || current() && guard.effect_current();
                if entry.is_cancel() {
                    session.cancel_typed_if(exact.id, exact.generation, exact.kind, exact.paused, current, claim)
                } else {
                    session.set_timer_paused_if(exact.id, exact.generation, exact.kind, exact.paused, current, claim)
                }
                    .map_err(anyhow::Error::msg).and_then(|changed| {
                        anyhow::ensure!(changed, "Timer changed; choose the current result again.");
                        Ok(())
                    })
            };
            let preferences = multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                };
            if gesture.is_some() {
                CommandBus.complete_checked_gesture_timer_mutation(entry.command(), &request.action, request.source, preferences, effect)
            } else {
                CommandBus.complete_checked_timer_search_mutation(entry.command(), &request.action, request.source, preferences, effect)
            }
        }
        RunCommand::StopwatchSearch { entry, command, input_epoch, input_epoch_signal, guard, gesture, .. } => {
            if request.action != entry.action
                || entry.command().as_ref() != Some(command)
                || !match gesture {
                    Some(gesture) => request.source == ActivationSource::Gesture && gesture.matches(&request.query, &request.action),
                    None => matches!(request.source, ActivationSource::Click | ActivationSource::Enter),
                }
            {
                return Err(CommandError::new("launcher", "Invalid checked Stopwatch Search action"));
            }
            let current = || {
                guard.current()
                    && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                    && super::stopwatch_search::current_watches().is_some_and(|watches| {
                        super::stopwatch_search::row_is_current(
                            entry,
                            &request.query,
                            &watches,
                            None,
                            None,
                        )
                    })
            };
            let effect = (|| -> anyhow::Result<()> {
                anyhow::ensure!(current(), "The exact current Stopwatch result is no longer available.");
                if let Some(gesture) = gesture {
                    anyhow::ensure!(gesture.current(guard), "Stopwatch Gesture was superseded.");
                    // The owner rechecks the watch while holding its store lock.
                    // Its callbacks must not reacquire that lock.
                    let authorized = || guard.current() && gesture.identity_current()
                        && gesture_copy_visibility_current(&guard.visibility)
                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch;
                    let claim = || claim_gesture_copy_without_visibility_request(&guard.visibility, ||
                        gesture.identity_current() && guard.effect_current());
                    return super::stopwatch_search::execute_gesture(entry, command, &authorized, &claim);
                }
                anyhow::ensure!(
                    guard.effect_gate.claim(|| current()) && current(),
                    "The Stopwatch result changed; choose the current result again."
                );
                match command {
                    multi_launcher::commands::TimerCommand::StopwatchStart(name) => {
                        multi_launcher::actions::stopwatch::start(name);
                        Ok(())
                    }
                    multi_launcher::commands::TimerCommand::StopwatchShow(_) => Ok(()),
                    multi_launcher::commands::TimerCommand::StopwatchPause(id) => {
                        multi_launcher::actions::stopwatch::pause_checked(*id)
                    }
                    multi_launcher::commands::TimerCommand::StopwatchResume(id) => {
                        multi_launcher::actions::stopwatch::resume_checked(*id)
                    }
                    multi_launcher::commands::TimerCommand::StopwatchStop(id) => {
                        multi_launcher::actions::stopwatch::stop_checked(*id)
                    }
                    _ => anyhow::bail!("Unsupported Stopwatch Search action"),
                }
            })();
            let preferences = multi_launcher::commands::LauncherRunPreferences {
                clear_query_after_run: request.settings.clear_query_after_run,
                hide_after_run: request.settings.hide_after_run, refocus: true,
            };
            if gesture.is_some() {
                CommandBus.complete_checked_gesture_stopwatch_action(command.clone(), &request.action, request.source, preferences, effect)
            } else {
                CommandBus.complete_checked_stopwatch_search_action(command.clone(), &request.action, request.source, preferences, effect)
            }
        }
        RunCommand::HistoryClear { snapshot, guard } => {
            let audit = HistoryEntry { query: request.query.clone(), query_lc: String::new(), action: request.action.clone(), source: Some(request.source.label().to_owned()), timestamp: 0 };
            let effect = multi_launcher::history::checked_clear_with_audit(snapshot, audit, request.settings.history_limit, || guard.current(), || guard.effect_current());
            CommandBus.complete_checked_history_clear(&request.action, request.source,
                multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: request.settings.clear_query_after_run, hide_after_run: request.settings.hide_after_run, refocus: true }, effect)
        }
        RunCommand::HistoryReplay { receipt, epoch, guard, dashboard } => {
            let current = || guard.current()
                && epoch.load(Ordering::Acquire) == receipt.canonical_revision
                && dashboard.as_ref().is_none_or(DashboardHistoryOrigin::effect_current);
            let effect = (|| -> anyhow::Result<()> {
                anyhow::ensure!(current(), "History result changed; search History again");
                if dashboard.is_some() {
                    anyhow::ensure!(request.action == receipt.entry.action && request.source == ActivationSource::Dashboard,
                        "Recent command changed");
                }
                use super::history_search::SavedKind;
                let action = &receipt.inner;
                let (command, association) = match receipt.kind {
                    SavedKind::Executable => (saved_external(action), None),
                    SavedKind::Document => (saved_document(action), Some(AssociationKind::SavedDocument)),
                    SavedKind::Folder => (super::saved_folder::candidate(action), Some(AssociationKind::SavedFolder)),
                    SavedKind::Url => (saved_url(action), Some(AssociationKind::SavedUrl)),
                    SavedKind::Shortcut => {
                        #[cfg(windows)] { (saved_shortcut(action), Some(AssociationKind::SavedShortcut)) }
                        #[cfg(not(windows))] { (None, None) }
                    }
                };
                let command = command.ok_or_else(|| anyhow::anyhow!("Saved target is no longer available"))?;
                super::history_search::checked_launch_with(
                    receipt,
                    std::path::Path::new(super::add_action::ACTIONS_FILE),
                    std::path::Path::new(multi_launcher::history::HISTORY_FILE),
                    current,
                    |shortcut_paths| {
                        #[cfg(windows)]
                        match receipt.kind {
                            SavedKind::Executable | SavedKind::Document => multi_launcher::actions::exec::checked_local_file(std::path::Path::new(&command.target))?,
                            SavedKind::Folder => multi_launcher::actions::exec::checked_local_directory(std::path::Path::new(&command.target))?,
                            SavedKind::Shortcut => {
                                multi_launcher::actions::exec::checked_local_file(std::path::Path::new(&command.target))?;
                                let (target, directory) = shortcut_paths.ok_or_else(|| anyhow::anyhow!("Shortcut target is unavailable"))?;
                                multi_launcher::actions::exec::checked_local_file(target)?;
                                multi_launcher::actions::exec::checked_local_directory(directory)?;
                            }
                            SavedKind::Url => {},
                        }
                        #[cfg(not(windows))]
                        let _ = shortcut_paths;
                        Ok(())
                    },
                    || guard.effect_current(),
                    |entry| {
                        let Some(kind) = association else {
                            return multi_launcher::actions::exec::launch_with_identity_if_current(&command.target, command.args.as_deref(), || entry(None)).map(|_| ());
                        };
                        checked_saved_association_with(kind, action, &command,
                            |target| {
                                if kind == AssociationKind::SavedDocument {
                                    launch_saved_document_if_current(target, command.args.as_deref(), || entry(None))
                                } else {
                                    multi_launcher::actions::exec::launch_association_if_current(target, || entry(None))
                                }
                            },
                            |target| {
                                #[cfg(windows)] { multi_launcher::actions::exec::launch_shortcut_if_current_with_paths(target, |target, directory| entry(Some((target, directory)))) }
                                #[cfg(not(windows))] { let _ = target; anyhow::bail!("Shortcuts require Windows") }
                            })
                    },
                )
            })();
            let preferences = multi_launcher::commands::LauncherRunPreferences {
                clear_query_after_run: request.settings.clear_query_after_run,
                hide_after_run: request.settings.hide_after_run,
                refocus: true,
            };
            if dashboard.is_some() {
                CommandBus.complete_checked_dashboard_history_replay(&receipt.entry, effect, preferences)
            } else {
                CommandBus.complete_checked_history_replay(
                    receipt.index, &request.action, request.source, effect, preferences,
                )
            }
        }
        RunCommand::External { command, .. } => CommandBus.dispatch_external(
            command, &request.action, request.source, None, host,
        ),
        RunCommand::DashboardDocument { command, origin, guard } => CommandBus.dispatch_external(
            command, &request.action, request.source, origin.query_override(),
            &mut DashboardDocumentHost { host, guard, origin },
        ),
        RunCommand::Omni { command, target, guard } => CommandBus.dispatch_external(
            command, &request.action, request.source, None, &mut OmniHost { host, target, guard, #[cfg(windows)] gesture: None },
        ),
        RunCommand::Indexed { command, authority, .. } => {
            CommandBus.dispatch_external(command, &request.action, request.source, None,
                &mut IndexedHost { host, authority })
        }
        RunCommand::Favorite(command) => CommandBus.dispatch_external(command, &request.action, request.source, None, &mut FavoriteHost { host, association_guard: None }),
        RunCommand::FavoriteAssociation { command, guard, origin } => CommandBus.dispatch_external(
            command, &request.action, request.source, None, &mut FavoriteHost { host, association_guard: Some((guard, origin)) },
        ),
        RunCommand::TempfileOpen { guard, dashboard, gesture } => {
            let preferences = multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
            };
            if let Some(gesture) = gesture {
                if dashboard.is_some() { return Err(CommandError::new("tempfile", "Invalid checked Tempfile Gesture")); }
                execute_gesture_tempfile(&multi_launcher::commands::StorageCommand::TempfileOpen, guard, gesture, request, preferences)
            } else if let Some((row, _)) = dashboard {
                let effect = open_listed_tempfile(row, &request.action, guard);
                CommandBus.complete_checked_dashboard_tempfile_open(row, preferences, effect)
            } else {
                let effect = multi_launcher::actions::tempfiles::open_directory_checked(|| guard.current(), || guard.effect_current());
                CommandBus.complete_checked_tempfile_open(&request.action, request.source, preferences, effect)
            }
        }
        RunCommand::TempfileCreate { command, guard, gesture } => {
            if let Some(gesture) = gesture {
                return execute_gesture_tempfile(command, guard, gesture, request, multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
                });
            }
            let effect = match command {
                multi_launcher::commands::StorageCommand::TempfileNew(alias) => {
                    multi_launcher::actions::tempfiles::create_immediate_and_open_with_effect(
                        alias.as_deref(), || guard.current(), || guard.effect_current(),
                    ).and_then(|outcome| match outcome {
                        multi_launcher::actions::tempfiles::CreateAndOpenOutcome::Opened(_) => Ok(()),
                        multi_launcher::actions::tempfiles::CreateAndOpenOutcome::Published { path, reason } => {
                            let reason = match reason {
                                multi_launcher::actions::tempfiles::PublishedReason::Superseded => "request was superseded",
                                multi_launcher::actions::tempfiles::PublishedReason::Changed => "the created file changed",
                                multi_launcher::actions::tempfiles::PublishedReason::OpenFailed => "the file association failed",
                            };
                            anyhow::bail!("File created at {} but not opened: {reason}", path.display())
                        },
                    })
                }
                _ => Err(anyhow::anyhow!("Invalid temporary file creation")),
            };
            CommandBus.complete_checked_tempfile_new(command.clone(), &request.action, request.source,
                request.settings.preserve_command, multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
                }, effect)
        }
        RunCommand::TempfileMutation { command, row, guard, dashboard, context } => {
            let effect = if row.action == request.action {
                let layout_current = || dashboard.as_ref().is_none_or(|origin| origin.current());
                let context_current = || context.as_ref().is_none_or(|(epoch, serial)| epoch.load(Ordering::Acquire) == *serial);
                multi_launcher::actions::tempfiles::mutate_listed_with_effect(
                    row, || layout_current() && context_current() && guard.current(),
                    || layout_current() && context_current() && guard.effect_current(),
                )
            } else { Err(anyhow::anyhow!("Temporary file result changed")) };
            CommandBus.complete_checked_tempfile_mutation(command.clone(), &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                })
        }
        RunCommand::BrowserSwitch { delivery, guard } => {
            let effect = delivery.execute(request, guard);
            let preferences = multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: false,
                };
            if delivery.gesture().is_some() {
                CommandBus.complete_checked_gesture_browser_switch(&delivery.receipt, &request.action, request.source, effect, preferences)
            } else {
                CommandBus.complete_checked_browser_switch(&delivery.receipt, &request.action, request.source, effect, preferences)
            }
        }
        RunCommand::RecycleClean { delivery, guard } => {
            let effect = multi_launcher::actions::system::recycle_clean_checked(|| {
                delivery.claim(&guard.effect_gate, &request.query, &request.action, request.source, || guard.current())
            });
            if delivery.is_dashboard() {
                return CommandBus.complete_checked_dashboard_recycle_clean(&request.action, request.source, effect);
            }
            CommandBus.complete_checked_recycle_clean(
                &request.action,
                request.source,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                },
                effect,
            )
        }
        RunCommand::TempfileClear { receipt, guard, origin, .. } => {
            let effect = (|| {
                let receipt = receipt.lock()
                    .map_err(|_| anyhow::anyhow!("Temporary-file clear review was unavailable"))?
                    .take()
                    .ok_or_else(|| anyhow::anyhow!("Temporary-file clear review expired"))?;
                multi_launcher::actions::tempfiles::clear_checked_tempfiles_with_effect(
                    receipt,
                    || origin.worker_scope_current() && guard.current(),
                    || origin.worker_scope_current() && guard.effect_current(),
                )
            })();
            CommandBus.complete_checked_tempfile_clear(
                &request.action,
                request.source,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                },
                effect,
            )
        }
        RunCommand::TodoMutation { receipt, guard, input_epoch, input_epoch_signal } => {
            if !matches!(request.source, ActivationSource::Click | ActivationSource::Enter) {
                return Err(CommandError::new("todo", "Invalid checked Todo mutation source"));
            }
            let command = multi_launcher::commands::parse_action(&request.action)
                .map_err(|error| CommandError::new("todo", error.to_string()).with_gui_failure_policy())?;
            let multi_launcher::commands::Command::Todo(command) = command else {
                return Err(CommandError::new("todo", "Invalid checked Todo mutation"));
            };
            let checked = AtomicBool::new(false);
            let entered = AtomicBool::new(false);
            let effect = receipt.execute(&request.query, &request.action, || todo_effect_current(&checked, &entered,
                || input_epoch_signal.load(Ordering::Acquire) == *input_epoch && guard.current(),
                || guard.effect_current()));
            CommandBus.complete_checked_todo_mutation(command, &request.action, request.source, &request.query,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
                }, effect)
        }
        RunCommand::TodoAdd { receipt, guard, input_epoch, input_epoch_signal } => {
            if !matches!(request.source, ActivationSource::Click | ActivationSource::Enter) {
                return Err(CommandError::new("todo", "Invalid checked Todo Add source"));
            }
            let command = multi_launcher::commands::parse_action(&request.action)
                .map_err(|error| CommandError::new("todo", error.to_string()).with_gui_failure_policy())?;
            let multi_launcher::commands::Command::Todo(command @ multi_launcher::commands::TodoCommand::Add { .. }) = command else {
                return Err(CommandError::new("todo", "Invalid checked Todo Add command"));
            };
            let checked = AtomicBool::new(false);
            let entered = AtomicBool::new(false);
            let effect = receipt.execute(&request.query, &request.action, || todo_effect_current(&checked, &entered,
                || input_epoch_signal.load(Ordering::Acquire) == *input_epoch && guard.current(),
                || guard.effect_current()));
            CommandBus.complete_checked_todo_add(command, &request.action, request.source,
                request.settings.preserve_command, multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: true,
                }, effect)
        }
        RunCommand::Todo { owner, receipt, scope, revision, guard, membership, gesture } => {
            let command = multi_launcher::commands::parse_action(&request.action).map_err(|error| CommandError::new("todo", error.to_string()).with_gui_failure_policy())?;
            let checked = AtomicBool::new(false);
            let entered = AtomicBool::new(false);
            let next = owner.toggle(receipt, || {
                todo_effect_current(&checked, &entered,
                    || membership() && scope.load(Ordering::Acquire) == *revision && guard.current()
                        && gesture.as_ref().is_none_or(|source| source.gesture.identity_current()),
                    || guard.effect_current())
            }).map_err(|error| CommandError::new("todo", error.to_string()).with_gui_failure_policy())?;
            if let Some(gesture) = gesture {
                *gesture.acknowledged.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(next);
            }
            let invocation = multi_launcher::commands::CommandInvocation { command, original_action: request.action.clone(), query_override: None, source: request.source };
            Ok(multi_launcher::commands::handlers::checked_todo_done_outcome(&invocation, &request.query))
        }
        RunCommand::CalendarJump { direct, owner, snapshot, scope, revision, guard, day } => {
            let checked = AtomicBool::new(false); let entered = AtomicBool::new(false);
            let now = chrono::Local::now().naive_local();
            owner.write_state_if_current(snapshot, *day, now, || todo_effect_current(&checked, &entered,
                || direct.as_ref().is_none_or(|authority| authority.matches(owner, snapshot))
                    && scope.load(Ordering::Acquire) == *revision && guard.current(), || guard.effect_current()))
                .map_err(|error| CommandError::new("calendar", error.to_string()).with_gui_failure_policy())?;
            Ok(multi_launcher::commands::handlers::calendar_jump_outcome(*day, true, None))
        }
        RunCommand::WindowSwitch(checked, invocation) => {
            let effect = (|| {
                if let window_search::WindowInvocation::ActionSheet(_, _, gate) = invocation {
                    let issuer = checked.initiating;
                    anyhow::ensure!(gate.claim(|| {
                        (checked.is_current)() && current_foreground_identity() == Some(ForegroundIdentity {
                            hwnd: issuer.hwnd, process_id: issuer.pid, thread_id: issuer.tid,
                        }) && (checked.is_current)()
                    }), "Window switch is no longer current");
                }
                multi_launcher::window_activation::activate_checked_window_switch(checked.clone())
                    .map_err(anyhow::Error::new)
            })();
            CommandBus.complete_checked_window_switch(
                checked.selected.native.hwnd as isize, &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: false,
                },
            ).map(|outcome| window_operation_outcome(invocation, outcome))
        }
        RunCommand::GestureWindowSwitch { checked, delivery } => {
            let effect = if delivery.current() && delivery.guard.effect_current() && delivery.current() {
                multi_launcher::window_activation::activate_checked_window_switch(checked.clone()).map_err(anyhow::Error::new)
            } else { Err(anyhow::anyhow!("Window switch was superseded")) };
            CommandBus.complete_checked_window_switch(
                checked.selected.native.hwnd as isize, &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run, refocus: false,
                },
            )
        }
        RunCommand::DashboardWindowSwitch { checked, delivery } => {
            let effect = if delivery.current() && delivery.guard.effect_current() && delivery.current() {
                multi_launcher::window_activation::activate_checked_window_switch(checked.clone()).map_err(anyhow::Error::new)
            } else { Err(anyhow::anyhow!("Window switch was superseded")) };
            CommandBus.complete_checked_window_switch(
                checked.selected.native.hwnd as isize, &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: false, hide_after_run: request.settings.hide_after_run, refocus: false,
                },
            )
        }
        RunCommand::DashboardWindowClose { checked, origin, guard } => {
            let effect = multi_launcher::window_close::post_checked_window_close_with_claim(
                checked.clone(), &|| guard.effect_current(),
            ).map_err(anyhow::Error::new);
            let _ = origin;
            CommandBus.complete_checked_window_close(
                checked.selected.native.hwnd as isize, &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: false, hide_after_run: request.settings.hide_after_run, refocus: true,
                },
            )
        }
        RunCommand::WindowClose(checked, invocation) => {
            let effect = multi_launcher::window_close::post_checked_window_close_with_claim(checked.clone(), &|| {
                match invocation {
                    window_search::WindowInvocation::Search => true,
                    window_search::WindowInvocation::ActionSheet(_, _, gate) => gate.claim(|| (checked.is_current)()),
                }
            })
                .map_err(anyhow::Error::new);
            CommandBus.complete_checked_window_close(
                checked.selected.native.hwnd as isize, &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                },
            ).map(|outcome| window_operation_outcome(invocation, outcome))
        }
        RunCommand::Copy(text) => {
            let effect = copy(text);
            CommandBus.complete_checked_clipboard_text(text.clone(), &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                })
        }
        RunCommand::Calculator(scalar) => {
            let effect = multi_launcher::actions::calc::copy_result(&scalar.result, scalar.expression.as_deref());
            CommandBus.complete_checked_calculator_result(
                multi_launcher::commands::CalculatorCommand::CopyResult {
                    result: scalar.result.clone(),
                    expression: scalar.expression.clone(),
                },
                &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                },
            )
        }
        RunCommand::CalculatorHistory(history) => {
            let effect = super::calculator_search::copy_checked_history_with(
                history,
                || multi_launcher::plugins::calc_history::load_history(
                    multi_launcher::plugins::calc_history::CALC_HISTORY_FILE,
                ),
                copy,
            );
            CommandBus.complete_checked_calculator_result(
                multi_launcher::commands::CalculatorCommand::CopyHistory { index: history.index },
                &request.action, request.source, effect,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                },
            )
        }
        RunCommand::Diagnostic { kind, message } => {
            let domain = match kind {
                DiagnosticKind::Date => "date_arithmetic",
                DiagnosticKind::Unit => "unit_convert",
            };
            Err(CommandError::new(domain, message.clone()).with_gui_failure_policy())
        }
        RunCommand::DashboardClipboardCopy { origin, guard } => {
            use multi_launcher::plugins::clipboard::GuardedHistoryOutcome;
            let exact = multi_launcher::dashboard::widgets::clipboard_history_widget_action(origin.index());
            if request.action != exact.action || request.source != ActivationSource::Dashboard {
                return Err(CommandError::new("clipboard", "Invalid checked Dashboard clipboard copy"));
            }
            let current = || guard.current() && origin.current();
            let effect = match origin.copy(&multi_launcher::clipboard_modify::clipboard::ArboardClipboardBackend, &current) {
                GuardedHistoryOutcome::Updated => Ok(()),
                GuardedHistoryOutcome::Conflict | GuardedHistoryOutcome::Stale => Err(anyhow::anyhow!("Clipboard history changed. Choose the current row again.")),
                GuardedHistoryOutcome::Unreadable | GuardedHistoryOutcome::Failed => Err(anyhow::anyhow!("Clipboard history could not be copied.")),
            };
            CommandBus.complete_checked_dashboard_clipboard_copy(
                origin.index(), &request.action,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                }, effect,
            )
        }
        RunCommand::ClipboardUndo(current, _, gesture) => {
            clipboard_undo_outcome(multi_launcher::clipboard_modify::runtime::clipboard_service().undo_checked_with_claim(
                current.as_ref(), gesture.as_ref().map(|(witness, _, _)| *witness),
                &|| gesture.as_ref().is_none_or(|(_, receipt, _)| receipt.claim()),
            ))
        }
        RunCommand::ClipboardExecute { intent, catalog, hide, current, gesture, .. } => {
            let result = multi_launcher::clipboard_modify::runtime::clipboard_service().execute_checked_with_claim(
                intent, catalog, &request.action.label, &|| false, current.as_ref(),
                &|| gesture.as_ref().is_none_or(|receipt| receipt.claim()),
            );
            clipboard_execute_outcome(result, &request.action.label, *hide)
        }
        RunCommand::SnippetRun { entry, path, history_query, timestamp, origin, current, radial, gesture, .. } => {
            use multi_launcher::snippet_prompt::{PreparedInvocation, PromptAttribution};
            let definition = match multi_launcher::snippet_prompt::prepare(entry) {
                Ok(PreparedInvocation::Plain(definition) | PreparedInvocation::Automatic(definition)) => definition,
                _ => return Err(CommandError::new("snippet", "The snippet is unavailable. Refresh and try again.").with_gui_failure_policy()),
            };
            if !current() {
                return Err(CommandError::new("snippet", "The snippet request is no longer current.").with_gui_failure_policy());
            }
            let context = definition.has_system_variables().then(|| {
                multi_launcher::snippet_prompt::capture_protected_context_guarded(
                    *timestamp, definition.uses_clipboard(),
                    definition.uses_window_title(), current.clone(), || {
                        if *radial || gesture.is_some() { return origin.clone(); }
                        multi_launcher::snippet_prompt::select_origin_window(
                            request.source, true, multi_launcher::active_window::ForegroundWindowObservation::Launcher, origin.clone(),
                        )
                    },
                )
            }).flatten();
            if !current() {
                return Err(CommandError::new("snippet", "The snippet request is no longer current.").with_gui_failure_policy());
            }
            let mut session = definition.begin_execution(path, context, PromptAttribution {
                source: request.source, history_query: history_query.clone(),
                root_policy: if *radial { RootLauncherPolicy::PreserveOrdinaryState } else { RootLauncherPolicy::Legacy },
            }).map_err(|_| CommandError::new("snippet", "The snippet could not be prepared.").with_gui_failure_policy())?;
            let clipboard = &multi_launcher::clipboard_modify::ArboardClipboardBackend;
            let completion = match gesture {
                Some(receipt) => session.execute_checked_with_claim(clipboard, current.as_ref(), &|| receipt.claim()),
                None => session.execute_checked(clipboard, current.as_ref()),
            }
                .map_err(|_| CommandError::new("snippet", "The snippet could not be copied. Refresh and try again.").with_gui_failure_policy())?;
            CommandBus.complete_checked_snippet_run(completion, multi_launcher::commands::LauncherRunPreferences {
                clear_query_after_run: request.settings.clear_query_after_run,
                hide_after_run: request.settings.hide_after_run,
                refocus: !*radial,
            })
        }
        RunCommand::SnippetUpsert { alias, text, owner, snapshot, current, .. } => {
            let effect = (|| -> anyhow::Result<()> {
                anyhow::ensure!(current(), "Snippet request is no longer current");
                match multi_launcher::plugins::snippets::upsert_snippet_snapshot_checked(
                    owner.as_ref(),
                    snapshot,
                    alias,
                    text,
                    || current(),
                )? {
                    multi_launcher::plugins::snippets::CheckedSnapshotUpdate::Saved(_)
                    | multi_launcher::plugins::snippets::CheckedSnapshotUpdate::Unchanged(_) => Ok(()),
                    multi_launcher::plugins::snippets::CheckedSnapshotUpdate::Rejected(
                        multi_launcher::plugins::snippets::SnapshotRejection::DuplicateAlias,
                    ) => anyhow::bail!("A snippet with this exact alias already exists."),
                    multi_launcher::plugins::snippets::CheckedSnapshotUpdate::Rejected(
                        multi_launcher::plugins::snippets::SnapshotRejection::StaleSnapshot,
                    ) | multi_launcher::plugins::snippets::CheckedSnapshotUpdate::DiskChanged => {
                        anyhow::bail!("Snippets changed on disk. Refresh and try again.")
                    }
                    multi_launcher::plugins::snippets::CheckedSnapshotUpdate::Superseded => {
                        anyhow::bail!("Snippet request is no longer current. Refresh and try again.")
                    }
                }
            })();
            let command = multi_launcher::commands::StorageCommand::SnippetAdd {
                alias: alias.clone(), text: text.clone(),
            };
            CommandBus.complete_checked_snippet_add(
                command, &request.action, request.source, request.settings.preserve_command,
                multi_launcher::commands::LauncherRunPreferences {
                    clear_query_after_run: request.settings.clear_query_after_run,
                    hide_after_run: request.settings.hide_after_run,
                    refocus: true,
                }, effect,
            )
        }
    }
}

fn run(request: &Request, password_copy: &Mutex<multi_launcher::password_generator::LegacyPasswordCopy>) -> WorkerResult {
    let mut host = Host {
        settings: request.settings.clone(),
        association: match &request.command {
            RunCommand::External { association, .. } => *association,
            RunCommand::GeneratedPasswordCopy { .. } | RunCommand::VirtualDesktop { .. } | RunCommand::SystemSearch { .. } | RunCommand::ProcessKill { .. } | RunCommand::ProcessSwitch { .. } | RunCommand::DashboardWindowSwitch { .. } | RunCommand::GestureWindowSwitch { .. } | RunCommand::DashboardWindowClose { .. } | RunCommand::GestureSaved { .. } | RunCommand::GestureExternal { .. } | RunCommand::TimerCreate { .. } | RunCommand::DashboardTimer { .. } | RunCommand::SheetTimerWatch { .. } | RunCommand::TimerSearchMutation { .. } | RunCommand::CheckedProviderCopy { .. } | RunCommand::KeysSearch { .. } | RunCommand::MediaSearch { .. } | RunCommand::DashboardMedia { .. } | RunCommand::DashboardSystem { .. } | RunCommand::DashboardLayout { .. } | RunCommand::TaskManagerSearch { .. } | RunCommand::StopwatchSearch { .. } | RunCommand::HistoryReplay { .. } | RunCommand::FavoriteAssociation { .. } | RunCommand::DashboardDocument { .. } | RunCommand::HistoryClear { .. } | RunCommand::Omni { .. } | RunCommand::TempfileCreate { .. } | RunCommand::TempfileOpen { .. } | RunCommand::TempfileMutation { .. } | RunCommand::TempfileClear { .. } | RunCommand::BrowserSwitch { .. } | RunCommand::RecycleClean { .. } | RunCommand::TodoAdd { .. } | RunCommand::TodoMutation { .. } | RunCommand::Todo { .. } | RunCommand::CalendarJump { .. } | RunCommand::WindowSwitch(..) | RunCommand::WindowClose(..) | RunCommand::Indexed { .. } | RunCommand::Favorite(_) | RunCommand::Copy(_) | RunCommand::Calculator(_) | RunCommand::CalculatorHistory(_) | RunCommand::Diagnostic { .. } | RunCommand::ClipboardUndo(..) | RunCommand::ClipboardExecute { .. } | RunCommand::SnippetRun { .. } | RunCommand::DashboardClipboardCopy { .. } | RunCommand::SnippetUpsert { .. } => None,
        },
        query: request.query.clone(),
    };
    let outcome = execute_request_with_password_copy(request, &mut host, multi_launcher::actions::clipboard::set_text, Some(password_copy));
    if let Ok(outcome) = &outcome {
        if let multi_launcher::commands::FavoriteLogPolicy::Ran { label, command } =
            &outcome.favorite_log
        {
            tracing::info!(fav = %label, command = %command, "ran favorite");
        }
    } else if let Err(error) = &outcome {
        multi_launcher::toast_log::append_toast_log(&format!("[error:launcher] {}", error.message));
        if let Some(favorite) = &error.favorite {
            tracing::warn!(fav = %favorite, error = %error.message, "favorite failed");
        }
    }
    let result = bookkeep(
        outcome,
        &request,
        |entry, limit| {
            multi_launcher::history::append_history(entry, limit).map_err(|error| error.to_string())
        },
        |key| {
            let path = multi_launcher::usage::USAGE_FILE;
            match &request.command {
                RunCommand::DashboardDocument { origin: DashboardAssociation::FrequentSaved(origin), .. } =>
                    origin.record_usage(path, key),
                _ => multi_launcher::usage::record_usage(path, key),
            }.map_err(|error| error.to_string())
        },
    );
    for error in result
        .history_error
        .iter()
        .chain(result.usage_result.as_ref().and_then(|r| r.as_ref().err()))
    {
        multi_launcher::toast_log::append_toast_log(&format!("[error:launcher] {error}"));
    }
    result
}

fn switch_receipt_foreground_current(
    success: bool, current: bool, foreground: Option<ForegroundIdentity>,
    initiating: ForegroundIdentity, target: ForegroundIdentity, root_active: bool,
) -> bool {
    current && if success { foreground == Some(target) } else { root_active && foreground == Some(initiating) }
}

fn virtual_desktop_local_receipt_current(
    success: bool, entered: bool, window_hosted: bool, local_current: bool,
) -> bool {
    local_current && !(success && entered && window_hosted)
}

/// The desktop effect can settle its own query even when the destination has no
/// foreground window. Foreground-dependent presentation is checked separately.
fn gesture_desktop_terminal_current(entered: bool, switched: bool, owner_current: bool, target_current: bool) -> bool {
    entered && switched && owner_current && target_current
}

#[derive(Debug, PartialEq, Eq)]
enum MutationSettlement {
    Unchanged,
    Retire,
    Refresh,
}

fn virtual_desktop_mutation_settlement(
    mutation: bool, success: bool, eligible_query: bool, visible: bool,
) -> MutationSettlement {
    if !mutation || !success || !eligible_query { MutationSettlement::Unchanged }
    else if visible { MutationSettlement::Refresh }
    else { MutationSettlement::Retire }
}

struct ExternalNotification;
struct NoteRemovalNotification;
struct MultiManagerWorkspaceNotification;

static NEXT_MULTI_MANAGER_WORKSPACE_NOTIFICATION_ID: AtomicU64 = AtomicU64::new(1);

impl RootWindow {
    #[cfg(windows)]
    pub(super) fn start_virtual_desktop_action(
        &mut self, action: Action, mut authority: super::virtual_desktop_search::Authority,
        query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt()
            || !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.root_menu_or_dialog_open(&window.context_stack())
            || self.plugin_membership_pending.is_some()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !authority.live() || !authority.matches_action(&action) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request()
            || !authority.active_origin_is_current(&self.root_visibility, revision) { return; }
        if let Some(text) = authority.query_target() {
            if authority.workspace_basis().is_some_and(|basis| self.workspace_binding_basis(cx).as_ref() != Some(basis)) { return; }
            self.search_catalog.providers.virtual_desktop.bind_navigation(&authority);
            self.set_launcher_query_and_local_focus(text.to_owned(), true, window, cx);
            return;
        }
        if authority.is_launch() {
            authority.attach_launch_catalog(self.shared_window_catalog().shared_window_catalog());
        }
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision, native, admission: self.restart_admission.clone(),
        };
        self.start_run(action, RunCommand::VirtualDesktop { authority, guard, switched: Arc::new(AtomicBool::new(false)) },
            query, source, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_virtual_desktop(
        &mut self, action: Action, authority: super::virtual_desktop_search::Authority,
        catalog: super::virtual_desktop_search::GestureCatalog, query: String,
        receipt: super::gesture_query::GestureDesktopReceipt, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !receipt.matches(&query, &action)
            || !authority.live() || !authority.matches_action(&action) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        let authority = authority.with_gesture(receipt, catalog);
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision, native, admission: self.restart_admission.clone() };
        self.start_run(action, RunCommand::VirtualDesktop { authority, guard, switched: Arc::new(AtomicBool::new(false)) },
            query, ActivationSource::Gesture, None, window, cx);
    }

    pub(super) fn start_gesture_external(&mut self, guard: super::gesture_query::Request, cx: &mut Context<Self>) {
        let source = guard.source();
        if source.process_id == std::process::id() && source != guard.root.identity { return; }
        if self.native_window != Some(guard.root) || !guard.current(guard.root, current_foreground_identity(),
            self.root_visibility.request_revision.load(Ordering::Acquire), self.restart_admission.is_fenced()) { return; }
        let action = guard.release.action.clone();
        let Ok(parsed) = multi_launcher::commands::parse_action(&action) else { return; };
        let multi_launcher::commands::Command::External(command) = parsed else { return; };
        if command.namespace.is_some() || command.target != action.action || command.args != action.args
            || multi_launcher::plugins::mouse_gestures::classify_gesture_target(&action.action, action.args.as_deref()).is_none()
        { return; }
        let Some(root) = self.root_window else { return; };
        let query = self.query.read(cx).value().to_string();
        let focus = if source == guard.root.identity && self.root_visibility.visible.load(Ordering::Acquire) {
            root.update(cx, |_, window, app| window.is_window_active().then(|| window.focused(app)).flatten()).ok().flatten()
        } else { None };
        let stamp = Stamp { root: root.window_id(), generation: self.launcher_results.generation,
            visibility_revision: guard.revision, query: query.clone(), focus };
        let request = Request { action, history_label: None,
            command: RunCommand::GestureExternal { command, guard, visibility: self.root_visibility.clone(),
                admission: self.restart_admission.clone(), gate: Arc::new(EffectGate::default()) },
            query, source: ActivationSource::Gesture, settings: self.external_launch_preferences.clone() };
        let Some(ticket) = self.external_launch.begin(&self.restart_admission, stamp, &request) else { return; };
        self.spawn_run_worker(ticket, request, root, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_saved(
        &mut self, action: Action, command: ExternalCommand, receipt: GestureSavedReceipt,
        guard: OmniGuard, query: String, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::GestureSaved { command, guard, receipt },
            query, ActivationSource::Gesture, None, window, cx);
    }

    #[cfg(windows)]
    #[cfg(windows)]
    pub(super) fn start_checked_system(&mut self, action: Action, command: multi_launcher::commands::SystemCommand,
        query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack())
            || !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.system_direct_current(&query, &action).as_ref() != Some(&command) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native) || self.root_visibility.has_current_visibility_request() { return; }
        let activation_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision, native, admission: self.restart_admission.clone() };
        let request = RunCommand::SystemSearch { command, guard, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), activation_epoch, activation_signal: self.search_command_epoch_signal.clone() };
        self.start_run(action, request, query, source, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_checked_process_kill(
        &mut self, action: Action, authority: super::process_search::KillAuthority, query: String,
        source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !authority.live()
            || !matches!(source, ActivationSource::Click | ActivationSource::Enter) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        let activation_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision, native, admission: self.restart_admission.clone() };
        let command = RunCommand::ProcessKill { authority, guard, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), activation_epoch,
            activation_signal: self.search_command_epoch_signal.clone(), dashboard: None };
        self.start_run(action, command, query, source, None, window, cx);
    }

    pub(super) fn start_checked_process_switch(
        &mut self, action: Action, authority: super::process_search::Authority, query: String,
        source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_process_switch(action, authority, query, source, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_dashboard_process_kill(&mut self, origin: super::dashboard::DashboardProcessOrigin,
        window: &mut Window, cx: &mut Context<Self>) {
        if !origin.current_ui(self, window, cx) || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) { return; }
        let Some(authority) = origin.kill_authority() else { return; };
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() || !origin.claim() { return; }
        let activation_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision, native, admission: self.restart_admission.clone() };
        let action = origin.action();
        let query = self.query.read(cx).value().to_string();
        let command = RunCommand::ProcessKill { authority, guard, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), activation_epoch,
            activation_signal: self.search_command_epoch_signal.clone(), dashboard: Some(origin) };
        self.start_run(action, command, query, ActivationSource::Dashboard, None, window, cx);
    }

    #[cfg(not(windows))]
    pub(super) fn start_dashboard_process_kill(&mut self, _: super::dashboard::DashboardProcessOrigin,
        _: &mut Window, _: &mut Context<Self>) {}

    #[cfg(windows)]
    pub(super) fn start_gesture_process_switch(
        &mut self, action: Action, authority: super::process_search::Authority, query: String,
        request: super::gesture_query::Request, turn: super::invocation::Turn,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_process_switch(action, authority, query, ActivationSource::Gesture, Some((request, turn)), window, cx);
    }

    #[cfg(windows)]
    fn start_process_switch(
        &mut self, action: Action, authority: super::process_search::Authority, query: String,
        source: ActivationSource, gesture: Option<(super::gesture_query::Request, super::invocation::Turn)>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native) || self.root_visibility.has_current_visibility_request() { return; }
        let activation_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision, native, admission: self.restart_admission.clone(),
        };
        let delivery = ProcessDelivery {
            authority, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(),
            activation_epoch, activation_signal: self.search_command_epoch_signal.clone(), gesture, dashboard: None,
            selected: Arc::new(Mutex::new(None)),
        };
        self.start_run(action, RunCommand::ProcessSwitch { delivery, guard }, query, source, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_dashboard_process_switch(&mut self, origin: super::dashboard::DashboardProcessOrigin,
        window: &mut Window, cx: &mut Context<Self>) {
        if !origin.current_ui(self, window, cx) || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
        let Some(authority) = origin.authority() else { return; };
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native) || self.root_visibility.has_current_visibility_request() { return; }
        if !origin.claim() { return; }
        let activation_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision, native,
            admission: self.restart_admission.clone() };
        let action = origin.action();
        let query = action.label.clone();
        let delivery = ProcessDelivery { authority, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), activation_epoch,
            activation_signal: self.search_command_epoch_signal.clone(), gesture: None, dashboard: Some(origin),
            selected: Arc::new(Mutex::new(None)) };
        self.start_run(action, RunCommand::ProcessSwitch { delivery, guard }, query, ActivationSource::Dashboard, None, window, cx);
    }

    #[cfg(not(windows))]
    pub(super) fn start_dashboard_process_switch(&mut self, _: super::dashboard::DashboardProcessOrigin,
        _: &mut Window, _: &mut Context<Self>) {}
    pub(super) fn start_typed_timer(
        &mut self, action: Action, query: String, source: ActivationSource,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Ok(multi_launcher::commands::Command::Timer(command @ (
            multi_launcher::commands::TimerCommand::Start { .. }
            | multi_launcher::commands::TimerCommand::AlarmSet { .. }
        ))) = multi_launcher::commands::parse_action(&action) else { return; };
        if !super::timer_view::current_provider(&query, &action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx)
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let Some(session) = self.timer_session.clone() else {
            self.restart_status = Some("Timer notifications are unavailable.".into());
            cx.notify();
            return;
        };
        let Some(lane) = super::timer_view::TypedTimerLane::acquire(self.timer_busy.clone(), self.timer_wake.clone()) else { return; };
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone(),
        };
        self.start_run(action, RunCommand::TimerCreate { session, command, guard, lane, gesture: None }, query, source, None, window, cx);
    }
    #[cfg(windows)]
    pub(super) fn start_gesture_timer(&mut self, action: Action, command: multi_launcher::commands::TimerCommand,
        query: String, gesture: super::gesture_query::GestureTimerReceipt, window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(session) = self.timer_session.clone() else { return; };
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native, admission: self.restart_admission.clone() };
        if !gesture.matches(&query, &action) || !gesture.current(&guard) || !gesture.ui_current(self, &command, cx)
            || !self.query.focus_handle(cx).is_focused(window) || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack()) { return; }
        let Some(lane) = super::timer_view::TypedTimerLane::acquire(self.timer_busy.clone(), self.timer_wake.clone()) else { return; };
        self.start_run(action, RunCommand::TimerCreate { session, command, guard, lane, gesture: Some(gesture) },
            query, ActivationSource::Gesture, None, window, cx);
    }
    pub(super) fn start_dashboard_timer_action(
        &mut self,
        operation: multi_launcher::plugins::timer_session::DashboardTimerAction,
        generation: u64,
        kind: multi_launcher::plugins::timer_session::TimerKind,
        origin: super::dashboard::TimerActionOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || !self.dashboard_timer_origin_current(&origin, window, cx) {
            return;
        }
        let Some(native) = self.native_window else { return; };
        let Some(session) = self.timer_session.clone() else { return; };
        let Some(lane) = super::timer_view::TypedTimerLane::acquire(self.timer_busy.clone(), self.timer_wake.clone()) else { return; };
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native,
            admission: self.restart_admission.clone(),
        };
        let query = self.query.read(cx).value().to_string();
        // The lane stays owned through receipt delivery so the focused card
        // row cannot disappear before the query and notification settle.
        self.start_run(operation.action(), RunCommand::DashboardTimer {
            session, operation, generation, kind, origin, guard, _lane: lane,
        }, query, ActivationSource::Dashboard, None, window, cx);
    }

    pub(super) fn start_sheet_timer_watch(
        &mut self,
        target: super::action_sheet::SheetTimerWatch,
        choice: multi_launcher::universal_actions::UniversalAction,
        query: String,
        generation: u64,
        index: usize,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt()
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !target.current(self, &query, generation, index, cx)
        {
            return;
        }
        let Some(operation) = target.operation(&choice) else { return; };
        let Some(action) = target.action(&operation) else { return; };
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let lane = if matches!(target, super::action_sheet::SheetTimerWatch::Timer(_)) {
            let Some(lane) = super::timer_view::TypedTimerLane::acquire(self.timer_busy.clone(), self.timer_wake.clone()) else { return; };
            Some(lane)
        } else { None };
        let input_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native,
            admission: self.restart_admission.clone(),
        };
        self.start_run(action, RunCommand::SheetTimerWatch {
            target, choice, generation, index, input_epoch, input_epoch_signal: self.search_command_epoch_signal.clone(), guard, _lane: lane,
        }, query, source, None, window, cx);
    }

    pub(super) fn start_timer_search_mutation(
        &mut self,
        entry: super::timer_search::SearchRow,
        query: String,
        generation: u64,
        index: usize,
        input_epoch: u64,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt()
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.timer_search_selection_current(&entry, &query, generation, index, cx)
        {
            return;
        }
        if entry.occurrence.is_none() {
            self.launcher_search_error = Some("The timer is no longer available in the requested state.".into());
            cx.notify();
            return;
        }
        let history_label = if entry.is_show() {
            let Some(label) = entry.show_label(&self.launcher_results, generation, index, &query) else { return; };
            Some(label)
        } else { None };
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let Some(session) = self.timer_session.clone() else { return; };
        let Some(lane) = super::timer_view::TypedTimerLane::acquire(self.timer_busy.clone(), self.timer_wake.clone()) else { return; };
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native,
            admission: self.restart_admission.clone(),
        };
        self.start_run(entry.action.clone(), RunCommand::TimerSearchMutation {
            session, entry, generation, index, input_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(), guard, _lane: lane, gesture: None,
        }, query, source, history_label, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_timer_mutation(&mut self, entry: super::timer_search::SearchRow,
        query: String, generation: u64, input_epoch: u64, gesture: super::gesture_query::GestureTimerMutationReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone() };
        if !gesture.matches(&query, &entry.action) || !gesture.current(&guard) || !gesture.ui_current(self, &entry, cx)
            || !super::stopwatch_search::gesture_ui_ready(window.is_window_active(), self.query.focus_handle(cx).is_focused(window),
                window.has_active_dialog(cx), window.has_active_prompt(), self.root_menu_or_dialog_open(&window.context_stack()))
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
        let Some(session) = self.timer_session.clone() else { return; };
        let Some(lane) = super::timer_view::TypedTimerLane::acquire(self.timer_busy.clone(), self.timer_wake.clone()) else { return; };
        self.start_run(entry.action.clone(), RunCommand::TimerSearchMutation {
            session, entry, generation, index: 0, input_epoch, input_epoch_signal: self.search_command_epoch_signal.clone(),
            guard, _lane: lane, gesture: Some(gesture),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    fn checked_provider_copy_current(
        &self, provider: &str, query: &str, action: &Action, generation: u64, cx: &Context<Self>,
    ) -> bool {
        self.plugin_membership_pending.is_none_or(|plugin| plugin.id() != provider)
            && self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains(provider))
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), provider)
            && (provider != "ip" || self.ip_direct_current(query, action))
            && (provider != "timestamp" || self.timestamp_direct_current(query, action))
            && self.query.read(cx).value().as_str() == query
            && self.launcher_results.query == query
            && self.launcher_results.generation == generation
            && self.launcher_results.actions.iter().any(|row|
                matches!(&row.origin, super::LauncherResultOrigin::Provider(name) if name == provider)
                    && &row.action == action)
    }

    fn generated_password_copy_current(&self, query: &str, action: &Action, length: usize,
        generation: u64, cx: &Context<Self>) -> bool
    {
        !self.plugin_membership_uncertain
            && self.search_catalog.providers.random.password_length(query, action, self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref()) == Some(length)
            && self.checked_provider_copy_current("random", query, action, generation, cx)
            && self.launcher_results.actions.iter().filter(|row|
                matches!(&row.origin, super::LauncherResultOrigin::Provider(name) if name == "random")
                    && &row.action == action).take(2).count() == 1
    }

    pub(super) fn start_generated_password_copy(&mut self, action: Action, length: usize, query: String,
        source: ActivationSource, window: &mut Window, cx: &mut Context<Self>)
    {
        if !generated_password_matches(&action, source, length) || self.restart_admission.is_fenced()
            || self.external_launch.operation_pending() || self.clipboard_modify_startup.pending
            || self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close())
            || self.dashboard_body_owned(cx) || !window.is_window_active() || window.has_active_dialog(cx)
            || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.generated_password_copy_current(&query, &action, length, self.launcher_results.generation, cx)
        { return; }
        let Some(native) = self.native_window.filter(|native| super::native_window_is_valid(*native)
            && current_foreground_identity() == Some(native.identity)) else { return; };
        let input_epoch = self.claim_search_command_epoch();
        let settings_signal = self.favorite_effect_settings_epoch.clone();
        let settings_epoch = settings_signal.load(Ordering::Acquire);
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone(),
        };
        self.start_run(action, RunCommand::GeneratedPasswordCopy { length, guard,
            generation: self.launcher_results.generation, generation_signal: self.launcher_results.generation_signal.clone(),
            input_epoch, input_epoch_signal: self.search_command_epoch_signal.clone(), settings_epoch, settings_signal,
        }, query, source, None, window, cx);
    }

    fn provider_gesture_copy_current(
        &self, provider: &str, text: &str, gesture: Option<&super::gesture_query::GestureClipboardReceipt>,
        request: &Request, generation: u64, cx: &Context<Self>,
    ) -> bool {
        match gesture {
            Some(gesture) => request.source == ActivationSource::Gesture
                && gesture_copy_visibility_current(&self.root_visibility)
                && gesture.matches(&request.query, &request.action)
                && match provider {
                    "timestamp" => self.timestamp_gesture_copy_current(&request.query, &request.action, generation, cx).as_deref() == Some(text),
                    "ip" => self.ip_gesture_copy_current(&request.query, &request.action, generation, cx)
                        .is_some_and(|authority| authority.value() == text),
                    "calculator" => self.calculator_gesture_copy_current(&request.query, generation, cx)
                        .is_some_and(|scalar| scalar.result == text)
                        && self.launcher_results.resolve_result(generation, 0, &request.query)
                            .is_some_and(|row| row.action == request.action),
                    "unit_convert" => self.unit_gesture_copy_current(&request.query, &request.action, generation, cx).as_deref() == Some(text),
                    "base_convert" => self.base_gesture_copy_current(&request.query, &request.action, generation, cx).as_deref() == Some(text),
                    "text_case" => self.text_case_gesture_copy_current(&request.query, &request.action, generation, cx).as_deref() == Some(text),
                    "date_arithmetic" => self.date_gesture_copy_current(&request.query, &request.action, generation, cx).as_deref() == Some(text),
                    _ => false,
                },
            None => request.source != ActivationSource::Gesture,
        }
    }

    pub(super) fn start_checked_provider_copy(
        &mut self, action: Action, text: String, query: String, source: ActivationSource,
        provider: &'static str, authority: Arc<dyn Fn() -> bool + Send + Sync>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !(matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || (source == ActivationSource::Dashboard && matches!(provider, "text_case" | "unit_convert")))
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx)
            || self.external_launch.pending.is_some() || window.has_active_prompt()
            || self.dashboard_body_owned(cx) || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.checked_provider_copy_current(provider, &query, &action, self.launcher_results.generation, cx)
            || !authority()
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let input_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native, admission: self.restart_admission.clone(),
        };
        self.start_run(action, RunCommand::CheckedProviderCopy { dashboard_query: None,
            provider, text, authority, guard, gesture: None, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, source, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_text_case_copy(
        &mut self, action: Action, text: String, query: String,
        gesture: super::gesture_query::GestureClipboardReceipt, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.operation_pending()
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !gesture.matches(&query, &action)
            || self.text_case_gesture_copy_current(&query, &action, self.launcher_results.generation, cx).as_ref() != Some(&text)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        // Preserve the published literal throughout the effect. The receipt
        // fences query, settings, release, focus and visibility changes.
        let authority_receipt = gesture.clone();
        let authority = Arc::new(move || authority_receipt.current());
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision,
            native, admission: self.restart_admission.clone() };
        self.start_run(action, RunCommand::CheckedProviderCopy { dashboard_query: None,
            provider: "text_case", text, authority, guard, gesture: Some(gesture), generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch: self.search_command_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_base_copy(
        &mut self, action: Action, text: String, query: String,
        gesture: super::gesture_query::GestureClipboardReceipt, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.operation_pending()
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !gesture.matches(&query, &action)
            || self.base_gesture_copy_current(&query, &action, self.launcher_results.generation, cx).as_ref() != Some(&text)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        let source_query = query.clone();
        let source_action = action.clone();
        let authority = Arc::new(move || super::base_convert_search::is_current(&source_query, &source_action, None, None));
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision,
            native, admission: self.restart_admission.clone() };
        self.start_run(action, RunCommand::CheckedProviderCopy { dashboard_query: None,
            provider: "base_convert", text, authority, guard, gesture: Some(gesture), generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch: self.search_command_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_unit_copy(
        &mut self, action: Action, text: String, query: String,
        gesture: super::gesture_query::GestureClipboardReceipt, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.operation_pending()
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !gesture.matches(&query, &action)
            || self.unit_gesture_copy_current(&query, &action, self.launcher_results.generation, cx).as_ref() != Some(&text)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        let source_query = query.clone();
        let source_action = action.clone();
        let authority = Arc::new(move || super::unit_convert_search::is_current(&source_query, &source_action, None, None));
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision,
            native, admission: self.restart_admission.clone() };
        self.start_run(action, RunCommand::CheckedProviderCopy { dashboard_query: None,
            provider: "unit_convert", text, authority, guard, gesture: Some(gesture), generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch: self.search_command_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_calculator_copy(
        &mut self, action: Action, scalar: super::calculator_search::ScalarResult, query: String,
        gesture: super::gesture_query::GestureClipboardReceipt, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.operation_pending()
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !gesture.matches(&query, &action)
            || self.calculator_gesture_copy_current(&query, self.launcher_results.generation, cx).as_ref() != Some(&scalar)
            || !self.launcher_results.resolve_result(self.launcher_results.generation, 0, &query).is_some_and(|row| row.action == action)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        let authority_receipt = gesture.clone();
        let authority = Arc::new(move || authority_receipt.current());
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision,
            native, admission: self.restart_admission.clone() };
        self.start_run(action, RunCommand::CheckedProviderCopy { dashboard_query: None,
            provider: "calculator", text: scalar.result, authority, guard, gesture: Some(gesture), generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch: self.search_command_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_date_copy(
        &mut self, action: Action, text: String, query: String,
        gesture: super::gesture_query::GestureClipboardReceipt, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.operation_pending()
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !gesture.matches(&query, &action)
            || self.date_gesture_copy_current(&query, &action, self.launcher_results.generation, cx).as_ref() != Some(&text)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        // The receipt binds the published row and generation. Keep its payload
        // frozen while the stamped writer acquires the clipboard.
        let authority_receipt = gesture.clone();
        let authority = Arc::new(move || authority_receipt.current());
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision,
            native, admission: self.restart_admission.clone() };
        self.start_run(action, RunCommand::CheckedProviderCopy { dashboard_query: None,
            provider: "date_arithmetic", text, authority, guard, gesture: Some(gesture), generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch: self.search_command_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_timestamp_copy(
        &mut self, action: Action, text: String, query: String,
        gesture: super::gesture_query::GestureClipboardReceipt, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.operation_pending()
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !gesture.matches(&query, &action)
            || self.timestamp_gesture_copy_current(&query, &action, self.launcher_results.generation, cx).as_ref() != Some(&text)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        let source_query = query.clone();
        let source_action = action.clone();
        let authority = Arc::new(move || super::timestamp_search::is_current(&source_query, &source_action, None, None));
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision,
            native, admission: self.restart_admission.clone() };
        self.start_run(action, RunCommand::CheckedProviderCopy { dashboard_query: None,
            provider: "timestamp", text, authority, guard, gesture: Some(gesture), generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch: self.search_command_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_ip_copy(
        &mut self, action: Action, authority: super::ip_search::Authority, query: String,
        gesture: super::gesture_query::GestureClipboardReceipt, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.operation_pending()
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !gesture.matches(&query, &action) || !authority.live()
            || !self.ip_gesture_copy_current(&query, &action, self.launcher_results.generation, cx)
                .is_some_and(|current| current.value() == authority.value())
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        let text = authority.value().to_owned();
        let authority = Arc::new(move || authority.live());
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision,
            native, admission: self.restart_admission.clone() };
        self.start_run(action, RunCommand::CheckedProviderCopy { dashboard_query: None,
            provider: "ip", text, authority, guard, gesture: Some(gesture), generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch: self.search_command_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    pub(super) fn start_dashboard_query_copy(
        &mut self, action: Action, text: String, query: String, origin: super::dashboard::PinnedResultOrigin,
        authority: Arc<dyn Fn() -> bool + Send + Sync>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.pending.is_some()
            || window.has_active_dialog(cx) || window.has_active_prompt() || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !authority()
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let signal = self.search_command_epoch_signal.clone();
        let epoch = signal.load(Ordering::Acquire);
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native, admission: self.restart_admission.clone(),
        };
        let lease = guard.lease.clone();
        let gate = guard.effect_gate.clone();
        let launcher_query = self.query.read(cx).value().to_string();
        self.start_run(action, RunCommand::CheckedProviderCopy {
            provider: "dashboard_query", dashboard_query: Some((query, origin)), text, authority, guard, gesture: None, generation: epoch,
            generation_signal: signal.clone(), input_epoch: epoch, input_epoch_signal: signal,
        }, launcher_query, ActivationSource::Dashboard, None, window, cx);
        if let Some(focus) = window.focused(cx) {
            let blur_lease = lease.clone();
            let blur_gate = gate.clone();
            let blur = cx.on_blur(&focus, window, move |_, _, _| {
                blur_gate.revoke_pending();
                blur_lease.store(false, Ordering::Release);
            });
            let inactive = cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    gate.revoke_pending();
                    lease.store(false, Ordering::Release);
                }
            });
            if let Some(pending) = self.external_launch.pending.as_mut() {
                pending.focus_guard = Some(gpui_kit::Subscription::join(blur, inactive));
            }
        }
    }

    pub(super) fn start_dashboard_favorite_copy(
        &mut self, action: Action, text: String, origin: super::dashboard::FavoriteSnippetOrigin,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.pending.is_some()
            || window.has_active_dialog(cx) || window.has_active_prompt() || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !origin.action_current(&action)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let signal = self.favorite_effect_settings_epoch.clone();
        let epoch = signal.load(Ordering::Acquire);
        let authority: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || origin.layout_current());
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native, admission: self.restart_admission.clone(),
        };
        let query = self.query.read(cx).value().to_string();
        let lease = guard.lease.clone();
        let gate = guard.effect_gate.clone();
        self.start_run(action, RunCommand::CheckedProviderCopy { dashboard_query: None,
            provider: "dashboard_favorite", text, authority, guard, gesture: None, generation: epoch,
            generation_signal: signal.clone(), input_epoch: epoch, input_epoch_signal: signal,
        }, query, ActivationSource::Dashboard, None, window, cx);
        if let Some(focus) = window.focused(cx) {
            let blur_lease = lease.clone();
            let blur_gate = gate.clone();
            let blur = cx.on_blur(&focus, window, move |_, _, _| {
                blur_gate.revoke_pending();
                blur_lease.store(false, Ordering::Release);
            });
            let inactive = cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    gate.revoke_pending();
                    lease.store(false, Ordering::Release);
                }
            });
            if let Some(pending) = self.external_launch.pending.as_mut() {
                pending.focus_guard = Some(gpui_kit::Subscription::join(blur, inactive));
            }
        }
    }

    pub(super) fn start_dashboard_media(
        &mut self, origin: super::dashboard::DashboardMediaOrigin, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.pending.is_some()
            || !origin.current_ui(self, window, cx) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone(),
        };
        let action = origin.action();
        let query = self.query.read(cx).value().to_string();
        self.start_run(action, RunCommand::DashboardMedia { origin, guard }, query,
            ActivationSource::Dashboard, None, window, cx);
    }

    pub(super) fn start_dashboard_layout(
        &mut self, origin: super::dashboard::DashboardLayoutOrigin, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.operation_pending()
            || self.require_confirm_destructive && !origin.confirmed()
            || !origin.current_ui(self, window, cx) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let Some(flight) = self.search_catalog.providers.layout.lifetime.try_effect_flight() else { return; };
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone(),
        };
        let action = origin.action();
        let query = self.query.read(cx).value().to_string();
        self.start_run(action, RunCommand::DashboardLayout { origin, guard, _flight: flight }, query,
            ActivationSource::Dashboard, None, window, cx);
    }

    pub(super) fn start_dashboard_system(
        &mut self, origin: super::dashboard::DashboardSystemOrigin, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.external_launch.pending.is_some()
            || !origin.current_ui(self, window, cx) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone(),
        };
        let action = origin.action();
        let query = self.query.read(cx).value().to_string();
        self.start_run(action, RunCommand::DashboardSystem { origin, guard }, query,
            ActivationSource::Dashboard, None, window, cx);
    }

    pub(super) fn start_media_search(
        &mut self,
        action: Action,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx)
            || self.external_launch.pending.is_some()
            || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.media_search_result_current(&query, &action, self.launcher_results.generation, cx)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let input_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native, admission: self.restart_admission.clone(),
        };
        self.start_run(action, RunCommand::MediaSearch {
            guard, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(),
            input_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
            gesture: None,
        }, query, source, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_media(&mut self, action: Action, command: multi_launcher::commands::MediaCommand,
        query: String, gesture: super::gesture_query::GestureMediaReceipt, window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone() };
        if !gesture.matches(&query, &action) || !gesture.current(&guard) || !gesture.ui_current(self, command, cx)
            || !super::stopwatch_search::gesture_ui_ready(window.is_window_active(), self.query.focus_handle(cx).is_focused(window),
                window.has_active_dialog(cx), window.has_active_prompt(), self.root_menu_or_dialog_open(&window.context_stack()))
            || self.dashboard_body_owned(cx) || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        { return; }
        self.start_run(action, RunCommand::MediaSearch { guard, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch: self.search_command_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(), gesture: Some(gesture),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    fn media_search_result_current(&self, query: &str, action: &Action, generation: u64, cx: &Context<Self>) -> bool {
        self.query.read(cx).value().as_str() == query
            && self.launcher_results.query == query
            && self.launcher_results.generation == generation
            && self.launcher_results.actions.iter().any(|row| {
                row.origin == super::LauncherResultOrigin::Provider("media".into()) && &row.action == action
            })
            && self.media_direct_current(query, action)
    }

    pub(super) fn start_keys_search(
        &mut self,
        action: Action,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx)
            || self.external_launch.pending.is_some()
            || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "keys")
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.keys_search_result_current(&query, &action, self.launcher_results.generation, cx)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let Some(target) = self.root_visibility.keys_origin.lock().ok()
            .and_then(|saved| saved.as_ref().filter(|(issued, _)| *issued == revision).map(|(_, target)| *target))
        else { return; };
        let input_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native, admission: self.restart_admission.clone(),
        };
        self.start_run(action, RunCommand::KeysSearch {
            target, guard, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(),
            input_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, source, None, window, cx);
    }

    fn keys_search_result_current(&self, query: &str, action: &Action, generation: u64, cx: &Context<Self>) -> bool {
        self.plugin_membership_pending.is_none_or(|plugin| plugin.id() != "keys")
            && self.query.read(cx).value().as_str() == query
            && self.launcher_results.query == query
            && self.launcher_results.generation == generation
            && self.launcher_results.actions.iter().any(|row| {
                row.origin == super::LauncherResultOrigin::Provider("keys".into()) && &row.action == action
            })
            && super::keys_search::provider_is_current(query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn start_task_manager_search(
        &mut self,
        action: Action,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx)
            || self.external_launch.pending.is_some()
            || window.has_active_prompt() || self.dashboard_body_owned(cx)
            || !self.task_manager_membership_enabled()
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.task_manager_search_result_current(&query, &action, self.launcher_results.generation, cx)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let input_epoch = self.claim_search_command_epoch();
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native, admission: self.restart_admission.clone(),
        };
        self.start_run(action, RunCommand::TaskManagerSearch {
            guard, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(),
            input_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(),
            gesture: None,
        }, query, source, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_task_manager(&mut self, action: Action, query: String,
        gesture: super::gesture_query::GestureTaskManagerReceipt, window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone() };
        if !gesture.matches(&query, &action) || !gesture.current(&guard) || !gesture.ui_current(self, cx)
            || !super::stopwatch_search::gesture_ui_ready(window.is_window_active(), self.query.focus_handle(cx).is_focused(window),
                window.has_active_dialog(cx), window.has_active_prompt(), self.root_menu_or_dialog_open(&window.context_stack()))
            || self.dashboard_body_owned(cx) || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        { return; }
        self.start_run(action, RunCommand::TaskManagerSearch { guard, generation: self.launcher_results.generation,
            generation_signal: self.launcher_results.generation_signal.clone(), input_epoch: self.search_command_epoch,
            input_epoch_signal: self.search_command_epoch_signal.clone(), gesture: Some(gesture),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    fn task_manager_search_result_current(&self, query: &str, action: &Action, generation: u64, cx: &Context<Self>) -> bool {
        self.task_manager_membership_enabled()
            && self.query.read(cx).value().as_str() == query
            && self.launcher_results.query == query
            && self.launcher_results.generation == generation
            && self.launcher_results.actions.iter().any(|row| {
                row.origin == super::LauncherResultOrigin::Provider("task_manager".into()) && &row.action == action
            })
            && self.task_manager_direct_current(query, action)
    }

    pub(super) fn start_stopwatch_search_run(
        &mut self,
        entry: super::stopwatch_search::SearchRow,
        command: multi_launcher::commands::TimerCommand,
        query: String,
        generation: u64,
        index: usize,
        input_epoch: u64,
        source: ActivationSource,
        guard: OmniGuard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_run(
            entry.action.clone(),
            RunCommand::StopwatchSearch {
                entry,
                command,
                generation,
                index,
                input_epoch,
                input_epoch_signal: self.search_command_epoch_signal.clone(),
                guard,
                gesture: None,
            },
            query,
            source,
            None,
            window,
            cx,
        );
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_stopwatch(&mut self, entry: super::stopwatch_search::SearchRow,
        query: String, generation: u64, input_epoch: u64, gesture: super::gesture_query::GestureStopwatchReceipt,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(command) = entry.command() else { return; };
        let Some(native) = self.native_window else { return; };
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone() };
        if !gesture.matches(&query, &entry.action) || !gesture.current(&guard) || !gesture.ui_current(self, &entry, cx)
            || !super::stopwatch_search::gesture_ui_ready(window.is_window_active(), self.query.focus_handle(cx).is_focused(window),
                window.has_active_dialog(cx), window.has_active_prompt(), self.root_menu_or_dialog_open(&window.context_stack()))
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
        self.start_run(entry.action.clone(), RunCommand::StopwatchSearch {
            entry, command, generation, index: 0, input_epoch, input_epoch_signal: self.search_command_epoch_signal.clone(),
            guard, gesture: Some(gesture),
        }, query, ActivationSource::Gesture, None, window, cx);
    }

    pub(super) fn start_dashboard_clipboard_copy(
        &mut self, action: Action, origin: super::dashboard::ClipboardHistoryCopyOrigin,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.clipboard_modify_startup.pending
            || self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close())
            || self.snippet_fill.as_ref().is_some_and(|view| view.read(cx).open)
            || window.has_active_dialog(cx)
            || !self.dashboard_clipboard_history_origin_current(&origin, window, cx)
            || !origin.current()
        {
            return;
        }
        let Some(native) = self.native_window else { return; };
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native,
            admission: self.restart_admission.clone(),
        };
        let query = self.query.read(cx).value().to_string();
        self.start_run(action, RunCommand::DashboardClipboardCopy { origin, guard }, query, ActivationSource::Dashboard, None, window, cx);
    }

    fn settle_snippet_lane(&mut self, cx: &mut Context<Self>) {
        if self.launcher_search_error.as_deref() == Some(super::clipboard_modify_view::LAUNCHER_EFFECT_WAIT) {
            self.launcher_search_error = None;
        }
        if let Some(view) = &self.clipboard_modify_view {
            view.update(cx, |view, cx| view.launcher_effect_settled(cx));
        }
        if self.restart_status.as_deref() == Some(CLOSE_STATUS) { self.restart_status = None; }
        if self.window_search.take_deferred_update() { self.root_visibility.notify_window_search(); }
        cx.notify();
    }

    fn bind_dashboard_snippet_query(
        &mut self, ticket: u64, request: &Request, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let lease = match &request.command {
            RunCommand::SnippetRun { dashboard: Some(_), lease, .. } => lease.clone(),
            RunCommand::CheckedProviderCopy { provider: "dashboard_favorite", guard, .. } => guard.lease.clone(),
            RunCommand::CheckedProviderCopy { provider: "dashboard_query", guard, .. } => guard.lease.clone(),
            _ => return,
        };
        let subscription = cx.subscribe_in(&self.query, window, move |_: &mut RootWindow, _, event: &InputEvent, _, _| {
            if matches!(event, InputEvent::Change) {
                lease.store(false, Ordering::Release);
            }
        });
        if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
            pending.query_guard = Some(subscription);
        }
    }

    fn prepare_snippet_fill(&mut self, action: Action, command: RunCommand, query: String,
        source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        if self.snippet_fill.as_ref().is_some_and(|view| view.read(cx).open) { return; }
        let Some(host) = self.root_window else { return; };
        let stamp = Stamp { root: host.window_id(), generation: self.launcher_results.generation,
            visibility_revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            query: query.clone(), focus: window.focused(cx) };
        let request = Request { action, history_label: None, command, query, source,
            settings: self.external_launch_preferences.clone() };
        let Some(ticket) = self.external_launch.begin(&self.restart_admission, stamp, &request) else { return; };
        self.bind_dashboard_snippet_query(ticket, &request, window, cx);
        if let RunCommand::SnippetRun { lease, .. } = &request.command {
            if let Some(focus) = window.focused(cx) {
                let lease = lease.clone();
                let guard = cx.on_blur(&focus, window, move |_, _, _| lease.store(false, Ordering::Release));
                if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                    pending.focus_guard = Some(guard);
                }
            } else { lease.store(false, Ordering::Release); }
        }
        let worker_request = request.clone();
        let task = cx.background_executor().spawn(async move {
            use multi_launcher::snippet_prompt::{PreparedInvocation, PromptAttribution};
            let RunCommand::SnippetRun { entry, path, history_query, timestamp, origin, current, snapshot, radial, gesture, .. } = &worker_request.command else { return None; };
            if !current() { return None; }
            let rows = match multi_launcher::plugins::snippets::load_snippets_for_reload(path) {
                Ok(multi_launcher::common::persistence::LoadState::Loaded(rows)) => rows,
                _ => return None,
            };
            if !super::snippets::exact_named_index(&rows, &snapshot.entries, &entry.alias)
                .and_then(|index| rows.get(index)).is_some_and(|row| row == entry) || !current() { return None; }
            let Ok(PreparedInvocation::Prompted(definition)) = multi_launcher::snippet_prompt::prepare(entry) else { return None; };
            let context = definition.has_system_variables().then(|| {
                multi_launcher::snippet_prompt::capture_protected_context_guarded(*timestamp, definition.uses_clipboard(), definition.uses_window_title(), current.clone(), || {
                    if *radial || gesture.is_some() { return origin.clone(); }
                    multi_launcher::snippet_prompt::select_origin_window(worker_request.source, true,
                        multi_launcher::active_window::ForegroundWindowObservation::Launcher, origin.clone())
                })
            }).flatten();
            if !current() { return None; }
            definition.begin_execution(path, context, PromptAttribution { source: worker_request.source,
                history_query: history_query.clone(), root_policy: if *radial { RootLauncherPolicy::PreserveOrdinaryState } else { RootLauncherPolicy::Legacy } }).ok()
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let session = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    let result = WorkerResult { outcome: Ok(CommandOutcome::default()), history_error: None, usage_result: None };
                    let Some(receipt) = root.external_launch.finish(ticket, request, result) else { return; };
                    root.settle_snippet_lane(cx);
                    let revision = root.root_visibility.request_revision.load(Ordering::Acquire);
                    let native = root.native_window;
                    let current = match &receipt.request.command { RunCommand::SnippetRun { current, .. } => current(), _ => false };
                    let eligible = current && !root.restart_admission.is_fenced() && window.is_window_active()
                        && !window.has_active_dialog(cx) && root.external_owner_is_current(receipt.stamp.focus.as_ref(), window, cx)
                        && root.gesture_snippet_request_current(&receipt.request, cx)
                        && receipt.stamp.presentation_is_current(host.window_id(), root.launcher_results.generation, revision,
                            root.query.read(cx).value().as_str(), root.root_visibility.visible.load(Ordering::Acquire))
                        && native.is_some_and(|native| current_foreground_identity() == Some(native.identity));
                    if !eligible { return; }
                    let Some(session) = session else {
                        root.launcher_search_error = Some("Could not prepare the snippet. Refresh and try again.".into());
                        cx.notify(); return;
                    };
                    let root_weak = cx.entity().downgrade();
                    let return_focus = if let Some(query) = receipt.request.dashboard_query_override() {
                        root.query_history.reset();
                        root.search_completion.clear_for_query_replacement();
                        root.query.update(cx, |state, cx| state.replace_all(query.to_owned(), window, cx));
                        Some(root.query.focus_handle(cx))
                    } else {
                        receipt.stamp.focus.clone()
                    };
                    let view = cx.new(|cx| super::snippet_fill::SnippetFill::new(session, receipt.request, root_weak, return_focus, window, cx));
                    view.update(cx, |view, cx| view.focus_initial(window, cx));
                    root.snippet_fill = Some(view);
                    cx.notify();
                });
            });
        }).detach();
    }

    fn gesture_snippet_request_current(&self, request: &Request, cx: &gpui_kit::App) -> bool {
        let RunCommand::SnippetRun { gesture: Some(gesture), entry, owner, snapshot, .. } = &request.command else { return true; };
        request.source == ActivationSource::Gesture
            && self.query.read(cx).value().as_str() == request.query
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && gesture.matches(&request.query, &request.action)
            && self.named_snippet_run_current(&request.query, &request.action, self.launcher_results.generation)
                .is_some_and(|(live, published, live_owner)| live == *entry
                    && published.generation == snapshot.generation
                    && Arc::ptr_eq(&published.entries, &snapshot.entries) && Arc::ptr_eq(&live_owner, owner))
    }

    pub(super) fn submit_snippet_fill(&mut self, weak: WeakEntity<super::snippet_fill::SnippetFill>,
        mount: utility_mount::MountReceipt, issued_host: gpui_kit::AnyWindowHandle, issued_native: super::NativeWindow,
        issued_revision: u64, issued_focus: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = weak.upgrade() else { return; };
        let installed = self.snippet_fill.as_ref().is_some_and(|current| current.entity_id() == view.entity_id());
        let (issued_current, prompt_focused) = {
            let view_state = view.read(cx);
            (super::snippet_fill::issued_mount_is_current(&mount, &view_state.mount, installed, view_state.open, view_state.pending),
                view_state.contains_focus(window, cx))
        };
        if self.clipboard_modify_startup.pending
            || self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close())
            || !issued_current || window.has_active_dialog(cx) || !window.is_window_active()
            || !prompt_focused
            || !self.external_owner_is_current(issued_focus.as_ref(), window, cx) { return; }
        let Some(host) = self.root_window else { return; };
        let Some(native) = self.native_window else { return; };
        if host.window_id() != issued_host.window_id() || host.window_id() != window.window_handle().window_id()
            || native != issued_native || self.root_visibility.request_revision.load(Ordering::Acquire) != issued_revision
            || current_foreground_identity() != Some(native.identity) { return; }
        let Some(mut request) = view.read(cx).request.clone() else { return; };
        if !self.gesture_snippet_request_current(&request, cx) {
            view.update(cx, |view, cx| view.refuse_stale_source(&mount, cx));
            return;
        }
        let dashboard = match &request.command {
            RunCommand::SnippetRun { dashboard: Some(origin), owner, snapshot, history_query, .. } => {
                if !origin.host_revision_current(issued_revision)
                    || !origin.layout_current() || !super::snippets::search_snapshot_current(owner, snapshot)
                {
                    view.update(cx, |view, cx| view.refuse_stale_source(&mount, cx));
                    return;
                }
                if history_query != self.query.read(cx).value().as_str() {
                    return;
                }
                Some((origin.clone(), owner.clone(), snapshot.clone()))
            }
            _ => None,
        };
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.restart_admission.clone();
        let lease = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let worker_lease = lease.clone();
        let worker_mount = mount.clone();
        let dashboard_copy_source = dashboard.clone();
        let radial_current = match &request.command {
            RunCommand::SnippetRun { radial: true, current, .. } => Some(current.clone()),
            _ => None,
        };
        let gesture_current = match &request.command {
            RunCommand::SnippetRun { gesture: Some(_), current, .. } => Some(current.clone()),
            _ => None,
        };
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || worker_lease.load(Ordering::Acquire) && worker_mount.is_current()
            && !admission.is_fenced() && super::json_utility::native_host_current(&visibility, revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity)
            && radial_current.as_ref().is_none_or(|current| current())
            && gesture_current.as_ref().is_none_or(|current| current())
            && dashboard.as_ref().is_none_or(|(origin, owner, snapshot)| {
                origin.layout_current() && super::snippets::search_snapshot_current(owner, snapshot)
            }));
        if let RunCommand::SnippetRun { current: command_current, lease: command_lease, .. } = &mut request.command {
            *command_current = current.clone(); *command_lease = lease.clone();
        } else { return; }
        request.query = self.query.read(cx).value().to_string();
        let stamp = Stamp { root: host.window_id(), generation: self.launcher_results.generation,
            visibility_revision: revision, query: request.query.clone(), focus: window.focused(cx) };
        let Some(ticket) = self.external_launch.begin(&self.restart_admission, stamp, &request) else { return; };
        self.bind_dashboard_snippet_query(ticket, &request, window, cx);
        let Some(mut session) = view.update(cx, |view, cx| view.take_session(cx)) else {
            self.external_launch.pending.take(); return;
        };
        if let Some(modify) = &self.clipboard_modify_view {
            modify.update(cx, |modify, cx| { modify.retire_read_for_effect(); cx.notify(); });
        }
        if let Some(focus) = window.focused(cx) {
            let guard = cx.on_blur(&focus, window, move |_, _, _| lease.store(false, Ordering::Release));
            if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) { pending.focus_guard = Some(guard); }
        }
        let worker_request = request.clone();
        let task = cx.background_executor().spawn(async move {
            let gesture_source = match &worker_request.command {
                RunCommand::SnippetRun { gesture: Some(gesture), owner, snapshot, .. } =>
                    Some((gesture.clone(), owner.clone(), snapshot.clone())),
                _ => None,
            };
            let clipboard = &multi_launcher::clipboard_modify::ArboardClipboardBackend;
            let copied = match &worker_request.command {
                RunCommand::SnippetRun { gesture: Some(gesture), .. } =>
                    session.execute_checked_with_claim(clipboard, current.as_ref(), &|| gesture.claim()),
                _ => session.execute_checked(clipboard, current.as_ref()),
            };
            let (outcome, error, written) = match copied {
                Ok(completion) => (CommandBus.complete_checked_snippet_run(completion, multi_launcher::commands::LauncherRunPreferences {
                        clear_query_after_run: worker_request.settings.clear_query_after_run,
                        hide_after_run: worker_request.settings.hide_after_run, refocus: !matches!(&worker_request.command, RunCommand::SnippetRun { radial: true, .. }),
                    }), None, true),
                Err(error) => {
                    use multi_launcher::snippet_prompt::PromptError;
                    let error = if error == PromptError::Superseded
                        && (dashboard_copy_source.as_ref().is_some_and(|(origin, owner, snapshot)| {
                            !origin.layout_current() || !super::snippets::search_snapshot_current(owner, snapshot)
                        }) || gesture_source.as_ref().is_some_and(|(gesture, owner, snapshot)| {
                            !gesture.current() || !super::snippets::search_snapshot_current(owner, snapshot)
                        }))
                    {
                        PromptError::StaleSnippet
                    } else {
                        error
                    };
                    (Err(CommandError::new("snippet", "The snippet could not be copied.").with_gui_failure_policy()), Some(error), false)
                },
            };
            let result = bookkeep(outcome, &worker_request,
                |entry, limit| multi_launcher::history::append_history(entry, limit).map_err(|error| error.to_string()),
                |key| multi_launcher::usage::record_usage(multi_launcher::usage::USAGE_FILE, key).map_err(|error| error.to_string()));
            (result, (!written).then_some(session), error)
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (result, session, error) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    let Some(receipt) = root.external_launch.finish(ticket, request, result) else { return; };
                    root.settle_snippet_lane(cx);
                    let view_state = view.read(cx);
                    let exact = mount.is_current() && mount.matches(&view_state.mount) && view_state.open && view_state.pending
                        && root.snippet_fill.as_ref().is_some_and(|current| current.entity_id() == view.entity_id());
                    if let Some(session) = session {
                        if exact { view.update(cx, |view, cx| view.restore(session, error.unwrap_or(multi_launcher::snippet_prompt::PromptError::ClipboardUnavailable), cx)); }
                    } else {
                        root.apply_external_receipt(ticket, receipt, window, cx);
                        if exact { view.update(cx, |view, cx| view.retire(cx)); }
                        return;
                    }
                    cx.notify();
                });
            });
        }).detach();
    }

    pub(super) fn start_plain_snippet_run(
        &mut self, action: Action, entry: multi_launcher::plugins::snippets::SnippetEntry,
        snapshot: multi_launcher::plugins::snippets::SnippetSearchSnapshot,
        query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_snippet_run(action, entry, snapshot, query.clone(), query, source, None, None, window, cx);
    }

    pub(super) fn start_radial_snippet_run(
        &mut self, binding: &multi_launcher::radial::dynamic::FrozenBinding, command: &multi_launcher::commands::Command,
        snippet: &super::radial_saved_actions::SnippetReveal, turn_current: Arc<dyn Fn() -> bool + Send + Sync>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        use multi_launcher::commands::Command;
        use multi_launcher::radial::dynamic::{FrozenBinding, RuntimeTargetIdentity};
        use multi_launcher::universal_actions::ActionTarget;
        let (FrozenBinding::Runtime { target: ActionTarget::Snippet { alias },
            identity: Some(RuntimeTargetIdentity::SnippetSnapshot { catalog_version, requires_launcher: true }), .. },
            Command::Storage(multi_launcher::commands::StorageCommand::SnippetRun(selected))) = (binding, command)
        else { anyhow::bail!("The radial snippet target changed."); };
        anyhow::ensure!(alias == selected && *catalog_version == snippet.snapshot.generation
            && self.snippets_membership_enabled()
            && self.search_catalog.providers.snippets_owner().is_some_and(|owner| Arc::ptr_eq(&owner, &snippet.owner))
            && super::snippets::search_snapshot_current(&snippet.owner, &snippet.snapshot)
            && turn_current() && !self.restart_admission.is_fenced(), "The radial snippet changed.");
        let index = super::snippets::exact_named_index(&snippet.snapshot.entries, &snippet.snapshot.entries, alias)
            .ok_or_else(|| anyhow::anyhow!("The radial snippet changed."))?;
        let entry = snippet.snapshot.entries[index].clone();
        let native = self.native_window.ok_or_else(|| anyhow::anyhow!("The launcher is unavailable."))?;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        anyhow::ensure!(self.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && super::json_utility::native_host_current(&self.root_visibility, revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity) && window.is_window_active()
            && !window.has_active_dialog(cx) && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            && !self.clipboard_modify_startup.pending
            && !self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close())
            && !self.snippets_view.as_ref().is_some_and(|view| view.read(cx).blocks_snippet_run())
            && !self.snippet_fill.as_ref().is_some_and(|view| view.read(cx).open), "The launcher cannot accept this snippet.");
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let owner = snippet.owner.clone();
        let snapshot = snippet.snapshot.clone();
        let worker_owner = owner.clone();
        let worker_snapshot = snapshot.clone();
        let lease = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let worker_lease = lease.clone();
        let membership = self.snippet_membership_guard();
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
            membership() && worker_lease.load(Ordering::Acquire) && turn_current() && !admission.is_fenced()
            && super::json_utility::native_host_current(&visibility, revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity)
            && super::snippets::search_snapshot_current(&worker_owner, &worker_snapshot));
        let path = self.app_data_root.path().join(multi_launcher::plugins::snippets::SNIPPETS_FILE);
        let prompted = matches!(multi_launcher::snippet_prompt::prepare(&entry),
            Ok(multi_launcher::snippet_prompt::PreparedInvocation::Prompted(_)));
        let command = RunCommand::SnippetRun { radial: true, gesture: None, entry, dashboard: None, path,
            history_query: snippet.query.clone(), timestamp: chrono::Local::now().fixed_offset(),
            origin: snippet.origin.clone(), owner, snapshot, current, lease };
        let query = self.query.read(cx).value().to_string();
        if prompted {
            self.prepare_snippet_fill(snippet.action.clone(), command, query, snippet.source, window, cx);
        } else {
            self.start_run(snippet.action.clone(), command, query, snippet.source, None, window, cx);
        }
        Ok(())
    }

    pub(super) fn start_dashboard_snippet_run(
        &mut self,
        action: Action,
        entry: multi_launcher::plugins::snippets::SnippetEntry,
        snapshot: multi_launcher::plugins::snippets::SnippetSearchSnapshot,
        origin: super::dashboard::DashboardSnippetOrigin,
        query_override: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_query = self.query.read(cx).value().to_string();
        self.start_snippet_run(action, entry, snapshot, current_query, query_override, ActivationSource::Dashboard, Some(origin), None, window, cx);
    }

    pub(super) fn start_gesture_snippet_run(
        &mut self, action: Action, entry: multi_launcher::plugins::snippets::SnippetEntry,
        snapshot: multi_launcher::plugins::snippets::SnippetSearchSnapshot,
        owner: Arc<multi_launcher::plugins::snippets::SnippetSearchOwner>, query: String, source: ActivationSource,
        gesture: super::gesture_query::GestureClipboardReceipt, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if source != ActivationSource::Gesture || !gesture.matches(&query, &action)
            || !super::snippets::gesture_run_supported(&entry)
            || !self.search_catalog.providers.snippets_owner().is_some_and(|live| Arc::ptr_eq(&live, &owner))
            || !self.query.focus_handle(cx).is_focused(window) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack())
        { return; }
        let history_query = format!("cs {}", entry.alias);
        self.start_snippet_run(action, entry, snapshot, query, history_query, source, None, Some(gesture), window, cx);
    }

    fn start_snippet_run(
        &mut self,
        action: Action,
        entry: multi_launcher::plugins::snippets::SnippetEntry,
        snapshot: multi_launcher::plugins::snippets::SnippetSearchSnapshot,
        query: String,
        history_query: String,
        source: ActivationSource,
        dashboard: Option<super::dashboard::DashboardSnippetOrigin>,
        gesture: Option<super::gesture_query::GestureClipboardReceipt>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.snippets_membership_enabled() || self.clipboard_modify_startup.pending
            || self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close())
            || self.snippets_view.as_ref().is_some_and(|view| view.read(cx).blocks_snippet_run())
            || self.snippet_fill.as_ref().is_some_and(|view| view.read(cx).open)
            || window.has_active_dialog(cx) || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
        let Some(owner) = self.search_catalog.providers.snippets_owner() else { return; };
        if !super::snippets::search_snapshot_current(&owner, &snapshot) { return; }
        let Some(native) = self.native_window else { return; };
        if self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || current_foreground_identity() != Some(native.identity) { return; }
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.restart_admission.clone();
        let origin = match &gesture {
            Some(gesture) => gesture.snippet_origin(),
            None => visibility.snippet_origin.lock().ok().and_then(|origin| {
                origin.as_ref().filter(|(issued, _)| *issued == revision).map(|(_, origin)| origin.clone())
            }),
        };
        let lease = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let worker_lease = lease.clone();
        let worker_owner = owner.clone();
        let worker_snapshot = snapshot.clone();
        let worker_dashboard = dashboard.clone();
        let worker_gesture = gesture.clone();
        let membership = self.snippet_membership_guard();
        let current = Arc::new(move || membership() && worker_lease.load(Ordering::Acquire) && !admission.is_fenced()
            && super::json_utility::native_host_current(&visibility, revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity)
            && super::snippets::search_snapshot_current(&worker_owner, &worker_snapshot)
            && worker_gesture.as_ref().is_none_or(|gesture| gesture.current())
            && worker_dashboard.as_ref().is_none_or(|origin| origin.layout_current()));
        #[cfg(windows)]
        let path = self.app_data_root.path().join(multi_launcher::plugins::snippets::SNIPPETS_FILE);
        #[cfg(not(windows))]
        let path = std::path::PathBuf::from(multi_launcher::plugins::snippets::SNIPPETS_FILE);
        let prompted = matches!(multi_launcher::snippet_prompt::prepare(&entry), Ok(multi_launcher::snippet_prompt::PreparedInvocation::Prompted(_)));
        let command = RunCommand::SnippetRun { radial: false, gesture: gesture.clone(), entry, dashboard, path, history_query, timestamp: chrono::Local::now().fixed_offset(), origin, owner, snapshot, current, lease };
        if prompted {
            self.prepare_snippet_fill(action, command, query, source, window, cx);
        } else {
            self.start_run(action, command, query, source, None, window, cx);
        }
    }

    pub(super) fn start_checked_snippet_add(
        &mut self,
        action: Action,
        query: String,
        generation: u64,
        snapshot: multi_launcher::plugins::snippets::SnippetSearchSnapshot,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugin_membership_pending.is_some()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        { return; }
        let Some((published_query, effective, published_generation, published_snapshot)) = &self.snippets_search.published else { return; };
        if published_query != &query || *published_generation != generation
            || generation != self.launcher_results.generation
            || self.launcher_results.query != query
            || self.query.read(cx).value().as_str() != query
            || published_snapshot.generation != snapshot.generation
            || !Arc::ptr_eq(&published_snapshot.entries, &snapshot.entries)
        { return; }
        let Some(owner) = self.search_catalog.providers.snippets_owner() else { return; };
        if !super::snippets::search_snapshot_current(&owner, &snapshot)
            || !super::snippets::named_row_is_current(
                &query, &action, &snapshot, Some(&owner),
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
            )
        { return; }
        let Some((alias, text)) = super::snippets::typed_add_result_is_current(
            &query, published_query, effective, *published_generation, self.launcher_results.generation,
            &action, &snapshot.entries, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
        ) else { return; };
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        if self.root_window.is_none_or(|root| root.window_id() != window.window_handle().window_id()) { return; }
        let allow_initial_absence = owner.allows_initial_create(&snapshot);
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.restart_admission.clone();
        let authority_epoch = self.snippets_search.request_epoch.clone();
        let epoch = authority_epoch.load(Ordering::Acquire);
        let lease = Arc::new(AtomicBool::new(true));
        let receipt_lease = lease.clone();
        let receipt_visibility = visibility.clone();
        let receipt_admission = admission.clone();
        let receipt_current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
            receipt_lease.load(Ordering::Acquire) && !receipt_admission.is_fenced()
                && super::json_utility::native_host_current(&receipt_visibility, revision, Some(native), false)
                && current_foreground_identity() == Some(native.identity)
        });
        let worker_lease = lease.clone();
        let worker_owner = owner.clone();
        let worker_snapshot = snapshot.clone();
        let worker_epoch = authority_epoch.clone();
        let worker_receipt = receipt_current.clone();
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
            worker_receipt() && worker_epoch.load(Ordering::Acquire) == epoch
                && worker_owner.snapshot_is_current(&worker_snapshot)
                && worker_owner.allows_initial_create(&worker_snapshot) == allow_initial_absence
                && worker_lease.load(Ordering::Acquire)
        });
        self.start_run(action, RunCommand::SnippetUpsert {
            alias, text, owner, snapshot, epoch, authority_epoch,
            current, receipt_current, lease,
        }, query, source, None, window, cx);
    }

    pub(super) fn start_clipboard_execute(
        &mut self, action: Action, intent: multi_launcher::clipboard_modify::parser::ClipboardModifyIntent,
        catalog: Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>, canonical: String,
        query: String, source: ActivationSource, gesture: Option<super::gesture_query::GestureClipboardReceipt>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.clipboard_modify_startup.pending || self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close())
            || window.has_active_dialog(cx) || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
        let Some(native) = self.native_window else { return; };
        if gesture.as_ref().is_some_and(|receipt| source != ActivationSource::Gesture || !receipt.matches(&query, &action)) { return; }
        if gesture.is_some() && (!self.query.focus_handle(cx).is_focused(window)
            || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())) { return; }
        if self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || current_foreground_identity() != Some(native.identity) { return; }
        let shared = self.search_catalog.providers.clipboard_modify_catalog();
        if !shared.read().ok().is_some_and(|live| Arc::ptr_eq(&live, &catalog)) { return; }
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.restart_admission.clone();
        let lease = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let worker_lease = lease.clone();
        let expected = catalog.clone();
        let gesture_current = gesture.clone();
        let current = Arc::new(move || worker_lease.load(Ordering::Acquire) && !admission.is_fenced()
            && super::json_utility::native_host_current(&visibility, revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity)
            && shared.read().ok().is_some_and(|live| Arc::ptr_eq(&live, &expected))
            && gesture_current.as_ref().is_none_or(|receipt| receipt.current()));
        let hide = clipboard_modify_hide(&intent, self.external_launch_preferences.clipboard_modify_hide_after_apply);
        self.start_run(action, RunCommand::ClipboardExecute { intent, catalog, canonical, hide, current, lease, gesture }, query, source, None, window, cx);
    }
    pub(super) fn start_clipboard_undo(&mut self, action: Action, query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard_modify_startup.pending {
            self.launcher_search_error = Some(super::clipboard_modify_view::BLOCK_WAIT.into()); cx.notify(); return;
        }
        if self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close()) || window.has_active_dialog(cx) || !window.is_window_active() || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
        let Some(native) = self.native_window else { return; };
        if self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id()) || current_foreground_identity() != Some(native.identity) { return; }
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.restart_admission.clone();
        let lease = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let worker_lease = lease.clone();
        let current = Arc::new(move || worker_lease.load(Ordering::Acquire) && !admission.is_fenced()
            && super::json_utility::native_host_current(&visibility, revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity));
        self.start_run(action, RunCommand::ClipboardUndo(current, lease, None), query, source, None, window, cx);
    }
    pub(super) fn start_checked_gesture_clipboard_undo(
        &mut self, action: Action, query: String, source: ActivationSource,
        witness: multi_launcher::clipboard_modify::clipboard::UndoWitness,
        catalog: Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>,
        gesture: super::gesture_query::GestureClipboardReceipt, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if source != ActivationSource::Gesture || !gesture.matches(&query, &action)
            || self.clipboard_modify_startup.pending
            || self.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close())
            || window.has_active_dialog(cx) || window.has_active_prompt() || !window.is_window_active()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || multi_launcher::clipboard_modify::runtime::clipboard_service().undo_witness() != Some(witness)
        { return; }
        let Some(native) = self.native_window else { return; };
        if self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || current_foreground_identity() != Some(native.identity) { return; }
        let shared = self.search_catalog.providers.clipboard_modify_catalog();
        if !shared.read().ok().is_some_and(|live| Arc::ptr_eq(&live, &catalog)) { return; }
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.restart_admission.clone();
        let lease = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let worker_lease = lease.clone();
        let authority = gesture.clone();
        let expected_catalog = catalog.clone();
        let current = Arc::new(move || worker_lease.load(Ordering::Acquire) && !admission.is_fenced()
            && super::json_utility::native_host_current(&visibility, revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity)
            && shared.read().ok().is_some_and(|live| Arc::ptr_eq(&live, &expected_catalog))
            && authority.current());
        self.start_run(action, RunCommand::ClipboardUndo(current, lease, Some((witness, gesture, catalog))), query, source, None, window, cx);
    }
    pub(super) fn external_owner_is_current(
        &self,
        origin: Option<&FocusHandle>,
        window: &Window,
        cx: &gpui_kit::App,
    ) -> bool {
        let contexts = window.context_stack();
        let blocked = self.root_menu_or_dialog_open(&contexts)
            || super::context_stack_has_primary(&contexts, "PopupMenu");
        let current = window.focused(cx);
        presentation_owner_matches(origin, current.as_ref(), blocked)
    }

    pub(super) fn root_menu_or_dialog_open(&self, contexts: &[super::KeyContext]) -> bool {
        self.action_sheet.is_some()
            || self.context_favorite_popup.is_some()
            || self.file_menu_open
            || self.settings_menu_open
            || self.help_menu_open
            || super::context_stack_has_primary(contexts, "AlertDialog")
            || super::context_stack_has_primary(contexts, "Dialog")
    }

    pub(super) fn start_external_launch(
        &mut self,
        action: Action,
        command: ExternalCommand,
        query: String,
        source: ActivationSource,
        association: Option<AssociationKind>,
        history_label: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_external_launch_with_policy(action, command, query, source, association,
            history_label, RootLauncherPolicy::Legacy, window, cx);
    }

    pub(super) fn start_external_launch_with_policy(
        &mut self, action: Action, command: ExternalCommand, query: String,
        source: ActivationSource, association: Option<AssociationKind>, history_label: Option<String>,
        root_policy: RootLauncherPolicy, window: &mut Window, cx: &mut Context<Self>,
    ) {
        // Direct provider launches must still be offered by the current
        // membership. A pending launch prevents a membership transition until
        // its worker receipt is consumed.
        let enabled = super::plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(), self.plugin_membership_pending,
        );
        let current = match association {
            Some(AssociationKind::Bookmark) => !self.plugin_membership_uncertain
                && self.search_catalog.providers.bookmark_row_is_current(
                    &query, &action, enabled.as_deref(), self.enabled_capabilities.as_ref(),
                ),
            Some(AssociationKind::Folder) => !self.plugin_membership_uncertain
                && self.search_catalog.providers.folder_row_is_current(
                    &query, &action, enabled.as_deref(), self.enabled_capabilities.as_ref(),
                ),
            _ => true,
        };
        if !current { return; }
        self.start_run(action, RunCommand::External { command, association, root_policy }, query, source, history_label, window, cx);
    }

    pub(super) fn start_history_replay(
        &mut self, action: Action, receipt: Arc<super::history_search::Receipt>,
        epoch: Arc<AtomicU64>, guard: OmniGuard, query: String, source: ActivationSource,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::HistoryReplay { receipt, epoch, guard, dashboard: None },
            query, source, None, window, cx);
    }

    pub(super) fn start_dashboard_history_replay(
        &mut self,
        receipt: Arc<super::history_search::Receipt>,
        origin: super::dashboard::RecentCommandOrigin,
        guard: OmniGuard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.query.read(cx).value().to_string();
        let epoch = self.search_catalog.canonical_epoch.clone();
        self.start_run(
            receipt.entry.action.clone(),
            RunCommand::HistoryReplay { receipt, epoch, guard, dashboard: Some(DashboardHistoryOrigin::Recent(origin)) },
            query, ActivationSource::Dashboard, None, window, cx,
        );
    }

    pub(super) fn start_pinned_history_replay(
        &mut self,
        receipt: Arc<super::history_search::Receipt>,
        origin: super::dashboard::PinnedResultOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || window.has_active_prompt()
            || !origin.current(self, window, cx)
            || !origin.history_receipt().is_some_and(|current| Arc::ptr_eq(&current, &receipt))
        {
            return;
        }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: origin.revision(),
            native,
            admission: self.restart_admission.clone(),
        };
        let query = self.query.read(cx).value().to_string();
        let epoch = self.search_catalog.canonical_epoch.clone();
        self.start_run(
            receipt.entry.action.clone(),
            RunCommand::HistoryReplay { receipt, epoch, guard, dashboard: Some(DashboardHistoryOrigin::Pinned(origin)) },
            query, ActivationSource::Dashboard, None, window, cx,
        );
    }

    pub(super) fn start_dashboard_document(
        &mut self,
        command: ExternalCommand,
        origin: super::dashboard::DocumentOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_dashboard_association(command, DashboardAssociation::Document(origin), window, cx);
    }

    pub(super) fn start_dashboard_frequent_saved(
        &mut self,
        command: ExternalCommand,
        origin: super::dashboard::FrequentSavedOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_dashboard_association(command, DashboardAssociation::FrequentSaved(origin), window, cx);
    }

    pub(super) fn start_dashboard_saved_pin(
        &mut self,
        command: ExternalCommand,
        origin: super::dashboard::SavedPinOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_dashboard_association(command, DashboardAssociation::SavedPin(origin), window, cx);
    }

    pub(super) fn start_dashboard_pinned_bookmark(
        &mut self,
        command: ExternalCommand,
        origin: super::dashboard::PinnedResultOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_dashboard_association(command, DashboardAssociation::PinnedResult(origin), window, cx);
    }

    pub(super) fn start_dashboard_pinned_folder(
        &mut self,
        command: ExternalCommand,
        origin: super::dashboard::PinnedResultOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_dashboard_association(command, DashboardAssociation::PinnedResult(origin), window, cx);
    }

    pub(super) fn start_dashboard_weather(
        &mut self,
        origin: super::dashboard::WeatherOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = ExternalCommand {
            target: origin.projected.action.action.clone(),
            args: None,
            namespace: None,
        };
        self.start_dashboard_association(command, DashboardAssociation::Weather(origin), window, cx);
    }

    pub(super) fn start_dashboard_web(
        &mut self,
        command: ExternalCommand,
        origin: super::dashboard::plugin_home::WebHomeOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_dashboard_association(command, DashboardAssociation::WebHome(origin), window, cx);
    }

    pub(super) fn start_dashboard_web_query(
        &mut self,
        command: ExternalCommand,
        origin: super::dashboard::plugin_home::WebQueryOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_dashboard_association(command, DashboardAssociation::WebQuery(origin), window, cx);
    }

    fn start_dashboard_association(
        &mut self,
        command: ExternalCommand,
        origin: DashboardAssociation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || window.has_active_prompt() { return; }
        let Some(native) = self.native_window else { return; };
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: origin.revision(),
            native,
            admission: self.restart_admission.clone(),
        };
        let query = self.query.read(cx).value().to_string();
        self.start_run(
            origin.action().clone(), RunCommand::DashboardDocument { command, origin, guard },
            query, ActivationSource::Dashboard, None, window, cx,
        );
    }

    pub(super) fn start_window_switch(
        &mut self, action: Action, checked: multi_launcher::window_activation::CheckedWindowSwitch,
        invocation: window_search::WindowInvocation,
        query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::WindowSwitch(checked, invocation), query, source, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_window_switch(
        &mut self, action: Action, authority: super::window_search::SwitchAuthority, query: String,
        receipt: super::gesture_query::GestureWindowReceipt, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !receipt.matches(&query, &action)
            || !authority.target_current() { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() { return; }
        let row = authority.row();
        let initiating = multi_launcher::window_catalog::WindowNativeIdentity {
            hwnd: native.identity.hwnd, pid: native.identity.process_id, tid: native.identity.thread_id,
        };
        let target = ForegroundIdentity { hwnd: row.identity.native.hwnd, process_id: row.identity.native.pid, thread_id: row.identity.native.tid };
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision, native,
            admission: self.restart_admission.clone() };
        let delivery = GestureWindowDelivery { authority, receipt, guard, target };
        let witness = delivery.clone();
        let checked = multi_launcher::window_activation::CheckedWindowSwitch {
            initiating, selected: row.identity, is_current: Arc::new(move || witness.checked_current()),
        };
        self.start_run(action, RunCommand::GestureWindowSwitch { checked, delivery },
            query, ActivationSource::Gesture, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_dashboard_window_switch(&mut self, origin: super::dashboard::DashboardWindowOrigin,
        window: &mut Window, cx: &mut Context<Self>) {
        if !origin.is_switch() || !origin.current_ui(self, window, cx) || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() || !origin.claim() { return; }
        let row = origin.row();
        let initiating = multi_launcher::window_catalog::WindowNativeIdentity {
            hwnd: native.identity.hwnd, pid: native.identity.process_id, tid: native.identity.thread_id,
        };
        let target = ForegroundIdentity { hwnd: row.identity.native.hwnd, process_id: row.identity.native.pid, thread_id: row.identity.native.tid };
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision, native,
            admission: self.restart_admission.clone() };
        let delivery = DashboardWindowDelivery { origin, guard, target };
        let witness = delivery.clone();
        let checked = multi_launcher::window_activation::CheckedWindowSwitch {
            initiating, selected: row.identity, is_current: Arc::new(move || witness.checked_current()),
        };
        let query = self.query.read(cx).value().to_string();
        self.start_run(row.action, RunCommand::DashboardWindowSwitch { checked, delivery },
            query, ActivationSource::Dashboard, None, window, cx);
    }

    #[cfg(not(windows))]
    pub(super) fn start_dashboard_window_switch(&mut self, _: super::dashboard::DashboardWindowOrigin,
        _: &mut Window, _: &mut Context<Self>) {}

    #[cfg(windows)]
    pub(super) fn start_dashboard_window_close(&mut self, origin: super::dashboard::DashboardWindowOrigin,
        window: &mut Window, cx: &mut Context<Self>) {
        if !origin.is_close() || !origin.current_ui(self, window, cx) || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request() || !origin.claim() { return; }
        let row = origin.row();
        let initiating = multi_launcher::window_catalog::WindowNativeIdentity {
            hwnd: native.identity.hwnd, pid: native.identity.process_id, tid: native.identity.thread_id,
        };
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(), revision, native,
            admission: self.restart_admission.clone() };
        let witness = origin.clone();
        let current_guard = guard.clone();
        let checked = multi_launcher::window_close::CheckedWindowClose {
            initiating, selected: row.identity, published_title: row.published_title,
            is_current: Arc::new(move || current_guard.current() && witness.current() && witness.birth_current()),
        };
        let query = self.query.read(cx).value().to_string();
        self.start_run(row.action, RunCommand::DashboardWindowClose { checked, origin, guard },
            query, ActivationSource::Dashboard, None, window, cx);
    }

    #[cfg(not(windows))]
    pub(super) fn start_dashboard_window_close(&mut self, _: super::dashboard::DashboardWindowOrigin,
        _: &mut Window, _: &mut Context<Self>) {}

    pub(super) fn start_window_close(
        &mut self, action: Action, checked: multi_launcher::window_close::CheckedWindowClose, invocation: window_search::WindowInvocation,
        query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::WindowClose(checked, invocation), query, source, None, window, cx);
    }

    pub(super) fn start_favorite_launch(&mut self, index: usize, action: Action, query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, command)) = super::favorite_search::association(&action) {
            if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || window.has_active_prompt()
                || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
            let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
            let guard = OmniGuard {
                catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
                effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
                revision: self.root_visibility.request_revision.load(Ordering::Acquire), native, admission: self.restart_admission.clone(),
            };
            let origin = super::favorite_search::AssociationOrigin::capture(&self.launcher_results, index, self.search_command_epoch_signal.clone());
            self.start_run(action, RunCommand::FavoriteAssociation { command, origin, guard }, query, source, None, window, cx);
            return;
        }
        let Some(command) = super::external_launch::saved_external(&action) else { return; };
        self.start_run(action, RunCommand::Favorite(command), query, source, None, window, cx);
    }

    pub(super) fn start_indexed_launch(
        &mut self, action: Action, command: ExternalCommand, authority: super::indexed_applications::LaunchAuthority,
        query: String, source: ActivationSource, history_label: Option<String>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_indexed_launch_with_policy(action, command, authority, query, source,
            history_label, RootLauncherPolicy::Legacy, window, cx);
    }

    pub(super) fn start_indexed_launch_with_policy(
        &mut self, action: Action, command: ExternalCommand, authority: super::indexed_applications::LaunchAuthority,
        query: String, source: ActivationSource, history_label: Option<String>, root_policy: RootLauncherPolicy,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::Indexed { command, authority, root_policy }, query, source, history_label, window, cx);
    }

    pub(super) fn start_date_launch(
        &mut self,
        action: Action,
        route: super::date_search::DateRoute,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = match route {
            super::date_search::DateRoute::Copy(text) => RunCommand::Copy(text),
            super::date_search::DateRoute::Diagnostic(message) => RunCommand::Diagnostic {
                kind: DiagnosticKind::Date,
                message,
            },
        };
        self.start_run(action, command, query, source, None, window, cx);
    }

    pub(super) fn start_calculator_launch(
        &mut self,
        action: Action,
        scalar: super::calculator_search::ScalarResult,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::Calculator(scalar), query, source, None, window, cx);
    }

    pub(super) fn start_calculator_history_launch(
        &mut self,
        action: Action,
        history: super::calculator_search::HistoryResult,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::CalculatorHistory(history), query, source, None, window, cx);
    }

    pub(super) fn start_unit_launch(
        &mut self,
        action: Action,
        route: super::unit_convert_search::UnitRoute,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = match route {
            super::unit_convert_search::UnitRoute::Copy(text) => RunCommand::Copy(text),
            super::unit_convert_search::UnitRoute::Diagnostic(message) => RunCommand::Diagnostic {
                kind: DiagnosticKind::Unit,
                message,
            },
        };
        self.start_run(action, command, query, source, None, window, cx);
    }

    pub(super) fn start_copy_launch(
        &mut self,
        action: Action,
        text: String,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::Copy(text), query, source, None, window, cx);
    }

    pub(super) fn start_omni_launch(&mut self, action: Action, command: ExternalCommand, target: OmniTarget,
        guard: OmniGuard, query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        self.start_run(action, RunCommand::Omni { command, target, guard }, query, source, None, window, cx);
    }

    pub(super) fn start_checked_history_clear(&mut self, action: Action, snapshot: Arc<std::collections::VecDeque<HistoryEntry>>, guard: OmniGuard, query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        self.start_run(action, RunCommand::HistoryClear { snapshot, guard }, query, source, None, window, cx);
    }

    pub(super) fn start_tempfile_open(&mut self, action: Action, guard: OmniGuard, query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        self.start_run(action, RunCommand::TempfileOpen { guard, dashboard: None, gesture: None }, query, source, None, window, cx);
    }

    pub(super) fn start_dashboard_tempfile_open(
        &mut self,
        row: multi_launcher::actions::tempfiles::ListedTempFile,
        origin: super::dashboard::TempfilesOrigin,
        guard: OmniGuard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.query.read(cx).value().to_string();
        self.start_run(
            row.action.clone(),
            RunCommand::TempfileOpen { guard, dashboard: Some((row, origin)), gesture: None },
            query, ActivationSource::Dashboard, None, window, cx,
        );
    }

    pub(super) fn start_tempfile_create(&mut self, action: Action, command: multi_launcher::commands::StorageCommand,
        guard: OmniGuard, query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        self.start_run(action, RunCommand::TempfileCreate { command, guard, gesture: None }, query, source, None, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn start_gesture_tempfile(&mut self, action: Action, command: multi_launcher::commands::StorageCommand,
        query: String, gesture: super::gesture_query::GestureTempfileReceipt, window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let guard = OmniGuard { catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(EffectGate::default()), visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), native,
            admission: self.restart_admission.clone() };
        if !gesture.matches(&query, &action) || !gesture.current(&guard) || !gesture.ui_current(self, &command, cx)
            || !super::stopwatch_search::gesture_ui_ready(window.is_window_active(), self.query.focus_handle(cx).is_focused(window),
                window.has_active_dialog(cx), window.has_active_prompt(), self.root_menu_or_dialog_open(&window.context_stack()))
            || self.dashboard_body_owned(cx) || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        { return; }
        let run = match command {
            multi_launcher::commands::StorageCommand::TempfileNew(_) => RunCommand::TempfileCreate { command, guard, gesture: Some(gesture) },
            multi_launcher::commands::StorageCommand::TempfileOpen => RunCommand::TempfileOpen { guard, dashboard: None, gesture: Some(gesture) },
            _ => return,
        };
        self.start_run(action, run, query, ActivationSource::Gesture, None, window, cx);
    }

    pub(super) fn start_tempfile_mutation(&mut self, action: Action, command: multi_launcher::commands::StorageCommand,
        row: multi_launcher::actions::tempfiles::ListedTempFile, guard: OmniGuard, query: String, source: ActivationSource,
        window: &mut Window, cx: &mut Context<Self>) {
        self.start_run(action, RunCommand::TempfileMutation { command, row, guard, dashboard: None, context: None }, query, source, None, window, cx);
    }

    pub(super) fn start_context_tempfile_mutation(
        &mut self, row: multi_launcher::actions::tempfiles::ListedTempFile,
        guard: OmniGuard, context: (Arc<AtomicU64>, u64), query: String,
        source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        use multi_launcher::commands::{Command, StorageCommand, parse_action};
        let Ok(Command::Storage(command @ StorageCommand::TempfileRemove(_))) = parse_action(&row.action) else { return; };
        self.start_run(row.action.clone(), RunCommand::TempfileMutation {
            command, row, guard, dashboard: None, context: Some(context),
        }, query, source, None, window, cx);
    }

    pub(super) fn start_dashboard_tempfile_remove(
        &mut self,
        row: multi_launcher::actions::tempfiles::ListedTempFile,
        card: super::dashboard::TempfilesOrigin,
        guard: OmniGuard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use multi_launcher::commands::{Command, StorageCommand, parse_action};
        let Ok(Command::Storage(command @ StorageCommand::TempfileRemove(_))) = parse_action(&row.action) else { return; };
        if !self.dashboard_tempfile_origin_current(&card, window, cx) {
            return;
        }
        let origin = self.dashboard_source.tempfile_mutation_origin(card);
        let query = self.query.read(cx).value().to_string();
        self.start_run(row.action.clone(), RunCommand::TempfileMutation {
            command, row, guard, dashboard: Some(origin), context: None,
        }, query, ActivationSource::Dashboard, None, window, cx);
    }
    pub(super) fn start_checked_browser_switch(
        &mut self, action: Action, delivery: super::browser_tabs::Delivery, guard: OmniGuard,
        query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::BrowserSwitch { delivery, guard }, query, source, None, window, cx);
    }

    pub(super) fn start_checked_recycle_clean(
        &mut self,
        action: Action,
        delivery: super::recycle_clean::Delivery,
        guard: OmniGuard,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_run(action, RunCommand::RecycleClean { delivery, guard }, query, source, None, window, cx);
    }

    pub(super) fn start_checked_tempfile_clear(
        &mut self,
        action: Action,
        receipt: multi_launcher::actions::tempfiles::CheckedTempClear,
        guard: OmniGuard,
        serial: u64,
        origin: super::tempfile_clear::Origin,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_run(
            action,
            RunCommand::TempfileClear {
                receipt: Arc::new(std::sync::Mutex::new(Some(receipt))),
                guard,
                serial,
                origin,
            },
            query,
            source,
            None,
            window,
            cx,
        );
    }
    pub(super) fn start_omni_todo(&mut self, action: Action, owner: Arc<multi_launcher::plugins::todo::CheckedTodoOwner>, receipt: multi_launcher::plugins::todo::CheckedTodoReceipt, scope: Arc<AtomicU64>, revision: u64, guard: OmniGuard, query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        if !self.todo_membership_enabled() { return; }
        let membership = self.todo_membership_guard();
        self.start_run(action, RunCommand::Todo { owner, receipt, scope, revision, guard, membership, gesture: None }, query, source, None, window, cx);
    }
    pub(super) fn start_gesture_omni_todo(&mut self, action: Action,
        owner: Arc<multi_launcher::plugins::todo::CheckedTodoOwner>, receipt: multi_launcher::plugins::todo::CheckedTodoReceipt,
        scope: Arc<AtomicU64>, revision: u64, guard: OmniGuard, gesture: super::gesture_query::GestureOmniReceipt,
        query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        if !self.todo_membership_enabled() || !gesture.presentation_current(self, window, cx) { return; }
        let membership = self.todo_membership_guard();
        let gesture = Some(GestureTodoCompletion { gesture, acknowledged: Arc::new(std::sync::Mutex::new(None)) });
        self.start_run(action, RunCommand::Todo { owner, receipt, scope, revision, guard, membership, gesture },
            query, source, None, window, cx);
    }
    pub(super) fn start_calendar_jump(&mut self, action: Action, direct: Option<calendar_view::OpenAuthority>, owner: Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>, snapshot: Arc<multi_launcher::plugins::calendar::CheckedCalendarSnapshot>, scope: Arc<AtomicU64>, revision: u64, guard: OmniGuard, day: chrono::NaiveDate, query: String, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        self.start_run(action, RunCommand::CalendarJump { direct, owner, snapshot, scope, revision, guard, day }, query, source, None, window, cx);
    }

    pub(super) fn start_run(
        &mut self,
        action: Action,
        command: RunCommand,
        query: String,
        source: ActivationSource,
        history_label: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root_window else {
            return;
        };
        let stamp = Stamp {
            root: root.window_id(),
            generation: self.launcher_results.generation,
            visibility_revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            query: match &command {
                RunCommand::TempfileClear { origin: super::tempfile_clear::Origin::Radial { launcher_query, .. }, .. } => launcher_query.clone(),
                _ => query.clone(),
            },
            focus: window.focused(cx),
        };
        let request = Request {
            action,
            history_label,
            command,
            query,
            source,
            settings: self.external_launch_preferences.clone(),
        };
        let Some(ticket) = self
            .external_launch
            .begin(&self.restart_admission, stamp, &request)
        else {
            return;
        };
        let search_focus_lease = match &request.command {
            RunCommand::GestureSaved { guard, .. } => Some(&guard.lease),
            RunCommand::TempfileMutation { guard, context: Some(_), .. } => Some(&guard.lease),
            RunCommand::ClipboardExecute { lease, gesture: Some(_), .. } => Some(lease),
            RunCommand::ClipboardUndo(_, lease, Some(_)) => Some(lease),
            RunCommand::WindowSwitch(_, invocation) | RunCommand::WindowClose(_, invocation) => invocation.focus_lease(),
            _ => None,
        };
        if let Some(lease) = search_focus_lease {
            let switch = self.external_launch.pending.as_ref()
                .filter(|pending| pending.ticket == ticket)
                .and_then(|pending| pending.sheet_switch.clone());
            let focus = self.query.focus_handle(cx);
            let blur = lease.clone();
            let inactive = lease.clone();
            let blur_switch = switch.clone();
            let query_focus = focus.clone();
            let blur_subscription = cx.on_blur(&focus, window, move |_, window, _| {
                // GPUI also emits blur on OS deactivation with the same focus handle.
                if blur_switch.as_ref().is_some_and(|handoff| handoff.accepts_blur(
                    window.is_window_active(), query_focus.is_focused(window), current_foreground_identity(),
                )) {
                    return;
                }
                blur.store(false, Ordering::Release);
            });
            let activation_subscription = cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active()
                    && !switch.as_ref().is_some_and(|handoff| handoff.accepts_deactivation(current_foreground_identity()))
                {
                    inactive.store(false, Ordering::Release);
                }
            });
            let query_lease = lease.clone();
            let query_subscription = cx.subscribe_in(&self.query, window, move |_: &mut RootWindow, _, event: &InputEvent, _, _| {
                if matches!(event, InputEvent::Change) { query_lease.store(false, Ordering::Release); }
            });
            if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                pending.focus_guard = Some(gpui_kit::Subscription::join(blur_subscription, activation_subscription));
                pending.query_guard = Some(query_subscription);
            }
        }
        self.bind_dashboard_snippet_query(ticket, &request, window, cx);
        if let RunCommand::ProcessKill { guard, .. } | RunCommand::SystemSearch { guard, .. } | RunCommand::DashboardSystem { guard, .. } | RunCommand::DashboardLayout { guard, .. } = &request.command {
            if let Some(focus) = window.focused(cx) {
                let gate = guard.effect_gate.clone();
                let lease = guard.lease.clone();
                let blur = cx.on_blur(&focus, window, move |_, _, _| {
                    gate.revoke_pending(); lease.store(false, Ordering::Release);
                });
                let gate = guard.effect_gate.clone();
                let lease = guard.lease.clone();
                let activation = cx.observe_window_activation(window, move |_, window, _| {
                    if !window.is_window_active() { gate.revoke_pending(); lease.store(false, Ordering::Release); }
                });
                if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                    pending.focus_guard = Some(gpui_kit::Subscription::join(blur, activation));
                }
            } else {
                guard.effect_gate.revoke_pending(); guard.lease.store(false, Ordering::Release);
            }
        }
        if let RunCommand::VirtualDesktop { guard, .. } = &request.command {
            if let Some(focus) = window.focused(cx) {
                let gate = guard.effect_gate.clone();
                let lease = guard.lease.clone();
                let blur = cx.on_blur(&focus, window, move |_, _, _| {
                    if !gate.is_entered() { gate.revoke_pending(); lease.store(false, Ordering::Release); }
                });
                let gate = guard.effect_gate.clone();
                let lease = guard.lease.clone();
                let activation = cx.observe_window_activation(window, move |_, window, _| {
                    if !window.is_window_active() && !gate.is_entered() {
                        gate.revoke_pending();
                        lease.store(false, Ordering::Release);
                    }
                });
                if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                    pending.focus_guard = Some(gpui_kit::Subscription::join(blur, activation));
                }
            } else {
                guard.effect_gate.revoke_pending();
                guard.lease.store(false, Ordering::Release);
            }
        }
        if let RunCommand::DashboardWindowSwitch { delivery, .. } = &request.command {
            if let Some(focus) = window.focused(cx) {
                let witness = delivery.clone();
                let blur = cx.on_blur(&focus, window, move |_, _, _| {
                    if !witness.handoff_current() {
                        witness.guard.effect_gate.revoke_pending();
                        witness.guard.lease.store(false, Ordering::Release);
                    }
                });
                let witness = delivery.clone();
                let activation = cx.observe_window_activation(window, move |_, window, _| {
                    if !window.is_window_active() && !witness.handoff_current() {
                        witness.guard.effect_gate.revoke_pending();
                        witness.guard.lease.store(false, Ordering::Release);
                    }
                });
                if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                    pending.focus_guard = Some(gpui_kit::Subscription::join(blur, activation));
                }
            } else {
                delivery.guard.effect_gate.revoke_pending();
                delivery.guard.lease.store(false, Ordering::Release);
            }
        }
        if let RunCommand::GestureWindowSwitch { delivery, .. } = &request.command {
            if let Some(focus) = window.focused(cx) {
                let witness = delivery.clone();
                let blur = cx.on_blur(&focus, window, move |_, _, _| {
                    if !witness.handoff_current() {
                        witness.guard.effect_gate.revoke_pending();
                        witness.guard.lease.store(false, Ordering::Release);
                    }
                });
                let witness = delivery.clone();
                let activation = cx.observe_window_activation(window, move |_, window, _| {
                    if !window.is_window_active() && !witness.handoff_current() {
                        witness.guard.effect_gate.revoke_pending();
                        witness.guard.lease.store(false, Ordering::Release);
                    }
                });
                if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                    pending.focus_guard = Some(gpui_kit::Subscription::join(blur, activation));
                }
            } else {
                delivery.guard.effect_gate.revoke_pending();
                delivery.guard.lease.store(false, Ordering::Release);
            }
        }
        if let RunCommand::ProcessSwitch { delivery, guard } = &request.command {
            if let Some(focus) = window.focused(cx) {
                let blur_delivery = delivery.clone();
                let blur_gate = guard.effect_gate.clone();
                let blur_lease = guard.lease.clone();
                let blur = cx.on_blur(&focus, window, move |_, _, _| {
                    if !process_focus_handoff(blur_gate.is_entered(), current_foreground_identity(), blur_delivery.target()) {
                        blur_gate.revoke_pending();
                        blur_lease.store(false, Ordering::Release);
                    }
                });
                let delivery = delivery.clone();
                let gate = guard.effect_gate.clone();
                let lease = guard.lease.clone();
                let activation = cx.observe_window_activation(window, move |_, window, _| {
                    if !window.is_window_active()
                        && !process_focus_handoff(gate.is_entered(), current_foreground_identity(), delivery.target())
                    {
                        gate.revoke_pending();
                        lease.store(false, Ordering::Release);
                    }
                });
                if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                    pending.focus_guard = Some(gpui_kit::Subscription::join(blur, activation));
                }
            } else {
                guard.effect_gate.revoke_pending();
                guard.lease.store(false, Ordering::Release);
            }
        }
        if let RunCommand::GeneratedPasswordCopy { guard, .. } | RunCommand::SheetTimerWatch { guard, .. } | RunCommand::TimerSearchMutation { guard, .. }
        | RunCommand::VirtualDesktop { guard, .. } | RunCommand::SystemSearch { guard, .. } | RunCommand::DashboardSystem { guard, .. } | RunCommand::DashboardLayout { guard, .. } | RunCommand::ProcessKill { guard, .. } | RunCommand::ProcessSwitch { guard, .. } | RunCommand::DashboardWindowSwitch { delivery: DashboardWindowDelivery { guard, .. }, .. } | RunCommand::GestureWindowSwitch { delivery: GestureWindowDelivery { guard, .. }, .. } | RunCommand::DashboardWindowClose { guard, .. }
        | RunCommand::BrowserSwitch { guard, .. } | RunCommand::RecycleClean { guard, .. }
        | RunCommand::CheckedProviderCopy { guard, .. } | RunCommand::KeysSearch { guard, .. } | RunCommand::MediaSearch { guard, .. } | RunCommand::DashboardMedia { guard, .. } | RunCommand::TaskManagerSearch { guard, .. } | RunCommand::StopwatchSearch { guard, .. } = &request.command
        {
            let lease = guard.lease.clone();
            let subscription = cx.subscribe_in(&self.query, window, move |_: &mut RootWindow, _, event: &InputEvent, _, _| {
                if matches!(event, InputEvent::Change) { lease.store(false, Ordering::Release); }
            });
            if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                pending.query_guard = Some(subscription);
            }
        }
        if let RunCommand::SnippetRun { lease, .. } | RunCommand::SnippetUpsert { lease, .. } = &request.command {
            if let Some(focus) = window.focused(cx) {
                let lease = lease.clone();
                let guard = cx.on_blur(&focus, window, move |_, _, _| {
                    lease.store(false, Ordering::Release);
                });
                if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                    pending.focus_guard = Some(guard);
                }
            } else {
                lease.store(false, Ordering::Release);
            }
        }
        if let RunCommand::SnippetRun { lease, gesture: Some(_), .. } = &request.command {
            let lease = lease.clone();
            let subscription = cx.subscribe_in(&self.query, window, move |_: &mut RootWindow, _, event: &InputEvent, _, _| {
                if matches!(event, InputEvent::Change) { lease.store(false, Ordering::Release); }
            });
            if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                pending.query_guard = Some(subscription);
            }
        }
        if let RunCommand::TimerCreate { guard, gesture: Some(_), .. } = &request.command {
            let lease = guard.lease.clone();
            let subscription = cx.subscribe_in(&self.query, window, move |_: &mut RootWindow, _, event: &InputEvent, _, _| {
                if matches!(event, InputEvent::Change) { lease.store(false, Ordering::Release); }
            });
            if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                pending.query_guard = Some(subscription);
            }
        }
        if let RunCommand::SnippetUpsert { lease, .. } = &request.command {
            let lease = lease.clone();
            let guard = cx.subscribe_in(&self.query, window, move |_: &mut RootWindow, _, event: &InputEvent, _, _| {
                if matches!(event, InputEvent::Change) { lease.store(false, Ordering::Release); }
            });
            if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                pending.query_guard = Some(guard);
            }
        }
        if let RunCommand::GeneratedPasswordCopy { guard, .. } | RunCommand::TimerCreate { guard, .. } | RunCommand::DashboardTimer { guard, .. } | RunCommand::SheetTimerWatch { guard, .. } | RunCommand::TimerSearchMutation { guard, .. } | RunCommand::CheckedProviderCopy { guard, .. } | RunCommand::KeysSearch { guard, .. } | RunCommand::MediaSearch { guard, .. } | RunCommand::DashboardMedia { guard, .. } | RunCommand::DashboardSystem { guard, .. } | RunCommand::DashboardLayout { guard, .. } | RunCommand::TaskManagerSearch { guard, .. } | RunCommand::StopwatchSearch { guard, .. } | RunCommand::DashboardClipboardCopy { guard, .. } | RunCommand::HistoryReplay { guard, .. } | RunCommand::FavoriteAssociation { guard, .. } | RunCommand::DashboardDocument { guard, .. } | RunCommand::HistoryClear { guard, .. } | RunCommand::Omni { guard, .. } | RunCommand::TempfileCreate { guard, .. } | RunCommand::TempfileOpen { guard, .. } | RunCommand::TempfileMutation { guard, .. } | RunCommand::TempfileClear { guard, .. } | RunCommand::BrowserSwitch { guard, .. } | RunCommand::RecycleClean { guard, .. } | RunCommand::TodoAdd { guard, .. } | RunCommand::TodoMutation { guard, .. } | RunCommand::Todo { guard, .. } | RunCommand::CalendarJump { guard, .. } = &request.command {
            if let Some(focus) = window.focused(cx) {
                let lease = guard.lease.clone();
                let effect_gate = guard.effect_gate.clone();
                let timer_link = matches!(&request.command, RunCommand::TimerSearchMutation { entry, gesture: None, .. } if entry.is_show());
                let strict_focus = !timer_link && matches!(&request.command, RunCommand::TodoAdd { .. } | RunCommand::TodoMutation { .. } | RunCommand::CalendarJump { .. } | RunCommand::TimerCreate { .. } | RunCommand::DashboardTimer { .. } | RunCommand::SheetTimerWatch { .. } | RunCommand::TimerSearchMutation { .. } | RunCommand::GeneratedPasswordCopy { .. } | RunCommand::CheckedProviderCopy { .. } | RunCommand::MediaSearch { .. } | RunCommand::DashboardMedia { .. } | RunCommand::DashboardSystem { .. } | RunCommand::DashboardLayout { .. } | RunCommand::StopwatchSearch { .. } | RunCommand::DashboardClipboardCopy { .. } | RunCommand::HistoryClear { .. } | RunCommand::TempfileClear { .. } | RunCommand::RecycleClean { .. });
                let shell_focus = matches!(&request.command, RunCommand::BrowserSwitch { .. } | RunCommand::FavoriteAssociation { .. } | RunCommand::DashboardDocument { .. } | RunCommand::TempfileCreate { .. } | RunCommand::TempfileOpen { .. })
                    || timer_link
                    || matches!(&request.command, RunCommand::HistoryReplay { receipt, .. } if receipt.kind != super::history_search::SavedKind::Executable);
                let native = guard.native;
                let task_manager = matches!(&request.command, RunCommand::TaskManagerSearch { .. });
                let subscription = cx.on_blur(&focus, window, move |_, _, _| {
                    if effect_gate.revoke_pending() || strict_focus
                        || (task_manager && !task_manager_foreground_departure(current_foreground_identity(), native.identity))
                        || (shell_focus && current_foreground_identity() == Some(native.identity)) {
                        lease.store(false, Ordering::Release);
                    }
                });
                if let Some(pending) = self.external_launch.pending.as_mut().filter(|pending| pending.ticket == ticket) {
                    pending.focus_guard = Some(subscription);
                }
            } else { guard.effect_gate.revoke_pending(); guard.lease.store(false, Ordering::Release); }
        }
        if matches!(&request.command, RunCommand::GeneratedPasswordCopy { .. } | RunCommand::ClipboardUndo(..) | RunCommand::ClipboardExecute { .. } | RunCommand::SnippetRun { .. } | RunCommand::DashboardClipboardCopy { .. })
            || matches!(&request.command, RunCommand::SheetTimerWatch { choice, .. } if sheet_stopwatch_copy(choice))
        {
            if let Some(view) = &self.clipboard_modify_view { view.update(cx, |view, cx| { view.retire_read_for_effect(); cx.notify(); }); }
        } else {
            self.query_history.reset();
        }
        if matches!(&request.command, RunCommand::VirtualDesktop { .. } | RunCommand::SystemSearch { .. } | RunCommand::ProcessKill { .. } | RunCommand::ProcessSwitch { .. } | RunCommand::DashboardWindowSwitch { .. } | RunCommand::GestureWindowSwitch { .. } | RunCommand::DashboardWindowClose { .. } | RunCommand::HistoryReplay { .. } | RunCommand::FavoriteAssociation { .. } | RunCommand::DashboardDocument { .. } | RunCommand::TimerCreate { .. } | RunCommand::DashboardTimer { .. } | RunCommand::SheetTimerWatch { .. } | RunCommand::TimerSearchMutation { .. } | RunCommand::GeneratedPasswordCopy { .. } | RunCommand::CheckedProviderCopy { .. } | RunCommand::KeysSearch { .. } | RunCommand::MediaSearch { .. } | RunCommand::DashboardMedia { .. } | RunCommand::DashboardSystem { .. } | RunCommand::DashboardLayout { .. } | RunCommand::TaskManagerSearch { .. } | RunCommand::StopwatchSearch { .. } | RunCommand::DashboardClipboardCopy { .. } | RunCommand::HistoryClear { .. } | RunCommand::TempfileCreate { .. } | RunCommand::TempfileOpen { .. } | RunCommand::TempfileClear { .. } | RunCommand::BrowserSwitch { .. } | RunCommand::RecycleClean { .. } | RunCommand::TempfileMutation { dashboard: Some(_), .. } | RunCommand::SnippetUpsert { .. }) {
            let root = cx.entity().downgrade();
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    let current = root.external_launch.pending.as_ref()
                        .filter(|pending| pending.ticket == ticket)
                        .is_some_and(|pending| {
                            let revision = root.root_visibility.request_revision.load(Ordering::Acquire);
                            let guard_current = match &request.command {
                                RunCommand::GeneratedPasswordCopy { length, guard, generation, generation_signal, input_epoch, input_epoch_signal, settings_epoch, settings_signal } =>
                                    guard.current() && root.native_window == Some(guard.native)
                                        && generation_signal.load(Ordering::Acquire) == *generation
                                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                                        && settings_signal.load(Ordering::Acquire) == *settings_epoch
                                        && !root.dashboard_body_owned(cx) && !window.has_active_dialog(cx)
                                        && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
                                        && root.generated_password_copy_current(&request.query, &request.action, *length, *generation, cx)
                                        && generated_password_matches(&request.action, request.source, *length),
                                RunCommand::DashboardLayout { origin, guard, .. } => guard.current()
                                    && root.native_window == Some(guard.native)
                                    && origin.current_ui(root, window, cx)
                                    && origin.receipt().is_some_and(|receipt| receipt.is_dashboard_action(&request.action)),
                                RunCommand::DashboardSystem { origin, guard } => guard.current()
                                    && root.native_window == Some(guard.native)
                                    && origin.current_ui(root, window, cx) && request.action == origin.action()
                                    && !root.root_menu_or_dialog_open(&window.context_stack()),
                                RunCommand::SystemSearch { command, guard, generation, generation_signal, activation_epoch, activation_signal } =>
                                    guard.current() && !super::system_search::visibility_pending(&guard.visibility) && root.native_window == Some(guard.native)
                                    && generation_signal.load(Ordering::Acquire) == *generation && activation_signal.load(Ordering::Acquire) == *activation_epoch
                                    && root.system_membership_enabled() && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && !root.root_menu_or_dialog_open(&window.context_stack())
                                    && root.system_direct_current(&request.query, &request.action).as_ref() == Some(command),
                                RunCommand::ProcessKill { authority, guard, generation, generation_signal, activation_epoch, activation_signal, dashboard } =>
                                    guard.current() && authority.live() && root.native_window == Some(guard.native)
                                    && generation_signal.load(Ordering::Acquire) == *generation
                                    && activation_signal.load(Ordering::Acquire) == *activation_epoch
                                    && root.plugin_membership_pending.is_none()
                                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && !root.root_menu_or_dialog_open(&window.context_stack())
                                    && dashboard.as_ref().map_or_else(|| root.search_catalog.providers.processes.kill_identity(&request.query, &request.action,
                                        root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()).is_some(),
                                        |origin| origin.current_ui(root, window, cx)),
                                RunCommand::VirtualDesktop { authority, guard, .. } => guard.current()
                                    && root.native_window == Some(guard.native) && authority.live()
                                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && !root.root_menu_or_dialog_open(&window.context_stack())
                                    && authority.active_origin_is_current(&guard.visibility, guard.revision)
                                    && root.plugin_membership_pending.is_none()
                                    && root.search_catalog.providers.virtual_desktop.current(&request.query, &request.action,
                                        root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
                                    && authority.gesture_receipt().is_none_or(|gesture| {
                                        request.source == ActivationSource::Gesture && gesture.matches(&request.query, &request.action)
                                            && root.launcher_results.resolve_result(root.launcher_results.generation, 0, &request.query)
                                                .is_some_and(|row| row.action == request.action && root.gesture_virtual_desktop_current(
                                                    &request.query, &row, root.launcher_results.generation, cx)
                                                    .is_some_and(|(current, _)| authority.same_gesture_switch(&current)))
                                    }),
                                RunCommand::DashboardWindowSwitch { delivery, .. } => delivery.current()
                                    && delivery.origin.current_ui(root, window, cx) && !window.has_active_dialog(cx)
                                    && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack()),
                                RunCommand::GestureWindowSwitch { delivery, .. } => delivery.current()
                                    && root.native_window == Some(delivery.guard.native)
                                    && delivery.receipt.matches(&request.query, &request.action)
                                    && root.window_search_membership_enabled() && !root.plugin_membership_uncertain
                                    && !root.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
                                    && root.launcher_results.resolve_result(root.launcher_results.generation, 0, &request.query)
                                        .is_some_and(|row| row.action == request.action && root.window_search.gesture_switch_current(
                                            &delivery.authority, root.launcher_results.generation, &row))
                                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && !root.root_menu_or_dialog_open(&window.context_stack()),
                                RunCommand::DashboardWindowClose { origin, guard, .. } => guard.current()
                                    && root.native_window == Some(guard.native) && origin.is_close()
                                    && origin.current_ui(root, window, cx) && !window.has_active_dialog(cx)
                                    && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack()),
                                RunCommand::ProcessSwitch { delivery, guard } => guard.current()
                                    && root.native_window == Some(guard.native) && delivery.live(guard)
                                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && delivery.dashboard.as_ref().map_or_else(|| root.search_catalog.providers.processes.current(
                                        &request.query, &request.action, root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()),
                                        |origin| origin.current_ui(root, window, cx)),
                                RunCommand::BrowserSwitch { delivery, guard } => guard.current()
                                    && root.native_window == Some(guard.native)
                                    && delivery.current(root, &request, window, cx),
                                RunCommand::RecycleClean { delivery, guard } => guard.current()
                                    && root.native_window == Some(guard.native)
                                    && delivery.current(root, &request, window, cx),
                                RunCommand::HistoryClear { guard, .. } => guard.current()
                                    && super::history_clear::current_provider(&request.query, &request.action, root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()),
                                RunCommand::HistoryReplay { receipt, epoch, guard, dashboard } => guard.current()
                                    && epoch.load(Ordering::Acquire) == receipt.canonical_revision
                                    && dashboard.as_ref().is_none_or(|origin| origin.current(root, window, cx)),
                                RunCommand::FavoriteAssociation { guard, origin, .. } => guard.current()
                                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && !root.dashboard_body_owned(cx)
                                    && !root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "favorites")
                                    && root.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("favorites"))
                                    && multi_launcher::settings::provider_search_capability_enabled(root.enabled_capabilities.as_ref(), "favorites")
                                    && origin.matches(&root.launcher_results, &request.query, &request.action),
                                RunCommand::DashboardDocument { guard, origin, .. } => guard.current()
                                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && origin.current(root, window, cx),
                                RunCommand::TempfileOpen { guard, gesture: Some(gesture), dashboard: None }
                                | RunCommand::TempfileCreate { guard, gesture: Some(gesture), .. } => {
                                    let command = match &request.command {
                                        RunCommand::TempfileCreate { command, .. } => command.clone(),
                                        _ => multi_launcher::commands::StorageCommand::TempfileOpen,
                                    };
                                    request.source == ActivationSource::Gesture && gesture.current(guard)
                                        && gesture.matches(&request.query, &request.action) && gesture.ui_current(root, &command, cx)
                                        && super::stopwatch_search::gesture_ui_ready(window.is_window_active(), root.query.focus_handle(cx).is_focused(window),
                                            window.has_active_dialog(cx), window.has_active_prompt(), root.root_menu_or_dialog_open(&window.context_stack()))
                                        && !root.dashboard_body_owned(cx)
                                }
                                RunCommand::TempfileOpen { guard, dashboard, .. } => guard.current()
                                    && if let Some((_, origin)) = dashboard {
                                        root.dashboard_tempfile_origin_current(origin, window, cx)
                                    } else {
                                        super::tempfile_search::current_open(&request.query, &request.action, root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
                                    },
                                RunCommand::TempfileCreate { guard, .. } => guard.current()
                                    && super::tempfile_search::current_create(&request.query, &request.action, root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()),
                                RunCommand::TempfileMutation { guard, dashboard: Some(origin), .. } => {
                                    guard.current() && origin.current()
                                        && root.dashboard_tempfile_origin_current(&origin.card, window, cx)
                                }
                                RunCommand::TempfileClear { guard, serial, origin, .. } => {
                                    guard.current()
                                        && root.tempfile_clear.current(*serial, &guard.lease)
                                        && root.tempfile_clear.claimed(*serial, &guard.lease)
                                        && origin.current(root, &request.query, &request.action, window, cx)
                                }
                                RunCommand::DashboardClipboardCopy { origin, guard } => guard.current()
                                    && !window.has_active_dialog(cx) && origin.current()
                                    && root.dashboard_clipboard_history_origin_current(origin, window, cx),
                                RunCommand::CheckedProviderCopy { provider, dashboard_query, text, authority, guard, generation, generation_signal, input_epoch, input_epoch_signal, gesture, .. } => {
                                    guard.current() && root.native_window == Some(guard.native)
                                        && generation_signal.load(Ordering::Acquire) == *generation
                                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                        && provider_copy_surface_current(provider, root.dashboard_body_owned(cx), ||
                                            root.checked_provider_copy_current(provider, &request.query, &request.action, *generation, cx))
                                        && dashboard_copy_origin_current(provider, dashboard_query.as_ref(), root, window, cx, &request.action, text)
                                        && root.provider_gesture_copy_current(provider, text, gesture.as_ref(), &request, *generation, cx)
                                        && authority()
                                }
                                RunCommand::DashboardMedia { origin, guard } => guard.current()
                                    && origin.current_ui(root, window, cx) && request.action == origin.action(),
                                RunCommand::MediaSearch { guard, generation, generation_signal, input_epoch, input_epoch_signal, gesture } => {
                                    guard.current() && root.native_window == Some(guard.native)
                                        && generation_signal.load(Ordering::Acquire) == *generation
                                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                        && !root.dashboard_body_owned(cx)
                                        && root.media_search_result_current(&request.query, &request.action, *generation, cx)
                                        && gesture.as_ref().is_none_or(|g| request.source == ActivationSource::Gesture
                                            && g.current(guard) && g.matches(&request.query, &request.action) && g.ui_action_current(root, &request.action, cx)
                                            && super::stopwatch_search::gesture_ui_ready(window.is_window_active(), root.query.focus_handle(cx).is_focused(window),
                                                window.has_active_dialog(cx), window.has_active_prompt(), root.root_menu_or_dialog_open(&window.context_stack())))
                                }
                                RunCommand::TaskManagerSearch { guard, generation, generation_signal, input_epoch, input_epoch_signal, gesture } => {
                                    guard.current() && root.native_window == Some(guard.native)
                                        && generation_signal.load(Ordering::Acquire) == *generation
                                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                        && !root.dashboard_body_owned(cx)
                                        && root.task_manager_search_result_current(&request.query, &request.action, *generation, cx)
                                        && gesture.as_ref().is_none_or(|g| request.source == ActivationSource::Gesture
                                            && g.current(guard) && g.matches(&request.query, &request.action) && g.ui_current(root, cx)
                                            && super::stopwatch_search::gesture_ui_ready(window.is_window_active(), root.query.focus_handle(cx).is_focused(window),
                                                window.has_active_dialog(cx), window.has_active_prompt(), root.root_menu_or_dialog_open(&window.context_stack())))
                                }
                                RunCommand::SheetTimerWatch { target, choice, generation, index, input_epoch, input_epoch_signal, guard, .. } => {
                                    guard.current() && root.native_window == Some(guard.native)
                                        && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                        && !root.root_menu_or_dialog_open(&window.context_stack())
                                        && root.query.focus_handle(cx).is_focused(window)
                                        && target.current_published(root, &request.query, *generation, *index, cx)
                                        && target.operation(choice).and_then(|operation| target.action(&operation)).as_ref() == Some(&request.action)
                                        && matches!(request.source, ActivationSource::Click | ActivationSource::Enter)
                                }
                                RunCommand::TimerSearchMutation { session, entry, generation, index, input_epoch, input_epoch_signal, guard, gesture, .. } => {
                                    guard.current() && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                                        && root.timer_session.as_ref().is_some_and(|live| Arc::ptr_eq(live, session))
                                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                        && root.timer_search_selection_current(entry, &request.query, *generation, *index, cx)
                                        && gesture.as_ref().is_none_or(|g| request.source == ActivationSource::Gesture
                                            && g.current(guard) && g.matches(&request.query, &request.action) && g.ui_current(root, entry, cx)
                                            && super::stopwatch_search::gesture_ui_ready(window.is_window_active(), root.query.focus_handle(cx).is_focused(window),
                                                window.has_active_dialog(cx), window.has_active_prompt(), root.root_menu_or_dialog_open(&window.context_stack())))
                                }
                                RunCommand::StopwatchSearch { entry, generation, index, input_epoch, input_epoch_signal, guard, gesture, .. } => {
                                    guard.current() && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                                        && !window.has_active_dialog(cx)
                                        && root.stopwatch_search_selection_current(entry, &request.query, *generation, *index, cx)
                                        && gesture.as_ref().is_none_or(|g| request.source == ActivationSource::Gesture
                                            && g.current(guard) && g.matches(&request.query, &request.action)
                                            && g.ui_current(root, entry, cx)
                                            && super::stopwatch_search::gesture_ui_ready(window.is_window_active(), root.query.focus_handle(cx).is_focused(window),
                                                window.has_active_dialog(cx), window.has_active_prompt(), root.root_menu_or_dialog_open(&window.context_stack())))
                                }
                                RunCommand::DashboardTimer { session, origin, guard, .. } => guard.current()
                                    && root.timer_session.as_ref().is_some_and(|live| Arc::ptr_eq(live, session))
                                    && !window.has_active_dialog(cx)
                                    && root.dashboard_timer_origin_current(origin, window, cx),
                                RunCommand::TimerCreate { session, command, guard, gesture, .. } => guard.current()
                                    && super::timer_view::current_provider(&request.query, &request.action,
                                        root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
                                    && gesture.as_ref().is_none_or(|gesture| request.source == ActivationSource::Gesture
                                        && gesture.current(guard) && gesture.matches(&request.query, &request.action)
                                        && gesture.ui_current(root, command, cx)
                                        && root.timer_session.as_ref().is_some_and(|live| Arc::ptr_eq(live, session))
                                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                        && !root.root_menu_or_dialog_open(&window.context_stack())),
                                RunCommand::SnippetUpsert { owner, snapshot, epoch, authority_epoch, current, .. } => {
                                    let exact_result = root.snippets_search.published.as_ref().is_some_and(|(published_query, effective, generation, published_snapshot)| {
                                        published_query == &request.query
                                            && *generation == root.launcher_results.generation
                                            && published_snapshot.generation == snapshot.generation
                                            && Arc::ptr_eq(&published_snapshot.entries, &snapshot.entries)
                                            && super::snippets::typed_add_result_is_current(
                                                &request.query, published_query, effective, *generation,
                                                root.launcher_results.generation, &request.action, &snapshot.entries,
                                                root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref(),
                                            ).is_some()
                                    });
                                    root.plugin_membership_pending.is_none()
                                        && authority_epoch.load(Ordering::Acquire) == *epoch
                                        && exact_result
                                        && super::snippets::search_snapshot_current(owner, snapshot)
                                        && super::snippets::named_row_is_current(
                                            &request.query, &request.action, snapshot, Some(owner.as_ref()),
                                            root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref(),
                                        )
                                        && current()
                                }
                                _ => false,
                            };
                            guard_current
                                && pending.stamp.presentation_is_current(
                                    window.window_handle().window_id(),
                                    root.launcher_results.generation,
                                    revision,
                                    root.query.read(cx).value().as_str(),
                                    root.root_visibility.visible.load(Ordering::Acquire),
                                )
                                && root.external_owner_is_current(pending.stamp.focus.as_ref(), window, cx)
                        });
                    if current {
                        root.spawn_run_worker(ticket, request, window.window_handle(), cx);
                    } else if root.external_launch.pending.as_ref()
                        .is_some_and(|pending| pending.ticket == ticket)
                    {
                        if let RunCommand::TempfileClear { serial, guard, .. } = &request.command {
                            root.tempfile_clear.cancel(*serial, &guard.lease);
                        }
                        root.external_launch.pending.take();
                        cx.notify();
                    }
                });
            });
            return;
        }
        self.spawn_run_worker(ticket, request, window.window_handle(), cx);
    }

    fn spawn_run_worker(
        &mut self,
        ticket: u64,
        request: Request,
        window_handle: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        if matches!(&request.command, RunCommand::VirtualDesktop { authority, .. } if authority.is_workspace_binding()) {
            self.spawn_workspace_binding_worker(ticket, request, window_handle, cx);
            return;
        }
        let checked_delivery = matches!(&request.command, RunCommand::GeneratedPasswordCopy { .. } | RunCommand::HistoryReplay { .. } | RunCommand::FavoriteAssociation { .. } | RunCommand::DashboardDocument { .. } | RunCommand::TimerCreate { .. } | RunCommand::DashboardTimer { .. } | RunCommand::SheetTimerWatch { .. } | RunCommand::TimerSearchMutation { .. } | RunCommand::CheckedProviderCopy { .. } | RunCommand::KeysSearch { .. } | RunCommand::MediaSearch { .. } | RunCommand::DashboardMedia { .. } | RunCommand::DashboardSystem { .. } | RunCommand::DashboardLayout { .. } | RunCommand::TaskManagerSearch { .. } | RunCommand::StopwatchSearch { .. } | RunCommand::DashboardClipboardCopy { .. } | RunCommand::HistoryClear { .. } | RunCommand::TempfileCreate { .. } | RunCommand::TempfileOpen { .. } | RunCommand::TempfileClear { .. } | RunCommand::BrowserSwitch { .. } | RunCommand::RecycleClean { .. } | RunCommand::GestureExternal { .. } | RunCommand::VirtualDesktop { .. } | RunCommand::SystemSearch { .. } | RunCommand::ProcessKill { .. } | RunCommand::ProcessSwitch { .. } | RunCommand::DashboardWindowSwitch { .. } | RunCommand::GestureWindowSwitch { .. } | RunCommand::DashboardWindowClose { .. } | RunCommand::GestureSaved { .. } | RunCommand::SnippetUpsert { .. });
        let tempfile_clear_owner = match &request.command {
            RunCommand::TempfileClear { serial, guard, .. } => Some((*serial, guard.lease.clone())),
            _ => None,
        };
        let password_copy = self.external_launch.password_copy.clone();
        let task = cx.background_executor().spawn(async move {
            let result = run(&request, &password_copy);
            if let RunCommand::TimerCreate { lane, .. } = &request.command { lane.release(); }
            (request, result)
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (request, result) = task.await;
            let delivered = window_handle.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    let Some(receipt) = root.external_launch.finish(ticket, request, result) else {
                        return;
                    };
                    root.apply_external_receipt(ticket, receipt, window, cx);
                    root.refresh_virtual_desktop_workspace_query(cx);
                    if root.external_launch.take_deferred_notes_wake() {
                        root.search_catalog.providers.notes_wake.notify();
                        root.todo_wake.notify();
                        root.calendar_wake.notify();
                    }
                    if root.window_search.take_deferred_update() {
                        root.root_visibility.notify_window_search();
                    }
                });
            });
            if checked_delivery && delivered.is_err() {
                let _ = root.update(cx, |root, cx| {
                    if root.external_launch.pending.as_ref()
                        .is_some_and(|pending| pending.ticket == ticket)
                    {
                        if let Some((serial, lease)) = &tempfile_clear_owner {
                            root.tempfile_clear.cancel(*serial, lease);
                        }
                        root.external_launch.pending.take();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn spawn_workspace_binding_worker(&mut self, ticket: u64, request: Request, host: AnyWindowHandle, cx: &mut Context<Self>) {
        let RunCommand::VirtualDesktop { authority, guard, .. } = &request.command else { return; };
        let authority = authority.clone();
        let guard = guard.clone();
        let task = cx.background_executor().spawn(async move { authority.verify_workspace_binding(&|| guard.current()) });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let verified = task.await;
            let effect = host.update(cx, |_, window, app| root.update(app, |root, cx| {
                let RunCommand::VirtualDesktop { authority, guard, .. } = &request.command else { return Err("Invalid workspace binding".to_owned()); };
                let current = root.external_launch.pending.as_ref().is_some_and(|pending| pending.ticket == ticket
                    && pending.stamp.presentation_is_current(host.window_id(), root.launcher_results.generation,
                        root.root_visibility.request_revision.load(Ordering::Acquire), root.query.read(cx).value().as_str(),
                        root.root_visibility.visible.load(Ordering::Acquire))
                    && root.external_owner_is_current(pending.stamp.focus.as_ref(), window, cx));
                if !current || !guard.current() || !window.is_window_active() || window.has_active_dialog(cx)
                    || window.has_active_prompt() || root.root_menu_or_dialog_open(&window.context_stack())
                    || !root.virtual_desktop_query_eligible(&request.query) || !authority.live() {
                    return Err("Workspace binding was superseded".into());
                }
                verified?;
                if !guard.effect_current() { return Err("Workspace binding was superseded".into()); }
                authority.apply_workspace_binding(root, cx)
            }));
            let effect = match effect { Ok(Ok(effect)) => effect, _ => Err("Workspace binding was superseded".into()) };
            let task = cx.background_executor().spawn(async move {
                let outcome = CommandBus.complete_checked_virtual_desktop_action(&request.action, request.source,
                    multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: request.settings.clear_query_after_run,
                        hide_after_run: request.settings.hide_after_run, refocus: false }, effect.map_err(anyhow::Error::msg));
                let result = bookkeep(outcome, &request,
                    |entry, limit| multi_launcher::history::append_history(entry, limit).map_err(|e| e.to_string()),
                    |key| multi_launcher::usage::record_usage(multi_launcher::usage::USAGE_FILE, key).map_err(|e| e.to_string()));
                (request, result)
            });
            let (request, result) = task.await;
            let delivered = host.update(cx, |_, window, app| root.update(app, |root, cx| {
                if let Some(receipt) = root.external_launch.finish(ticket, request, result) {
                    root.apply_external_receipt(ticket, receipt, window, cx);
                    root.refresh_virtual_desktop_workspace_query(cx);
                }
            }));
            if !matches!(delivered, Ok(Ok(()))) {
                let _ = root.update(cx, |root, cx| {
                    if root.external_launch.pending.as_ref().is_some_and(|pending| pending.ticket == ticket) {
                        root.external_launch.pending.take();
                        cx.notify();
                    }
                });
            }
        }).detach();
    }

    fn settle_virtual_desktop_mutation(&mut self, receipt: &Receipt, visible: bool, cx: &mut Context<Self>) {
        let mutation = matches!(&receipt.request.command,
            RunCommand::VirtualDesktop { authority, .. } if authority.is_mutation());
        let query = self.query.read(cx).value().to_string();
        match virtual_desktop_mutation_settlement(
            mutation, receipt.result.outcome.is_ok(), self.virtual_desktop_query_eligible(&query), visible,
        ) {
            MutationSettlement::Unchanged => {}
            MutationSettlement::Retire => self.search_catalog.providers.virtual_desktop.retire_after_mutation(&query),
            MutationSettlement::Refresh => {
                self.search_catalog.providers.virtual_desktop.retire_after_mutation(&query);
                if self.project_virtual_desktop(&query) {
                    self.refresh_launcher_results_with_viewport(query, false, cx);
                }
            }
        }
    }

    fn apply_external_receipt(
        &mut self,
        ticket: u64,
        mut receipt: Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let RunCommand::WindowClose(checked, _) = &receipt.request.command
            && receipt.result.outcome.is_ok()
        {
            self.refresh_window_catalog_after_close(checked.selected.native, cx);
        }
        if matches!(&receipt.request.command, RunCommand::GeneratedPasswordCopy { .. } | RunCommand::ClipboardUndo(..) | RunCommand::ClipboardExecute { .. } | RunCommand::SnippetRun { .. } | RunCommand::DashboardClipboardCopy { .. }) && self.launcher_search_error.as_deref() == Some(super::clipboard_modify_view::LAUNCHER_EFFECT_WAIT) {
            self.launcher_search_error = None;
        }
        if matches!(&receipt.request.command, RunCommand::GeneratedPasswordCopy { .. } | RunCommand::ClipboardUndo(..) | RunCommand::ClipboardExecute { .. } | RunCommand::SnippetRun { .. } | RunCommand::DashboardClipboardCopy { .. }) {
            if let Some(view) = &self.clipboard_modify_view { view.update(cx, |view, cx| view.launcher_effect_settled(cx)); }
        }
        if self.restart_status.as_deref() == Some(CLOSE_STATUS) {
            self.restart_status = None;
        }
        let frequent_usage = match &receipt.request.command {
            RunCommand::DashboardDocument { origin: DashboardAssociation::FrequentSaved(origin), .. } =>
                Some(origin.publish_usage(&mut self.search_catalog.usage)),
            _ => None,
        };
        let frequent_audit_failed = frequent_usage == Some(true)
            && matches!(&receipt.result.usage_result, Some(Err(_)));
        if frequent_usage.is_none() && receipt.result.outcome.is_ok()
            && !matches!(&receipt.request.command, RunCommand::ClipboardUndo(..) | RunCommand::GeneratedPasswordCopy { .. }) {
            let count = self
                .search_catalog
                .usage
                .entry(receipt.request.action.action.clone())
                .or_default();
            *count = match &receipt.result.usage_result {
                Some(Ok(canonical)) => *canonical,
                _ => count.saturating_add(1),
            };
        }
        let Some(root) = self.root_window else {
            cx.notify();
            return;
        };
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let mut visible = self.root_visibility.visible.load(Ordering::Acquire)
            && self.root_visibility.active.load(Ordering::Acquire);
        #[cfg(windows)]
        {
            visible &= self.native_window.is_some_and(|native| {
                self.root_visibility
                    .is_current_visible_revision(revision, native)
            });
        }
        let switch_target = match &receipt.request.command {
            RunCommand::ProcessSwitch { delivery, .. } => delivery.target(),
            RunCommand::BrowserSwitch { delivery, .. } => Some(delivery.target()),
            RunCommand::WindowSwitch(checked, _) => Some(ForegroundIdentity {
                hwnd: checked.selected.native.hwnd,
                process_id: checked.selected.native.pid,
                thread_id: checked.selected.native.tid,
            }),
            RunCommand::DashboardWindowSwitch { delivery, .. } => Some(delivery.target),
            RunCommand::GestureWindowSwitch { delivery, .. } => Some(delivery.target),
            RunCommand::VirtualDesktop { authority, guard, .. } if receipt.result.outcome.is_ok() && authority.gesture_receipt().is_some() =>
                authority.gesture_foreground(guard.native.identity),
            _ => None,
        };
        let close_target = match &receipt.request.command {
            RunCommand::WindowClose(checked, _) => Some(ForegroundIdentity {
                hwnd: checked.selected.native.hwnd,
                process_id: checked.selected.native.pid,
                thread_id: checked.selected.native.tid,
            }),
            _ => None,
        };
        let browser_handoff = matches!(&receipt.request.command,
            RunCommand::BrowserSwitch { delivery, guard }
                if receipt.result.outcome.is_ok() && guard.effect_gate.is_entered() && delivery.live(guard)
                    && current_foreground_identity() == Some(delivery.target()));
        let tempfile_gesture_handoff = matches!(&receipt.request.command,
            RunCommand::TempfileCreate { guard, gesture: Some(gesture), .. }
            | RunCommand::TempfileOpen { guard, gesture: Some(gesture), dashboard: None }
                if receipt.request.source == ActivationSource::Gesture && receipt.result.outcome.is_ok()
                    && guard.effect_gate.is_entered() && guard.receipt_current() && gesture.identity_current()
                    && gesture.matches(&receipt.request.query, &receipt.request.action)
                    && self.native_window == Some(guard.native) && gesture_copy_visibility_current(&guard.visibility)
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&window.context_stack()));
        let timer_shell_handoff = matches!(&receipt.request.command,
            RunCommand::TimerSearchMutation { entry, guard, gesture: None, .. }
                if entry.is_show() && receipt.result.outcome.is_ok() && guard.effect_gate.is_entered()
                    && guard.receipt_current() && self.native_window == Some(guard.native));
        let favorite_shell_handoff = matches!(&receipt.request.command,
            RunCommand::FavoriteAssociation { guard, .. }
                if receipt.result.outcome.is_ok() && guard.effect_gate.is_entered() && guard.receipt_current());
        let keys_handoff = matches!(&receipt.request.command,
            RunCommand::KeysSearch { target, guard, .. }
                if guard.effect_gate.is_entered() && guard.receipt_current() && target.is_foreground());
        let task_manager_gesture = matches!(&receipt.request.command, RunCommand::TaskManagerSearch { gesture: Some(_), .. });
        // The stock launcher starts a shell process without returning a target window.
        // A Gesture may settle its query and history after that launch, but it has
        // no authority to hide or refocus a different foreground application.
        let task_manager_gesture_terminal = matches!(&receipt.request.command,
            RunCommand::TaskManagerSearch { guard, gesture: Some(gesture), .. }
                if receipt.request.source == ActivationSource::Gesture && receipt.result.outcome.is_ok()
                    && guard.effect_gate.is_entered() && guard.receipt_current() && gesture.identity_current()
                    && gesture.matches(&receipt.request.query, &receipt.request.action)
                    && self.native_window == Some(guard.native) && gesture_copy_visibility_current(&guard.visibility));
        let task_manager_handoff = matches!(&receipt.request.command,
            RunCommand::TaskManagerSearch { guard, gesture: None, .. }
                if task_manager_handoff_current(
                    receipt.result.outcome.is_ok(), guard.effect_gate.is_entered(),
                    guard.receipt_current(), window.is_window_active(),
                    current_foreground_identity(), guard.native.identity,
                )) || task_manager_gesture_terminal;
        let dashboard_shell_handoff = matches!(&receipt.request.command,
            RunCommand::DashboardDocument { guard, origin, .. }
                if receipt.result.outcome.is_ok()
                    && guard.effect_gate.is_entered()
                    && guard.visible_lease_current()
                    && frequent_usage != Some(false)
                    && origin.handoff_current(self, window));
        #[cfg(windows)]
        let provider_shell_handoff = matches!(&receipt.request.command,
            RunCommand::Omni { target: OmniTarget::GestureProvider(gesture), guard, .. }
                if receipt.result.outcome.is_ok() && guard.effect_gate.is_entered()
                    && gesture.settlement_current(guard) && self.native_window == Some(guard.native));
        #[cfg(not(windows))]
        let provider_shell_handoff = false;
        let desktop_gesture = matches!(&receipt.request.command,
            RunCommand::VirtualDesktop { authority, .. } if authority.gesture_receipt().is_some());
        let desktop_gesture_terminal = match &receipt.request.command {
            RunCommand::VirtualDesktop { authority, guard, switched } if authority.gesture_receipt().is_some() => {
                gesture_desktop_terminal_current(guard.effect_gate.is_entered(), switched.load(Ordering::Acquire),
                    receipt.result.outcome.is_ok() && receipt.request.source == ActivationSource::Gesture
                        && authority.matches_action(&receipt.request.action)
                        && authority.gesture_receipt().is_some_and(|g| g.matches(&receipt.request.query, &receipt.request.action))
                        && authority.live() && guard.receipt_current() && self.native_window == Some(guard.native)
                        && window.window_handle().window_id() == root.window_id()
                        && gesture_copy_visibility_current(&guard.visibility)
                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                        && !self.root_menu_or_dialog_open(&window.context_stack()),
                    authority.gesture_target().is_some() && authority.destination_current())
            }
            _ => false,
        };
        let desktop_handoff = matches!(&receipt.request.command,
            RunCommand::VirtualDesktop { authority, guard, switched }
                if receipt.result.outcome.is_ok() && switched.load(Ordering::Acquire)
                    && guard.effect_gate.is_entered() && guard.receipt_current() && authority.live()
                    && (if authority.gesture_receipt().is_some() { desktop_gesture_terminal && switch_target.is_some_and(|target| authority.gesture_foreground(guard.native.identity) == Some(target)) }
                        else if authority.exact_foreground_handoff() { authority.foreground_target_current() }
                        else { current_foreground_identity().is_some_and(|foreground| foreground != guard.native.identity) })
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && (authority.gesture_receipt().is_none() || !self.root_menu_or_dialog_open(&window.context_stack())));
        // Lock and logoff can remove the foreground before the worker returns.
        // Only an entered successful effect may settle without local focus.
        let system_settlement = match &receipt.request.command {
            RunCommand::DashboardLayout { origin, guard, .. } => dashboard_system_settlement_current(
                guard.effect_gate.is_entered() && receipt.result.outcome.is_ok(),
                self.native_window == Some(guard.native) && super::native_window_is_valid(guard.native)
                    && window.window_handle().window_id() == root.window_id(),
                receipt.request.source == ActivationSource::Dashboard
                    && origin.receipt().is_some_and(|r| r.is_dashboard_action(&receipt.request.action))
                    && origin.settlement_source_current(),
                receipt.stamp.presentation_is_current(root.window_id(), self.launcher_results.generation,
                    revision, self.query.read(cx).value().as_str(), self.root_visibility.is_current(revision, true))
                    && !super::system_search::visibility_pending(&guard.visibility)
                    && guard.revision == revision && !self.restart_admission.is_fenced(),
                window.has_active_dialog(cx) || window.has_active_prompt()
                    || self.root_menu_or_dialog_open(&window.context_stack()),
            ),
            RunCommand::DashboardSystem { origin, guard } => dashboard_system_settlement_current(
                guard.effect_gate.is_entered() && receipt.result.outcome.is_ok(),
                self.native_window == Some(guard.native) && super::native_window_is_valid(guard.native)
                    && window.window_handle().window_id() == root.window_id(),
                receipt.request.source == ActivationSource::Dashboard
                    && receipt.request.action == origin.action() && origin.settlement_current(self),
                receipt.stamp.presentation_is_current(
                    root.window_id(), self.launcher_results.generation, revision,
                    self.query.read(cx).value().as_str(), self.root_visibility.is_current(revision, true),
                ) && !super::system_search::visibility_pending(&guard.visibility)
                    && guard.revision == revision && !self.restart_admission.is_fenced(),
                window.has_active_dialog(cx) || window.has_active_prompt()
                    || self.root_menu_or_dialog_open(&window.context_stack()),
            ),
            _ => false,
        };
        let switch_current = match &receipt.request.command {
            RunCommand::DashboardLayout { origin, guard, .. } => self.native_window == Some(guard.native)
                && origin.receipt().is_some_and(|r| r.is_dashboard_action(&receipt.request.action))
                && ((guard.current() && origin.current_ui(self, window, cx)) || system_settlement),
            RunCommand::DashboardSystem { origin, guard } =>
                receipt.request.action == origin.action() && self.native_window == Some(guard.native)
                && ((guard.current() && origin.current_ui(self, window, cx))
                    || system_settlement),
            RunCommand::SystemSearch { command, guard, generation, generation_signal, activation_epoch, activation_signal } =>
                guard.current() && !super::system_search::visibility_pending(&guard.visibility)
                    && self.native_window == Some(guard.native) && generation_signal.load(Ordering::Acquire) == *generation
                    && activation_signal.load(Ordering::Acquire) == *activation_epoch && self.system_membership_enabled()
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && self.system_direct_current(&receipt.request.query, &receipt.request.action).as_ref() == Some(command),
            RunCommand::ProcessKill { authority, guard, generation, generation_signal, activation_epoch, activation_signal, dashboard } =>
                authority.live() && guard.current() && generation_signal.load(Ordering::Acquire) == *generation
                    && activation_signal.load(Ordering::Acquire) == *activation_epoch
                    && dashboard.as_ref().is_none_or(|origin| origin.current())
                    && !window.has_active_dialog(cx) && !window.has_active_prompt(),
            RunCommand::VirtualDesktop { authority, guard, switched } if authority.gesture_receipt().is_some() => authority.live()
                && receipt.request.source == ActivationSource::Gesture
                && authority.gesture_receipt().is_some_and(|g| g.matches(&receipt.request.query, &receipt.request.action))
                && self.native_window == Some(guard.native) && !window.has_active_dialog(cx) && !window.has_active_prompt()
                && !self.root_menu_or_dialog_open(&window.context_stack())
                && (if receipt.result.outcome.is_ok() { desktop_gesture_terminal } else { guard.current() && window.is_window_active() }),
            RunCommand::VirtualDesktop { authority, guard, switched } => authority.live()
                && (desktop_handoff || virtual_desktop_local_receipt_current(
                    receipt.result.outcome.is_ok(), guard.effect_gate.is_entered(), authority.exact_foreground_handoff(),
                    guard.current() && window.is_window_active(),
                ))
                && (receipt.result.outcome.is_err() || !guard.effect_gate.is_entered()
                    || !authority.requires_foreground_handoff() || switched.load(Ordering::Acquire)),
            RunCommand::ProcessSwitch { delivery, guard } => delivery.target().is_some_and(|target| {
                let foreground = current_foreground_identity();
                let current = if receipt.result.outcome.is_ok() && delivery.dashboard.is_some() {
                    delivery.dashboard_handoff_current(guard, foreground)
                } else { delivery.live(guard) };
                switch_receipt_foreground_current(receipt.result.outcome.is_ok(), current,
                    foreground, guard.native.identity, target, window.is_window_active())
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
            }),
            RunCommand::GestureSaved { guard, receipt, .. } => receipt.current(guard)
                && window.is_window_active(),
            RunCommand::GestureExternal { guard, .. } => window.is_window_active()
                && current_foreground_identity() == Some(guard.root.identity),
            RunCommand::BrowserSwitch { delivery, guard } => {
                switch_receipt_foreground_current(
                    receipt.result.outcome.is_ok(), delivery.live(guard), current_foreground_identity(),
                    guard.native.identity, delivery.target(), window.is_window_active(),
                ) && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && delivery.gesture().is_none_or(|gesture| receipt.request.source == ActivationSource::Gesture
                        && gesture.matches(&receipt.request.query, &receipt.request.action)
                        && delivery.target_current()
                        && !self.root_menu_or_dialog_open(&window.context_stack()))
            }
            RunCommand::WindowSwitch(checked, _) => {
                let initiating = ForegroundIdentity {
                    hwnd: checked.initiating.hwnd,
                    process_id: checked.initiating.pid,
                    thread_id: checked.initiating.tid,
                };
                let target = ForegroundIdentity {
                    hwnd: checked.selected.native.hwnd,
                    process_id: checked.selected.native.pid,
                    thread_id: checked.selected.native.tid,
                };
                switch_receipt_foreground_current(
                    receipt.result.outcome.is_ok(), (checked.is_current)(), current_foreground_identity(),
                    initiating, target, window.is_window_active(),
                )
            }
            RunCommand::DashboardWindowSwitch { delivery, .. } => {
                let current = if receipt.result.outcome.is_ok() { delivery.handoff_current() } else { delivery.current() };
                current && !window.has_active_dialog(cx) && !window.has_active_prompt()
            }
            RunCommand::GestureWindowSwitch { delivery, .. } => {
                let current = if receipt.result.outcome.is_ok() { delivery.handoff_current() } else { delivery.current() };
                receipt.request.source == ActivationSource::Gesture
                    && delivery.receipt.matches(&receipt.request.query, &receipt.request.action)
                    && current && !window.has_active_dialog(cx) && !window.has_active_prompt()
            }
            RunCommand::DashboardWindowClose { origin, guard, .. } => guard.current()
                && origin.current() && window.is_window_active()
                && !window.has_active_dialog(cx) && !window.has_active_prompt(),
            RunCommand::WindowClose(checked, _) => {
                let initiating = ForegroundIdentity {
                    hwnd: checked.initiating.hwnd,
                    process_id: checked.initiating.pid,
                    thread_id: checked.initiating.tid,
                };
                (checked.is_current)() && window.is_window_active()
                    && current_foreground_identity() == Some(initiating)
            }
            RunCommand::ClipboardUndo(current, _, Some((_, gesture, _))) => current()
                && receipt.request.source == ActivationSource::Gesture
                && gesture.matches(&receipt.request.query, &receipt.request.action)
                && self.query.read(cx).value().as_str() == receipt.request.query
                && !window.has_active_dialog(cx) && !window.has_active_prompt() && window.is_window_active(),
            RunCommand::ClipboardUndo(current, _, None) => current() && window.is_window_active(),
            RunCommand::ClipboardExecute { current, gesture: Some(gesture), .. } => current()
                && receipt.request.source == ActivationSource::Gesture
                && gesture.matches(&receipt.request.query, &receipt.request.action)
                && self.query.read(cx).value().as_str() == receipt.request.query
                && !window.has_active_dialog(cx) && !window.has_active_prompt() && window.is_window_active(),
            RunCommand::ClipboardExecute { current, .. } => current() && window.is_window_active(),
            RunCommand::SnippetRun { current, gesture: Some(gesture), .. } => current()
                && receipt.request.source == ActivationSource::Gesture
                && gesture.matches(&receipt.request.query, &receipt.request.action)
                && self.query.read(cx).value().as_str() == receipt.request.query
                && !window.has_active_dialog(cx) && !window.has_active_prompt() && window.is_window_active(),
            RunCommand::SnippetRun { current, .. } => current() && window.is_window_active(),
            RunCommand::SnippetUpsert { owner, receipt_current, .. } => {
                let snapshot = owner.snapshot();
                receipt_current()
                    && self.plugin_membership_pending.is_none()
                    && self.launcher_results.query == receipt.request.query
                    && self.query.read(cx).value().as_str() == receipt.request.query
                    && super::snippets::named_row_is_current(
                        &receipt.request.query, &receipt.request.action, &snapshot, Some(owner.as_ref()),
                        self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                    )
                    && window.is_window_active()
            }
            RunCommand::TimerCreate { session, command, guard, gesture: Some(gesture), .. } => guard.current()
                && gesture.current(guard) && receipt.request.source == ActivationSource::Gesture
                && gesture.matches(&receipt.request.query, &receipt.request.action) && gesture.ui_current(self, command, cx)
                && self.timer_session.as_ref().is_some_and(|live| Arc::ptr_eq(live, session))
                && window.is_window_active() && !window.has_active_dialog(cx) && !window.has_active_prompt(),
            RunCommand::TimerCreate { guard, .. } => guard.current() && window.is_window_active(),
            RunCommand::DashboardClipboardCopy { guard, origin } => guard.current()
                && !window.has_active_dialog(cx) && self.dashboard_clipboard_history_origin_current(origin, window, cx),
            RunCommand::TimerSearchMutation { session, entry, generation, index, input_epoch, input_epoch_signal, guard, gesture, .. } =>
                (guard.current() || timer_shell_handoff)
                && (!entry.is_show() || (!window.has_active_prompt()
                    && self.timer_search_selection_current(entry, &receipt.request.query, *generation, *index, cx)))
                && input_epoch_signal.load(Ordering::Acquire) == *input_epoch && !window.has_active_dialog(cx)
                && self.timer_session.as_ref().is_some_and(|live| Arc::ptr_eq(live, session))
                && gesture.as_ref().is_none_or(|g| receipt.request.source == ActivationSource::Gesture
                    && g.current(guard) && g.matches(&receipt.request.query, &receipt.request.action)
                    && self.native_window == Some(guard.native) && window.is_window_active()
                    && self.query.focus_handle(cx).is_focused(window) && !window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&window.context_stack())),
            RunCommand::GeneratedPasswordCopy { length, guard, generation, generation_signal, input_epoch, input_epoch_signal, settings_epoch, settings_signal } => guard.current()
                && self.native_window == Some(guard.native)
                && generation_signal.load(Ordering::Acquire) == *generation
                && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                && settings_signal.load(Ordering::Acquire) == *settings_epoch
                && !window.has_active_dialog(cx) && !window.has_active_prompt() && !self.dashboard_body_owned(cx)
                && !self.root_menu_or_dialog_open(&window.context_stack())
                && self.generated_password_copy_current(&receipt.request.query, &receipt.request.action, *length, *generation, cx)
                && generated_password_matches(&receipt.request.action, receipt.request.source, *length),
            RunCommand::CheckedProviderCopy { provider, dashboard_query, text, authority, guard, generation, generation_signal, input_epoch, input_epoch_signal, gesture, .. } => guard.current()
                && self.native_window == Some(guard.native)
                && generation_signal.load(Ordering::Acquire) == *generation
                && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                && !window.has_active_dialog(cx) && !window.has_active_prompt()
                && provider_copy_surface_current(provider, self.dashboard_body_owned(cx), ||
                    self.checked_provider_copy_current(provider, &receipt.request.query, &receipt.request.action, *generation, cx))
                && dashboard_copy_origin_current(provider, dashboard_query.as_ref(), self, window, cx, &receipt.request.action, text)
                && self.provider_gesture_copy_current(provider, text, gesture.as_ref(), &receipt.request, *generation, cx)
                && authority(),
            RunCommand::KeysSearch { target, guard, generation, generation_signal, input_epoch, input_epoch_signal } =>
                (guard.current() || (guard.effect_gate.is_entered() && guard.receipt_current() && target.is_foreground()))
                && self.native_window == Some(guard.native)
                && generation_signal.load(Ordering::Acquire) == *generation
                && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                && !window.has_active_dialog(cx) && !window.has_active_prompt()
                && self.keys_search_result_current(&receipt.request.query, &receipt.request.action, *generation, cx),
            RunCommand::DashboardMedia { origin, guard } => guard.current()
                && origin.current_ui(self, window, cx) && receipt.request.action == origin.action(),
            RunCommand::MediaSearch { guard, generation, generation_signal, input_epoch, input_epoch_signal, gesture } => guard.current()
                && self.native_window == Some(guard.native)
                && generation_signal.load(Ordering::Acquire) == *generation
                && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                && !window.has_active_dialog(cx) && !window.has_active_prompt()
                && self.media_search_result_current(&receipt.request.query, &receipt.request.action, *generation, cx)
                && gesture.as_ref().is_none_or(|g| receipt.request.source == ActivationSource::Gesture && g.current(guard)
                    && g.matches(&receipt.request.query, &receipt.request.action) && g.ui_action_current(self, &receipt.request.action, cx)
                    && window.is_window_active()
                    && self.query.focus_handle(cx).is_focused(window) && !self.root_menu_or_dialog_open(&window.context_stack())),
            RunCommand::TaskManagerSearch { guard, generation, generation_signal, input_epoch, input_epoch_signal, gesture } => (guard.current() || task_manager_handoff)
                && self.native_window == Some(guard.native)
                && generation_signal.load(Ordering::Acquire) == *generation
                && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                && !window.has_active_dialog(cx) && !window.has_active_prompt()
                && self.task_manager_search_result_current(&receipt.request.query, &receipt.request.action, *generation, cx)
                && gesture.as_ref().is_none_or(|g| receipt.request.source == ActivationSource::Gesture
                    && g.identity_current() && g.matches(&receipt.request.query, &receipt.request.action) && g.ui_current(self, cx)
                    && !self.root_menu_or_dialog_open(&window.context_stack())),
            RunCommand::StopwatchSearch { input_epoch, input_epoch_signal, guard, gesture, .. } => guard.current()
                && input_epoch_signal.load(Ordering::Acquire) == *input_epoch && !window.has_active_dialog(cx)
                && gesture.as_ref().is_none_or(|g| receipt.request.source == ActivationSource::Gesture
                    && g.current(guard) && g.matches(&receipt.request.query, &receipt.request.action)
                    && self.native_window == Some(guard.native) && !window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&window.context_stack())),
            RunCommand::DashboardTimer { session, origin, guard, .. } => guard.current()
                && self.timer_session.as_ref().is_some_and(|live| Arc::ptr_eq(live, session))
                && !window.has_active_dialog(cx)
                && self.dashboard_timer_origin_current(origin, window, cx),
            RunCommand::TempfileCreate { guard, gesture: Some(gesture), .. }
            | RunCommand::TempfileOpen { guard, gesture: Some(gesture), dashboard: None } => {
                receipt.request.source == ActivationSource::Gesture && self.native_window == Some(guard.native)
                    && gesture.matches(&receipt.request.query, &receipt.request.action)
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&window.context_stack())
                    && (if receipt.result.outcome.is_ok() { tempfile_gesture_handoff }
                        else { guard.current() && window.is_window_active() })
            }
            RunCommand::TempfileCreate { guard, .. } | RunCommand::TempfileOpen { guard, .. } => {
                let dashboard_open = matches!(&receipt.request.command, RunCommand::TempfileOpen { dashboard: Some(_), .. });
                receipt.result.outcome.is_ok()
                    && guard.effect_gate.0.load(Ordering::Acquire) == EFFECT_ENTERED
                    && (guard.receipt_current() || (dashboard_open && guard.visible_lease_current()))
                    || guard.current() && window.is_window_active()
            },
            RunCommand::HistoryClear { guard, .. } => guard.current() && window.is_window_active(),
            RunCommand::RecycleClean { delivery, guard } => guard.effect_gate.is_entered()
                && guard.current()
                && self.native_window == Some(guard.native)
                && delivery.current(self, &receipt.request, window, cx),
            RunCommand::TempfileClear { guard, serial, origin, .. } => {
                guard.current()
                    && self.tempfile_clear.current(*serial, &guard.lease)
                    && self.tempfile_clear.claimed(*serial, &guard.lease)
                    && origin.current(self, &receipt.request.query, &receipt.request.action, window, cx)
                    && window.is_window_active()
            },
            RunCommand::HistoryReplay { receipt, epoch, guard, dashboard } => guard.receipt_current()
                && epoch.load(Ordering::Acquire) == receipt.canonical_revision
                && dashboard.as_ref().is_none_or(|origin| origin.layout_current()),
            RunCommand::FavoriteAssociation { guard, origin, .. } => origin.presentation_current()
                && (favorite_shell_handoff || guard.current()),
            // A successful Frequent launch may move its own row. Only the exact
            // transaction witness can admit success, even at a saturated count.
            RunCommand::DashboardDocument { origin: DashboardAssociation::FrequentSaved(_), .. }
                if receipt.result.outcome.is_ok() && !frequent_audit_failed => dashboard_shell_handoff,
            RunCommand::DashboardDocument { origin, guard, .. } => dashboard_shell_handoff
                || (guard.current() && origin.current(self, window, cx)),
            RunCommand::TempfileMutation { guard, dashboard: Some(origin), .. } => {
                guard.receipt_current() && origin.current()
                    && self.dashboard_tempfile_origin_current(&origin.card, window, cx)
            }
            #[cfg(windows)]
            RunCommand::Omni { target: OmniTarget::Gesture(_, gesture), guard, .. } =>
                receipt.request.source == ActivationSource::Gesture
                    && receipt.request.action == gesture.action
                    && receipt.request.query == gesture.query
                    && self.native_window == Some(guard.native)
                    && gesture.settlement_current(guard),
            #[cfg(windows)]
            RunCommand::Omni { target: OmniTarget::GestureProvider(gesture), guard, .. } =>
                receipt.request.source == ActivationSource::Gesture
                    && receipt.request.action == gesture.action
                    && receipt.request.query == gesture.query
                    && self.native_window == Some(guard.native)
                    && gesture.settlement_current(guard)
                    && !window.has_active_dialog(cx) && !window.has_active_prompt(),
            RunCommand::Omni { guard, .. } | RunCommand::TempfileMutation { guard, .. } => guard.receipt_current(),
            RunCommand::TodoAdd { receipt: todo, guard, input_epoch, input_epoch_signal } =>
                matches!(receipt.request.source, ActivationSource::Click | ActivationSource::Enter)
                    && todo.settlement_current(self, &receipt.request.query, &receipt.request.action)
                    && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                    && self.native_window == Some(guard.native) && guard.current() && window.is_window_active(),
            RunCommand::TodoMutation { receipt: todo, guard, input_epoch, input_epoch_signal } =>
                matches!(receipt.request.source, ActivationSource::Click | ActivationSource::Enter)
                    && todo.settlement_current(self, &receipt.request.query, &receipt.request.action)
                    && input_epoch_signal.load(Ordering::Acquire) == *input_epoch
                    && self.native_window == Some(guard.native) && guard.current() && window.is_window_active(),
            RunCommand::Todo { owner, guard, scope, revision, membership, gesture: Some(gesture), .. } =>
                receipt.request.source == ActivationSource::Gesture
                    && receipt.request.action == gesture.gesture.action
                    && receipt.request.query == gesture.gesture.query
                    && self.native_window == Some(guard.native)
                    && membership() && guard.current() && scope.load(Ordering::Acquire) == *revision
                    && gesture.current(owner),
            RunCommand::Todo { guard, scope, revision, membership, .. } => membership() && guard.current() && scope.load(Ordering::Acquire) == *revision,
            RunCommand::CalendarJump { guard, scope, revision, direct, .. } => guard.current()
                && direct.as_ref().is_none_or(|authority| authority.current()) && scope.load(Ordering::Acquire) == *revision,
            _ => true,
        };
        let local_focus_owned = self.external_owner_is_current(receipt.stamp.focus.as_ref(), window, cx);
        let native_switch_handoff = checked_native_switch_handoff(
            receipt.result.outcome.is_ok(),
            switch_current && matches!(&receipt.request.command,
                RunCommand::WindowSwitch(..) | RunCommand::DashboardWindowSwitch { .. } | RunCommand::GestureWindowSwitch { .. } | RunCommand::ProcessSwitch { .. }),
            current_foreground_identity(), switch_target,
        );
        let presentation_current = if matches!(&receipt.request.command, RunCommand::SnippetUpsert { .. } | RunCommand::TodoAdd { .. } | RunCommand::TodoMutation { .. }) {
            receipt.stamp.root == root.window_id()
                && receipt.stamp.visibility_revision == revision
                && receipt.stamp.query == self.query.read(cx).value().as_str()
                && self.launcher_results.query == receipt.request.query
                && visible
        } else {
            receipt.stamp.presentation_is_current(
                root.window_id(), self.launcher_results.generation, revision,
                self.query.read(cx).value().as_str(), visible,
            )
        };
        let current = (presentation_current || system_settlement) && window.window_handle().window_id() == root.window_id()
            && !matches!(&receipt.request.command, RunCommand::FavoriteAssociation { .. } | RunCommand::DashboardDocument { .. }
                if window.has_active_dialog(cx) || window.has_active_prompt())
            && (local_focus_owned || native_switch_handoff || system_settlement || desktop_gesture_terminal
                || ((timer_shell_handoff || desktop_handoff || favorite_shell_handoff || dashboard_shell_handoff || provider_shell_handoff || browser_handoff || task_manager_handoff || keys_handoff || tempfile_gesture_handoff) && !window.is_window_active())) && switch_current;
        // A successful mutation changes its own row. Refresh even if a clock
        // publication superseded the original result generation, including
        // when the last paused/running occurrence has just been removed.
        let sheet_timer_watch_refresh = match &receipt.request.command {
            RunCommand::SheetTimerWatch { target, guard, .. } => {
                guard.effect_gate.is_entered() && target.membership_current(self)
                    && self.native_window == Some(guard.native)
                    && receipt.stamp.visibility_revision == revision
                    && receipt.request.query == self.query.read(cx).value().as_str()
                    && self.launcher_results.query == receipt.request.query
                    && visible && !self.restart_admission.is_fenced()
                    && receipt.result.outcome.as_ref().is_ok_and(|outcome| outcome.search)
            }
            _ => false,
        };
        if let RunCommand::DashboardSystem { origin, .. } = &receipt.request.command {
            origin.settle(self);
        }
        if let RunCommand::DashboardLayout { origin, .. } = &receipt.request.command {
            origin.settle(self, receipt.result.outcome.is_ok());
        }
        if let RunCommand::TempfileClear { serial, guard, .. } = &receipt.request.command {
            self.tempfile_clear.cancel(*serial, &guard.lease);
        }
        if !current {
            if sheet_timer_watch_refresh {
                self.refresh_launcher_results_with_viewport(receipt.request.query.clone(), false, cx);
            }
            if matches!(&receipt.request.command, RunCommand::StopwatchSearch { gesture: None, .. })
                && receipt.result.outcome.as_ref().is_ok_and(|outcome| outcome.search)
                && receipt.request.query == self.query.read(cx).value().as_str()
                && visible
                && !self.restart_admission.is_fenced()
            {
                self.refresh_launcher_results_with_viewport(receipt.request.query.clone(), false, cx);
            }
            if matches!(&receipt.request.command, RunCommand::HistoryClear { .. }) && receipt.result.outcome.is_ok()
                && visible && !self.restart_admission.is_fenced() {
                let query = self.query.read(cx).value().to_string();
                if multi_launcher::common::strip_prefix_ci(&multi_launcher::common::query::split_action_filters(&query).0, "hi").is_some() {
                    self.refresh_launcher_results_with_viewport(query, false, cx);
                }
            }
            if matches!(&receipt.request.command, RunCommand::HistoryReplay { .. })
                && receipt.result.outcome.is_ok() && receipt.result.history_error.is_none()
                && receipt.stamp.generation == self.launcher_results.generation
                && receipt.stamp.query == self.query.read(cx).value().as_str()
                && receipt.stamp.visibility_revision == revision && visible
                && !self.restart_admission.is_fenced()
            {
                self.refresh_launcher_results_with_viewport(receipt.stamp.query.clone(), false, cx);
            }
            if matches!(&receipt.request.command, RunCommand::TempfileMutation { .. })
                && receipt.result.outcome.is_ok() && visible && !self.restart_admission.is_fenced() {
                let query = self.query.read(cx).value().to_string();
                if super::tempfile_search::supported_query(&query)
                    && super::tempfile_search::enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
                    && self.launcher_results.query == query {
                    self.refresh_launcher_results_with_viewport(query, false, cx);
                }
            }
            self.settle_virtual_desktop_mutation(&receipt, visible, cx);
            cx.notify();
            return;
        }
        if matches!(&receipt.request.command, RunCommand::CalendarJump { .. })
            && let Ok(outcome) = &mut receipt.result.outcome
        {
            // Use the live Dashboard preference only after the exact query,
            // generation, window and foreground checks above have settled.
            finish_calendar_jump(outcome, self.dashboard_source.enabled());
        }
        if receipt.result.outcome.is_ok() {
            if let RunCommand::RecycleClean { delivery, .. } = &receipt.request.command {
                delivery.refresh_dashboard(self, window, cx);
            }
        }
        let may_refocus = if matches!(&receipt.request.command, RunCommand::SnippetUpsert { .. }) {
            receipt.stamp.root == root.window_id()
                && receipt.stamp.visibility_revision == revision
                && receipt.stamp.query == self.query.read(cx).value().as_str()
                && window.is_window_active()
        } else {
            receipt.stamp.may_refocus(root.window_id(), window.is_window_active())
        };
        let focus_owned = !desktop_gesture && may_refocus
            && (!timer_shell_handoff || self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)))
            && local_focus_owned
            && (!matches!(&receipt.request.command, RunCommand::HistoryReplay { .. } | RunCommand::FavoriteAssociation { .. } | RunCommand::DashboardDocument { .. } | RunCommand::TempfileOpen { .. }
                    | RunCommand::TaskManagerSearch { gesture: Some(_), .. })
                || self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)));
        let settings = &receipt.request.settings;
        let mut changed_query = None;
        let mut deferred_inline = None;
        // Plugin Home and Query List supply the clicked label as their query override. The
        // checked receipt above still owns the original input and focus here.
        let home_copy_query = match &receipt.request.command {
            RunCommand::CheckedProviderCopy { provider: "dashboard_query", dashboard_query: Some((_, origin)), guard, .. }
                if receipt.request.source == ActivationSource::Dashboard && receipt.result.outcome.is_ok()
                    && guard.effect_gate.is_entered() => origin.dashboard_static_copy_query(),
            _ => None,
        };
        let query_to_apply = match receipt.result.outcome.as_ref().ok().map(|outcome| &outcome.query) {
            _ if frequent_audit_failed => None,
            Some(multi_launcher::commands::QueryPolicy::Set(query)) => Some(query.as_str()),
            _ if home_copy_query.is_some() => home_copy_query,
            _ if receipt.result.outcome.is_err()
                && matches!(&receipt.request.command, RunCommand::DashboardDocument { .. } | RunCommand::DashboardTimer { .. } | RunCommand::DashboardClipboardCopy { .. } | RunCommand::SnippetRun { dashboard: Some(_), .. } | RunCommand::CheckedProviderCopy { provider: "dashboard_favorite" | "dashboard_query", .. }) => None,
            _ => receipt.request.dashboard_query_override(),
        };
        let clipboard_gesture_settlement = match (&receipt.request.command, query_to_apply) {
            (RunCommand::SnippetRun { gesture: Some(gesture), .. }
                | RunCommand::CheckedProviderCopy { gesture: Some(gesture), .. }, Some(query)) => {
                gesture.acknowledge_query_change(&receipt.request.query, query)
            }
            _ => None,
        };
        let timer_mutation_refresh = matches!(&receipt.request.command, RunCommand::TimerSearchMutation { gesture: Some(_), .. })
            && receipt.result.outcome.as_ref().is_ok_and(|outcome| outcome.search) && query_to_apply.is_none();
        let timer_gesture_settlement = match (&receipt.request.command, query_to_apply) {
            (RunCommand::TimerCreate { gesture: Some(gesture), guard, .. }, Some(query)) =>
                gesture.acknowledge_query_change(&receipt.request.query, query, guard.effect_gate.is_entered()),
            (RunCommand::TimerSearchMutation { gesture: Some(gesture), guard, .. }, Some(query)) =>
                gesture.acknowledge_query_change(&receipt.request.query, query, guard.effect_gate.is_entered()),
            (RunCommand::TimerSearchMutation { gesture: Some(gesture), guard, .. }, None) if timer_mutation_refresh =>
                gesture.acknowledge_refresh(guard.effect_gate.is_entered()),
            _ => None,
        };
        let media_gesture_settlement = match (&receipt.request.command, query_to_apply) {
            (RunCommand::MediaSearch { gesture: Some(gesture), guard, .. }, Some(query)) =>
                gesture.acknowledge_query_change(&receipt.request.query, query, guard.effect_gate.is_entered()),
            _ => None,
        };
        let task_manager_gesture_settlement = match (&receipt.request.command, query_to_apply) {
            (RunCommand::TaskManagerSearch { gesture: Some(gesture), guard, .. }, Some(query)) =>
                gesture.acknowledge_query_change(&receipt.request.query, query, guard.effect_gate.is_entered()),
            _ => None,
        };
        let tempfile_gesture_settlement = match (&receipt.request.command, query_to_apply) {
            (RunCommand::TempfileCreate { gesture: Some(gesture), guard, .. }, Some(query))
            | (RunCommand::TempfileOpen { gesture: Some(gesture), guard, .. }, Some(query)) =>
                gesture.acknowledge_query_change(&receipt.request.query, query, guard.effect_gate.is_entered()),
            _ => None,
        };
        let stopwatch_refresh = matches!(&receipt.request.command, RunCommand::StopwatchSearch { gesture: Some(_), .. })
            && receipt.result.outcome.as_ref().is_ok_and(|outcome| outcome.search) && query_to_apply.is_none();
        let stopwatch_gesture_settlement = match (&receipt.request.command, query_to_apply) {
            (RunCommand::StopwatchSearch { gesture: Some(gesture), guard, .. }, Some(query)) =>
                gesture.acknowledge_query_change(&receipt.request.query, query, guard.effect_gate.is_entered()),
            (RunCommand::StopwatchSearch { gesture: Some(gesture), guard, .. }, None) if stopwatch_refresh =>
                gesture.acknowledge_refresh(guard.effect_gate.is_entered()),
            _ => None,
        };
        let window_gesture_settlement = match (&receipt.request.command, query_to_apply) {
            (RunCommand::GestureWindowSwitch { delivery, .. }, Some(query)) => {
                delivery.receipt.acknowledge_query_change(&receipt.request.query, query, delivery.guard.effect_gate.is_entered())
            }
            _ => None,
        };
        let desktop_gesture_settlement = match (&receipt.request.command, query_to_apply) {
            (RunCommand::VirtualDesktop { authority, guard, .. }, Some(query)) => authority.gesture_receipt()
                .and_then(|gesture| gesture.acknowledge_query_change(&receipt.request.query, query, guard.effect_gate.is_entered())),
            _ => None,
        };
        let browser_gesture_settlement = match (&receipt.request.command, query_to_apply) {
            (RunCommand::BrowserSwitch { delivery, guard }, Some(query)) => delivery.gesture()
                .and_then(|gesture| gesture.acknowledge_query_change(&receipt.request.query, query, guard.effect_gate.is_entered())),
            _ => None,
        };
        if let Some(query) = query_to_apply {
            changed_query = Some(query.to_owned());
            self.query_history.reset();
            self.search_completion.clear_for_query_replacement();
            self.query.update(cx, |state, cx| state.replace_all(query.to_owned(), window, cx));
        }
        if stopwatch_refresh && stopwatch_gesture_settlement.is_some() {
            self.refresh_launcher_results_with_viewport(receipt.request.query.clone(), false, cx);
        }
        if timer_mutation_refresh && timer_gesture_settlement.is_some() {
            self.refresh_launcher_results_with_viewport(receipt.request.query.clone(), false, cx);
        }
        match &receipt.result.outcome {
            // Report the bookkeeping error below without claiming alias, hide
            // or focus behavior for an unverified ranking.
            Ok(_) if frequent_audit_failed => {}
            Ok(outcome) => {
                if receipt.request.root_policy() == RootLauncherPolicy::Legacy {
                    self.launcher_search_error = None;
                }
                let snippet = matches!(&receipt.request.command, RunCommand::SnippetRun { .. });
                if snippet && outcome.focus && focus_owned && switch_target.is_none() {
                    self.query.focus_handle(cx).focus(window, cx);
                }
                if outcome.visibility == multi_launcher::commands::VisibilityPolicy::Hide && (!desktop_gesture || desktop_handoff)
                    && (!task_manager_gesture || self.native_window.is_some_and(|native| task_manager_gesture_may_hide(
                        window.is_window_active(), current_foreground_identity(), native.identity) && !window.has_active_dialog(cx)
                        && !window.has_active_prompt() && !self.root_menu_or_dialog_open(&window.context_stack()))) {
                    if let Some(target) = switch_target {
                        let current: Option<Arc<dyn Fn() -> bool + Send + Sync>> = match &receipt.request.command {
                            RunCommand::BrowserSwitch { delivery, guard } if delivery.gesture().is_some() => {
                                let delivery = delivery.clone();
                                let gesture = delivery.gesture().unwrap().clone();
                                let lease = guard.lease.clone();
                                let settlement = browser_gesture_settlement.clone();
                                let query_changed = changed_query.is_some();
                                Some(Arc::new(move || lease.load(Ordering::Acquire) && delivery.target_current()
                                    && if query_changed { settlement.as_ref().is_some_and(|s| s.current()) }
                                        else { gesture.current() }))
                            }
                            RunCommand::GestureWindowSwitch { delivery, .. } => {
                                let authority = delivery.authority.clone();
                                let receipt = delivery.receipt.clone();
                                let lease = delivery.guard.lease.clone();
                                let settlement = window_gesture_settlement.clone();
                                let query_changed = changed_query.is_some();
                                Some(Arc::new(move || lease.load(Ordering::Acquire)
                                    && authority.target_exists()
                                    && if query_changed { settlement.as_ref().is_some_and(|s| s.current()) }
                                        else { receipt.current() }))
                            }
                            RunCommand::VirtualDesktop { authority, guard, .. } if authority.gesture_receipt().is_some() => {
                                let authority = authority.clone();
                                let gesture = authority.gesture_receipt().unwrap().clone();
                                let lease = guard.lease.clone();
                                let initiating = guard.native.identity;
                                let settlement = desktop_gesture_settlement.clone();
                                let query_changed = changed_query.is_some();
                                Some(Arc::new(move || lease.load(Ordering::Acquire)
                                    && authority.gesture_foreground(initiating).is_some()
                                    && if query_changed { settlement.as_ref().is_some_and(|s| s.current()) }
                                        else { gesture.current() }))
                            }
                            _ => None,
                        };
                        if matches!(&receipt.request.command, RunCommand::VirtualDesktop { authority, .. } if authority.gesture_receipt().is_some())
                            || matches!(&receipt.request.command, RunCommand::BrowserSwitch { delivery, .. } if delivery.gesture().is_some()) {
                            if let Some(current) = current {
                                self.root_visibility.request_gesture_switch_hide(
                                    revision, target, changed_query.as_deref().unwrap_or(&receipt.request.query), current,
                                );
                            }
                        } else {
                            self.root_visibility.request_window_switch_hide(
                                revision, target, changed_query.as_deref().unwrap_or(&receipt.request.query), current,
                            );
                        }
                    } else if let Some(target) = close_target {
                        if let RunCommand::WindowClose(checked, _) = &receipt.request.command {
                            let root = ForegroundIdentity {
                                hwnd: checked.initiating.hwnd,
                                process_id: checked.initiating.pid,
                                thread_id: checked.initiating.tid,
                            };
                            self.root_visibility.request_window_close_hide(
                                revision, root, target, changed_query.as_deref().unwrap_or(&receipt.request.query),
                            );
                        }
                    } else if let RunCommand::ClipboardUndo(_, lease, _) | RunCommand::ClipboardExecute { lease, .. } | RunCommand::SnippetRun { lease, .. }
                        | RunCommand::CheckedProviderCopy { guard: OmniGuard { lease, .. }, gesture: Some(_), .. }
                        | RunCommand::StopwatchSearch { guard: OmniGuard { lease, .. }, gesture: Some(_), .. }
                        | RunCommand::MediaSearch { guard: OmniGuard { lease, .. }, gesture: Some(_), .. }
                        | RunCommand::TaskManagerSearch { guard: OmniGuard { lease, .. }, gesture: Some(_), .. }
                        | RunCommand::TempfileCreate { guard: OmniGuard { lease, .. }, gesture: Some(_), .. }
                        | RunCommand::TempfileOpen { guard: OmniGuard { lease, .. }, gesture: Some(_), .. }
                        | RunCommand::TimerSearchMutation { guard: OmniGuard { lease, .. }, gesture: Some(_), .. }
                        | RunCommand::TimerCreate { guard: OmniGuard { lease, .. }, gesture: Some(_), .. } = &receipt.request.command {
                        if let Some(native) = self.native_window {
                            let strict_gesture_hide = matches!(&receipt.request.command, RunCommand::TimerCreate { gesture: Some(_), .. }
                                | RunCommand::TimerSearchMutation { gesture: Some(_), .. }
                                | RunCommand::MediaSearch { gesture: Some(_), .. }
                                | RunCommand::TaskManagerSearch { gesture: Some(_), .. }
                                | RunCommand::TempfileCreate { gesture: Some(_), .. }
                                | RunCommand::TempfileOpen { gesture: Some(_), .. }
                                | RunCommand::StopwatchSearch { gesture: Some(_), .. })
                                || matches!(&receipt.request.command, RunCommand::CheckedProviderCopy { provider, gesture: Some(_), .. }
                                    if gesture_copy_rejects_hide_prompt(provider));
                            let catalog_current: Option<Arc<dyn Fn() -> bool + Send + Sync>> = match &receipt.request.command {
                                RunCommand::ClipboardUndo(_, _, Some((_, gesture, catalog))) => {
                                    let catalog = catalog.clone();
                                    let gesture = gesture.clone();
                                    let shared = self.search_catalog.providers.clipboard_modify_catalog();
                                    Some(Arc::new(move || shared.read().ok().is_some_and(|live| Arc::ptr_eq(&live, &catalog))
                                        && gesture.current()))
                                }
                                RunCommand::ClipboardExecute { catalog, gesture, .. } => {
                                    let catalog = catalog.clone();
                                    let gesture = gesture.clone();
                                    let shared = self.search_catalog.providers.clipboard_modify_catalog();
                                    Some(Arc::new(move || shared.read().ok().is_some_and(|live| Arc::ptr_eq(&live, &catalog))
                                        && gesture.as_ref().is_none_or(|receipt| receipt.current())))
                                }
                                RunCommand::CheckedProviderCopy { gesture: Some(gesture), .. } => {
                                    let gesture = gesture.clone();
                                    let settlement = clipboard_gesture_settlement.clone();
                                    let query_changed = changed_query.is_some();
                                    let visibility = self.root_visibility.clone();
                                    Some(Arc::new(move || gesture_copy_visibility_current(&visibility)
                                        && if query_changed {
                                            settlement.as_ref().is_some_and(|settlement| settlement.current())
                                        } else {
                                            gesture.current()
                                        }))
                                }
                                RunCommand::TimerCreate { gesture: Some(gesture), guard, .. } => {
                                    let gesture = gesture.clone();
                                    let settlement = timer_gesture_settlement.clone();
                                    let query_changed = changed_query.is_some();
                                    let visibility = guard.visibility.clone();
                                    Some(Arc::new(move || gesture_copy_visibility_current(&visibility)
                                        && if query_changed { settlement.as_ref().is_some_and(|s| s.current()) }
                                            else { gesture.identity_current() }))
                                }
                                RunCommand::TimerSearchMutation { gesture: Some(gesture), guard, .. } => {
                                    let gesture = gesture.clone();
                                    let settlement = timer_gesture_settlement.clone();
                                    let own_change = changed_query.is_some() || timer_mutation_refresh;
                                    let visibility = guard.visibility.clone();
                                    Some(Arc::new(move || gesture_copy_visibility_current(&visibility)
                                        && if own_change { settlement.as_ref().is_some_and(|s| s.current()) }
                                            else { gesture.identity_current() }))
                                }
                                RunCommand::MediaSearch { gesture: Some(gesture), guard, .. } => {
                                    let gesture = gesture.clone();
                                    let settlement = media_gesture_settlement.clone();
                                    let query_changed = changed_query.is_some();
                                    let visibility = guard.visibility.clone();
                                    Some(Arc::new(move || gesture_copy_visibility_current(&visibility)
                                        && if query_changed { settlement.as_ref().is_some_and(|s| s.current()) }
                                            else { gesture.identity_current() }))
                                }
                                RunCommand::TaskManagerSearch { gesture: Some(gesture), guard, .. } => {
                                    let gesture = gesture.clone();
                                    let settlement = task_manager_gesture_settlement.clone();
                                    let query_changed = changed_query.is_some();
                                    let visibility = guard.visibility.clone();
                                    Some(Arc::new(move || gesture_copy_visibility_current(&visibility)
                                        && if query_changed { settlement.as_ref().is_some_and(|s| s.current()) }
                                            else { gesture.identity_current() }))
                                }
                                RunCommand::TempfileCreate { gesture: Some(gesture), guard, .. }
                                | RunCommand::TempfileOpen { gesture: Some(gesture), guard, .. } => {
                                    let gesture = gesture.clone();
                                    let settlement = tempfile_gesture_settlement.clone();
                                    let query_changed = changed_query.is_some();
                                    let visibility = guard.visibility.clone();
                                    Some(Arc::new(move || gesture_copy_visibility_current(&visibility) && gesture.scope_current()
                                        && if query_changed { settlement.as_ref().is_some_and(|s| s.current()) }
                                            else { gesture.identity_current() }))
                                }
                                RunCommand::StopwatchSearch { gesture: Some(gesture), guard, .. } => {
                                    let gesture = gesture.clone();
                                    let settlement = stopwatch_gesture_settlement.clone();
                                    let own_change = changed_query.is_some() || stopwatch_refresh;
                                    let visibility = guard.visibility.clone();
                                    Some(Arc::new(move || gesture_copy_visibility_current(&visibility)
                                        && if own_change { settlement.as_ref().is_some_and(|s| s.current()) }
                                            else { gesture.identity_current() }))
                                }
                                RunCommand::SnippetRun { owner, snapshot, dashboard, gesture, .. } => {
                                    let owner = owner.clone();
                                    let snapshot = snapshot.clone();
                                    let dashboard = dashboard.clone();
                                    let gesture = gesture.clone();
                                    let settlement = clipboard_gesture_settlement.clone();
                                    let query_changed = changed_query.is_some();
                                    Some(Arc::new(move || super::snippets::search_snapshot_current(&owner, &snapshot)
                                        && dashboard.as_ref().is_none_or(|origin| origin.layout_current())
                                        && gesture.as_ref().is_none_or(|gesture| if query_changed {
                                            settlement.as_ref().is_some_and(|settlement| settlement.current())
                                        } else {
                                            gesture.current()
                                        })))
                                }
                                _ => None,
                            };
                            if matches!(&receipt.request.command, RunCommand::SnippetRun { .. }
                                | RunCommand::CheckedProviderCopy { gesture: Some(_), .. }
                                | RunCommand::TimerCreate { gesture: Some(_), .. }
                                | RunCommand::TimerSearchMutation { gesture: Some(_), .. }
                                | RunCommand::MediaSearch { gesture: Some(_), .. }
                                | RunCommand::TaskManagerSearch { gesture: Some(_), .. }
                                | RunCommand::TempfileCreate { gesture: Some(_), .. }
                                | RunCommand::TempfileOpen { gesture: Some(_), .. }
                                | RunCommand::StopwatchSearch { gesture: Some(_), .. }) && changed_query.is_some() {
                                let expected_query = changed_query.clone().unwrap_or_default();
                                let expected_generation = receipt.stamp.generation.wrapping_add(1).max(1);
                                let expected_focus = window.focused(cx);
                                let lease = lease.clone();
                                let root = cx.entity().downgrade();
                                window.defer(cx, move |window, app| {
                                    let _ = root.update(app, |root, cx| {
                                        if root.launcher_results.generation == expected_generation
                                            && root.query.read(cx).value().as_str() == expected_query
                                            && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                                            && root.native_window == Some(native) && window.is_window_active()
                                            && !window.has_active_dialog(cx)
                                            && (!strict_gesture_hide || !window.has_active_prompt())
                                            && root.external_owner_is_current(expected_focus.as_ref(), window, cx)
                                            && !root.restart_admission.is_fenced()
                                            && current_foreground_identity() == Some(native.identity)
                                        {
                                            if strict_gesture_hide {
                                                root.root_visibility.request_strict_gesture_hide(revision, native.identity, expected_generation, &expected_query, lease, expected_focus, catalog_current);
                                            } else {
                                                root.root_visibility.request_clipboard_undo_hide(revision, native.identity, expected_generation, &expected_query, lease, expected_focus, catalog_current);
                                            }
                                        }
                                    });
                                });
                            } else if stopwatch_refresh || timer_mutation_refresh {
                                let settled = if timer_mutation_refresh { timer_gesture_settlement.as_ref().is_some_and(|s| s.current()) }
                                    else { stopwatch_gesture_settlement.as_ref().is_some_and(|s| s.current()) };
                                if !window.has_active_prompt() && settled {
                                    self.root_visibility.request_strict_gesture_hide(revision, native.identity,
                                        self.launcher_results.generation, &receipt.request.query, lease.clone(), receipt.stamp.focus.clone(), catalog_current);
                                }
                            } else if strict_gesture_hide {
                                if !window.has_active_prompt() {
                                    self.root_visibility.request_strict_gesture_hide(revision, native.identity, receipt.stamp.generation, &receipt.request.query, lease.clone(), receipt.stamp.focus.clone(), catalog_current);
                                }
                            } else {
                                self.root_visibility.request_clipboard_undo_hide(revision, native.identity, receipt.stamp.generation, &receipt.request.query, lease.clone(), receipt.stamp.focus.clone(), catalog_current);
                            }
                        }
                    } else if let RunCommand::SnippetUpsert { owner, lease, .. } = &receipt.request.command {
                        if let Some(native) = self.native_window {
                            if outcome.focus && focus_owned && switch_target.is_none() {
                                self.query.focus_handle(cx).focus(window, cx);
                            }
                            let expected_query = self.query.read(cx).value().to_string();
                            let expected_focus = window.focused(cx);
                            if let Some(expected_focus) = expected_focus {
                                let owner = owner.clone();
                                let lease = lease.clone();
                                let weak_root = cx.entity().downgrade();
                                window.defer(cx, move |window, app| {
                                    let _ = weak_root.update(app, |root, cx| {
                                        if root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                                            && root.native_window == Some(native)
                                            && root.root_visibility.request_revision.load(Ordering::Acquire) == revision
                                            && root.root_visibility.visible.load(Ordering::Acquire)
                                            && root.root_visibility.active.load(Ordering::Acquire)
                                            && root.query.read(cx).value().as_str() == expected_query
                                            && root.launcher_results.query == expected_query
                                            && window.is_window_active()
                                            && !window.has_active_dialog(cx)
                                            && root.external_owner_is_current(Some(&expected_focus), window, cx)
                                            && !root.restart_admission.is_fenced()
                                            && current_foreground_identity() == Some(native.identity)
                                        {
                                            let snapshot = owner.snapshot();
                                            if !owner.snapshot_is_current(&snapshot) { return; }
                                            let current_owner = owner.clone();
                                            let current_snapshot = snapshot.clone();
                                            let snapshot_current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                                                current_owner.snapshot_is_current(&current_snapshot)
                                            });
                                            root.root_visibility.request_clipboard_undo_hide(
                                                revision,
                                                native.identity,
                                                root.launcher_results.generation,
                                                &expected_query,
                                                lease,
                                                Some(expected_focus),
                                                Some(snapshot_current),
                                            );
                                        }
                                    });
                                });
                            }
                        }
                    } else {
                        self.root_visibility.request_external_hide(revision);
                    }
                }
                if !snippet && outcome.focus && focus_owned && switch_target.is_none() {
                    self.query.focus_handle(cx).focus(window, cx);
                    if outcome.move_cursor_end && matches!(&receipt.request.command, RunCommand::ClipboardExecute { .. }) {
                        let len = self.query.read(cx).value().len();
                        self.query.update(cx, |input, cx| input.set_selected_range(len..len, cx));
                    }
                }
                if settings.enable_toasts && (!desktop_gesture || desktop_handoff) {
                    for (index, toast) in outcome.toasts.iter().enumerate() {
                        let message = match toast {
                            multi_launcher::commands::ToastPolicy::Launched(label) => {
                                format!("Launched {label}")
                            }
                            multi_launcher::commands::ToastPolicy::Copied(label) => {
                                format!("Copied {label}")
                            }
                            multi_launcher::commands::ToastPolicy::Info(message)
                            | multi_launcher::commands::ToastPolicy::Success(message)
                            | multi_launcher::commands::ToastPolicy::Error(message) => {
                                message.clone()
                            }
                        };
                        self.external_notification(
                            ticket,
                            index,
                            message,
                            false,
                            settings.toast_duration,
                            window,
                            cx,
                        );
                    }
                }
            }
            Err(error) => {
                if let RunCommand::ClipboardExecute { canonical, gesture: None, .. } = &receipt.request.command {
                    if self.query.read(cx).value().as_str() != canonical {
                        changed_query = Some(canonical.clone());
                        self.query_history.reset();
                        self.search_completion.clear_for_query_replacement();
                        self.query.update(cx, |state, cx| state.replace_all(canonical.clone(), window, cx));
                    }
                    if focus_owned {
                        let len = self.query.read(cx).value().len();
                        self.query.update(cx, |input, cx| input.set_selected_range(len..len, cx));
                    }
                }
                if settings.show_inline_errors || matches!(&receipt.request.command, RunCommand::ClipboardUndo(..) | RunCommand::ClipboardExecute { .. } | RunCommand::SnippetRun { .. } | RunCommand::DashboardClipboardCopy { .. }) {
                    if changed_query.is_some() { deferred_inline = Some(error.message.clone()); }
                    else { self.launcher_search_error = Some(error.message.clone()); }
                }
                if error.toast && settings.enable_toasts && settings.show_error_toasts {
                    if matches!(&receipt.request.command, RunCommand::TempfileClear { .. } | RunCommand::RecycleClean { .. }) {
                        self.present_notification::<ExternalNotification>(
                            ticket, 0, error.message.clone(), true, settings.toast_duration, window, cx,
                        );
                    } else {
                        self.external_notification(
                            ticket,
                            0,
                            error.message.clone(),
                            true,
                            settings.toast_duration,
                            window,
                            cx,
                        );
                    }
                }
                if error.refocus && focus_owned {
                    self.query.focus_handle(cx).focus(window, cx);
                }
            }
        }
        for (index, error) in receipt
            .result
            .history_error
            .iter()
            .chain(
                receipt
                    .result
                    .usage_result
                    .as_ref()
                    .and_then(|r| r.as_ref().err()),
            )
            .enumerate()
        {
            let message = if matches!(&receipt.request.command, RunCommand::TimerCreate { .. }) {
                format!("Timer or alarm started, but bookkeeping failed: {error}")
            } else if matches!(&receipt.request.command, RunCommand::TimerSearchMutation { entry, .. } if entry.is_show()) {
                format!("Timer link launched, but bookkeeping failed: {error}")
            } else if let RunCommand::SheetTimerWatch { target, choice, .. } = &receipt.request.command {
                if sheet_stopwatch_copy(choice) {
                    format!("Stopwatch time copied, but bookkeeping failed: {error}")
                } else if matches!(target, super::action_sheet::SheetTimerWatch::Timer(_)) {
                    format!("Timer updated, but bookkeeping failed: {error}")
                } else {
                    format!("Stopwatch updated, but bookkeeping failed: {error}")
                }
            } else if matches!(&receipt.request.command, RunCommand::DashboardTimer { .. } | RunCommand::TimerSearchMutation { .. }) {
                format!("Timer updated, but bookkeeping failed: {error}")
            } else if matches!(&receipt.request.command, RunCommand::StopwatchSearch { .. }) {
                format!("Stopwatch updated, but bookkeeping failed: {error}")
            } else if matches!(&receipt.request.command, RunCommand::TempfileCreate { .. }) {
                format!("Temporary file opened, but bookkeeping failed: {error}")
            } else if matches!(&receipt.request.command, RunCommand::Copy(_) | RunCommand::GeneratedPasswordCopy { .. } | RunCommand::CheckedProviderCopy { .. } | RunCommand::Calculator(_) | RunCommand::CalculatorHistory(_) | RunCommand::SnippetRun { .. }) {
                format!("Copied, but bookkeeping failed: {error}")
            } else {
                format!("Application launched, but bookkeeping failed: {error}")
            };
            if settings.show_inline_errors {
                if changed_query.is_some() {
                    deferred_inline = Some(message.clone());
                } else {
                    self.launcher_search_error = Some(message.clone());
                }
            }
            if settings.enable_toasts && settings.show_error_toasts {
                self.external_notification(
                    ticket,
                    index + 100,
                    message,
                    true,
                    settings.toast_duration,
                    window,
                    cx,
                );
            }
        }
        if matches!(&receipt.request.command, RunCommand::HistoryClear { .. }) && receipt.result.outcome.is_ok() && changed_query.is_none() {
            let query = self.query.read(cx).value().to_string();
            if multi_launcher::common::strip_prefix_ci(&multi_launcher::common::query::split_action_filters(&query).0, "hi").is_some() {
                self.refresh_launcher_results_with_viewport(query, false, cx);
            }
        }
        if matches!(&receipt.request.command, RunCommand::TempfileMutation { .. } | RunCommand::Todo { .. } | RunCommand::TodoAdd { .. } | RunCommand::TodoMutation { .. })
            && receipt.result.outcome.as_ref().is_ok_and(|outcome| outcome.search)
            && changed_query.is_none() {
            let query = self.query.read(cx).value().to_string();
            self.refresh_launcher_results_with_viewport(query, false, cx);
        }
        if matches!(&receipt.request.command, RunCommand::StopwatchSearch { .. })
            && receipt.result.outcome.as_ref().is_ok_and(|outcome| outcome.search)
            && changed_query.is_none() && !stopwatch_refresh
        {
            let query = self.query.read(cx).value().to_string();
            self.refresh_launcher_results_with_viewport(query, false, cx);
        }
        if sheet_timer_watch_refresh && changed_query.is_none() {
            self.refresh_launcher_results_with_viewport(receipt.request.query.clone(), false, cx);
        }
        if matches!(&receipt.request.command, RunCommand::HistoryReplay { .. })
            && receipt.result.outcome.is_ok() && receipt.result.history_error.is_none()
            && changed_query.is_none() && receipt.stamp.generation == self.launcher_results.generation
            && receipt.stamp.query == self.query.read(cx).value().as_str()
        {
            self.refresh_launcher_results_with_viewport(receipt.stamp.query.clone(), false, cx);
        }
        self.settle_virtual_desktop_mutation(&receipt, visible, cx);
        if let (Some(expected_query), Some(message)) = (changed_query, deferred_inline) {
            let expected_generation = receipt.stamp.generation.wrapping_add(1).max(1);
            let origin_focus = if matches!(&receipt.request.command, RunCommand::ClipboardExecute { .. })
                && receipt.result.outcome.is_err()
            {
                window.focused(cx)
            } else {
                receipt.stamp.focus.clone()
            };
            let root_id = root.window_id();
            let weak_root = cx.entity().downgrade();
            window.defer(cx, move |window, app| {
                let _ = weak_root.update(app, |root, cx| {
                    if root
                        .root_window
                        .is_some_and(|handle| handle.window_id() == root_id)
                        && window.window_handle().window_id() == root_id
                        && root
                            .root_visibility
                            .request_revision
                            .load(Ordering::Acquire)
                            == revision
                        && root.root_visibility.visible.load(Ordering::Acquire)
                        && deferred_inline_is_current(
                            expected_generation,
                            root.launcher_results.generation,
                            &expected_query,
                            &root.launcher_results.query,
                            root.query.read(cx).value().as_str(),
                            root.external_owner_is_current(origin_focus.as_ref(), window, cx),
                        )
                    {
                        root.launcher_search_error = Some(message);
                        cx.notify();
                    }
                });
            });
        }
        cx.notify();
    }

    pub(super) fn external_notification(
        &self,
        ticket: u64,
        index: usize,
        message: String,
        error: bool,
        duration: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        multi_launcher::toast_log::append_toast_log(&message);
        self.present_notification::<ExternalNotification>(
            ticket, index, message, error, duration, window, cx,
        );
    }

    pub(super) fn note_removal_notification(
        &self,
        ticket: u64,
        message: String,
        duration: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.present_notification::<NoteRemovalNotification>(
            ticket, 0, message, false, duration, window, cx,
        );
    }

    pub(super) fn snippet_saved_notification(&self, window: &mut Window, cx: &mut Context<Self>) {
        struct SnippetSaved;
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        if !self.external_launch_preferences.enable_toasts { return; }
        let message = "Saved snippet";
        multi_launcher::toast_log::append_toast_log(message);
        self.present_notification::<SnippetSaved>(
            NEXT_ID.fetch_add(1, Ordering::Relaxed), 0, message.to_owned(), false,
            self.external_launch_preferences.toast_duration, window, cx,
        );
    }

    pub(super) fn multi_manager_workspace_notification(
        &self,
        message: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.external_launch_preferences.enable_toasts {
            return;
        }

        multi_launcher::toast_log::append_toast_log(message);
        let ticket = NEXT_MULTI_MANAGER_WORKSPACE_NOTIFICATION_ID.fetch_add(1, Ordering::Relaxed);
        self.present_notification::<MultiManagerWorkspaceNotification>(
            ticket,
            0,
            message.to_owned(),
            false,
            self.external_launch_preferences.toast_duration,
            window,
            cx,
        );
    }

    pub(super) fn present_notification<Id: 'static>(
        &self,
        ticket: u64,
        index: usize,
        message: String,
        error: bool,
        duration: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = format!("{ticket}:{index}");
        let notification = if error {
            Notification::error(message)
        } else {
            Notification::success(message)
        };
        window.push_notification(
            notification
                .id1::<Id>(key.clone())
                .delivery(NotificationDelivery::InApp)
                .autohide(false),
            cx,
        );
        let window_handle = window.window_handle();
        let delay = std::time::Duration::try_from_secs_f32(duration)
            .unwrap_or(std::time::Duration::from_secs(5));
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(delay).await;
            let _ = window_handle.update(cx, |_, window, app| {
                window.remove_notification1::<Id>(key, app)
            });
        })
        .detach();
    }
}

fn bookkeep(
    outcome: Result<CommandOutcome, CommandError>,
    request: &Request,
    history: impl FnOnce(HistoryEntry, usize) -> Result<(), String>,
    usage: impl FnOnce(&str) -> Result<u32, String>,
) -> WorkerResult {
    let outcome = outcome.map(|outcome| {
        multi_launcher::commands::normalize_outcome_for_root_policy(outcome, request.root_policy())
    });
    let query = match &request.command {
        RunCommand::ClipboardExecute { canonical, .. } => canonical.clone(),
        RunCommand::SnippetRun { history_query, .. } => history_query.clone(),
        RunCommand::ProcessKill { dashboard: Some(_), .. } => request.action.label.clone(),
        RunCommand::DashboardWindowSwitch { .. } => request.action.label.clone(),
        RunCommand::DashboardWindowClose { .. } => request.action.label.clone(),
        RunCommand::DashboardSystem { .. } | RunCommand::DashboardLayout { .. } => request.action.label.clone(),
        RunCommand::RecycleClean { delivery, .. } if delivery.is_dashboard() => request.action.label.clone(),
        RunCommand::DashboardMedia { origin, .. } => origin.query().to_owned(),
        _ => request.dashboard_query_override().unwrap_or(&request.query).to_owned(),
    };
    let mut action = request.action.clone();
    if let Some(label) = &request.history_label { action.label = label.clone(); }
    if matches!(&request.command, RunCommand::HistoryClear { .. }) {
        return bookkeep_precommitted(outcome, &action, usage);
    }
    bookkeep_action(outcome, action, query, request.source, request.settings.history_limit, history, usage)
}

fn bookkeep_precommitted(outcome: Result<CommandOutcome, CommandError>, action: &Action,
    usage: impl FnOnce(&str) -> Result<u32, String>) -> WorkerResult {
    let usage_result = outcome.as_ref().is_ok_and(|outcome| outcome.history == HistoryPolicy::Record).then(|| usage(&action.action));
    WorkerResult { outcome, history_error: None, usage_result }
}

fn bookkeep_action(
    outcome: Result<CommandOutcome, CommandError>, action: Action, query: String, source: ActivationSource,
    limit: usize, history: impl FnOnce(HistoryEntry, usize) -> Result<(), String>,
    usage: impl FnOnce(&str) -> Result<u32, String>,
) -> WorkerResult {
    let mut history_error = None;
    let mut usage_result = None;
    if outcome.as_ref().is_ok_and(|outcome| outcome.history == HistoryPolicy::Record) {
        let usage_key = action.action.clone();
        history_error = history(HistoryEntry { query, query_lc: String::new(), action,
            source: Some(source.label().to_owned()), timestamp: 0 }, limit).err();
        usage_result = Some(usage(&usage_key));
    }
    WorkerResult { outcome, history_error, usage_result }
}

fn finish_calendar_jump(outcome: &mut CommandOutcome, dashboard_enabled: bool) {
    if dashboard_enabled {
        outcome.query = multi_launcher::commands::QueryPolicy::Set(String::new());
        outcome.search = true;
        outcome.invalidate_results = true;
        outcome.focus = true;
    }
}

pub(super) fn bookkeep_checked_action(outcome: Result<CommandOutcome, CommandError>, action: Action,
    query: String, source: ActivationSource, limit: usize) -> WorkerResult {
    bookkeep_action(outcome, action, query, source, limit,
        |entry, limit| multi_launcher::history::append_history(entry, limit).map_err(|error| error.to_string()),
        |key| multi_launcher::usage::record_usage(multi_launcher::usage::USAGE_FILE, key).map_err(|error| error.to_string()))

}

pub(super) fn bookkeep_bookmark(outcome: Result<CommandOutcome, CommandError>, action: Action,
    query: String, source: ActivationSource, limit: usize) -> WorkerResult {
    bookkeep_action(outcome, action, query, source, limit,
        |entry, limit| multi_launcher::history::append_history(entry, limit).map_err(|error| error.to_string()),
        |key| multi_launcher::usage::record_usage(multi_launcher::usage::USAGE_FILE, key).map_err(|error| error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_stopwatch_copy_reserves_the_clipboard_until_settlement() {
        use multi_launcher::universal_actions::{
            ActionResolutionContext, ActionSurface, ActionTarget, ResolvedActionTarget,
            UniversalActionRegistry, action_ids,
        };
        let target = super::super::stopwatch_search::sheet_test_target();
        let resolved = ResolvedActionTarget {
            target: ActionTarget::Stopwatch { id: target.watch.id },
            selected_action: target.entry.action.clone(), custom_action_index: None,
        };
        let mut context = ActionResolutionContext::new(ActionSurface::ActionSheet, "sw show");
        context.stopwatch_paused = Some(false);
        let choices = UniversalActionRegistry.resolve(&resolved, &context);
        let copy = choices.iter().find(|choice| choice.id == action_ids::STOPWATCH_COPY_TIME).unwrap().clone();
        let pause = choices.iter().find(|choice| choice.id == action_ids::STOPWATCH_PAUSE).unwrap();
        assert!(!sheet_stopwatch_copy(pause));
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: lease.clone(),
            effect_gate: Arc::new(EffectGate::default()), visibility: super::super::RootVisibility::new(),
            revision: 0, native: super::super::NativeWindow {
                identity: super::super::ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 },
            }, admission: admission.clone(),
        };
        let command = RunCommand::SheetTimerWatch {
            target: super::super::action_sheet::SheetTimerWatch::Stopwatch(target), choice: copy,
            generation: 1, index: 0, input_epoch: 1, input_epoch_signal: Arc::new(AtomicU64::new(1)),
            guard, _lane: None,
        };
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            ticket: 1, stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 0, query: "sw show".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false,
            process_switch: false, dashboard_process_handoff: None, dashboard_window_handoff: None,
            gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false,
            system_search_effect: false, virtual_desktop_effect: false, keys_effect: false, media_effect: false,
            dashboard_media_effect: false, task_manager_effect: false, provider_copy: false, timestamp_copy: false,
            clipboard_effect: clipboard_request(&command), clipboard_lease: Some(lease.clone()),
            focus_guard: None, query_guard: None, snippet_effect: false, omni_lease: None,
            guard_catalog: None, omni_gate: None, omni_category_effect: false, query_retire_lease: false,
            shell_handoff: false, history_effect: false,
        });
        assert!(owner.clipboard_effect_pending());
        assert!(!owner.begin_auxiliary_effect(Arc::new(AtomicBool::new(true)), true));
        owner.retire_clipboard_effect();
        assert!(!lease.load(Ordering::Acquire));
        owner.pending.take();
        assert!(owner.begin_auxiliary_effect(Arc::new(AtomicBool::new(true)), true));
    }

    #[test]
    fn calendar_jump_returns_to_enabled_dashboard_only_for_the_current_search() {
        use multi_launcher::commands::{QueryPolicy, ToastPolicy};
        let day = chrono::NaiveDate::from_ymd_opt(2027, 1, 4).unwrap();
        let stamp = Stamp {
            root: WindowId::from(1), generation: 4, visibility_revision: 8,
            query: "cal find MuxUnknown".into(), focus: None,
        };
        let settle = |enabled, generation, query: &str| {
            let mut outcome = multi_launcher::commands::handlers::calendar_jump_outcome(day, true, None);
            if stamp.presentation_is_current(stamp.root, generation, 8, query, true) {
                finish_calendar_jump(&mut outcome, enabled);
            }
            outcome
        };
        let returned = settle(true, 4, &stamp.query);
        assert_eq!(returned.query, QueryPolicy::Set(String::new()));
        assert!(returned.search && returned.invalidate_results && returned.focus);
        assert!(matches!(returned.toasts.as_slice(),
            [ToastPolicy::Success(message)] if message == "Jumped to 2027-01-04"));
        for kept in [settle(false, 4, &stamp.query), settle(true, 5, &stamp.query), settle(true, 4, "edited")] {
            assert_eq!(kept.query, QueryPolicy::Keep);
            assert!(!kept.search && !kept.invalidate_results);
        }
    }

    #[::core::prelude::v1::test]
    fn checked_provider_copy_rejects_stale_and_forged_payloads() {
        let action = Action {
            label: "123".into(), desc: "Midnight TS".into(),
            action: "clipboard:123".into(), args: None,
        };
        let copied = AtomicBool::new(false);
        checked_provider_copy_with(&action, ActivationSource::Enter, "123", || true, |text, current| {
            assert_eq!(text, "123");
            assert!(current());
            copied.store(true, Ordering::Release);
            Ok(())
        }).unwrap();
        assert!(copied.load(Ordering::Acquire));
        for (text, current) in [("456", true), ("123", false)] {
            assert!(checked_provider_copy_with(&action, ActivationSource::Click, text, || current,
                |_, _| panic!("Rejected rows must not copy")).is_err());
        }
        let live = AtomicBool::new(true);
        assert!(checked_provider_copy_with(&action, ActivationSource::Click, "123", || live.load(Ordering::Acquire),
            |_, current| {
                live.store(false, Ordering::Release);
                if current() { Ok(()) } else { Err("Superseded".into()) }
            }).is_err());
    }

    #[::core::prelude::v1::test]
    fn copy_preflight_does_not_acquire_a_writer_for_stale_actions() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        struct NoAccess;
        impl ClipboardBackend for NoAccess {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("Unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("Unexpected write") }
            fn write_text_if(&self, _: &str, _: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                panic!("Unexpected writer access")
            }
            fn write_text_acquired_if(&self, _: &str, _: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                panic!("Unexpected acquired writer access")
            }
        }
        assert!(copy_if_current(&NoAccess, "123", &|| false).is_err());
    }

    #[::core::prelude::v1::test]
    fn timestamp_gesture_copy_claims_only_at_the_acquired_writer() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        struct Backend {
            live: AtomicBool,
            revoke_on_acquire: bool,
            clipboard_stamp: AtomicU64,
            change_stamp_on_acquire: bool,
            writes: AtomicU64,
        }
        impl Backend {
            fn acquire(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                if self.revoke_on_acquire { self.live.store(false, Ordering::Release); }
                if !current() { return Ok(false); }
                assert_eq!(text, "3723456");
                self.writes.fetch_add(1, Ordering::AcqRel);
                Ok(true)
            }
        }
        impl ClipboardBackend for Backend {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("Unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("Unexpected write") }
            fn write_text_if(&self, _: &str, _: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                panic!("Gesture Copy must use a stamped writer")
            }
            fn write_text_acquired_if(&self, _: &str, _: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                panic!("Gesture Copy must use a stamped writer")
            }
            fn write_text_stamped_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                let stamp = self.clipboard_stamp.load(Ordering::Acquire);
                if self.change_stamp_on_acquire { self.clipboard_stamp.fetch_add(1, Ordering::AcqRel); }
                if self.clipboard_stamp.load(Ordering::Acquire) != stamp { return Ok(false); }
                self.acquire(text, current)
            }
        }
        let action = Action { label: "3723456".into(), desc: "Midnight TS".into(),
            action: "clipboard:3723456".into(), args: None };
        for (revoke_on_acquire, change_stamp_on_acquire) in [(false, false), (true, false), (false, true)] {
            let backend = Backend { live: AtomicBool::new(true), revoke_on_acquire, clipboard_stamp: AtomicU64::new(1),
                change_stamp_on_acquire, writes: AtomicU64::new(0) };
            let gate = EffectGate::default();
            let claim_attempts = AtomicU64::new(0);
            let copy = || checked_timestamp_gesture_copy_with(&action, ActivationSource::Gesture, "3723456",
                || backend.live.load(Ordering::Acquire), |text, current| {
                    copy_at_stamped_write_boundary(&backend, text, &|| {
                        claim_attempts.fetch_add(1, Ordering::AcqRel);
                        gate.claim(current)
                    })
                });
            let succeeds = !revoke_on_acquire && !change_stamp_on_acquire;
            assert_eq!(copy().is_ok(), succeeds);
            assert_eq!(gate.is_entered(), succeeds);
            if change_stamp_on_acquire { assert_eq!(claim_attempts.load(Ordering::Acquire), 0); }
            let expected_writes = if succeeds { 1 } else { 0 };
            assert_eq!(backend.writes.load(Ordering::Acquire), expected_writes);
            assert!(copy().is_err());
            assert_eq!(backend.writes.load(Ordering::Acquire), expected_writes);
        }
        assert!(checked_provider_copy_with(&action, ActivationSource::Gesture, "3723456", || true,
            |_, _| panic!("Generic provider Copy must reject Gesture")).is_err());
        for (source, text, current) in [
            (ActivationSource::Click, "3723456", true),
            (ActivationSource::Gesture, "123", true),
            (ActivationSource::Gesture, "3723456", false),
        ] {
            assert!(checked_timestamp_gesture_copy_with(&action, source, text, || current,
                |_, _| panic!("Rejected Gesture Copy must not acquire a writer")).is_err());
        }
        let forged = Action { desc: "IP".into(), ..action };
        assert!(checked_timestamp_gesture_copy_with(&forged, ActivationSource::Gesture, "3723456", || true,
            |_, _| panic!("Other providers must not acquire a writer")).is_err());
    }

    #[::core::prelude::v1::test]
    fn ordinary_copy_keeps_the_unstamped_writer() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        struct Backend(AtomicBool);
        impl ClipboardBackend for Backend {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("Unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("Unexpected unchecked write") }
            fn write_text_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                assert_eq!(text, "123");
                let allowed = current();
                self.0.store(allowed, Ordering::Release);
                Ok(allowed)
            }
            fn write_text_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                self.write_text_if(text, current)
            }
            fn write_text_stamped_acquired_if(&self, _: &str, _: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                panic!("Ordinary Copy must retain its existing writer")
            }
        }
        let backend = Backend(AtomicBool::new(false));
        assert!(copy_at_write_boundary(&backend, "123", &|| true).is_ok());
        assert!(backend.0.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn ip_gesture_copy_uses_exact_local_or_public_text_and_stamped_claim() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        struct Backend { expected: String, changed: bool, writes: AtomicU64 }
        impl ClipboardBackend for Backend {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("Unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("Unexpected unchecked write") }
            fn write_text_stamped_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                assert_eq!(text, self.expected);
                if self.changed || !current() { return Ok(false); }
                self.writes.fetch_add(1, Ordering::AcqRel);
                Ok(true)
            }
        }
        for (label, value) in [("Ethernet", "192.0.2.1"), ("Public", "2001:db8::1")] {
            let action = Action { label: format!("{label}: {value}"), desc: "IP".into(),
                action: format!("clipboard:{value}"), args: None };
            for changed in [false, true] {
                let backend = Backend { expected: value.into(), changed, writes: AtomicU64::new(0) };
                let gate = EffectGate::default();
                let copy = || checked_ip_gesture_copy_with(&action, ActivationSource::Gesture, value, || true,
                    |text, current| copy_at_stamped_write_boundary(&backend, text, &|| gate.claim(current)));
                assert_eq!(copy().is_ok(), !changed);
                assert_eq!(gate.is_entered(), !changed);
                assert!(copy().is_err());
                assert_eq!(backend.writes.load(Ordering::Acquire), if changed { 0 } else { 1 });
            }
            for (source, text, current) in [(ActivationSource::Click, value, true),
                (ActivationSource::Gesture, "forged", true), (ActivationSource::Gesture, value, false)] {
                assert!(checked_ip_gesture_copy_with(&action, source, text, || current,
                    |_, _| panic!("Rejected IP copy must not acquire a writer")).is_err());
            }
            assert!(checked_provider_copy_with(&action, ActivationSource::Gesture, value, || true,
                |_, _| panic!("Generic Copy must reject Gesture")).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn dashboard_calculator_copy_claims_history_then_rechecks_before_copy() {
        use std::cell::{Cell, RefCell};
        use super::super::calculator_search::DashboardScalar;

        for save in [false, true] {
            for superseded_after_history in [false, true] {
                let action = Action { label: "6 * 7 = 42".into(), desc: "Calculator".into(),
                    action: "calc:42".into(), args: save.then(|| "6 * 7".into()) };
                let scalar = DashboardScalar { action: action.clone(), result: "42".into(),
                    expression: "6 * 7".into(), save_on_enter: save };
                let live = Cell::new(true);
                let calls = RefCell::new(Vec::new());
                let gate = EffectGate::default();
                let history_entered = Cell::new(false);
                let invoke = || checked_dashboard_calculator_copy_with(&scalar, &action, ActivationSource::Dashboard, "42",
                    || live.get(), || {
                        let claimed = gate.claim(|| live.get());
                        history_entered.set(claimed);
                        claimed
                    }, |expr, result| {
                        calls.borrow_mut().push(format!("history:{expr}:{result}"));
                        if superseded_after_history { live.set(false); }
                        // History is best effort even when persistence fails.
                        Err(anyhow::anyhow!("fake history failure"))
                    }, |text, current| {
                        if !current() || !(history_entered.get() && gate.is_entered() || gate.claim(current)) {
                            return Err("superseded".into());
                        }
                        calls.borrow_mut().push(format!("copy:{text}"));
                        Ok(())
                    });
                let succeeds = !save || !superseded_after_history;
                assert_eq!(invoke().is_ok(), succeeds);
                let mut expected = Vec::new();
                if save { expected.push("history:6 * 7:42".to_owned()); }
                if succeeds { expected.push("copy:42".to_owned()); }
                assert_eq!(*calls.borrow(), expected);
                assert!(invoke().is_err());
                assert_eq!(*calls.borrow(), expected);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn dashboard_calculator_copy_rejects_wrong_source_action_text_and_stale_receipt() {
        use super::super::calculator_search::DashboardScalar;
        let action = Action { label: "6 * 7 = 42".into(), desc: "Calculator".into(),
            action: "calc:42".into(), args: Some("6 * 7".into()) };
        let scalar = DashboardScalar { action: action.clone(), result: "42".into(),
            expression: "6 * 7".into(), save_on_enter: true };
        let forged = Action { args: Some("7 * 6".into()), ..action.clone() };
        for (candidate, source, text, current) in [
            (&action, ActivationSource::Click, "42", true),
            (&forged, ActivationSource::Dashboard, "42", true),
            (&action, ActivationSource::Dashboard, "41", true),
            (&action, ActivationSource::Dashboard, "42\0", true),
            (&action, ActivationSource::Dashboard, "42", false),
        ] {
            assert!(checked_dashboard_calculator_copy_with(&scalar, candidate, source, text, || current,
                || panic!("Rejected history claim"), |_, _| panic!("Rejected history append"),
                |_, _| panic!("Rejected clipboard write")).is_err());
        }
        assert!(checked_dashboard_calculator_copy_with(&scalar, &action, ActivationSource::Dashboard, "42", || true,
            || false, |_, _| panic!("Rejected history append"), |_, _| panic!("Rejected clipboard write")).is_err());
    }

    #[::core::prelude::v1::test]
    fn calculator_gesture_preserves_history_modes_and_stamped_one_shot() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        use std::sync::Mutex;
        struct Backend { changed: bool, calls: Mutex<Vec<String>> }
        impl ClipboardBackend for Backend {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("Unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("Unexpected unchecked write") }
            fn write_text_stamped_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                if self.changed || !current() { return Ok(false); }
                self.calls.lock().unwrap().push(format!("copy:{text}"));
                Ok(true)
            }
        }
        for save in [false, true] {
            for changed in [false, true] {
                let action = Action { label: "6 * 7 = 42".into(), desc: "Calculator".into(), action: "calc:42".into(),
                    args: save.then(|| "6 * 7".into()) };
                let backend = Backend { changed, calls: Mutex::new(Vec::new()) };
                let gate = EffectGate::default();
                let invoke = || {
                    let history_entered = AtomicBool::new(false);
                    checked_calculator_gesture_copy_with(&action, "= 6 * 7", ActivationSource::Gesture, "42", || true,
                        || { let ok = gate.claim(|| true); history_entered.store(ok, Ordering::Release); ok },
                        |expr, result| { backend.calls.lock().unwrap().push(format!("history:{expr}:{result}")); Ok(()) },
                        |text, current| copy_at_stamped_write_boundary(&backend, text, &|| current()
                            && (history_entered.load(Ordering::Acquire) || gate.claim(current))))
                };
                assert_eq!(invoke().is_ok(), !changed);
                let first = backend.calls.lock().unwrap().clone();
                let mut expected = Vec::new();
                if save { expected.push("history:6 * 7:42".to_owned()); }
                if !changed { expected.push("copy:42".to_owned()); }
                assert_eq!(first, expected);
                assert!(invoke().is_err());
                assert_eq!(*backend.calls.lock().unwrap(), first);
            }
        }
        let action = Action { label: "6 * 7 = 42".into(), desc: "Calculator".into(), action: "calc:42".into(), args: Some("6 * 7".into()) };
        for (source, text, current) in [(ActivationSource::Click, "42", true),
            (ActivationSource::Gesture, "41", true), (ActivationSource::Gesture, "42", false)] {
            assert!(checked_calculator_gesture_copy_with(&action, "= 6 * 7", source, text, || current,
                || panic!("Rejected history"), |_, _| panic!("Rejected append"), |_, _| panic!("Rejected copy")).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn unit_gesture_copy_requires_exact_or_approximate_stamped_payload() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        use multi_launcher::{plugin::Plugin, plugins::unit_convert::UnitConvertPlugin};
        struct Backend { changed: bool, writes: AtomicU64, claims: AtomicU64 }
        impl ClipboardBackend for Backend {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("Unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("Unexpected unchecked write") }
            fn write_text_stamped_acquired_if(&self, _: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                if self.changed { return Ok(false); }
                self.claims.fetch_add(1, Ordering::AcqRel);
                if !current() { return Ok(false); }
                self.writes.fetch_add(1, Ordering::AcqRel);
                Ok(true)
            }
        }
        let plugin = UnitConvertPlugin;
        for (query, text) in [("CONVERT 1 MB to Mb", "8 Mb"), ("conv 1 month to day", "30 day")] {
            let action = plugin.search(query).remove(0);
            for changed in [false, true] {
                let backend = Backend { changed, writes: AtomicU64::new(0), claims: AtomicU64::new(0) };
                let gate = EffectGate::default();
                let invoke = || checked_unit_gesture_copy_with(&action, ActivationSource::Gesture, text, || true,
                    |text, current| copy_at_stamped_write_boundary(&backend, text, &|| gate.claim(current)));
                assert_eq!(invoke().is_ok(), !changed);
                if changed { assert_eq!(backend.claims.load(Ordering::Acquire), 0); }
                assert_eq!(gate.is_entered(), !changed);
                assert!(invoke().is_err());
                assert_eq!(backend.writes.load(Ordering::Acquire), if changed { 0 } else { 1 });
            }
            for (source, value, current) in [(ActivationSource::Click, text, true),
                (ActivationSource::Gesture, "forged", true), (ActivationSource::Gesture, text, false)] {
                assert!(checked_unit_gesture_copy_with(&action, source, value, || current,
                    |_, _| panic!("Rejected conversion must not acquire a writer")).is_err());
            }
        }
        let diagnostic = plugin.search("conv 3 km to kg").remove(0);
        assert!(checked_unit_gesture_copy_with(&diagnostic, ActivationSource::Gesture, "error", || true,
            |_, _| panic!("Diagnostics must not acquire a writer")).is_err());
    }

    #[::core::prelude::v1::test]
    fn date_gesture_copy_claims_only_at_stamped_writer() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        use multi_launcher::plugins::date_arithmetic::DateArithmeticPlugin;
        use std::sync::Mutex;
        struct Backend { changed: bool, claims: AtomicU64, writes: Mutex<Vec<String>> }
        impl ClipboardBackend for Backend {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("Unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("Unexpected unchecked write") }
            fn write_text_stamped_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                if self.changed { return Ok(false); }
                self.claims.fetch_add(1, Ordering::AcqRel);
                if !current() { return Ok(false); }
                self.writes.lock().unwrap().push(text.to_owned());
                Ok(true)
            }
        }
        let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5).unwrap().and_hms_opt(12, 0, 0).unwrap();
        let plugin = DateArithmeticPlugin;
        let action = plugin.search_with_reference("date today + 1 day", now).remove(0);
        let diagnostic = plugin.search_with_reference("date invalid input", now).remove(0);
        for changed in [false, true] {
            let backend = Backend { changed, claims: AtomicU64::new(0), writes: Mutex::new(Vec::new()) };
            let gate = EffectGate::default();
            let invoke = || checked_date_gesture_copy_with(&action, ActivationSource::Gesture, "2026-10-06", || true,
                |text, current| copy_at_stamped_write_boundary(&backend, text, &|| gate.claim(current)));
            assert_eq!(invoke().is_ok(), !changed);
            assert_eq!(gate.is_entered(), !changed);
            if changed { assert_eq!(backend.claims.load(Ordering::Acquire), 0); }
            assert!(invoke().is_err());
            assert_eq!(*backend.writes.lock().unwrap(), if changed { vec![] } else { vec!["2026-10-06".to_owned()] });
        }
        for (row, source, text, current) in [(&action, ActivationSource::Click, "2026-10-06", true),
            (&action, ActivationSource::Gesture, "2026-10-07", true),
            (&action, ActivationSource::Gesture, "2026-10-06", false),
            (&diagnostic, ActivationSource::Gesture, "error", true)] {
            assert!(checked_date_gesture_copy_with(row, source, text, || current,
                |_, _| panic!("Rejected date must not acquire a writer")).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn base_gesture_copy_preserves_literal_text_and_claims_only_at_stamped_writer() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        use multi_launcher::{plugin::Plugin, plugins::base_convert::BaseConvertPlugin};
        use std::sync::Mutex;
        struct Backend { changed: bool, writes: Mutex<Vec<String>>, claims: AtomicU64 }
        impl ClipboardBackend for Backend {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("Unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("Unexpected unchecked write") }
            fn write_text_stamped_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                if self.changed { return Ok(false); }
                self.claims.fetch_add(1, Ordering::AcqRel);
                if !current() { return Ok(false); }
                self.writes.lock().unwrap().push(text.to_owned());
                Ok(true)
            }
        }
        let plugin = BaseConvertPlugin;
        for (query, text) in [("CONVERT 20436166c3a920 hex to text", " Café "),
            ("conv 200a436166c3a920 hex to text", " \nCafé "),
            ("conv 636f70793a6e6f7065 hex to text", "copy:nope")] {
            let action = plugin.search(query).remove(0);
            for changed in [false, true] {
                let backend = Backend { changed, writes: Mutex::new(Vec::new()), claims: AtomicU64::new(0) };
                let gate = EffectGate::default();
                let invoke = || checked_base_gesture_copy_with(&action, ActivationSource::Gesture, text, || true,
                    |text, current| copy_at_stamped_write_boundary(&backend, text, &|| gate.claim(current)));
                assert_eq!(invoke().is_ok(), !changed);
                if changed { assert_eq!(backend.claims.load(Ordering::Acquire), 0); }
                assert_eq!(gate.is_entered(), !changed);
                assert!(invoke().is_err());
                assert_eq!(*backend.writes.lock().unwrap(), if changed { vec![] } else { vec![text.to_owned()] });
            }
            for (source, value, current) in [(ActivationSource::Click, text, true),
                (ActivationSource::Gesture, "forged", true), (ActivationSource::Gesture, text, false)] {
                assert!(checked_base_gesture_copy_with(&action, source, value, || current,
                    |_, _| panic!("Rejected conversion must not acquire a writer")).is_err());
            }
        }
        for (query, text) in [("conv 636c656172 hex to text", "clear"), ("conv 6469616c6f67 hex to text", "dialog"),
            ("conv 636f70793a30 hex to text", "copy:0"), ("conv 610062 hex to text", "a\0b")] {
            let action = plugin.search(query).remove(0);
            assert!(checked_base_gesture_copy_with(&action, ActivationSource::Gesture, text, || true,
                |_, _| panic!("Reserved or NUL text must not acquire a writer")).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn text_case_gesture_copies_literal_reserved_text_with_stamped_one_shot() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        use multi_launcher::{plugin::Plugin, plugins::text_case::TextCasePlugin};
        use std::sync::Mutex;
        struct Backend { changed: bool, writes: Mutex<Vec<String>>, claims: AtomicU64 }
        impl ClipboardBackend for Backend {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("Unexpected read") }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("Unexpected unchecked write") }
            fn write_text_stamped_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                if self.changed { return Ok(false); }
                self.claims.fetch_add(1, Ordering::AcqRel);
                if !current() { return Ok(false); }
                self.writes.lock().unwrap().push(text.to_owned());
                Ok(true)
            }
        }
        for (query, text) in [("case lower clear", "clear"), ("case lower dialog", "dialog"),
            ("case lower copy:0", "copy:0"), ("case upper straße café", "STRASSE CAFÉ"),
            ("case lower \"α\nβ\"", "\"α\nβ\"")] {
            let action = TextCasePlugin.search(query).remove(0);
            for changed in [false, true] {
                let backend = Backend { changed, writes: Mutex::new(Vec::new()), claims: AtomicU64::new(0) };
                let gate = EffectGate::default();
                let invoke = || checked_text_case_gesture_copy_with(&action, ActivationSource::Gesture, text, || true,
                    |text, current| copy_at_stamped_write_boundary(&backend, text, &|| gate.claim(current)));
                assert_eq!(invoke().is_ok(), !changed);
                if changed { assert_eq!(backend.claims.load(Ordering::Acquire), 0); }
                assert_eq!(gate.is_entered(), !changed);
                assert!(invoke().is_err());
                assert_eq!(*backend.writes.lock().unwrap(), if changed { vec![] } else { vec![text.to_owned()] });
            }
            for (source, value, current) in [(ActivationSource::Click, text, true),
                (ActivationSource::Gesture, "forged", true), (ActivationSource::Gesture, text, false)] {
                assert!(checked_text_case_gesture_copy_with(&action, source, value, || current,
                    |_, _| panic!("Rejected Text Case copy must not acquire a writer")).is_err());
            }
        }
        let nul = TextCasePlugin.search("case lower a\0b").remove(0);
        assert!(checked_text_case_gesture_copy_with(&nul, ActivationSource::Gesture, "a\0b", || true,
            |_, _| panic!("NUL must not acquire a writer")).is_err());
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn gesture_copy_claim_yields_to_queued_visibility() {
        let visibility = super::super::RootVisibility::new();
        let (sender, _receiver) = std::sync::mpsc::channel();
        visibility.bind_request_sender(sender);
        assert!(visibility.activate());
        assert!(gesture_copy_visibility_current(&visibility));
        assert!(claim_gesture_copy_without_visibility_request(&visibility, || true));
        assert!(visibility.request_external_hide(0));
        assert!(!gesture_copy_visibility_current(&visibility));
        assert!(!claim_gesture_copy_without_visibility_request(&visibility, || panic!("Queued visibility owns the edge")));
        assert!(visibility.take_requested_visible().is_some());
        assert!(gesture_copy_visibility_current(&visibility));
    }

    #[cfg(windows)]
    #[test]
    fn gesture_timer_creation_claim_is_single_use_and_yields_to_visibility() {
        use std::cell::Cell;
        let visibility = super::super::RootVisibility::new();
        let (sender, _receiver) = std::sync::mpsc::channel();
        visibility.bind_request_sender(sender);
        assert!(visibility.activate());
        let gate = EffectGate::default();
        let live = Cell::new(false);
        let effects = Cell::new(0);
        let create = || {
            let current = || live.get();
            if !current() || !claim_gesture_copy_without_visibility_request(&visibility, || gate.claim(current)) || !current() {
                return false;
            }
            effects.set(effects.get() + 1);
            true
        };
        assert!(!create());
        live.set(true);
        assert!(visibility.request_external_hide(0));
        assert!(!create());
        assert!(!gate.is_entered());
        assert!(visibility.take_requested_visible().is_some());
        assert!(create());
        assert!(!create());
        assert_eq!(effects.get(), 1);
    }

    #[::core::prelude::v1::test]
    fn process_switch_only_preserves_the_claimed_target_handoff() {
        let target = ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 };
        let other = ForegroundIdentity { hwnd: 4, ..target };
        assert!(process_focus_handoff(true, Some(target), Some(target)));
        assert!(!process_focus_handoff(false, Some(target), Some(target)));
        assert!(!process_focus_handoff(true, Some(other), Some(target)));
        assert!(!process_focus_handoff(true, None, None));
    }

    #[::core::prelude::v1::test]
    fn dashboard_process_handoff_requires_live_settlement_even_after_exact_focus_transfer() {
        let target = ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 };
        let other = ForegroundIdentity { hwnd: 4, ..target };
        let settlement = AtomicBool::new(true);
        let handoff = |entered, foreground, current| process_dashboard_handoff_current(
            entered, foreground, Some(target), || current, || settlement.load(Ordering::Acquire),
        );
        assert!(handoff(true, Some(target), true));
        assert!(!handoff(false, Some(target), true));
        assert!(!handoff(true, Some(other), true));
        assert!(!handoff(true, Some(target), false));
        settlement.store(false, Ordering::Release);
        assert!(!handoff(true, Some(target), true));
    }

    #[::core::prelude::v1::test]
    fn native_switch_settlement_requires_success_and_exact_checked_foreground() {
        let target = ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 };
        let other = ForegroundIdentity { hwnd: 4, ..target };
        assert!(checked_native_switch_handoff(true, true, Some(target), Some(target)));
        assert!(!checked_native_switch_handoff(false, true, Some(target), Some(target)));
        assert!(!checked_native_switch_handoff(true, false, Some(target), Some(target)));
        assert!(!checked_native_switch_handoff(true, true, Some(other), Some(target)));
        assert!(!checked_native_switch_handoff(true, true, None, None));
        assert!(!revoke_on_deactivation(false, false, true));
        assert!(revoke_on_deactivation(false, false, false));
        assert!(revoke_on_deactivation(false, true, true));
        assert!(!revoke_on_deactivation(true, false, false));
    }

    #[::core::prelude::v1::test]
    fn omni_membership_revokes_only_the_issued_catalog_before_effect() {
        let admission = Arc::new(RestartAdmission::default());
        let catalog = Arc::new(AtomicBool::new(true));
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            guard_catalog: Some(catalog.clone()),
            ticket: 1,
            stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "o".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false, virtual_desktop_effect: false,
            process_switch: false, dashboard_process_handoff: None, dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false, system_search_effect: false, keys_effect: false, media_effect: false, dashboard_media_effect: false, task_manager_effect: false,
            provider_copy: false, timestamp_copy: false, clipboard_effect: false, clipboard_lease: None, focus_guard: None,
            query_guard: None, snippet_effect: false, omni_lease: Some(lease.clone()), omni_gate: Some(gate.clone()),
            omni_category_effect: true, query_retire_lease: false, shell_handoff: false, history_effect: false,
        });
        owner.retire_omni_catalog_before_effect(&Arc::new(AtomicBool::new(true)));
        assert!(lease.load(Ordering::Acquire));
        owner.retire_omni_catalog_before_effect(&catalog);
        assert!(!lease.load(Ordering::Acquire));
        assert!(!gate.claim(|| true));
    }

    #[::core::prelude::v1::test]
    fn system_membership_revokes_only_its_pending_effect() {
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            guard_catalog: None, ticket: 1,
            stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "sys".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false,
            virtual_desktop_effect: false, process_switch: false, dashboard_process_handoff: None,
            dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: true, dashboard_layout_effect: false, system_search_effect: true,
            keys_effect: false, media_effect: false, dashboard_media_effect: false, task_manager_effect: false,
            provider_copy: false, timestamp_copy: false, clipboard_effect: false, clipboard_lease: None, focus_guard: None,
            query_guard: None, snippet_effect: false, omni_lease: Some(lease.clone()), omni_gate: Some(gate.clone()),
            omni_category_effect: false, query_retire_lease: true, shell_handoff: false, history_effect: false,
        });
        owner.retire_media();
        assert!(lease.load(Ordering::Acquire));
        owner.retire_system_search();
        assert!(!lease.load(Ordering::Acquire));
        assert!(!gate.claim(|| true));
        let fresh = EffectGate::default();
        assert!(fresh.claim(|| true));
        assert!(!fresh.claim(|| true));
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let pending = owner.pending.as_mut().unwrap();
        pending.system_search_effect = false;
        pending.omni_lease = Some(lease.clone());
        pending.omni_gate = Some(gate.clone());
        owner.retire_system_search();
        assert!(lease.load(Ordering::Acquire));
        assert!(gate.claim(|| true));
    }

    #[::core::prelude::v1::test]
    fn media_modal_and_membership_revocation_prevent_effect() {
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            guard_catalog: None,
            ticket: 1,
            stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "media".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false, virtual_desktop_effect: false, process_switch: false, dashboard_process_handoff: None, dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false, system_search_effect: false, keys_effect: false, media_effect: true, dashboard_media_effect: false, task_manager_effect: false, provider_copy: false, timestamp_copy: false,
            clipboard_effect: false, clipboard_lease: None, focus_guard: None, query_guard: None, snippet_effect: false,
            omni_lease: Some(lease.clone()), omni_gate: Some(gate.clone()), omni_category_effect: false,
            query_retire_lease: true, shell_handoff: false, history_effect: false,
        });
        owner.retire_process_if_blocked(false);
        assert!(lease.load(Ordering::Acquire));
        owner.retire_process_if_blocked(true);
        assert!(!lease.load(Ordering::Acquire));
        assert!(!gate.claim(|| true));
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let pending = owner.pending.as_mut().unwrap();
        pending.omni_lease = Some(lease.clone());
        pending.omni_gate = Some(gate.clone());
        owner.retire_media();
        assert!(!lease.load(Ordering::Acquire));
        assert!(!gate.claim(|| true));
        // Restoring membership cannot restore a receipt issued before retirement.
        let fresh_gate = EffectGate::default();
        assert!(!gate.claim(|| true));
        assert!(fresh_gate.claim(|| true));
        assert!(!fresh_gate.claim(|| true));
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let pending = owner.pending.as_mut().unwrap();
        pending.media_effect = false;
        pending.dashboard_media_effect = true;
        pending.omni_lease = Some(lease.clone());
        pending.omni_gate = Some(gate.clone());
        owner.retire_media();
        assert!(lease.load(Ordering::Acquire));
        owner.retire_process_if_blocked(false);
        assert!(lease.load(Ordering::Acquire));
        owner.retire_process_if_blocked(true);
        assert!(!lease.load(Ordering::Acquire));
        assert!(!gate.claim(|| true));
    }

    #[::core::prelude::v1::test]
    fn virtual_desktop_modal_revokes_pending_authority() {
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            guard_catalog: None,
            ticket: 1,
            stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "vd next".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false, virtual_desktop_effect: true,
            process_switch: false, dashboard_process_handoff: None, dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false, system_search_effect: false, keys_effect: false, media_effect: false, dashboard_media_effect: false, task_manager_effect: false,
            provider_copy: false, timestamp_copy: false, clipboard_effect: false, clipboard_lease: None, focus_guard: None,
            query_guard: None, snippet_effect: false, omni_lease: Some(lease.clone()), omni_gate: Some(gate.clone()),
            omni_category_effect: false, query_retire_lease: true, shell_handoff: true, history_effect: false,
        });
        owner.retire_process_if_blocked(false);
        assert!(lease.load(Ordering::Acquire));
        owner.retire_process_if_blocked(true);
        assert!(!lease.load(Ordering::Acquire));
        assert!(!gate.claim(|| true));
    }

    #[::core::prelude::v1::test]
    fn process_switch_modal_retires_pending_and_entered_authority() {
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            guard_catalog: None,
            ticket: 1,
            stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "ps".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false, virtual_desktop_effect: false, process_switch: true, dashboard_process_handoff: None, dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false, system_search_effect: false, keys_effect: false, media_effect: false, dashboard_media_effect: false, task_manager_effect: false, provider_copy: false, timestamp_copy: false, clipboard_effect: false,
            clipboard_lease: None, focus_guard: None, query_guard: None, snippet_effect: false,
            omni_lease: Some(lease.clone()), omni_gate: Some(gate.clone()), omni_category_effect: false,
            query_retire_lease: true, shell_handoff: false, history_effect: false,
        });
        owner.retire_process_if_blocked(false);
        assert!(lease.load(Ordering::Acquire));
        owner.retire_process_if_blocked(true);
        assert!(!lease.load(Ordering::Acquire));
        assert!(!gate.claim(|| true));
        let entered_gate = Arc::new(EffectGate::default());
        let entered_lease = Arc::new(AtomicBool::new(true));
        assert!(entered_gate.claim(|| true));
        let pending = owner.pending.as_mut().unwrap();
        pending.omni_gate = Some(entered_gate.clone());
        pending.omni_lease = Some(entered_lease.clone());
        owner.retire_process_if_blocked(true);
        assert!(entered_gate.is_entered());
        assert!(!entered_lease.load(Ordering::Acquire));
    }

    #[test]
    fn automatic_radial_external_result_keeps_an_exact_matching_visible_root() {
        use multi_launcher::commands::{QueryPolicy, VisibilityPolicy};
        let query = "tool";
        let stamp = Stamp { root: WindowId::from(1), generation: 4, visibility_revision: 8,
            query: query.into(), focus: None };
        assert!(stamp.presentation_is_current(WindowId::from(1), 4, 8, query, true));
        assert!(stamp.may_refocus(WindowId::from(1), true));
        let request = Request {
            action: Action { label: "Tool".into(), desc: String::new(), action: "tool.exe".into(), args: None },
            history_label: None,
            command: RunCommand::External {
                command: ExternalCommand { target: "tool.exe".into(), args: None, namespace: None },
                association: None, root_policy: RootLauncherPolicy::PreserveOrdinaryState,
            },
            query: query.into(), source: ActivationSource::RadialRelease,
            settings: Settings { preserve_command: false, clear_query_after_run: true, hide_after_run: true,
                history_limit: 10, enable_toasts: false, show_error_toasts: false, show_inline_errors: false,
                toast_duration: 1.0, clipboard_modify_hide_after_apply: true },
        };
        let outcome = CommandOutcome { history: HistoryPolicy::Record, query: QueryPolicy::Set(String::new()),
            visibility: VisibilityPolicy::Hide, focus: true, search: true, move_cursor_end: true,
            ..CommandOutcome::default() };
        let result = bookkeep(Ok(outcome), &request, |entry, limit| {
            assert_eq!(entry.query, query);
            assert_eq!(entry.source.as_deref(), Some("radial_release"));
            assert_eq!(limit, 10);
            Ok(())
        }, |key| { assert_eq!(key, "tool.exe"); Ok(1) });
        let outcome = result.outcome.unwrap();
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert!(!outcome.focus && !outcome.search && !outcome.move_cursor_end);
        assert!(result.history_error.is_none());
        assert!(matches!(result.usage_result, Some(Ok(1))));
    }

    #[test]
    fn radial_completion_records_once_without_root_mutations() {
        use multi_launcher::commands::{QueryPolicy, VisibilityPolicy};
        let outcome = CommandOutcome { history: HistoryPolicy::Record,
            visibility: VisibilityPolicy::Hide, query: QueryPolicy::Set("replacement".into()),
            ..CommandOutcome::default() };
        let outcome = multi_launcher::commands::normalize_outcome_for_root_policy(
            outcome, multi_launcher::universal_actions::RootLauncherPolicy::PreserveOrdinaryState,
        );
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        let action = Action { label: "Snippet".into(), desc: "Snippet".into(), action: "snippet:run:test".into(), args: None };
        let receipt = bookkeep_action(Ok(outcome), action, "original query".into(), ActivationSource::RadialRelease, 10,
            |entry, limit| {
                assert_eq!(entry.query, "original query");
                assert_eq!(entry.source.as_deref(), Some("radial_release"));
                assert_eq!(limit, 10);
                Ok(())
            }, |key| { assert_eq!(key, "snippet:run:test"); Ok(1) });
        assert!(receipt.outcome.is_ok() && receipt.history_error.is_none());
        assert!(matches!(receipt.usage_result, Some(Ok(1))));
    }

    #[test]
    fn window_sheet_switch_only_accepts_entered_exact_native_handoff_with_retained_focus() {
        let target = ForegroundIdentity { hwnd: 42, process_id: 7, thread_id: 8 };
        let pending = SheetSwitch { target, gate: Arc::default() };
        assert!(!pending.accepts_deactivation(Some(target)));
        assert!(!pending.gate.claim(|| true));
        let issued = SheetSwitch { target, gate: Arc::default() };
        assert!(issued.gate.claim(|| true));
        assert!(issued.accepts_deactivation(Some(target)));
        assert!(issued.accepts_blur(false, true, Some(target)));
        assert!(!issued.accepts_blur(true, true, Some(target)));
        assert!(!issued.accepts_blur(false, false, Some(target)));
        assert!(!issued.accepts_deactivation(None));
        for other in [
            ForegroundIdentity { hwnd: 41, ..target },
            ForegroundIdentity { process_id: 9, ..target },
            ForegroundIdentity { thread_id: 10, ..target },
        ] {
            assert!(!issued.accepts_deactivation(Some(other)));
        }
    }

    #[test]
    fn window_sheet_close_focus_retirement_is_permanent_and_spares_direct_close() {
        use multi_launcher::window_catalog::{
            WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity,
        };
        use window_search::WindowInvocation;
        let admission = Arc::new(RestartAdmission::default());
        let descriptor = WindowDescriptor {
            title: "Editor".into(), hwnd: 42, pid: 7,
            executable: None, process_path: None, class_name: None,
        };
        use window_search::SheetRole::{Execute, Secondary};
        for (role, switch) in [
            (Some(Secondary), false), (Some(Execute), false), (None, false),
            (Some(Secondary), true), (Some(Execute), true), (None, true),
        ] {
            let sheet = role.is_some();
            let invocation = role.map_or(WindowInvocation::Search, WindowInvocation::sheet);
            let lease = invocation.focus_lease().cloned();
            let checked = multi_launcher::window_close::CheckedWindowClose {
                initiating: WindowNativeIdentity { hwnd: 1, pid: 2, tid: 3 },
                selected: WindowSwitchIdentity {
                    native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 },
                    descriptor: WindowTargetIdentity::from_descriptor(&descriptor),
                },
                published_title: descriptor.title.clone(),
                is_current: Arc::new(move || lease.as_ref().is_none_or(|lease| lease.load(Ordering::Acquire))),
            };
            let request = Request {
                action: Action {
                    label: if switch { "Switch to Editor" } else { "Close Editor" }.into(),
                    desc: "Windows".into(),
                    action: if switch { "window:switch:42" } else { "window:close:42" }.into(),
                    args: None,
                },
                history_label: None, query: "win Editor".into(), source: ActivationSource::Click,
                command: if switch {
                    RunCommand::WindowSwitch(multi_launcher::window_activation::CheckedWindowSwitch {
                        initiating: checked.initiating.clone(),
                        selected: checked.selected.clone(),
                        is_current: checked.is_current.clone(),
                    }, invocation)
                } else {
                    RunCommand::WindowClose(checked.clone(), invocation)
                },
                settings: Settings {
                    preserve_command: false, clear_query_after_run: false, hide_after_run: false,
                    history_limit: 10, enable_toasts: true, show_error_toasts: true,
                    show_inline_errors: true, toast_duration: 1.0, clipboard_modify_hide_after_apply: false,
                },
            };
            let stamp = Stamp {
                root: WindowId::from(1), generation: 1, visibility_revision: 1,
                query: request.query.clone(), focus: None,
            };
            let mut owner = ExternalLaunch::default();
            let ticket = owner.begin(&admission, stamp, &request).unwrap();
            assert!((checked.is_current)());
            assert!(!owner.defer_notes_wake_for_omni());
            owner.retire_focus_bound_effects();
            assert_eq!((checked.is_current)(), !sheet);
            owner.finish(ticket, request, WorkerResult {
                outcome: Ok(CommandOutcome::default()), history_error: None, usage_result: None,
            }).unwrap();
            assert_eq!((checked.is_current)(), !sheet);
        }
    }

    #[test]
    fn window_sheet_close_preserves_search_and_skips_primary_bookkeeping() {
        use multi_launcher::commands::{LauncherRunPreferences, ToastPolicy, VisibilityPolicy};
        use window_search::WindowInvocation;
        let action = Action {
            label: "Switch to Editor".into(), desc: "Windows".into(),
            action: "window:switch:42".into(), args: None,
        };
        let ordinary = CommandBus.complete_checked_window_close(
            42, &action, ActivationSource::Click, Ok(()),
            LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true },
        ).unwrap();
        assert_eq!(ordinary.history, HistoryPolicy::Record);
        assert_eq!(ordinary.visibility, VisibilityPolicy::Hide);
        assert_eq!(window_operation_outcome(&WindowInvocation::Search, ordinary.clone()), ordinary);
        let sheet = WindowInvocation::sheet(window_search::SheetRole::Secondary);
        let execute = WindowInvocation::sheet(window_search::SheetRole::Execute);
        assert_eq!(window_operation_outcome(&execute, ordinary.clone()), ordinary);
        let switched = CommandBus.complete_checked_window_switch(
            42, &action, ActivationSource::Click, Ok(()),
            LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: false },
        ).unwrap();
        assert_eq!(window_operation_outcome(&WindowInvocation::Search, switched.clone()), switched);
        assert_eq!(window_operation_outcome(&execute, switched.clone()), switched);
        assert_eq!(window_operation_outcome(&sheet, switched), CommandOutcome::default());
        let secondary = window_operation_outcome(&sheet, ordinary);
        assert_eq!(secondary, CommandOutcome::default());
        let result = bookkeep_action(
            Ok(secondary), action, "win Editor".into(), ActivationSource::Click, 10,
            |_, _| panic!("secondary Close recorded History"),
            |_| panic!("secondary Close recorded usage"),
        );
        assert!(result.outcome.is_ok());
        assert!(result.usage_result.is_none());
        let message = ToastPolicy::Info("Feedback".into());
        let feedback = window_operation_outcome(&sheet, CommandOutcome {
            toasts: vec![ToastPolicy::Launched("Editor".into()), message.clone()],
            ..CommandOutcome::default()
        });
        assert_eq!(feedback.toasts, [message]);
    }

    #[test]
    fn gesture_saved_worker_rejects_changed_or_ambiguous_persisted_action() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("actions.json");
        let action = Action {
            label: "Saved test app".into(),
            desc: "Original description".into(),
            action: r"C:\Apps\sample.exe".into(),
            args: Some(r#"--name "two words""#.into()),
        };
        let write = |rows: &[Action]| std::fs::write(&path, serde_json::to_vec(rows).unwrap()).unwrap();
        let canonical = std::slice::from_ref(&action);
        write(canonical);
        assert!(saved_catalog_matches(&path, canonical, &action));
        for changed in [
            Action { args: Some("--name changed".into()), ..action.clone() },
            Action { desc: "Changed description".into(), ..action.clone() },
        ] {
            write(&[changed]);
            assert!(!saved_catalog_matches(&path, canonical, &action));
        }
        let duplicated = [action.clone(), action.clone()];
        write(&duplicated);
        assert!(!saved_catalog_matches(&path, &duplicated, &action));
    }

    #[test]
    fn clipboard_visibility_keeps_inline_hide_and_captures_named_policy() {
        use multi_launcher::clipboard_modify::parser::ClipboardModifyIntent;
        assert!(super::clipboard_modify_hide(&ClipboardModifyIntent::Stages(vec![]), false));
        let named = ClipboardModifyIntent::ApplyTemplate { name: "example".into() };
        let captured = super::clipboard_modify_hide(&named, true);
        assert!(captured);
        assert!(!super::clipboard_modify_hide(&named, false));
        assert!(!super::clipboard_modify_hide(&ClipboardModifyIntent::ApplySavedPipeline { name: "example".into() }, false));
    }

    #[test]
    fn todo_replace_retries_keep_one_claim_but_recheck_authority() {
        let checked = AtomicBool::new(false);
        let entered = AtomicBool::new(false);
        let current = AtomicBool::new(true);
        let claims = std::cell::Cell::new(0);
        let check = || todo_effect_current(&checked, &entered,
            || current.load(Ordering::Acquire),
            || { claims.set(claims.get() + 1); true });
        assert!(check()); // initial source admission
        assert!(check()); // first replace
        assert!(check()); // retry after a sharing violation
        assert_eq!(claims.get(), 1);
        current.store(false, Ordering::Release);
        assert!(!check());
        assert_eq!(claims.get(), 1);
    }

    #[test]
    fn notes_wake_waits_for_exact_omni_settlement_without_revoking_lease() {
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let mut owner = ExternalLaunch::default();
        assert!(!owner.defer_notes_wake_for_omni());
        owner.pending = Some(Pending {
            guard_catalog: None,
            ticket: 1,
            stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "o".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false, virtual_desktop_effect: false, process_switch: false, dashboard_process_handoff: None, dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false, system_search_effect: false, keys_effect: false, media_effect: false, dashboard_media_effect: false, task_manager_effect: false, provider_copy: false, timestamp_copy: false, clipboard_effect: false,
            clipboard_lease: None, focus_guard: None, query_guard: None, snippet_effect: false,
            omni_lease: Some(lease.clone()), omni_gate: Some(Arc::new(EffectGate::default())), omni_category_effect: true, query_retire_lease: false, shell_handoff: false, history_effect: false,
        });
        assert!(owner.defer_notes_wake_for_omni());
        assert!(owner.defer_notes_wake_for_omni());
        assert!(!owner.take_deferred_notes_wake());
        assert!(lease.load(Ordering::Acquire));
        owner.retire_omni();
        assert!(!lease.load(Ordering::Acquire));
        owner.pending.take();
        assert!(owner.take_deferred_notes_wake());
        assert!(!owner.take_deferred_notes_wake());
    }

    #[test]
    fn timer_retirement_revokes_liveness_after_claim_without_deferring_notes() {
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            guard_catalog: None,
            ticket: 1,
            stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "timer add 5m".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false, virtual_desktop_effect: false, process_switch: false, dashboard_process_handoff: None, dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false, system_search_effect: false, keys_effect: false, media_effect: false, dashboard_media_effect: false, task_manager_effect: false, provider_copy: false, timestamp_copy: false, clipboard_effect: false,
            clipboard_lease: None, focus_guard: None, query_guard: None, snippet_effect: false,
            omni_lease: Some(lease.clone()), omni_gate: Some(gate.clone()), omni_category_effect: false, query_retire_lease: true, shell_handoff: false, history_effect: false,
        });
        assert!(!owner.defer_notes_wake_for_omni());
        owner.retire_omni_categories_before_effect();
        assert!(lease.load(Ordering::Acquire));
        owner.retire_timer_before_effect();
        assert!(!lease.load(Ordering::Acquire));
        assert_eq!(gate.0.load(Ordering::Acquire), EFFECT_REVOKED);
        let entered = Arc::new(EffectGate::default());
        assert!(claim_omni_effect(&entered, || true));
        let lease = Arc::new(AtomicBool::new(true));
        let pending = owner.pending.as_mut().unwrap();
        pending.omni_gate = Some(entered.clone());
        pending.omni_lease = Some(lease.clone());
        owner.retire_timer_before_effect();
        assert!(!lease.load(Ordering::Acquire));
        assert_eq!(entered.0.load(Ordering::Acquire), EFFECT_ENTERED);
    }

    #[::core::prelude::v1::test]
    fn dashboard_system_settlement_requires_exact_successful_presentation() {
        assert!(dashboard_system_settlement_current(true, true, true, true, false));
        assert!(!dashboard_system_settlement_current(false, true, true, true, false));
        assert!(!dashboard_system_settlement_current(true, false, true, true, false));
        assert!(!dashboard_system_settlement_current(true, true, false, true, false));
        assert!(!dashboard_system_settlement_current(true, true, true, false, false));
        assert!(!dashboard_system_settlement_current(true, true, true, true, true));
    }

    #[test]
    fn os_deactivation_preserves_only_entered_shell_handoff() {
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            guard_catalog: None,
            ticket: 1, stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "tmp new".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false, virtual_desktop_effect: false, process_switch: false, dashboard_process_handoff: None, dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false, system_search_effect: false, keys_effect: false, media_effect: false, dashboard_media_effect: false, task_manager_effect: false, provider_copy: false, timestamp_copy: false, clipboard_effect: false,
            clipboard_lease: None, focus_guard: None, query_guard: None, snippet_effect: false,
            omni_lease: Some(lease.clone()), omni_gate: Some(gate.clone()), omni_category_effect: false,
            query_retire_lease: true, shell_handoff: true, history_effect: false,
        });
        owner.retire_on_os_deactivation();
        assert!(!lease.load(Ordering::Acquire));
        assert_eq!(gate.0.load(Ordering::Acquire), EFFECT_REVOKED);
        let entered = Arc::new(EffectGate::default());
        assert!(claim_omni_effect(&entered, || true));
        let live = Arc::new(AtomicBool::new(true));
        let pending = owner.pending.as_mut().unwrap();
        pending.omni_gate = Some(entered.clone()); pending.omni_lease = Some(live.clone());
        owner.retire_on_os_deactivation();
        assert!(live.load(Ordering::Acquire));
        owner.retire_timer_before_effect();
        assert!(!live.load(Ordering::Acquire));
        let timer_live = Arc::new(AtomicBool::new(true));
        let pending = owner.pending.as_mut().unwrap();
        pending.shell_handoff = false; pending.omni_lease = Some(timer_live.clone());
        owner.retire_on_os_deactivation();
        assert!(!timer_live.load(Ordering::Acquire));
    }

    #[test]
    fn history_publication_revokes_only_unentered_history_effect() {
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            guard_catalog: None,
            ticket: 1, stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "hi".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false, virtual_desktop_effect: false, process_switch: false, dashboard_process_handoff: None, dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false, system_search_effect: false, keys_effect: false, media_effect: false, dashboard_media_effect: false, task_manager_effect: false, provider_copy: false, timestamp_copy: false, clipboard_effect: false,
            clipboard_lease: None, focus_guard: None, query_guard: None, snippet_effect: false,
            omni_lease: Some(lease.clone()), omni_gate: Some(gate.clone()), omni_category_effect: true,
            query_retire_lease: false, shell_handoff: true, history_effect: true,
        });
        owner.retire_history_before_effect();
        assert!(!lease.load(Ordering::Acquire));
        let entered = Arc::new(EffectGate::default()); assert!(claim_omni_effect(&entered, || true));
        let live = Arc::new(AtomicBool::new(true));
        let pending = owner.pending.as_mut().unwrap(); pending.omni_gate = Some(entered); pending.omni_lease = Some(live.clone());
        owner.retire_history_before_effect();
        assert!(live.load(Ordering::Acquire));
        let pending = owner.pending.as_mut().unwrap(); pending.history_effect = false;
        let unrelated = Arc::new(EffectGate::default()); pending.omni_gate = Some(unrelated.clone());
        owner.retire_history_before_effect();
        assert!(live.load(Ordering::Acquire));
        assert_eq!(unrelated.0.load(Ordering::Acquire), EFFECT_PENDING);
    }

    #[test]
    fn saved_association_dispatch_forwards_exact_url_and_rejects_changed_action() {
        let action = multi_launcher::actions::Action { label: "site".into(), desc: "saved".into(), action: "https://example.com/path".into(), args: None };
        let command = super::saved_url(&action).unwrap();
        let calls = std::cell::RefCell::new(Vec::new());
        super::checked_saved_association_with(super::AssociationKind::SavedUrl, &action, &command,
            |target| { calls.borrow_mut().push(target.to_owned()); Ok(()) }, |_| panic!("shortcut invoked")).unwrap();
        assert_eq!(*calls.borrow(), vec![action.action.clone()]);
        let mut changed = action.clone(); changed.action.push_str("/changed");
        assert!(super::checked_saved_association_with(super::AssociationKind::SavedUrl, &changed, &command,
            |_| panic!("stale association invoked"), |_| panic!("shortcut invoked")).is_err());
    }

    #[test]
    fn category_retirement_preserves_direct_and_entered_effects() {
        let admission = Arc::new(RestartAdmission::default());
        let lease = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let mut owner = ExternalLaunch::default();
        owner.pending = Some(Pending {
            guard_catalog: None,
            ticket: 1,
            stamp: Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "tmp list".into(), focus: None },
            permit: admission.admit().unwrap(), window_catalog: false, dashboard_window_effect: false, virtual_desktop_effect: false, process_switch: false, dashboard_process_handoff: None, dashboard_window_handoff: None, gesture_window_handoff: None, sheet_switch: None, process_kill: false, dashboard_layout_effect: false, system_search_effect: false, keys_effect: false, media_effect: false, dashboard_media_effect: false, task_manager_effect: false, provider_copy: false, timestamp_copy: false, clipboard_effect: false,
            clipboard_lease: None, focus_guard: None, query_guard: None, snippet_effect: false,
            omni_lease: Some(lease.clone()), omni_gate: Some(gate.clone()), omni_category_effect: false, query_retire_lease: false, shell_handoff: false, history_effect: false,
        });
        owner.retire_omni_categories_before_effect();
        assert!(lease.load(Ordering::Acquire));
        assert_eq!(gate.0.load(Ordering::Acquire), EFFECT_PENDING);
        owner.pending.as_mut().unwrap().omni_category_effect = true;
        owner.retire_omni_categories_before_effect();
        assert!(!lease.load(Ordering::Acquire));
        assert_eq!(gate.0.load(Ordering::Acquire), EFFECT_REVOKED);
        let entered = Arc::new(EffectGate::default());
        assert!(claim_omni_effect(&entered, || true));
        let lease = Arc::new(AtomicBool::new(true));
        let pending = owner.pending.as_mut().unwrap();
        pending.omni_gate = Some(entered.clone()); pending.omni_lease = Some(lease.clone());
        owner.retire_omni_categories_before_effect();
        assert!(lease.load(Ordering::Acquire));
        assert_eq!(entered.0.load(Ordering::Acquire), EFFECT_ENTERED);
    }

    #[test]
    fn omni_final_effect_rechecks_current_and_marks_only_entered_calls() {
        let gate = EffectGate::default();
        let current = AtomicBool::new(true);
        let calls = std::cell::Cell::new(0);
        let run = |revoke: bool| {
            if revoke { current.store(false, Ordering::Release); }
            if claim_omni_effect(&gate, || current.load(Ordering::Acquire)) {
                calls.set(calls.get() + 1);
            }
        };
        run(true);
        assert_eq!(calls.get(), 0);
        assert_eq!(gate.0.load(Ordering::Acquire), EFFECT_PENDING);
        current.store(true, Ordering::Release);
        run(false);
        assert_eq!(calls.get(), 1);
        assert_eq!(gate.0.load(Ordering::Acquire), EFFECT_ENTERED);
        assert!(!gate.revoke_pending());
        assert!(!claim_omni_effect(&gate, || true));
    }

    #[test]
    fn omni_effect_cannot_enter_after_completed_revocation() {
        let gate = EffectGate::default();
        assert!(!claim_omni_effect(&gate, || { assert!(gate.revoke_pending()); true }));
        assert_eq!(gate.0.load(Ordering::Acquire), EFFECT_REVOKED);
        assert!(!claim_omni_effect(&gate, || true));
    }

    #[test]
    fn auxiliary_clipboard_reservation_is_exclusive_and_exactly_retired() {
        let mut owner = ExternalLaunch::default();
        let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let other = Arc::new(std::sync::atomic::AtomicBool::new(true));
        assert!(owner.begin_auxiliary_effect(first.clone(), true));
        assert!(owner.clipboard_effect_pending());
        assert!(!owner.begin_auxiliary_effect(other.clone(), true));
        owner.finish_auxiliary_effect(&other);
        assert!(owner.clipboard_effect_pending());
        owner.retire_focus_bound_effects();
        assert!(!first.load(Ordering::Acquire));
        assert!(owner.clipboard_effect_pending());
        owner.finish_auxiliary_effect(&first);
        assert!(!owner.clipboard_effect_pending());
    }

    #[test]
    fn usage_repair_gate_serializes_all_usage_writers_until_matching_receipt() {
        let action = |key: &str| multi_launcher::actions::Action {
            label: key.to_owned(),
            desc: String::new(),
            action: key.to_owned(),
            args: None,
        };
        let request = |key: &str| Request {
            action: action(key),
            history_label: None,
            command: RunCommand::Copy("value".into()),
            query: "q".into(),
            source: ActivationSource::Click,
            settings: Settings {
                preserve_command: false,
                clear_query_after_run: false,
                hide_after_run: false,
                history_limit: 10,
                enable_toasts: true,
                show_error_toasts: true,
                show_inline_errors: true,
                toast_duration: 1.0,
                clipboard_modify_hide_after_apply: false,
            },
        };
        let stamp = |_key: &str| Stamp {
            root: WindowId::from(1),
            generation: 1,
            visibility_revision: 1,
            query: "q".into(),
            focus: None,
        };
        let admission = Arc::new(RestartAdmission::default());
        let mut owner = ExternalLaunch::default();

        let pending = owner.begin(&admission, stamp("old"), &request("old")).unwrap();
        assert!(owner.begin_usage_repair().is_none());
        let _ = owner.finish(
            pending,
            request("old"),
            WorkerResult {
                outcome: Ok(CommandOutcome::default()),
                history_error: None,
                usage_result: None,
            },
        );

        let repair = owner.begin_usage_repair().unwrap();
        assert!(owner.usage_repair_pending());
        for key in [
            "C:/repaired.exe",
            "folder:add:docs",
            "bookmark:remove:https://example.test",
        ] {
            let request = request(key);
            assert!(owner.begin(&admission, stamp(key), &request).is_none());
        }

        owner.finish_usage_repair(repair + 1);
        assert!(owner.usage_repair_pending());
        let blocked = request("folder:add:docs");
        assert!(owner.begin(&admission, stamp("folder:add:docs"), &blocked).is_none());
        owner.finish_usage_repair(repair);
        assert!(!owner.usage_repair_pending());
        let allowed = request("bookmark:add:https://example.test");
        assert!(owner.begin(&admission, stamp("bookmark:add:https://example.test"), &allowed).is_some());
    }

    #[test]
    fn precommitted_history_clear_records_usage_without_reappending() {
        let action = multi_launcher::plugins::history::clear_action("hi clear").unwrap();
        let preferences = multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: true, hide_after_run: false, refocus: true };
        let outcome = CommandBus.complete_checked_history_clear(&action, ActivationSource::Enter, preferences, Ok(()));
        let guard = OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)), effect_gate: Arc::new(EffectGate::default()),
            visibility: super::super::RootVisibility::new(), revision: 0,
            native: super::super::NativeWindow { identity: super::super::ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } },
            admission: Arc::new(super::super::RestartAdmission::default()),
        };
        let request = Request { action: action.clone(), history_label: None, command: RunCommand::HistoryClear { snapshot: Arc::new(Default::default()), guard },
            query: "hi clear".into(), source: ActivationSource::Enter,
            settings: Settings { preserve_command: false, clear_query_after_run: true, hide_after_run: false, history_limit: 10, enable_toasts: true, show_error_toasts: true, show_inline_errors: true, toast_duration: 1.0, clipboard_modify_hide_after_apply: true } };
        let result = bookkeep(outcome, &request, |_, _| panic!("History was already committed"), |key| { assert_eq!(key, "history:clear"); Ok(1) });
        assert!(result.outcome.is_ok()); assert!(result.history_error.is_none()); assert!(matches!(result.usage_result, Some(Ok(1))));
    }

    #[test]
    fn clipboard_execute_success_uses_canonical_history_and_requested_visibility() {
        use multi_launcher::commands::{QueryPolicy, VisibilityPolicy};
        use multi_launcher::clipboard_modify::parser::ClipboardModifyIntent;
        let catalog = Arc::new(multi_launcher::clipboard_modify::defaults::default_catalog());
        let action = multi_launcher::plugins::clipboard_modify::search_with_catalog("cm uppercase", &catalog).remove(0);
        let request = Request {
            action: action.clone(), history_label: None,
            command: RunCommand::ClipboardExecute {
                intent: ClipboardModifyIntent::Stages(vec![]), catalog,
                canonical: "cm uppercase".into(), hide: true,
                current: Arc::new(|| true), lease: Arc::new(std::sync::atomic::AtomicBool::new(true)), gesture: None,
            },
            query: "CM UPPERCASE -id:other".into(), source: ActivationSource::Click,
            settings: Settings { preserve_command: false, clear_query_after_run: false, hide_after_run: false, history_limit: 10, enable_toasts: true, show_error_toasts: true, show_inline_errors: true, toast_duration: 1.0, clipboard_modify_hide_after_apply: true },
        };
        let hidden = clipboard_execute_outcome(Ok(true), &action.label, true).unwrap();
        assert_eq!(hidden.query, QueryPolicy::Keep);
        assert_eq!(hidden.visibility, VisibilityPolicy::Hide);
        assert!(!hidden.focus);
        let visible = clipboard_execute_outcome(Ok(true), &action.label, false).unwrap();
        assert_eq!(visible.visibility, VisibilityPolicy::Keep);
        assert!(visible.focus && visible.move_cursor_end);
        let recorded = bookkeep(Ok(hidden), &request, |entry, _| {
            assert_eq!(entry.query, "cm uppercase");
            assert_eq!(entry.action, action);
            assert_eq!(entry.source.as_deref(), Some(request.source.label()));
            Ok(())
        }, |key| { assert_eq!(key, "clipboard_modify:execute"); Ok(1) });
        assert!(matches!(recorded.usage_result, Some(Ok(1))));
        assert!(clipboard_execute_outcome(Ok(false), "ignored", true).is_err());
    }

    #[test]
    fn clipboard_undo_outcome_preserves_search_and_skips_bookkeeping() {
        use multi_launcher::commands::{QueryPolicy, ResultsPolicy, ToastPolicy, VisibilityPolicy};
        let request = Request {
            action: multi_launcher::plugins::clipboard_modify::bare_undo_action("cm undo").unwrap(),
            history_label: None,
            command: RunCommand::ClipboardUndo(Arc::new(|| true), Arc::new(std::sync::atomic::AtomicBool::new(true)), None),
            query: "cm undo".into(), source: ActivationSource::Enter,
            settings: Settings { preserve_command: false, clear_query_after_run: true, hide_after_run: false, history_limit: 10, enable_toasts: true, show_error_toasts: true, show_inline_errors: true, toast_duration: 1.0, clipboard_modify_hide_after_apply: true },
        };
        let outcome = clipboard_undo_outcome(Ok(true)).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.results, ResultsPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
        assert_eq!(outcome.toasts, vec![ToastPolicy::Success("Undid Clipboard Modify".into())]);
        assert!(!outcome.move_cursor_end);
        let receipt = bookkeep(Ok(outcome), &request, |_, _| panic!("history"), |_| panic!("usage"));
        assert!(receipt.usage_result.is_none());
        assert!(clipboard_undo_outcome(Ok(false)).is_err());
        let admission = Arc::new(RestartAdmission::default());
        let mut owner = ExternalLaunch::default();
        let stamp = Stamp { root: WindowId::from(1), generation: 1, visibility_revision: 1, query: "cm undo".into(), focus: None };
        let ticket = owner.begin(&admission, stamp, &request).unwrap();
        assert!(owner.clipboard_effect_pending());
        owner.retire_clipboard_effect();
        let RunCommand::ClipboardUndo(_, lease, _) = &request.command else { unreachable!() };
        assert!(!lease.load(Ordering::Acquire));
        assert!(owner.finish(ticket + 1, request.clone(), WorkerResult { outcome: clipboard_undo_outcome(Ok(false)), history_error: None, usage_result: None }).is_none());
        assert!(owner.clipboard_effect_pending());
        assert!(owner.finish(ticket, request, WorkerResult { outcome: clipboard_undo_outcome(Ok(false)), history_error: None, usage_result: None }).is_some());
        assert!(!owner.clipboard_effect_pending());
    }

    #[test]
    fn window_switch_receipt_separates_success_and_failure_foreground_ownership() {
        let root = ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 };
        let target = ForegroundIdentity { hwnd: 4, process_id: 5, thread_id: 6 };
        let other = ForegroundIdentity { hwnd: 7, ..target };
        assert!(switch_receipt_foreground_current(true, true, Some(target), root, target, false));
        assert!(!switch_receipt_foreground_current(true, true, Some(root), root, target, true));
        assert!(switch_receipt_foreground_current(false, true, Some(root), root, target, true));
        assert!(!switch_receipt_foreground_current(false, true, Some(other), root, target, true));
        assert!(!switch_receipt_foreground_current(true, false, Some(target), root, target, false));
    }

    #[::core::prelude::v1::test]
    fn successful_window_hosted_receipts_cannot_settle_on_returned_root() {
        assert!(!virtual_desktop_local_receipt_current(true, true, true, true));
        assert!(virtual_desktop_local_receipt_current(false, true, true, true));
        assert!(virtual_desktop_local_receipt_current(true, true, false, true));
        assert!(!virtual_desktop_local_receipt_current(false, true, true, false));
    }

    #[::core::prelude::v1::test]
    fn empty_desktop_switch_settles_only_its_entered_current_effect() {
        assert!(gesture_desktop_terminal_current(true, true, true, true));
        assert!(!gesture_desktop_terminal_current(false, true, true, true));
        assert!(!gesture_desktop_terminal_current(true, false, true, true));
        assert!(!gesture_desktop_terminal_current(true, true, false, true));
        assert!(!gesture_desktop_terminal_current(true, true, true, false));
    }

    #[::core::prelude::v1::test]
    fn settled_mutation_refreshes_the_current_eligible_visible_query() {
        assert_eq!(virtual_desktop_mutation_settlement(true, true, true, true), MutationSettlement::Refresh);
        // A different bounded query can also contain a pre-mutation snapshot.
        let current = multi_launcher::plugins::virtual_desktop::VirtualDesktopPlugin::is_bounded_search("vd current");
        assert_eq!(virtual_desktop_mutation_settlement(true, true, current, true), MutationSettlement::Refresh);
        assert_eq!(virtual_desktop_mutation_settlement(true, true, true, false), MutationSettlement::Retire);
        assert_eq!(virtual_desktop_mutation_settlement(true, false, true, true), MutationSettlement::Unchanged);
        assert_eq!(virtual_desktop_mutation_settlement(true, true, false, true), MutationSettlement::Unchanged);
        assert_eq!(virtual_desktop_mutation_settlement(false, true, true, true), MutationSettlement::Unchanged);
    }

    #[test]
    fn base_convert_copy_preserves_literal_spaces_and_unicode() {
        use multi_launcher::plugin::Plugin;
        let query = "CONVERT 20436166c3a920 hex to text";
        let action = multi_launcher::plugins::base_convert::BaseConvertPlugin
            .search(query)
            .remove(0);
        let text = super::super::base_convert_search::classify("base_convert", &action).unwrap();
        let settings = Settings {
            preserve_command: false,
            clear_query_after_run: false,
            hide_after_run: false,
            history_limit: 10,
            enable_toasts: true,
            show_error_toasts: true,
            show_inline_errors: true,
            toast_duration: 1.0, clipboard_modify_hide_after_apply: true,
        };
        let request = Request {
            history_label: None,
            action: action.clone(),
            command: RunCommand::Copy(text),
            query: query.into(),
            source: ActivationSource::Click,
            settings: settings.clone(),
        };
        let mut host = Host {
            settings,
            association: None,
            query: query.into(),
        };
        let mut copied = None;
        let outcome = execute_request(&request, &mut host, |text| {
            copied = Some(text.to_owned());
            Ok(())
        }).unwrap();
        assert_eq!(copied.as_deref(), Some(" Café "));
        assert!(matches!(
            &outcome.toasts[0],
            multi_launcher::commands::ToastPolicy::Copied(_)
        ));
        let mut history = None;
        let result = bookkeep(Ok(outcome), &request, |entry, _| {
            history = Some(entry);
            Ok(())
        }, |_| Ok(1));
        assert!(result.outcome.is_ok());
        assert_eq!(history.unwrap().action, action);
    }

    #[test]
    fn date_copy_uses_exact_published_text_and_diagnostics_never_copy() {
        use crate::gpui_frontend::date_search::{DateRoute, classify};
        let settings = Settings {
            preserve_command: false,
            clear_query_after_run: false,
            hide_after_run: false,
            history_limit: 10,
            enable_toasts: true,
            show_error_toasts: true,
            show_inline_errors: true,
            toast_duration: 1.0, clipboard_modify_hide_after_apply: true,
        };
        let query = "date 1 month after 2026-01-31";
        let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let action = multi_launcher::plugins::date_arithmetic::DateArithmeticPlugin
            .search_with_reference(query, now)
            .remove(0);
        assert_eq!(action.action, "clipboard:2026-02-28");
        assert_ne!(action.label, "2026-02-28");
        let route = classify("date_arithmetic", &action).unwrap();
        let mut request = Request {
            history_label: None,
            action: action.clone(),
            command: match route {
                DateRoute::Copy(text) => RunCommand::Copy(text),
                DateRoute::Diagnostic(message) => RunCommand::Diagnostic { kind: DiagnosticKind::Date, message },
            },
            query: query.into(),
            source: ActivationSource::Enter,
            settings: settings.clone(),
        };
        let mut host = Host {
            settings,
            association: None,
            query: request.query.clone(),
        };
        let mut copied = Vec::new();
        let outcome = execute_request(&request, &mut host, |text| {
            copied.push(text.to_owned());
            Ok(())
        }).unwrap();
        assert_eq!(copied, ["2026-02-28"]);
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert!(matches!(&outcome.toasts[0], multi_launcher::commands::ToastPolicy::Copied(_)));
        let mut recorded = None;
        let mut usage_key = None;
        let result = bookkeep(Ok(outcome), &request, |entry, limit| {
            assert_eq!(limit, 10);
            recorded = Some(entry);
            Ok(())
        }, |key| {
            usage_key = Some(key.to_owned());
            Ok(1)
        });
        assert!(result.outcome.is_ok());
        let recorded = recorded.unwrap();
        assert_eq!(recorded.action, action);
        assert_eq!(recorded.query, query);
        assert_eq!(recorded.source.as_deref(), Some("enter"));
        assert_eq!(usage_key.as_deref(), Some("clipboard:2026-02-28"));

        let error = execute_request(&request, &mut host, |_| anyhow::bail!("clipboard unavailable"))
            .unwrap_err();
        assert!(error.message.contains("clipboard unavailable"));
        request.command = RunCommand::Diagnostic { kind: DiagnosticKind::Date, message: "bad date".into() };
        let error = execute_request(&request, &mut host, |_| panic!("diagnostic copied")).unwrap_err();
        assert_eq!(error.message, "bad date");
        let result = bookkeep(
            Err(error),
            &request,
            |_, _| panic!("diagnostic history"),
            |_| panic!("diagnostic usage"),
        );
        assert!(result.outcome.is_err());
        request.command = RunCommand::Diagnostic {
            kind: DiagnosticKind::Unit,
            message: "Cannot convert length to mass".into(),
        };
        let error = execute_request(&request, &mut host, |_| panic!("unit diagnostic copied"))
            .unwrap_err();
        assert_eq!(error.domain, "unit_convert");
        assert_eq!(error.message, "Cannot convert length to mass");
        let result = bookkeep(
            Err(error), &request,
            |_, _| panic!("unit diagnostic history"),
            |_| panic!("unit diagnostic usage"),
        );
        assert!(result.outcome.is_err());
    }

    #[test]
    fn provider_paths_allow_directory_roots_and_require_literal_url_authority() {
        use super::{AssociationKind, association_command, ordinary_executable, ordinary_path};
        assert!(ordinary_path(r"C:\", false));
        assert!(ordinary_path(r"\", false));
        assert!(ordinary_path("/", false));
        assert!(!ordinary_path("C:", false));
        assert!(!ordinary_path(r"\\server", false));
        assert!(ordinary_path(r"\\server\share", false));
        assert!(!ordinary_executable(r"C:\"));
        assert!(!ordinary_executable(r"\\server\share"));
        let mut action = Action {
            label: "URL".into(),
            desc: "Bookmark".into(),
            action: "HTTPS://example.com/x".into(),
            args: None,
        };
        assert!(association_command(AssociationKind::Bookmark, &action).is_some());
        for invalid in [
            "https:example.com",
            "https:///example.com",
            "https:////example.com",
            "https://",
        ] {
            action.action = invalid.into();
            assert!(
                association_command(AssociationKind::Bookmark, &action).is_none(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn saved_url_association_forwards_literal_and_rejects_invalid_shapes() {
        use super::{checked_saved_url_with, saved_url};
        let mut action = Action {
            label: "URL".into(), desc: String::new(),
            action: "HTTPS://Example.COM:443/a.exe?q=Mixed%2fValue#Part".into(),
            args: Some(" \t".into()),
        };
        let command = saved_url(&action).expect("valid literal URL");
        let mut calls = Vec::new();
        checked_saved_url_with(&action, &command, |target| { calls.push(target.to_owned()); Ok(()) }).unwrap();
        assert_eq!(calls, [action.action.clone()]);
        action.args = Some("--extra".into());
        assert!(saved_url(&action).is_none());
        assert!(checked_saved_url_with(&action, &command, |_| panic!("invalid URL launched")).is_err());
        action.args = None;
        for invalid in ["https:example.com", "https:///example.com", "https://", "https://example.com/a b", "https://example.com/\\path", "https://example.com/%", "https://example.com/%2X", "https://example.com/a\"b", "https://user@@example.com/", "ftp://example.com", "https://example.com/\n"] {
            action.action = invalid.into();
            assert!(saved_url(&action).is_none(), "{invalid:?}");
        }
        action.action = "http://127.0.0.1:8123/a%2Fb".into();
        assert!(saved_url(&action).is_some());
    }

    #[test]
    fn document_extension_rule_preserves_final_leaf_and_leading_dot() {
        for path in [r"C:\Docs\a.TXT", "C:/Docs/a.rtf", r"C:\Docs\a.pdf", r"C:\Docs\a.docx", r"C:\Docs\a.xlsx", r"C:\Docs\a.pptx", r"C:\Docs\.txt"] {
            assert!(super::document_extension_supported(path), "{path}");
        }
        for path in [r"C:\Docs.txt\item", r"C:\Docs\a.txt.exe", r"C:\Docs\a", r"C:\Docs\a.", r"C:\Docs\a.lnk"] {
            assert!(!super::document_extension_supported(path), "{path}");
        }
    }

    #[::core::prelude::v1::test]
    fn saved_search_document_extensions_do_not_change_other_classifiers() {
        use super::{document_external, document_extension_supported, saved_document, saved_search_document,
            search_document_external};
        for path in [r"C:\Docs\Résumé.CsV", r"C:\Docs\table.TSV", "notes.MD", r"..\Notes\guide.MarkDown"] {
            let mut action = Action { label: "Document".into(), desc: String::new(), action: path.into(), args: None };
            let parsed = multi_launcher::commands::parse_action(&action).unwrap();
            assert!(search_document_external(&action, &parsed).is_some(), "{path}");
            assert_eq!(saved_search_document(&action).unwrap().target, path);
            assert!(document_external(&action, &parsed).is_none());
            assert!(saved_document(&action).is_none());
            assert!(!document_extension_supported(path));
            for args in ["", "  ", "--argument"] {
                action.args = Some(args.into());
                assert!(saved_search_document(&action).is_none(), "{path} {args:?}");
            }
        }
        for path in [r"C:\Docs.csv\item", r"C:\Docs\item.csv.exe", r"C:\Docs\item.md.lnk",
            r"C:\Docs\item.md\", r"C:\Docs\item.tsv:stream", "https://example.com/item.md",
            "file:///item.csv", "shell:item.markdown", r"\\?\C:\Docs\item.md", r"\\server\share\item.md"] {
            let action = Action { label: "Document".into(), desc: String::new(), action: path.into(), args: None };
            assert!(saved_search_document(&action).is_none(), "{path}");
        }
    }

    #[::core::prelude::v1::test]
    fn saved_search_documents_recheck_exact_command_and_regular_file() {
        use super::{checked_document_association_with, launch_saved_document_if_current, saved_search_document};
        let dir = tempfile::tempdir().unwrap();
        for extension in ["csv", "tsv", "md", "markdown"] {
            let path = dir.path().join(format!("Document.{extension}"));
            std::fs::write(&path, b"document").unwrap();
            let action = Action { label: "Document".into(), desc: String::new(),
                action: path.to_str().unwrap().into(), args: None };
            let command = saved_search_document(&action).unwrap();
            let mut forwarded = Vec::new();
            checked_document_association_with(&action, &command, |target| {
                forwarded.push(target.to_owned());
                Ok(())
            }).unwrap();
            assert_eq!(forwarded, [action.action.clone()]);
            let mut changed = command.clone();
            changed.args = Some("--argument".into());
            assert!(checked_document_association_with(&action, &changed, |_| panic!("changed command launched")).is_err());
            assert!(checked_document_association_with(&action, &command, |target|
                launch_saved_document_if_current(target, None, || false)).is_err());
            std::fs::remove_file(&path).unwrap();
            assert!(checked_document_association_with(&action, &command, |_| panic!("missing file launched")).is_err());
            std::fs::create_dir(&path).unwrap();
            assert!(checked_document_association_with(&action, &command, |_| panic!("directory launched")).is_err());
        }
    }

    #[test]
    fn dashboard_weather_association_preserves_history_and_checked_transport() {
        use multi_launcher::dashboard::widgets::WeatherSiteConfig;
        for (url, transport) in [
            (None, "https://www.google.com/search?q=weather+S%C3%A3o%20Paulo"),
            (Some("HTTPS://Example.COM:443/a?q=New%20York%2f"), "HTTPS://Example.COM:443/a?q=New%20York%2f"),
        ] {
            let projected = WeatherSiteConfig {
                location: Some("São Paulo".into()), url: url.map(str::to_owned),
            }.widget_action(None);
            let action = &projected.action;
            let command = ExternalCommand { target: action.action.clone(), args: None, namespace: None };
            let gate = EffectGate::default();
            let live = std::cell::Cell::new(true);
            let mut calls = Vec::new();
            let mut attempt = |retire: bool| dashboard_weather_with(action, action, &command,
                || gate.claim(|| live.get()),
                |target, verify| {
                    live.set(!retire);
                    anyhow::ensure!(verify(), "stale");
                    calls.push(target.to_owned());
                    Ok(())
                });
            assert!(attempt(true).is_err());
            assert!(!gate.is_entered());
            attempt(false).unwrap();
            assert!(attempt(false).is_err());
            assert_eq!(calls, [transport]);
            assert_eq!(action.action, url.unwrap_or("https://www.google.com/search?q=weather+São Paulo"));
            assert_eq!(projected.query_override.as_deref(), Some("weather São Paulo"));
        }
    }

    #[test]
    fn dashboard_weather_rejects_non_http_changed_and_malformed_actions_before_launch() {
        let mut action = Action { label: "Weather: here".into(), desc: "Weather".into(), action: String::new(), args: None };
        let reject = |action: &Action, expected: &Action, command: &ExternalCommand| {
            assert!(dashboard_weather_with(action, expected, command, || panic!("invalid claim"),
                |_, _| panic!("invalid shell target")).is_err());
        };
        for raw in ["", "queryexec:danger", "file:///a.txt", r"C:\a.exe", "https:///path", "https://example.invalid/%ZZ", "https://example.invalid/\n"] {
            action.action = raw.into();
            reject(&action, &action, &ExternalCommand { target: raw.into(), args: None, namespace: None });
        }
        action.action = "https://example.invalid/".into();
        let mut command = ExternalCommand { target: action.action.clone(), args: None, namespace: None };
        let mut changed = action.clone();
        changed.label.push('x');
        reject(&action, &changed, &command);
        command.target.push('x');
        reject(&action, &action, &command);
        command.target = action.action.clone();
        command.args = Some("--unexpected".into());
        reject(&action, &action, &command);
    }

    #[cfg(windows)]
    #[test]
    fn dashboard_frequent_associations_require_current_rank_and_handoff_literal_once() {
        use crate::gpui_frontend::dashboard::SavedActionKind;
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("Café witness");
        std::fs::create_dir(&folder).unwrap();
        for (kind, raw) in [
            (SavedActionKind::Url, "http://127.0.0.1:38123/fixture%20path?probe=Mixed%2fValue"),
            (SavedActionKind::Folder, folder.to_str().unwrap()),
        ] {
            let action = Action {
                label: "Frequent alias".into(), desc: "Original".into(),
                action: raw.into(), args: Some("  ".into()),
            };
            let command = match kind {
                SavedActionKind::Url => super::saved_url(&action),
                SavedActionKind::Folder => crate::gpui_frontend::saved_folder::candidate(&action),
                SavedActionKind::Application => unreachable!(),
            }.unwrap();
            let gate = EffectGate::default();
            let mut launches = vec![];
            let mut attempt = |command: &super::ExternalCommand, ranked: bool, retire: bool| {
                let live = std::cell::Cell::new(true);
                super::launch_dashboard_association_with(command, || {
                    super::claim_dashboard_saved_action(kind, &action, &action, command, &gate,
                        || live.get(), || {
                            anyhow::ensure!(ranked, "rank changed");
                            live.set(!retire);
                            Ok(())
                        })
                }, |target, admit| {
                    anyhow::ensure!(admit(), "denied");
                    launches.push(target.to_owned());
                    Ok(())
                })
            };
            assert!(attempt(&command, false, false).is_err());
            assert!(attempt(&command, true, true).is_err());
            let mut wrong = command.clone();
            wrong.target.push('x');
            assert!(attempt(&wrong, true, false).is_err());
            if kind == SavedActionKind::Folder {
                std::fs::remove_dir(&folder).unwrap();
                assert!(attempt(&command, true, false).is_err());
                std::fs::create_dir(&folder).unwrap();
            }
            assert!(!gate.is_entered());
            attempt(&command, true, false).unwrap();
            assert!(attempt(&command, true, false).is_err());
            assert_eq!(launches, [raw]);
        }
    }

    #[cfg(windows)]
    #[test]
    fn dashboard_frequent_application_launch_requires_exact_ranked_action_and_live_claim() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Ranked fixture.exe");
        std::fs::write(&file, b"inert fixture").unwrap();
        let first = Action {
            label: "Ranked".into(), desc: "Original".into(), action: file.to_str().unwrap().into(),
            args: Some(r#"--window "First witness" 70 100 440 180"#.into()),
        };
        let mut second = first.clone();
        second.args = Some("--other".into());
        let gate = EffectGate::default();
        let launches = std::cell::Cell::new(0);
        let attempt = |action: &Action, ranked: bool, revoke: bool| {
            let command = super::saved_local_application(action).unwrap();
            let live = std::cell::Cell::new(true);
            super::launch_dashboard_application_with(&command, || {
                super::claim_dashboard_saved_action(crate::gpui_frontend::dashboard::SavedActionKind::Application,
                    action, &first, &command, &gate,
                    || live.get(), || {
                        anyhow::ensure!(ranked, "rank changed");
                        live.set(!revoke);
                        Ok(())
                    })
            }, |target, args, claim| {
                anyhow::ensure!(claim(), "denied");
                assert_eq!(target, first.action);
                assert_eq!(args, first.args.as_deref());
                launches.set(launches.get() + 1);
                Ok(())
            })
        };
        assert!(attempt(&second, true, false).is_err());
        assert!(attempt(&first, false, false).is_err());
        assert!(attempt(&first, true, true).is_err());
        assert!(!gate.is_entered());
        attempt(&first, true, false).unwrap();
        assert!(attempt(&first, true, false).is_err());
        assert_eq!(launches.get(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn dashboard_pinned_saved_application_requires_literal_drive_qualified_exe() {
        let classify = |target: &str| super::saved_local_application(&Action {
            label: "Alias".into(), desc: String::new(),
            action: target.into(), args: Some(r#"--window "Title with spaces" 70 100 440 180"#.into()),
        });
        for invalid in [
            "tool.exe", r"C:tool.exe", r"\tool.exe", r"\\server\share\tool.exe",
            r"\\?\C:\tool.exe", r"\\.\C:\tool.exe", r"C:\bin\..\tool.exe",
            r"C:\tool.exe:stream", r"C:\bin\app.cmd", r"C:\app.lnk", r"C:\bin\app.ps1",
            "shell:tool.exe", "https://example.com/tool.exe",
        ] {
            assert!(classify(invalid).is_none(), "{invalid}");
        }
        let literal = r"C:\Fixture apps\Café.EXE";
        let command = classify(literal).unwrap();
        assert_eq!(command.target, literal);
        assert_eq!(command.args.as_deref(), Some(r#"--window "Title with spaces" 70 100 440 180"#));
    }

    #[cfg(windows)]
    #[test]
    fn dashboard_pinned_saved_application_checks_after_argv_and_forwards_spawn_failure() {
        use crate::gpui_frontend::dashboard::SavedActionKind::Application;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Café fixture.exe");
        let action = Action {
            label: "Alias".into(), desc: "Application".into(),
            action: file.to_str().unwrap().to_owned(),
            args: Some(r#"  --window "Literal title" 70 100 440 180  "#.into()),
        };
        let command = super::saved_local_application(&action).unwrap();
        let gate = EffectGate::default();
        let live = std::cell::Cell::new(true);
        let calls = std::cell::Cell::new(0);
        let attempt = |command: &super::ExternalCommand, gate: &EffectGate, retire: bool, fail: bool| {
            super::launch_dashboard_application_with(command, || {
                super::claim_dashboard_saved_action(Application, &action, &action, command, gate,
                    || live.get(), || { if retire { live.set(false); } Ok(()) })
            }, |target, args, admit| {
                anyhow::ensure!(admit(), "denied");
                assert_eq!(target, action.action);
                assert_eq!(args, action.args.as_deref());
                calls.set(calls.get() + 1);
                anyhow::ensure!(!fail, "fixture spawn refused");
                Ok(())
            })
        };
        assert!(attempt(&command, &gate, false, false).is_err());
        std::fs::create_dir(&file).unwrap();
        assert!(attempt(&command, &gate, false, false).is_err());
        std::fs::remove_dir(&file).unwrap();
        std::fs::write(&file, b"inert fixture").unwrap();
        let mut wrong = command.clone();
        wrong.args = Some("--changed".into());
        assert!(attempt(&wrong, &gate, false, false).is_err());
        assert!(attempt(&command, &gate, true, false).is_err());
        live.set(true);
        assert!(super::claim_dashboard_saved_action(Application, &action, &action, &command, &gate,
            || true, || anyhow::bail!("catalog retired")).is_err());
        assert!(!gate.is_entered());
        assert_eq!(calls.get(), 0);
        attempt(&command, &gate, false, false).unwrap();
        assert!(gate.is_entered());
        assert!(attempt(&command, &gate, false, false).is_err());
        assert_eq!(calls.get(), 1);
        let failed = EffectGate::default();
        let error = attempt(&command, &failed, false, true).unwrap_err();
        assert_eq!(error.to_string(), "fixture spawn refused");
        assert!(failed.is_entered());
        assert!(attempt(&command, &failed, false, false).is_err());
        assert_eq!(calls.get(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn dashboard_pinned_saved_application_refuses_reparse_leaf_and_ancestor_when_available() {
        use crate::gpui_frontend::dashboard::SavedActionKind::Application;
        use std::os::windows::fs::{symlink_dir, symlink_file};
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("real");
        std::fs::create_dir(&parent).unwrap();
        let file = parent.join("fixture.exe");
        std::fs::write(&file, b"inert fixture").unwrap();
        let check = |path: &std::path::Path| {
            let action = Action {
                label: "Alias".into(), desc: String::new(), action: path.to_str().unwrap().into(), args: None,
            };
            let command = super::saved_local_application(&action).unwrap();
            let gate = EffectGate::default();
            assert!(super::claim_dashboard_saved_action(Application, &action, &action,
                &command, &gate, || true, || Ok(())).is_err());
            assert!(!gate.is_entered());
        };
        let leaf = temp.path().join("link.exe");
        if symlink_file(&file, &leaf).is_ok() {
            check(&leaf);
        }
        let linked = temp.path().join("linked");
        if symlink_dir(&parent, &linked).is_ok() {
            check(&linked.join("fixture.exe"));
        }
    }

    #[test]
    fn dashboard_pinned_saved_url_claim_preserves_literal_and_rejects_stale_or_changed_targets() {
        use crate::gpui_frontend::dashboard::SavedActionKind;
        let action = Action {
            label: "Fixture alias".into(), desc: "URL".into(),
            action: "http://127.0.0.1:38123/fixture%20path?probe=Mixed%2fValue#Part".into(),
            args: Some("  ".into()),
        };
        let command = super::saved_url(&action).unwrap();
        let gate = EffectGate::default();
        let live = std::cell::Cell::new(true);
        let claim = |kind, actual: &Action, command: &super::ExternalCommand| {
            super::claim_dashboard_saved_action(kind, actual, &action, command, &gate, || live.get(), || Ok(()))
        };
        let mut changed = action.clone();
        changed.label.push('x');
        assert!(claim(SavedActionKind::Url, &changed, &command).is_err());
        let mut wrong = command.clone();
        wrong.target = wrong.target.replace("%2f", "%2F");
        assert!(claim(SavedActionKind::Url, &action, &wrong).is_err());
        assert!(claim(SavedActionKind::Folder, &action, &command).is_err());
        assert!(super::claim_dashboard_saved_action(SavedActionKind::Url, &action, &action, &command, &gate,
            || live.get(), || { live.set(false); Ok(()) }).is_err());
        live.set(true);
        assert!(super::claim_dashboard_saved_action(SavedActionKind::Url, &action, &action, &command, &gate,
            || true, || anyhow::bail!("catalog changed")).is_err());
        assert!(!gate.is_entered());
        let mut launched = vec![];
        for _ in 0..2 {
            if claim(SavedActionKind::Url, &action, &command).is_ok() {
                launched.push(command.target.clone());
            }
        }
        assert_eq!(launched, [action.action]);
        assert!(gate.is_entered());
    }

    #[cfg(windows)]
    #[test]
    fn dashboard_pinned_saved_folder_rechecks_literal_directory_and_enters_once() {
        use crate::gpui_frontend::dashboard::SavedActionKind;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Café pinned folder");
        std::fs::create_dir(&path).unwrap();
        let action = Action {
            label: "Alias".into(), desc: String::new(),
            action: path.to_str().unwrap().to_owned(), args: Some("  ".into()),
        };
        let command = crate::gpui_frontend::saved_folder::candidate(&action).unwrap();
        let gate = EffectGate::default();
        let live = std::cell::Cell::new(true);
        let claim = |target: &Action, command: &super::ExternalCommand| {
            super::claim_dashboard_saved_action(SavedActionKind::Folder, target, &action, command, &gate, || live.get(), || Ok(()))
        };
        let mut changed = action.clone();
        changed.label.push('x');
        assert!(claim(&changed, &command).is_err());
        let mut wrong = command.clone();
        wrong.target = dir.path().to_str().unwrap().into();
        assert!(claim(&action, &wrong).is_err());
        wrong = command.clone();
        wrong.args = Some("--unexpected".into());
        assert!(claim(&action, &wrong).is_err());
        assert!(super::claim_dashboard_saved_action(SavedActionKind::Folder, &action, &action, &command, &gate,
            || live.get(), || { live.set(false); Ok(()) }).is_err());
        live.set(true);
        assert!(super::claim_dashboard_saved_action(SavedActionKind::Folder, &action, &action, &command, &gate,
            || true, || anyhow::bail!("catalog changed")).is_err());
        std::fs::remove_dir(&path).unwrap();
        assert!(claim(&action, &command).is_err());
        std::fs::write(&path, b"file").unwrap();
        assert!(claim(&action, &command).is_err());
        assert!(!gate.is_entered());
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        claim(&action, &command).unwrap();
        assert!(gate.is_entered());
        assert!(claim(&action, &command).is_err());
    }

    #[test]
    fn dashboard_document_claim_rechecks_after_durable_read_and_enters_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ranked.txt");
        std::fs::write(&file, b"ranked document").unwrap();
        let action = Action {
            label: "Ranked".into(), desc: String::new(),
            action: file.to_str().unwrap().to_owned(), args: None,
        };
        let command = super::saved_document(&action).unwrap();
        let gate = EffectGate::default();
        let live = std::cell::Cell::new(true);
        let claim = |retire: bool| super::claim_dashboard_document(&action, &command, &gate, || live.get(), || {
            live.set(!retire);
            Ok(())
        });
        assert!(claim(true).is_err());
        assert!(!gate.is_entered());
        live.set(true);
        assert!(super::claim_dashboard_document(&action, &command, &gate, || true,
            || anyhow::bail!("rank changed")).is_err());
        assert!(!gate.is_entered());
        claim(false).unwrap();
        assert!(gate.is_entered());
        assert!(claim(false).is_err());
    }

    #[test]
    fn saved_document_association_checks_file_and_forwards_exact_target() {
        use super::{checked_document_association_with, saved_document};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Mixed Case.PDF");
        std::fs::write(&file, b"document").unwrap();
        let action = Action {
            label: "Document".into(),
            desc: String::new(),
            action: file.to_str().unwrap().to_owned(),
            args: Some("  ".into()),
        };
        let command = saved_document(&action).expect("ordinary document");
        let mut calls = Vec::new();
        checked_document_association_with(&action, &command, |target| {
            calls.push(target.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, [action.action.clone()]);
        std::fs::remove_file(&file).unwrap();
        assert!(
            checked_document_association_with(&action, &command, |_| panic!(
                "missing file launched"
            ))
            .is_err()
        );
        std::fs::create_dir(&file).unwrap();
        assert!(
            checked_document_association_with(&action, &command, |_| panic!("directory launched"))
                .is_err()
        );
        let mut invalid = action.clone();
        for extension in ["txt", "rtf", "pdf", "docx", "xlsx", "pptx"] {
            invalid.action = format!(r"C:\Docs\document.{extension}");
            invalid.args = None;
            assert!(saved_document(&invalid).is_some());
        }
        invalid = action.clone();
        invalid.args = Some(r#"--argument "two words""#.into());
        let with_args = saved_document(&invalid).unwrap();
        assert_eq!(with_args.args, invalid.args);
        assert_eq!(shlex::split(with_args.args.as_deref().unwrap()).unwrap(), ["--argument", "two words"]);
        let mut changed = with_args.clone();
        changed.args = None;
        assert!(checked_document_association_with(&invalid, &changed, |_| panic!("changed command launched")).is_err());
        assert!(super::launch_saved_document_if_current(&with_args.target, with_args.args.as_deref(), || false).is_err());
        for path in [
            "https://example.com/file.pdf",
            r"C:\x\file.lnk",
            r"C:\x\file.exe",
            r"\\?\C:\x\file.txt",
        ] {
            invalid.action = path.into();
            invalid.args = None;
            assert!(saved_document(&invalid).is_none());
        }
    }

    #[test]
    fn saved_document_launch_rejects_revoked_authority_and_propagates_errors() {
        use super::{checked_document_association_with, launch_saved_document_if_current, saved_document};

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("document.txt");
        std::fs::write(&file, b"document").unwrap();
        let mut action = Action {
            label: "Document".into(),
            desc: String::new(),
            action: file.to_str().unwrap().to_owned(),
            args: None,
        };
        for args in [None, Some("  ".to_owned()), Some(r#"--flag "two words""#.to_owned())] {
            action.args = args;
            let command = saved_document(&action).unwrap();
            // Both the association and process paths check authority before any OS effect.
            assert!(checked_document_association_with(&action, &command, |target| {
                launch_saved_document_if_current(target, command.args.as_deref(), || false)
            }).is_err());
            let error = checked_document_association_with(&action, &command, |target| {
                assert_eq!(target, action.action);
                anyhow::bail!("launch failed")
            }).unwrap_err();
            assert_eq!(error.to_string(), "launch failed");
        }
    }

    #[cfg(unix)]
    #[test]
    fn saved_document_rejects_symlink_components() {
        use super::{checked_document_association_with, saved_document};
        let dir = tempfile::tempdir().unwrap();
        let actual = dir.path().join("actual");
        std::fs::create_dir(&actual).unwrap();
        std::fs::write(actual.join("file.txt"), b"document").unwrap();
        std::os::unix::fs::symlink(&actual, dir.path().join("link")).unwrap();
        let action = Action {
            label: "Document".into(),
            desc: String::new(),
            action: dir
                .path()
                .join("link/file.txt")
                .to_str()
                .unwrap()
                .to_owned(),
            args: None,
        };
        let command = saved_document(&action).unwrap();
        assert!(
            checked_document_association_with(&action, &command, |_| panic!("symlink launched"))
                .is_err()
        );
    }

    #[test]
    fn gesture_web_association_claims_only_current_once() {
        use super::{checked_web_association_with, EffectGate};
        use crate::gpui_frontend::search_providers::WebProvider;
        use std::cell::Cell;
        let provider = WebProvider::Google;
        let query = "g fixture";
        let action = provider.plugin().search(query).remove(0);
        let (_, command) = super::provider_association_by_name("web_search", &action).unwrap();
        let current = Cell::new(true);
        let calls = Cell::new(0);
        let gate = EffectGate::default();
        for (live, expected) in [(false, false), (true, true), (true, false)] {
            current.set(live);
            let result = checked_web_association_with(provider, &action, &command, query, |target| {
                anyhow::ensure!(target == action.action && gate.claim(|| current.get()), "retired");
                calls.set(calls.get() + 1);
                Ok(())
            });
            assert_eq!(result.is_ok(), expected);
        }
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn web_association_requires_exact_current_stock_row_and_forwards_raw_url() {
        use super::{checked_web_association_with, provider_association, AssociationKind};
        use crate::gpui_frontend::{LauncherResultOrigin, search_providers::WebProvider};
        for (provider, name, query) in [
            (WebProvider::Google, "web_search", "g Café+Tea"),
            (WebProvider::Reddit, "reddit", "red snow & ice"),
            (WebProvider::Runescape, "runescape_search", "rs dragon sword"),
            (WebProvider::Runescape, "runescape_search", "osrs dragon sword"),
            (WebProvider::Weather, "weather", "weather New York"),
            (WebProvider::Wikipedia, "wikipedia", "wiki space & time"),
            (WebProvider::Youtube, "youtube", "yt rust language"),
        ] {
            let action = provider.plugin().search(query).remove(0);
            let origin = LauncherResultOrigin::Provider(name.into());
            let (kind, command) = provider_association(&origin, &action).unwrap();
            assert_eq!(kind, AssociationKind::Web(provider));
            let mut forwarded = None;
            checked_web_association_with(provider, &action, &command, query, |target| {
                forwarded = Some(target.to_owned()); Ok(())
            }).unwrap();
            assert_eq!(forwarded.as_deref(), Some(action.action.as_str()));
            assert!(checked_web_association_with(provider, &action, &command, "other query", |_| panic!("stale row launched")).is_err());
            let mut modified = action.clone();
            modified.desc.push('!');
            assert!(checked_web_association_with(provider, &modified, &command, query, |_| panic!("modified row launched")).is_err());
            modified = action.clone();
            modified.args = Some(String::new());
            assert!(provider_association(&origin, &modified).is_none());
            assert!(provider_association(&LauncherResultOrigin::Saved, &action).is_none());
        }
    }

    #[test]
    fn guarded_document_rechecks_file_catalog_and_authority_at_single_claim() {
        guarded_file_fixture("Document.txt", None, super::SavedFileKind::Document);
    }

    #[cfg(windows)]
    #[test]
    fn guarded_application_rechecks_exact_argv_file_catalog_and_single_spawn_claim() {
        for args in [None, Some(r#"  --title "Café test" --flag  "#)] {
            guarded_file_fixture("Local Tool.exe", args, super::SavedFileKind::Application);
        }
    }

    #[cfg(windows)]
    #[test]
    fn guarded_app_directory_rechecks_catalog_identity_and_single_claim() {
        guarded_file_fixture("Local Reports", None, super::SavedFileKind::Directory);
    }

    #[cfg(windows)]
    #[test]
    fn guarded_app_directory_denies_remote_shortcut_and_reparse_targets() {
        use super::{GuardedSavedFile, SavedFileCatalog};
        let dir = tempfile::tempdir().unwrap();
        let check = |target: &str| {
            let row = Action { label: "Reports".into(), desc: "App".into(), action: target.into(), args: None };
            let catalog = SavedFileCatalog {
                path: dir.path().join("actions.json"), rows: vec![row.clone()].into(),
                revision: 1, epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
            };
            std::fs::write(&catalog.path, serde_json::to_vec(catalog.rows.as_ref()).unwrap()).unwrap();
            assert!(GuardedSavedFile::prepare_directory(&catalog, &row, None).is_err());
        };
        check(r"\\invalid.example\share\directory");
        let shortcut = dir.path().join("shortcut.lnk");
        std::fs::write(&shortcut, "inert").unwrap();
        check(shortcut.to_str().unwrap());
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let link = dir.path().join("link");
        if std::os::windows::fs::symlink_dir(folder, &link).is_ok() {
            check(link.to_str().unwrap());
        }
    }

    fn guarded_file_fixture(filename: &str, args: Option<&str>, expected: super::SavedFileKind) {
        use super::{SavedFileCatalog, EffectGate, GuardedSavedFile};
        use std::cell::Cell;
        let directory = expected == super::SavedFileKind::Directory;
        let additional = directory.then_some(["replace_directory", "competing_folder"]).into_iter().flatten();
        for change in ["row", "label", "args", "epoch", "late_epoch", "late_projection", "missing", "replace", "lease", "macro", "claim", "platform", "success"].into_iter().chain(additional) {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join(filename);
            let store = dir.path().join("folders.json");
            if directory {
                std::fs::create_dir(&file).unwrap();
                std::fs::write(&store, "[]").unwrap();
            } else {
                std::fs::write(&file, "original").unwrap();
            }
            let row = Action { label: "Report".into(), desc: "Retained".into(), action: file.to_str().unwrap().into(), args: args.map(str::to_owned) };
            let catalog = SavedFileCatalog {
                path: dir.path().join("actions.json"), rows: vec![row.clone()].into(),
                revision: 4, epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(4)),
            };
            std::fs::write(&catalog.path, serde_json::to_vec(&[row.clone()]).unwrap()).unwrap();
            let prepare = |step: &Action| if directory {
                GuardedSavedFile::prepare_directory(&catalog, step, store.to_str())
            } else {
                GuardedSavedFile::prepare(&catalog, step)
            };
            let receipt = prepare(&Action { desc: String::new(), ..row.clone() }).unwrap();
            assert_eq!(receipt.row.desc, "Retained");
            let mismatch = Action { args: Some("--different".into()), ..row.clone() };
            assert!(prepare(&mismatch).unwrap_err()
                .to_string().contains("label, path and arguments"));
            let live = Cell::new(true);
            let canonical = Cell::new(true);
            let gate = EffectGate::default();
            let result = receipt.run_with(|| live.get(), || {
                if change == "late_epoch" { live.set(false); }
                if change == "late_projection" { catalog.epoch.store(5, std::sync::atomic::Ordering::Release); }
                canonical.get()
            }, || gate.claim(|| true), |kind, command, verify| {
                assert_eq!(kind, expected);
                assert_eq!(command.target, row.action);
                assert_eq!(command.args.as_deref(), args);
                match change {
                    "row" => std::fs::write(&catalog.path, serde_json::to_vec(&[Action { desc: "Changed".into(), ..row.clone() }]).unwrap()).unwrap(),
                    "label" => std::fs::write(&catalog.path, serde_json::to_vec(&[Action { label: "Other".into(), ..row.clone() }]).unwrap()).unwrap(),
                    "args" => std::fs::write(&catalog.path, serde_json::to_vec(&[Action { args: Some("--other".into()), ..row.clone() }]).unwrap()).unwrap(),
                    "epoch" => catalog.epoch.store(5, std::sync::atomic::Ordering::Release),
                    "missing" => std::fs::rename(&file, dir.path().join("moved.txt")).unwrap(),
                    "replace_directory" => {
                        std::fs::rename(&file, dir.path().join("old")).unwrap();
                        std::fs::create_dir(&file).unwrap();
                    }
                    "competing_folder" => std::fs::write(&store,
                        serde_json::json!([{ "label": row.label, "path": row.action }]).to_string()).unwrap(),
                    "replace" => {
                        std::fs::rename(&file, dir.path().join("old.txt")).unwrap();
                        std::fs::write(&file, "original").unwrap();
                    }
                    "lease" => live.set(false),
                    "macro" => canonical.set(false),
                    "claim" => { gate.revoke_pending(); }
                    _ => {}
                }
                assert_eq!(verify(), matches!(change, "success" | "platform"));
                live.set(true);
                canonical.set(true);
                assert!(!verify());
                if change == "platform" { anyhow::bail!("fake launch failure"); }
                Ok(())
            });
            assert_eq!(gate.is_entered(), matches!(change, "success" | "platform"));
            assert_eq!(result.is_ok(), change == "success");
            if change == "platform" { assert_eq!(result.unwrap_err().to_string(), "fake launch failure"); }
        }
    }

    #[cfg(windows)]
    #[test]
    fn guarded_application_refuses_unsupported_paths_blank_args_and_reparse_points() {
        use super::{GuardedSavedFile, SavedFileCatalog};
        let dir = tempfile::tempdir().unwrap();
        let check = |path: &std::path::Path, args: Option<&str>| {
            let row = Action { label: "Tool".into(), desc: "Saved".into(), action: path.to_str().unwrap().into(), args: args.map(str::to_owned) };
            let catalog = SavedFileCatalog {
                path: dir.path().join("actions.json"), rows: vec![row.clone()].into(),
                revision: 1, epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
            };
            std::fs::write(&catalog.path, serde_json::to_vec(&[row.clone()]).unwrap()).unwrap();
            assert!(GuardedSavedFile::prepare(&catalog, &row).is_err());
        };
        let exe = dir.path().join("fixture.exe");
        std::fs::write(&exe, "inert fixture").unwrap();
        for args in ["", "  ", "arg\0invalid"] { check(&exe, Some(args)); }
        for name in ["fixture.cmd", "fixture.lnk", "fixture.exe.bat", "fixture.ps1"] {
            let path = dir.path().join(name);
            std::fs::write(&path, "inert fixture").unwrap();
            check(&path, None);
        }
        let link = dir.path().join("alias.exe");
        if std::os::windows::fs::symlink_file(&exe, &link).is_ok() { check(&link, None); }
    }

    #[cfg(windows)]
    #[test]
    fn guarded_folder_named_rechecks_disk_for_a_competing_app_before_claim() {
        use super::{EffectGate, GuardedFolder, SavedFileCatalog, checked_folder_effect_with};
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("folders.json");
        let target = dir.path().join("Reports");
        std::fs::create_dir(&target).unwrap();
        let literal = target.to_str().unwrap();
        let row = Action { label: "Reports".into(), desc: literal.into(), action: literal.into(), args: None };
        std::fs::write(&store, serde_json::json!([{ "label": row.label, "path": literal }]).to_string()).unwrap();
        let catalog = SavedFileCatalog {
            path: dir.path().join("actions.json"), rows: Vec::new().into(),
            revision: 1, epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
        };
        let prepare = || GuardedFolder::prepare_named(store.to_str().unwrap(), row.clone(), Some(&catalog));
        let receipt = prepare().unwrap();
        let gate = EffectGate::default();
        let result = checked_folder_effect_with(
            &receipt.row, &receipt.command, &receipt.store_path, || true, || true,
            || receipt.claim_current(|| gate.claim(|| true)),
            |_, verify| {
                let app = Action { desc: "Saved App".into(), ..row.clone() };
                std::fs::write(&catalog.path, serde_json::to_vec(&[app])?)?;
                assert!(!verify());
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(!gate.is_entered());
        assert!(prepare().is_err());
        assert!(GuardedFolder::prepare(store.to_str().unwrap(), row.clone()).is_ok());
        std::fs::write(&catalog.path, "{").unwrap();
        assert!(prepare().is_err());
        std::fs::write(&catalog.path, "[]").unwrap();
        assert!(prepare().is_ok());
    }

    #[test]
    fn named_folder_replacement_after_preflight_refuses_the_launch_claim() {
        use super::{EffectGate, GuardedFolder, checked_folder_effect_with};
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("folders.json");
        let target = dir.path().join("Reports");
        let previous = dir.path().join("Original");
        std::fs::create_dir(&target).unwrap();
        let literal = target.to_str().unwrap();
        let row = Action { label: "Reports".into(), desc: literal.into(), action: literal.into(), args: None };
        std::fs::write(&store, serde_json::json!([{ "label": row.label, "path": literal }]).to_string()).unwrap();
        let single = || GuardedFolder::prepare_named(store.to_str().unwrap(), row.clone(), None);
        assert!(single().unwrap().named_directory.is_none());
        let prepare = || single()?.pin_for_sequence();
        let receipt = prepare().unwrap();
        assert!(receipt.named_directory_current());
        let gate = EffectGate::default();
        let result = checked_folder_effect_with(
            &receipt.row, &receipt.command, &receipt.store_path, || true, || true,
            || receipt.claim_current(|| gate.claim(|| true)),
            |_, verify| {
                std::fs::rename(&target, &previous).unwrap();
                std::fs::create_dir(&target).unwrap();
                assert!(!verify());
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(!gate.is_entered());
        assert!(prepare().unwrap().named_directory_current());
        std::fs::remove_dir(&target).unwrap();
        // Even a redirect to the original directory must fail.
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(&previous, &target).is_ok();
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&previous, &target).is_ok();
        #[cfg(any(windows, unix))]
        if linked {
            assert!(!receipt.claim_current(|| gate.claim(|| true)));
            assert!(!gate.is_entered());
            assert!(prepare().is_err());
            assert!(single().is_ok(), "the original single Folder route still accepts directory links");
        }
    }

    #[test]
    fn guarded_folder_rechecks_lease_canonical_source_and_exact_row_at_effect() {
        use super::{EffectGate, GuardedFolder, checked_folder_effect_with};
        use std::cell::Cell;

        let directory = tempfile::tempdir().unwrap();
        let store = directory.path().join("folders.json");
        let target = directory.path().join("Owned Folder");
        std::fs::create_dir(&target).unwrap();
        let literal = target.to_str().unwrap();
        let write = |label: &str| {
            std::fs::write(&store, serde_json::json!([{ "label": label, "path": literal }]).to_string()).unwrap();
        };
        let row = Action { label: "Owned Folder".into(), desc: literal.into(), action: literal.into(), args: None };
        write(&row.label);
        let prepared = GuardedFolder::prepare(store.to_str().unwrap(), row).unwrap();
        let attempts = Cell::new(0);

        for revoke in ["lease", "macro", "folder", "late_epoch", "none"] {
            write(&prepared.row.label);
            let live = Cell::new(true);
            let canonical = Cell::new(true);
            let gate = EffectGate::default();
            let result = checked_folder_effect_with(
                &prepared.row, &prepared.command, &prepared.store_path,
                || live.get(), || {
                    if revoke == "late_epoch" { live.set(false); }
                    canonical.get()
                }, || gate.claim(|| true),
                |target, verify| {
                    assert_eq!(target, literal);
                    match revoke {
                        "lease" => { live.set(false); gate.revoke_pending(); }
                        "macro" => canonical.set(false),
                        "folder" => write("Changed label"),
                        _ => (),
                    }
                    anyhow::ensure!(verify(), "refused before shell effect");
                    attempts.set(attempts.get() + 1);
                    anyhow::bail!("fake ShellExecute failure")
                },
            );
            let error = result.unwrap_err().to_string();
            assert_eq!(gate.is_entered(), revoke == "none");
            assert_eq!(error, if revoke == "none" { "fake ShellExecute failure" } else { "Saved Folder launch is no longer current" });
        }
        assert_eq!(attempts.get(), 1);
    }

    #[test]
    fn dashboard_folder_handoff_claims_once_and_rejects_missing_or_file_destinations() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("folders.json");
        let target = dir.path().join("Café Alpha");
        let literal = target.to_str().unwrap();
        let row = Action { label: "mux-folder-alpha".into(), desc: literal.into(), action: literal.into(), args: None };
        std::fs::write(&store, serde_json::json!([{
            "label": "Folder Alpha", "path": literal, "alias": row.label,
        }]).to_string()).unwrap();
        let prepare = || GuardedFolder::prepare(store.to_str().unwrap(), row.clone());
        assert!(prepare().is_err());
        std::fs::write(&target, "not a directory").unwrap();
        assert!(prepare().is_err());
        std::fs::remove_file(&target).unwrap();
        std::fs::create_dir(&target).unwrap();
        let prepared = prepare().unwrap();
        let gate = EffectGate::default();
        let calls = std::cell::Cell::new(0);
        let run = || checked_folder_effect_with(
            &row, &prepared.command, &prepared.store_path, || true, || true, || gate.claim(|| true),
            |path, verify| {
                anyhow::ensure!(verify(), "stale folder receipt");
                assert_eq!(path, literal);
                calls.set(calls.get() + 1);
                Ok(())
            });
        run().unwrap();
        assert!(run().is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn provider_association_revalidates_before_forwarding_exact_targets() {
        use super::{AssociationKind, checked_association_with, provider_association};
        use crate::gpui_frontend::LauncherResultOrigin;
        use std::cell::RefCell;
        let dir = tempfile::tempdir().unwrap();
        let bookmarks = dir.path().join("bookmarks.json");
        let folders = dir.path().join("folders.json");
        let bookmark_path = bookmarks.to_str().unwrap();
        let folder_path = folders.to_str().unwrap();
        let raw = "https://example.com/a.exe?token=Raw%2FValue";
        std::fs::write(
            &bookmarks,
            serde_json::json!([{ "url": raw, "alias": "Alias" }]).to_string(),
        )
        .unwrap();
        let action = Action {
            label: "Alias".into(),
            desc: "Bookmark".into(),
            action: raw.into(),
            args: None,
        };
        let origin = LauncherResultOrigin::Provider("bookmarks".into());
        let (kind, command) = provider_association(&origin, &action).unwrap();
        assert_eq!(kind, AssociationKind::Bookmark);
        let calls = RefCell::new(Vec::new());
        let run = || {
            checked_association_with(
                kind,
                &action,
                &command,
                folder_path,
                bookmark_path,
                |target| {
                    calls.borrow_mut().push(target.to_owned());
                    Ok(())
                },
            )
        };
        run().unwrap();
        assert_eq!(&*calls.borrow(), &[raw.to_owned()]);
        std::fs::write(&bookmarks, "[]").unwrap();
        assert!(run().is_err());
        std::fs::write(&bookmarks, "{broken").unwrap();
        assert!(run().is_err());
        assert_eq!(calls.borrow().len(), 1);
        assert!(provider_association(&LauncherResultOrigin::Saved, &action).is_none());
        let mut changed = action.clone();
        changed.args = Some(String::new());
        assert!(provider_association(&origin, &changed).is_none());

        let folder = dir.path().join("folder.exe");
        std::fs::create_dir(&folder).unwrap();
        let target = folder.to_str().unwrap();
        std::fs::write(
            &folders,
            serde_json::json!([{ "label": "Folder", "path": target }]).to_string(),
        )
        .unwrap();
        let action = Action {
            label: "Folder".into(),
            desc: target.into(),
            action: target.into(),
            args: None,
        };
        let (kind, command) =
            provider_association(&LauncherResultOrigin::Provider("folders".into()), &action)
                .unwrap();
        checked_association_with(
            kind,
            &action,
            &command,
            folder_path,
            bookmark_path,
            |target| {
                calls.borrow_mut().push(target.to_owned());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(calls.borrow().last().unwrap(), target);
        std::fs::remove_dir(&folder).unwrap();
        assert!(
            checked_association_with(
                kind,
                &action,
                &command,
                folder_path,
                bookmark_path,
                |_| panic!("stale directory launched")
            )
            .is_err()
        );
    }

    #[test]
    fn ordinary_executable_admission_rejects_protocols_and_invalid_windows_paths() {
        for target in [
            r"C:\Apps\Tool.EXE",
            r"..\Tool.exe",
            "tool.exe",
            r"\\server\share\Tool.exe",
        ] {
            assert!(ordinary_executable(target), "{target}");
        }
        for target in [
            "https://host/tool.exe",
            "shell:tool.exe",
            r"\\?\C:\tool.exe",
            r"C:\NUL.exe",
            "tool.exe:stream",
            r"C:\bad?name.exe",
            "tool.exe ",
            "tool.bat",
            ".exe",
        ] {
            assert!(!ordinary_executable(target), "{target}");
        }
        let action = Action {
            label: "same".into(),
            desc: String::new(),
            action: r"C:\app.exe".into(),
            args: Some("--exact value".into()),
        };
        assert_eq!(saved_external(&action).unwrap().args, action.args);
    }

    #[test]
    fn queued_external_hide_requires_current_visible_revision_and_no_new_request() {
        let hide = super::super::RootVisibilityRequest::HideAfterExternalLaunch(3);
        assert!(hide.is_current(3, true, false));
        assert!(!hide.is_current(4, true, false));
        assert!(!hide.is_current(3, false, false));
        assert!(!hide.is_current(3, true, true));
    }

    #[test]
    fn presentation_requires_original_local_owner_without_native_foreground() {
        assert!(presentation_owner_matches(Some(&1), Some(&1), false));
        assert!(!presentation_owner_matches(Some(&1), Some(&2), false));
        assert!(!presentation_owner_matches(Some(&1), Some(&1), true));
        assert!(!presentation_owner_matches::<u8>(None, None, false));
    }

    #[test]
    fn pending_hotkey_supersedes_conditional_hide_but_not_dock_reveal() {
        use super::super::RootVisibilityRequest::{DockHash, HideAfterExternalLaunch};
        use super::super::{ForegroundIdentity, HashWakeSignal, NativeWindow, hash_dock};
        let hide = HideAfterExternalLaunch(2);
        assert!(hide.superseded_by_hotkey(|| true));
        assert!(!hide.superseded_by_hotkey(|| false));
        let reveal = DockHash(hash_dock::Reveal {
            gesture: hash_dock::Gesture {
                source: NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } },
                foreground_authorized: true,
                visibility_revision: 2,
            },
            mount_generation: 5,
            editor_focus: None,
            acknowledgement: hash_dock::Acknowledgement {
                signal: Arc::new(HashWakeSignal::default()),
                accepted_revision: Arc::new(AtomicU64::new(0)),
            },
        });
        assert!(reveal.is_current(2, false, false));
        assert!(!reveal.is_current(3, false, false));
        assert!(!reveal.is_current(2, false, true));
        assert!(!reveal.superseded_by_hotkey(|| panic!("explicit reveal precedes the hotkey")));
    }

    #[test]
    fn deferred_inline_error_requires_exact_internal_change_and_owner() {
        assert!(deferred_inline_is_current(5, 5, "", "", "", true));
        assert!(!deferred_inline_is_current(5, 4, "", "old", "", true));
        assert!(!deferred_inline_is_current(5, 6, "", "", "", true));
        assert!(!deferred_inline_is_current(5, 5, "", "", "new", true));
        assert!(!deferred_inline_is_current(5, 5, "", "", "", false));
    }

    #[test]
    fn external_ticket_retires_once_and_stale_presentation_cannot_apply() {
        let admission = Arc::new(RestartAdmission::default());
        let mut state = ExternalLaunch::default();
        let request = Request {
            history_label: None,
            action: Action {
                label: "Tool".into(),
                desc: String::new(),
                action: "tool.exe".into(),
                args: None,
            },
            command: RunCommand::External { command: ExternalCommand {
                target: "tool.exe".into(),
                args: None,
                namespace: None,
            }, association: None, root_policy: RootLauncherPolicy::Legacy },
            query: "tool".into(),
            source: ActivationSource::Enter,
            settings: Settings {
                preserve_command: false,
            clear_query_after_run: false,
                hide_after_run: false,
                history_limit: 10,
                enable_toasts: false,
                show_error_toasts: false,
                show_inline_errors: false,
                toast_duration: 1.0, clipboard_modify_hide_after_apply: true,
            },
        };
        let stamp = Stamp {
            root: WindowId::from(1),
            generation: 4,
            visibility_revision: 8,
            query: "tool".into(),
            focus: None,
        };
        let ticket = state.begin(&admission, stamp, &request).unwrap();
        let duplicate = Stamp {
            root: WindowId::from(1),
            generation: 4,
            visibility_revision: 8,
            query: "tool".into(),
            focus: None,
        };
        assert!(state.begin(&admission, duplicate, &request).is_none());
        assert_eq!(admission.pending_effects(), 1);
        let stale_result = WorkerResult {
            outcome: Ok(CommandOutcome::default()),
            history_error: None,
            usage_result: None,
        };
        assert!(
            state
                .finish(ticket + 1, request.clone(), stale_result)
                .is_none()
        );
        assert!(state.is_pending());
        let result = WorkerResult {
            outcome: Ok(CommandOutcome::default()),
            history_error: None,
            usage_result: None,
        };
        let receipt = state.finish(ticket, request.clone(), result).unwrap();
        assert!(!state.is_pending());
        let repeated = WorkerResult {
            outcome: Ok(CommandOutcome::default()),
            history_error: None,
            usage_result: None,
        };
        assert!(state.finish(ticket, request, repeated).is_none());
        assert!(
            !receipt
                .stamp
                .presentation_is_current(WindowId::from(1), 5, 8, "tool", true)
        );
        assert!(
            !receipt
                .stamp
                .presentation_is_current(WindowId::from(1), 4, 9, "tool", true)
        );
        assert!(
            !receipt
                .stamp
                .presentation_is_current(WindowId::from(1), 4, 8, "changed", true)
        );
        assert!(!receipt.stamp.may_refocus(WindowId::from(1), false));
        assert_eq!(admission.pending_effects(), 1);
        drop(receipt);
        assert_eq!(admission.pending_effects(), 0);
    }

    #[test]
    fn blank_saved_launch_history_uses_display_label_and_canonical_usage() {
        let request = Request {
            action: Action {
                label: "Folder".into(), desc: "Saved".into(),
                action: r"C:\Data\Project".into(), args: Some(" ".into()),
            },
            history_label: Some("app Folder".into()),
            command: RunCommand::External {
                command: ExternalCommand {
                    target: r"C:\Data\Project".into(), args: Some(" ".into()), namespace: None,
                },
                association: Some(AssociationKind::SavedFolder),
                root_policy: RootLauncherPolicy::Legacy,
            },
            query: " \t".into(),
            source: ActivationSource::Click,
            settings: Settings {
                preserve_command: false,
            clear_query_after_run: false, hide_after_run: false, history_limit: 10,
                enable_toasts: true, show_error_toasts: true, show_inline_errors: true,
                toast_duration: 2.0, clipboard_modify_hide_after_apply: true,
            },
        };
        let outcome = CommandOutcome { history: HistoryPolicy::Record, ..CommandOutcome::default() };
        let result = bookkeep(Ok(outcome), &request, |entry, _| {
            assert_eq!(entry.query, " \t");
            assert_eq!(entry.action.label, "app Folder");
            assert_eq!(entry.action.action, request.action.action);
            assert_eq!(entry.action.args, request.action.args);
            Ok(())
        }, |key| {
            assert_eq!(key, request.action.action);
            Ok(1)
        });
        assert!(result.outcome.is_ok());
        assert_eq!(request.action.label, "Folder");
    }

    #[test]
    fn bookkeeping_attempts_both_stores_after_success_without_relaunch() {
        let request = Request {
            history_label: None,
            action: Action {
                label: "Tool".into(),
                desc: String::new(),
                action: "tool.exe".into(),
                args: Some("--arg".into()),
            },
            command: RunCommand::External { command: ExternalCommand {
                target: "tool.exe".into(),
                args: Some("--arg".into()),
                namespace: None,
            }, association: None, root_policy: RootLauncherPolicy::Legacy },
            query: "tool".into(),
            source: ActivationSource::Click,
            settings: Settings {
                preserve_command: false,
            clear_query_after_run: false,
                hide_after_run: false,
                history_limit: 10,
                enable_toasts: true,
                show_error_toasts: true,
                show_inline_errors: true,
                toast_duration: 2.0, clipboard_modify_hide_after_apply: true,
            },
        };
        let outcome = CommandOutcome {
            history: HistoryPolicy::Record,
            ..CommandOutcome::default()
        };
        let result = bookkeep(
            Ok(outcome),
            &request,
            |entry, limit| {
                assert_eq!(entry.query, "tool");
                assert_eq!(entry.action, request.action);
                assert_eq!(entry.source.as_deref(), Some("click"));
                assert_eq!(limit, 10);
                Err("history failed".into())
            },
            |key| {
                assert_eq!(key, "tool.exe");
                Ok(4)
            },
        );
        assert!(result.outcome.is_ok());
        assert_eq!(result.history_error.as_deref(), Some("history failed"));
        assert_eq!(result.usage_result, Some(Ok(4)));
    }
}
