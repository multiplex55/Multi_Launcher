//! Checked saved macro and note destinations for radial dispatch.
use super::*;
use multi_launcher::commands::{Command, MacroCommand, NoteCommand};
use multi_launcher::radial::dynamic::{FrozenBinding, MacroDocumentSnapshot, RuntimeTargetIdentity};
use multi_launcher::universal_actions::ActionTarget;
use multi_launcher::radial::handoff::InteractionRequirement;

pub(super) struct Reveal {
    pub(super) revision: u64,
    pub(super) config: multi_launcher::radial::model::ConfigRevision,
    pub(super) foreground: ForegroundIdentity,
    pub(super) keyboard_target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
    pub(super) binding: FrozenBinding,
    pub(super) command: Command,
    pub(super) current: Arc<dyn Fn() -> bool + Send + Sync>,
    pub(super) _permit: EffectPermit,
}

impl Reveal {
    pub(super) fn current(&self, revision: u64) -> bool {
        self.revision == revision && (self.current)() && current_foreground_identity() == Some(self.foreground)
    }
}

pub(super) fn requirement(binding: &FrozenBinding, original: InteractionRequirement) -> InteractionRequirement {
    match binding {
        FrozenBinding::Runtime { target: ActionTarget::MkMacro { .. }, identity: Some(RuntimeTargetIdentity::MacroSnapshot { .. }), .. } => InteractionRequirement::LauncherUi,
        _ => original,
    }
}

enum SavedDestination {
    Macro { id: u64, document: MacroDocumentSnapshot },
    Note { slug: String, version: u64 },
}

fn destination(binding: &FrozenBinding, command: &Command) -> Option<SavedDestination> {
    match (binding, command) {
        (FrozenBinding::Runtime { target: ActionTarget::MkMacro { id },
            identity: Some(RuntimeTargetIdentity::MacroSnapshot { document }), .. },
            Command::Macro(MacroCommand::MkRun(selected))) if id == selected => {
            Some(SavedDestination::Macro { id: *id, document: document.clone() })
        }
        (FrozenBinding::Runtime { target: ActionTarget::Note { slug },
            identity: Some(RuntimeTargetIdentity::Note { catalog_version }), .. },
            Command::Note(NoteCommand::Open { slug: selected })) if slug == selected => {
            Some(SavedDestination::Note { slug: slug.clone(), version: *catalog_version })
        }
        _ => None,
    }
}

fn host_admitted(visible: bool, active: bool, native_matches: bool, owner_current: bool) -> bool {
    visible && active && native_matches && owner_current
}

impl RootWindow {
    pub(super) fn queue_radial_saved_action(
        &mut self, binding: FrozenBinding, command: Command, current: Arc<dyn Fn() -> bool + Send + Sync>,
        permit: EffectPermit, foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>,
        keyboard_target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
        config: multi_launcher::radial::model::ConfigRevision,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        if self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && window.is_window_active() {
            return self.dispatch_radial_saved_action(&binding, &command, keyboard_target, current, window, cx);
        }
        let source = foreground.ok_or_else(|| anyhow::anyhow!("The radial invocation has no native foreground."))?;
        let foreground = ForegroundIdentity { hwnd: source.hwnd, process_id: source.pid, thread_id: source.tid };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let reveal = Reveal { revision, config, foreground, keyboard_target, binding, command, current, _permit: permit };
        anyhow::ensure!(self.root_visibility.queue_visible(RootVisibilityRequest::RadialSaved(reveal)),
            "The launcher could not accept the radial destination.");
        Ok(())
    }

    /// The caller supplies the admitted radial turn and the established launcher
    /// host after the shared interaction handoff has restored it.
    pub(in crate::gpui_frontend) fn dispatch_radial_saved_action(
        &mut self, binding: &FrozenBinding, command: &Command,
        keyboard_target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
        current: Arc<dyn Fn() -> bool + Send + Sync>, window: &mut Window, cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(current() && !self.restart_admission.is_fenced(), "The radial action was superseded.");
        let native = self.native_window;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let visible = native.is_some_and(|native| json_utility::native_host_current(&self.root_visibility, revision, Some(native), false));
        let native_matches = native.is_some_and(|native| checked_native_window(window) == Ok(Some(native))
            && current_foreground_identity() == Some(native.identity));
        let owner_current = self.root_window == Some(window.window_handle())
            && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx);
        anyhow::ensure!(host_admitted(visible, window.is_window_active(), native_matches, owner_current),
            "The launcher is not the current visible radial destination.");
        match destination(binding, command) {
            Some(SavedDestination::Macro { id, document }) => {
                anyhow::ensure!(self.mkmacro_search_enabled(), "The macro provider is disabled.");
                self.start_radial_saved_macro(document, id, keyboard_target, current, window, cx);
            }
            Some(SavedDestination::Note { slug, version }) => {
                self.open_radial_saved_note(slug, version, current, window, cx);
            }
            None => {
                anyhow::bail!("The radial saved target changed.");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(target: ActionTarget, identity: Option<RuntimeTargetIdentity>) -> FrozenBinding {
        FrozenBinding::Runtime {
            target, identity, action_id: multi_launcher::universal_actions::action_ids::RESULT_EXECUTE,
            selected_action: Action { label: "Saved".into(), desc: "Saved".into(), action: "saved".into(), args: None },
        }
    }

    #[::core::prelude::v1::test]
    fn saved_dispatch_requires_matching_target_command_and_receipt() {
        let note = binding(ActionTarget::Note { slug: "alpha".into() }, Some(RuntimeTargetIdentity::Note { catalog_version: 4 }));
        assert!(destination(&note, &Command::Note(NoteCommand::Open { slug: "alpha".into() })).is_some());
        assert!(destination(&note, &Command::Note(NoteCommand::Open { slug: "beta".into() })).is_none());
        let no_receipt = binding(ActionTarget::Note { slug: "alpha".into() }, None);
        assert!(destination(&no_receipt, &Command::Note(NoteCommand::Open { slug: "alpha".into() })).is_none());
        let doc = Arc::new(multi_launcher::mkmacro::model::MkMacroDocument::default());
        let macro_binding = binding(ActionTarget::MkMacro { id: 8 }, Some(RuntimeTargetIdentity::MacroSnapshot {
            document: MacroDocumentSnapshot::new(doc),
        }));
        assert!(destination(&macro_binding, &Command::Macro(MacroCommand::MkRun(8))).is_some());
        assert!(destination(&macro_binding, &Command::Macro(MacroCommand::MkRun(9))).is_none());
        assert!(destination(&macro_binding, &Command::Note(NoteCommand::Open { slug: "alpha".into() })).is_none());
    }

    #[::core::prelude::v1::test]
    fn hidden_or_changed_host_cannot_receive_saved_actions() {
        assert!(host_admitted(true, true, true, true));
        assert!(!host_admitted(false, true, true, true));
        assert!(!host_admitted(true, false, true, true));
        assert!(!host_admitted(true, true, false, true));
        assert!(!host_admitted(true, true, true, false));
    }
}
