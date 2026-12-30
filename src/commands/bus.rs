use super::{
    ActivationSource, Command, CommandError, CommandHost, CommandInvocation, CommandOutcome,
    ExternalCommand, ExternalCommandHost,
};
use crate::actions::Action;
use crate::commands::handlers::{
    handle_batch_rename, handle_calendar, handle_clipboard_modify_with_history_query,
    handle_color_pick, handle_coordinate_tool, handle_crop, handle_data, handle_diff,
    handle_checked_headless_effect, handle_checked_tempfile_mutation, handle_external, handle_file_search, handle_hash_generator,
    handle_headless_gui_with_history_query, handle_hotfolder, handle_json_utility, handle_launcher,
    handle_link, handle_mouse_gesture, handle_multi_manager, handle_note, handle_ocr,
    handle_paste_sequence, handle_pinboard, handle_query, handle_radial, handle_recording,
    handle_screen_draw, handle_screenshot, handle_search_replace, handle_simple_dialog,
    handle_snippet_run, handle_table_utility, handle_todo, handle_xml_toolkit,
    handle_zip_extractor,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LauncherRunPreferences {
    pub clear_query_after_run: bool,
    pub hide_after_run: bool,
    pub refocus: bool,
}

#[derive(Debug, Default)]
pub struct CommandBus;

pub fn normalize_outcome_for_root_policy(
    outcome: CommandOutcome,
    root_policy: crate::universal_actions::RootLauncherPolicy,
) -> CommandOutcome {
    if root_policy == crate::universal_actions::RootLauncherPolicy::Legacy { return outcome; }
    CommandOutcome { history: outcome.history, toasts: outcome.toasts, favorite_log: outcome.favorite_log, ..CommandOutcome::default() }
}

impl CommandBus {
    /// Settle a checked Todo mutation without executing its write again.
    pub fn complete_checked_todo_mutation(
        &self, command: super::TodoCommand, action: &Action, source: ActivationSource,
        current_query: &str, preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, super::TodoCommand::Clear | super::TodoCommand::Remove { .. } | super::TodoCommand::Done { .. }
            | super::TodoCommand::SetPriority { .. } | super::TodoCommand::SetTags { .. })
            || super::parse_action(action).ok() != Some(Command::Todo(command.clone())) {
            return Err(CommandError::new("launcher", "Invalid checked Todo mutation"));
        }
        let invocation = CommandInvocation { command: Command::Todo(command), original_action: action.clone(), query_override: None, source };
        super::handlers::checked_todo_mutation_outcome(&invocation, current_query, preferences, result)
    }

    /// Settle a checked Todo Add without executing its write again.
    pub fn complete_checked_todo_add(
        &self, command: super::TodoCommand, action: &Action, source: ActivationSource,
        preserve_command: bool, preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, super::TodoCommand::Add { .. })
            || super::parse_action(action).ok() != Some(Command::Todo(command.clone())) {
            return Err(CommandError::new("launcher", "Invalid checked Todo Add"));
        }
        let invocation = CommandInvocation { command: Command::Todo(command), original_action: action.clone(), query_override: None, source };
        super::handlers::checked_todo_add_outcome(&invocation, preserve_command, preferences, result)
    }

    /// Complete a restore admitted by the Dashboard's exact saved layout receipt.
    pub fn complete_checked_dashboard_layout(
        &self, receipt: &crate::plugins::layout::LayoutCommandReceipt, action: &Action,
        source: ActivationSource, preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::commands::LayoutCommand;
        let Ok(command) = super::parse_action(action) else {
            return Err(CommandError::new("layout", "Invalid checked Dashboard layout"));
        };
        let valid = receipt.is_dashboard_action(action) && match (&command, receipt.operation()) {
            (Command::Layout(LayoutCommand::Load { name, flags }), crate::plugins::layout::LayoutOperation::Load) =>
                name == receipt.name() && flags.as_deref() == receipt.flags(),
            (Command::Layout(LayoutCommand::Remove { name, flags: None }), crate::plugins::layout::LayoutOperation::Remove) => name == receipt.name(),
            (Command::Layout(LayoutCommand::Edit), crate::plugins::layout::LayoutOperation::Edit) => true,
            _ => false,
        };
        if source != ActivationSource::Dashboard || !valid {
            return Err(CommandError::new("layout", "Invalid checked Dashboard layout"));
        }
        let invocation = CommandInvocation { command, original_action: action.clone(), query_override: None, source };
        handle_checked_headless_effect(LauncherRunPreferences { clear_query_after_run: false, ..preferences }, &invocation, result)
    }
    /// Complete one admitted stock System search action.
    pub fn complete_checked_system_action(&self, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>) -> Result<CommandOutcome, CommandError> {
        use crate::plugin::Plugin;
        let Ok(command @ Command::System(super::SystemCommand::Shutdown | super::SystemCommand::Reboot | super::SystemCommand::Lock | super::SystemCommand::Logoff)) = super::parse_action(action) else {
            return Err(CommandError::new("system", "Invalid checked System action"));
        };
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter | ActivationSource::Dashboard)
            || !crate::plugins::system::SystemPlugin.search("sys").contains(action) {
            return Err(CommandError::new("system", "Invalid checked System action"));
        }
        let invocation = CommandInvocation { command, original_action: action.clone(), query_override: None, source };
        let preferences = LauncherRunPreferences {
            clear_query_after_run: preferences.clear_query_after_run && source != ActivationSource::Dashboard,
            ..preferences
        };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    pub fn complete_checked_process_kill(
        &self, pid: u32, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        let command = Command::System(super::SystemCommand::ProcessKill(pid));
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter | ActivationSource::Dashboard)
            || super::parse_action(action).ok() != Some(command.clone()) {
            return Err(CommandError::new("processes", "Invalid checked Process Kill action"));
        }
        let invocation = CommandInvocation { command, original_action: action.clone(), query_override: None, source };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    /// Settle a snapshot-checked Virtual Desktop search action with launcher policy.
    pub fn complete_checked_virtual_desktop_action(
        &self, action: &Action, source: ActivationSource, preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use super::VirtualDesktopCommand;
        let Ok(command @ Command::VirtualDesktop(
            VirtualDesktopCommand::List | VirtualDesktopCommand::Current |
            VirtualDesktopCommand::Switch { .. } | VirtualDesktopCommand::SwitchNext |
            VirtualDesktopCommand::SwitchPrevious | VirtualDesktopCommand::ActivateWindow { .. } |
            VirtualDesktopCommand::MoveWindow { .. } | VirtualDesktopCommand::MoveActiveWindow { .. } | VirtualDesktopCommand::Create |
            VirtualDesktopCommand::CloseCurrent | VirtualDesktopCommand::Rename { .. } | VirtualDesktopCommand::Launch(_) |
            VirtualDesktopCommand::BindWorkspace { .. } | VirtualDesktopCommand::UnbindWorkspace { .. }
        )) = super::parse_action(action) else {
            return Err(CommandError::new("launcher", "Invalid checked Virtual Desktop action"));
        };
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter) {
            return Err(CommandError::new("launcher", "Invalid Virtual Desktop activation"));
        }
        let invocation = CommandInvocation { command, original_action: action.clone(), query_override: None, source };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    /// Settle only the explicit desktop GUID switch admitted by a Gesture.
    pub fn complete_checked_gesture_desktop_switch(
        &self, target: &crate::virtual_desktop::VirtualDesktopId, action: &Action,
        source: ActivationSource, preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use super::VirtualDesktopCommand;
        let Ok(command) = super::parse_action(action) else {
            return Err(CommandError::new("launcher", "Invalid Gesture desktop switch"));
        };
        let Command::VirtualDesktop(VirtualDesktopCommand::Switch { target: actual }) = &command else {
            return Err(CommandError::new("launcher", "Invalid Gesture desktop switch"));
        };
        if source != ActivationSource::Gesture || action.action != "vd:switch"
            || crate::virtual_desktop::VirtualDesktopId::parse(actual).ok().as_ref() != Some(target) {
            return Err(CommandError::new("launcher", "Invalid Gesture desktop switch"));
        }
        let invocation = CommandInvocation { command, original_action: action.clone(), query_override: None, source };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    /// Settle an explicitly admitted stock Data Folder action after its checked open.
    pub fn complete_checked_data_folder(
        &self, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::plugin::Plugin;
        let command = Command::Data(super::DataCommand::OpenFolder);
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || super::parse_action(action).ok() != Some(command.clone())
            || !crate::plugins::data::DataPlugin.search("data folder").contains(action)
        {
            return Err(CommandError::new("launcher", "Invalid checked Data Folder action"));
        }
        result.map_err(|error| CommandError::new("data", error.to_string()).with_gui_failure_policy())?;
        Ok(CommandOutcome { focus: preferences.refocus, ..CommandOutcome::default() })
    }
    /// Settle the exact stock Keys Search action after the guarded handoff.
    pub fn complete_checked_keys_search_action(
        &self, spec: &str, query: &str, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::plugin::Plugin;
        let command = Command::System(super::SystemCommand::Keys(spec.to_owned()));
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || super::parse_action(action).ok() != Some(command.clone())
            || !crate::plugins::keys::KeysPlugin.search(query).contains(action)
        {
            return Err(CommandError::new("launcher", "Invalid checked Keys Search action"));
        }
        let invocation = CommandInvocation {
            command, original_action: action.clone(), query_override: None, source,
        };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    /// Settle the reviewed Layout command using the ordinary launcher policy.
    pub fn complete_checked_layout_search_action(
        &self,
        receipt: &crate::plugins::layout::LayoutCommandReceipt,
        query: &str,
        action: &Action,
        source: ActivationSource,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::plugins::layout::LayoutOperation;
        let Ok(command) = super::parse_action(action) else {
            return Err(CommandError::new("launcher", "Invalid checked Layout Search action"));
        };
        let valid = matches!((&command, receipt.operation()),
            (Command::Layout(super::LayoutCommand::Save { .. }), LayoutOperation::Save) |
            (Command::Layout(super::LayoutCommand::Load { .. }), LayoutOperation::Load) |
            (Command::Layout(super::LayoutCommand::Remove { .. }), LayoutOperation::Remove) |
            (Command::Layout(super::LayoutCommand::Edit), LayoutOperation::Edit));
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || !receipt.matches(query, action) || !valid
        {
            return Err(CommandError::new("launcher", "Invalid checked Layout Search action"));
        }
        let invocation = CommandInvocation {
            command, original_action: action.clone(), query_override: None, source,
        };
        handle_checked_headless_effect(preferences, &invocation, result)
    }

    /// The reviewed typed row owns the command. Parsing the legacy display
    /// action again could reinterpret a literal command as an editor action.
    pub fn complete_checked_shell_search_action(
        &self,
        row: &crate::plugins::shell::ShellSearchRow,
        source: ActivationSource,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use super::ShellCommand;
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || !matches!(row.command(), ShellCommand::Run { .. } | ShellCommand::Add { .. } | ShellCommand::Remove { .. })
        {
            return Err(CommandError::new("launcher", "Invalid checked Shell Search action"));
        }
        let invocation = CommandInvocation {
            command: Command::Shell(row.command().clone()), original_action: row.action().clone(),
            query_override: None, source,
        };
        let mut outcome = handle_checked_headless_effect(preferences, &invocation, result)?;
        // History replays the legacy action without the typed receipt. Only
        // persist it if replay would still mean the same operation.
        if super::parse_action(row.action()).as_ref().ok() != Some(&invocation.command) {
            outcome.history = super::HistoryPolicy::Skip;
        }
        Ok(outcome)
    }

    /// Settle the exact stock Task Manager Search action after its effect.
    pub fn complete_checked_task_manager_search_action(
        &self,
        action: &Action,
        source: ActivationSource,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::plugin::Plugin;
        let command = Command::Shell(super::ShellCommand::TaskManager);
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || super::parse_action(action).ok() != Some(command.clone())
            || !crate::plugins::task_manager::TaskManagerPlugin.search("tm").contains(action)
        {
            return Err(CommandError::new("launcher", "Invalid checked Task Manager Search action"));
        }
        let invocation = CommandInvocation {
            command, original_action: action.clone(), query_override: None, source,
        };
        handle_checked_headless_effect(preferences, &invocation, result)
    }

    /// Complete only the exact stock Task Manager action admitted by a Gesture.
    pub fn complete_checked_gesture_task_manager_action(
        &self, action: &Action, source: ActivationSource, preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::plugin::Plugin as _;
        let command = Command::Shell(super::ShellCommand::TaskManager);
        if source != ActivationSource::Gesture || super::parse_action(action).ok() != Some(command.clone())
            || !crate::plugins::task_manager::TaskManagerPlugin.search("tm").contains(action) {
            return Err(CommandError::new("launcher", "Invalid checked Task Manager Gesture"));
        }
        let invocation = CommandInvocation { command, original_action: action.clone(), query_override: None, source };
        handle_checked_headless_effect(preferences, &invocation, result)
    }

    /// Settle a completed Media Search effect using the ordinary launcher policy.
    pub fn complete_checked_dashboard_media_action(
        &self, command: super::MediaCommand, action: &Action, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::plugin::Plugin as _;
        let command = Command::Media(command);
        if !crate::plugins::media::MediaPlugin.search("media").iter().any(|stock|
            stock == action && super::parse_action(stock).ok().as_ref() == Some(&command))
        {
            return Err(CommandError::new("media", "Invalid checked Dashboard Media action"));
        }
        let invocation = CommandInvocation {
            command, original_action: action.clone(), query_override: None, source: ActivationSource::Dashboard,
        };
        handle_checked_headless_effect(LauncherRunPreferences {
            clear_query_after_run: false, hide_after_run: false, refocus: false,
        }, &invocation, result)
    }

    pub fn complete_checked_media_search_action(
        &self,
        command: super::MediaCommand,
        action: &Action,
        source: ActivationSource,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter) {
            return Err(CommandError::new("launcher", "Invalid checked Media Search action"));
        }
        self.complete_media_search_action(command, action, source, preferences, result)
    }

    pub fn complete_checked_gesture_media_search_action(
        &self, command: super::MediaCommand, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if source != ActivationSource::Gesture {
            return Err(CommandError::new("launcher", "Invalid checked Media Gesture"));
        }
        self.complete_media_search_action(command, action, source, preferences, result)
    }

    fn complete_media_search_action(
        &self, command: super::MediaCommand, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::plugin::Plugin;
        if super::parse_action(action).ok() != Some(Command::Media(command))
            || !crate::plugins::media::MediaPlugin.search("media").contains(action)
        {
            return Err(CommandError::new("launcher", "Invalid checked Media Search action"));
        }
        let invocation = CommandInvocation {
            command: Command::Media(command),
            original_action: action.clone(),
            query_override: None,
            source,
        };
        handle_checked_headless_effect(preferences, &invocation, result)
    }

    /// Complete an already admitted typed Timer or Alarm creation.
    pub fn complete_checked_timer_start(
        &self,
        command: super::TimerCommand,
        action: &Action,
        raw_query: &str,
        source: ActivationSource,
        preserve_command: bool,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, super::TimerCommand::Start { .. } | super::TimerCommand::AlarmSet { .. })
            || super::parse_action(action).ok() != Some(Command::Timer(command.clone()))
        {
            return Err(CommandError::new("launcher", "Invalid checked timer start command"));
        }
        let invocation = CommandInvocation {
            command: Command::Timer(command), original_action: action.clone(), query_override: None, source,
        };
        super::handlers::checked_timer_start_outcome(&invocation, raw_query, preserve_command, preferences, result)
    }
    /// Account for an exact Timer card action after the session mutation settles.
    pub fn complete_checked_dashboard_timer_action(
        &self,
        operation: crate::plugins::timer_session::DashboardTimerAction,
        action: &Action,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        let command = Command::Timer(operation.command());
        if action != &operation.action() || super::parse_action(action).ok() != Some(command.clone()) {
            return Err(CommandError::new("launcher", "Invalid checked Dashboard Timer action"));
        }
        let invocation = CommandInvocation {
            command,
            original_action: action.clone(),
            query_override: Some(operation.query().into()),
            source: ActivationSource::Dashboard,
        };
        let mut outcome = handle_checked_headless_effect(preferences, &invocation, result)?;
        if !preferences.clear_query_after_run {
            outcome.query = super::QueryPolicy::Set(operation.query().into());
        }
        outcome.search = true;
        outcome.invalidate_results = true;
        Ok(outcome)
    }

    /// Complete a checked Search Pause/Resume without dispatching it a second time.
    pub fn complete_checked_timer_search_mutation(
        &self,
        command: super::TimerCommand,
        action: &Action,
        source: ActivationSource,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter
                | ActivationSource::RadialRelease | ActivationSource::RadialShortcut | ActivationSource::RadialHotstring)
        {
            return Err(CommandError::new("launcher", "Invalid checked Timer Search action"));
        }
        self.complete_timer_search_mutation(command, action, source, preferences, result)
    }

    /// Settle only a checked Gesture Pause or Resume.
    pub fn complete_checked_gesture_timer_mutation(
        &self, command: super::TimerCommand, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if source != ActivationSource::Gesture || !matches!(command, super::TimerCommand::Pause(_) | super::TimerCommand::Resume(_)) {
            return Err(CommandError::new("launcher", "Invalid checked Timer Gesture"));
        }
        self.complete_timer_search_mutation(command, action, source, preferences, result)
    }

    fn complete_timer_search_mutation(
        &self, command: super::TimerCommand, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, super::TimerCommand::Pause(_) | super::TimerCommand::Resume(_) | super::TimerCommand::Cancel(_))
            || action.desc != "Timer" || action.args.is_some()
            || super::parse_action(action).ok() != Some(Command::Timer(command.clone()))
        {
            return Err(CommandError::new("launcher", "Invalid checked Timer Search action"));
        }
        let invocation = CommandInvocation {
            command: Command::Timer(command), original_action: action.clone(), query_override: None, source,
        };
        let mut outcome = handle_checked_headless_effect(preferences, &invocation, result)?;
        outcome.search = true;
        outcome.invalidate_results = true;
        Ok(outcome)
    }

    /// Settle an admitted Stopwatch Search result without repeating the effect.
    pub fn complete_checked_stopwatch_search_action(
        &self,
        command: super::TimerCommand,
        action: &Action,
        source: ActivationSource,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter | ActivationSource::RadialRelease) {
            return Err(CommandError::new("launcher", "Invalid checked Stopwatch Search activation"));
        }
        self.complete_stopwatch_action(command, action, source, preferences, result)
    }

    /// Complete the exact Stopwatch action after a checked Gesture effect.
    pub fn complete_checked_gesture_stopwatch_action(
        &self, command: super::TimerCommand, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        if source != ActivationSource::Gesture {
            return Err(CommandError::new("launcher", "Invalid Stopwatch Gesture activation"));
        }
        self.complete_stopwatch_action(command, action, source, preferences, result)
    }

    fn complete_stopwatch_action(
        &self, command: super::TimerCommand, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use super::TimerCommand;
        if !matches!(
            command,
            TimerCommand::StopwatchStart(_)
                | TimerCommand::StopwatchShow(_)
                | TimerCommand::StopwatchPause(_)
                | TimerCommand::StopwatchResume(_)
                | TimerCommand::StopwatchStop(_)
        ) || action.desc != "Stopwatch"
            || action.args.is_some()
            || super::parse_action(action).ok() != Some(Command::Timer(command.clone()))
        {
            return Err(CommandError::new("launcher", "Invalid checked Stopwatch Search action"));
        }
        let changed = !matches!(command, TimerCommand::StopwatchShow(_));
        let invocation = CommandInvocation {
            command: Command::Timer(command),
            original_action: action.clone(),
            query_override: None,
            source,
        };
        let mut outcome = handle_checked_headless_effect(preferences, &invocation, result)?;
        if changed {
            outcome.search = true;
            outcome.invalidate_results = true;
        }
        Ok(outcome)
    }

    /// Complete an atomically committed checked History clear without repeating its effect.
    pub fn complete_checked_history_clear(&self, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>) -> Result<CommandOutcome, CommandError> {
        if crate::plugins::history::clear_action("hi clear").as_ref() != Some(action)
            || super::parse_action(action).ok() != Some(Command::Storage(super::StorageCommand::HistoryClear)) {
            return Err(CommandError::new("launcher", "Invalid checked History clear"));
        }
        let invocation = CommandInvocation { command: Command::Storage(super::StorageCommand::HistoryClear), original_action: action.clone(), query_override: None, source };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    /// Complete the exact checked stock temp directory open without repeating its effect.
    pub fn complete_checked_tempfile_open(&self, action: &Action, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>) -> Result<CommandOutcome, CommandError> {
        if *action != crate::plugins::tempfile::open_directory_action("tmp open").unwrap()
            || super::parse_action(action).ok() != Some(Command::Storage(super::StorageCommand::TempfileOpen)) {
            return Err(CommandError::new("launcher", "Invalid checked temporary directory open"));
        }
        let invocation = CommandInvocation { command: Command::Storage(super::StorageCommand::TempfileOpen), original_action: action.clone(), query_override: None, source };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    /// Complete an exact checked temporary-file search Open without repeating the effect.
    pub fn complete_checked_tempfile_search_open(
        &self, row: &crate::actions::tempfiles::ListedTempFile, source: ActivationSource,
        preferences: LauncherRunPreferences, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        let Ok(command @ Command::External(_)) = super::parse_action(&row.action) else {
            return Err(CommandError::new("launcher", "Invalid checked temporary-file Open"));
        };
        if !row.is_search_open() {
            return Err(CommandError::new("launcher", "Invalid checked temporary-file receipt"));
        }
        let invocation = CommandInvocation { command, original_action: row.action.clone(), query_override: None, source };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    /// Complete a file Open bound to an exact Dashboard listing receipt.
    pub fn complete_checked_dashboard_tempfile_open(
        &self,
        row: &crate::actions::tempfiles::ListedTempFile,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        let action = &row.action;
        let Ok(command @ Command::Storage(super::StorageCommand::TempfileOpenFile(_))) = super::parse_action(action) else {
            return Err(CommandError::new("launcher", "Invalid checked Dashboard temporary file Open"));
        };
        if !row.is_dashboard_open() {
            return Err(CommandError::new("launcher", "Invalid checked Dashboard temporary file receipt"));
        }
        let invocation = CommandInvocation {
            command,
            original_action: action.clone(),
            query_override: Some(action.label.clone()),
            source: ActivationSource::Dashboard,
        };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    /// Complete an already opened checked temporary file without repeating its effect.
    pub fn complete_checked_tempfile_new(&self, command: super::StorageCommand, action: &Action,
        source: ActivationSource, preserve_command: bool, preferences: LauncherRunPreferences,
        result: anyhow::Result<()>) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, super::StorageCommand::TempfileNew(_))
            || super::parse_action(action).ok() != Some(Command::Storage(command.clone())) {
            return Err(CommandError::new("launcher", "Invalid checked temporary file creation"));
        }
        let invocation = CommandInvocation { command: Command::Storage(command), original_action: action.clone(), query_override: None, source };
        super::handlers::checked_tempfile_new_outcome(&invocation, preserve_command, preferences, result)
    }
    pub fn complete_checked_tempfile_mutation(&self, command: super::StorageCommand, action: &Action,
        source: ActivationSource, effect: anyhow::Result<()>, preferences: LauncherRunPreferences) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, super::StorageCommand::TempfileRemove(_) | super::StorageCommand::TempfileAlias { .. })
            || super::parse_action(action).ok() != Some(Command::Storage(command.clone())) {
            return Err(CommandError::new("launcher", "Invalid temporary file mutation"));
        }
        let invocation = CommandInvocation { command: Command::Storage(command), original_action: action.clone(), query_override: None, source };
        handle_checked_tempfile_mutation(preferences, &invocation, effect)
    }
    /// Settle the Windows Shell result without dispatching another cleanup.
    pub fn complete_checked_recycle_clean(
        &self,
        action: &Action,
        source: ActivationSource,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::plugin::Plugin as _;
        let command = Command::Storage(super::StorageCommand::RecycleClean);
        if !matches!(source, ActivationSource::Enter | ActivationSource::Click)
            || crate::plugins::recycle::RecyclePlugin.search("rec").first() != Some(action)
            || super::parse_action(action).as_ref().ok() != Some(&command)
        {
            return Err(CommandError::new("launcher", "Invalid checked Recycle Bin cleanup"));
        }
        let invocation = CommandInvocation {
            command,
            original_action: action.clone(),
            query_override: None,
            source,
        };
        let mut outcome = handle_checked_headless_effect(preferences, &invocation, result)?;
        outcome.toasts.push(super::ToastPolicy::Success("Emptied Recycle Bin".into()));
        Ok(outcome)
    }

    /// Settle a Dashboard cleanup without changing the launcher's query or visibility.
    pub fn complete_checked_dashboard_recycle_clean(
        &self, action: &Action, source: ActivationSource, result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        use crate::plugin::Plugin as _;
        let command = Command::Storage(super::StorageCommand::RecycleClean);
        if source != ActivationSource::Dashboard
            || crate::plugins::recycle::RecyclePlugin.search("rec").first() != Some(action)
            || super::parse_action(action).ok() != Some(command.clone()) {
            return Err(CommandError::new("launcher", "Invalid checked Dashboard Recycle Bin cleanup"));
        }
        let invocation = CommandInvocation {
            command, original_action: action.clone(), query_override: None, source,
        };
        let preferences = LauncherRunPreferences {
            clear_query_after_run: false, hide_after_run: false, refocus: false,
        };
        let mut outcome = handle_checked_headless_effect(preferences, &invocation, result)?;
        outcome.toasts.push(super::ToastPolicy::Success("Emptied Recycle Bin".into()));
        Ok(outcome)
    }

    /// Complete a checked stock temporary-file clear without repeating the
    /// held-file effect. Only a fully confirmed clear receives normal success
    /// query, visibility, history, and usage policy.
    pub fn complete_checked_tempfile_clear(
        &self,
        action: &Action,
        source: ActivationSource,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<crate::actions::tempfiles::CheckedTempClearOutcome>,
    ) -> Result<CommandOutcome, CommandError> {
        if crate::plugins::tempfile::clear_action("tmp clear").as_ref() != Some(action)
            || super::parse_action(action).ok() != Some(Command::Storage(super::StorageCommand::TempfileClear))
        {
            return Err(CommandError::new("launcher", "Invalid checked temporary-file clear"));
        }
        let result = match result {
            Ok(crate::actions::tempfiles::CheckedTempClearOutcome::Cleared { .. }) => Ok(()),
            Ok(crate::actions::tempfiles::CheckedTempClearOutcome::Partial { removed, reason }) => {
                return Err(CommandError::new(
                    "tempfile_clear_partial",
                    format!("Removed {removed} temporary file(s), but {reason}. Inspect the remaining files before retrying."),
                ).with_gui_failure_policy());
            }
            Ok(crate::actions::tempfiles::CheckedTempClearOutcome::EffectUncertain { confirmed_removed, reason }) => {
                return Err(CommandError::new(
                    "tempfile_clear_uncertain",
                    format!("Confirmed {confirmed_removed} temporary file(s) removed, but another deletion is uncertain: {reason}. Inspect the directory before retrying."),
                ).with_gui_failure_policy());
            }
            Err(error) => Err(error),
        };
        let invocation = CommandInvocation {
            command: Command::Storage(super::StorageCommand::TempfileClear),
            original_action: action.clone(),
            query_override: None,
            source,
        };
        handle_checked_headless_effect(preferences, &invocation, result)
    }
    /// Complete a checked folder write without repeating its filesystem effect.
    pub fn complete_checked_folder(&self, command: super::StorageCommand, action: &Action,
        source: ActivationSource, preserve_command: bool, preferences: LauncherRunPreferences,
        result: anyhow::Result<()>) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, super::StorageCommand::FolderAdd(_) | super::StorageCommand::FolderRemove(_)) {
            return Err(CommandError::new("launcher", "Invalid checked storage authoring command"));
        }
        let invocation = CommandInvocation { command: Command::Storage(command), original_action: action.clone(), query_override: None, source };
        super::handlers::checked_storage_authoring_outcome(&invocation, preserve_command, preferences, result)
    }

    /// Complete a checked bookmark write without repeating its filesystem effect.
    pub fn complete_checked_bookmark(&self, command: super::StorageCommand, action: &Action,
        source: ActivationSource, preserve_command: bool, preferences: LauncherRunPreferences,
        result: anyhow::Result<()>) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, super::StorageCommand::BookmarkAdd(_) | super::StorageCommand::BookmarkRemove(_)) {
            return Err(CommandError::new("launcher", "Invalid checked bookmark command"));
        }
        let invocation = CommandInvocation { command: Command::Storage(command), original_action: action.clone(), query_override: None, source };
        super::handlers::checked_storage_authoring_outcome(&invocation, preserve_command, preferences, result)
    }

    /// Complete a checked stock Snippet Add/Edit write without dispatching its
    /// filesystem effect a second time.
    pub fn complete_checked_snippet_add(&self, command: super::StorageCommand, action: &Action,
        source: ActivationSource, preserve_command: bool, preferences: LauncherRunPreferences,
        result: anyhow::Result<()>) -> Result<CommandOutcome, CommandError> {
        if !matches!(command, super::StorageCommand::SnippetAdd { .. })
            || super::parse_action(action).ok() != Some(Command::Storage(command.clone())) {
            return Err(CommandError::new("launcher", "Invalid checked snippet write"));
        }
        let invocation = CommandInvocation { command: Command::Storage(command), original_action: action.clone(), query_override: None, source };
        super::handlers::checked_storage_authoring_outcome(&invocation, preserve_command, preferences, result)
    }

    /// Apply the normal alias-only launcher policy to a completed checked snippet write.
    pub fn complete_checked_snippet_run(
        &self,
        completion: crate::snippet_prompt::PromptCompletion,
        preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        let invocation = CommandInvocation {
            command: Command::Storage(super::StorageCommand::SnippetRun(completion.alias.clone())),
            original_action: completion.safe_action.clone(),
            query_override: None,
            source: completion.source,
        };
        handle_checked_headless_effect(preferences, &invocation, Ok(()))
            .map(|outcome| normalize_outcome_for_root_policy(outcome, completion.root_policy))
    }
    /// Account for a checked Dashboard copy without exposing its clipboard contents.
    pub fn complete_checked_dashboard_clipboard_copy(
        &self,
        index: usize,
        action: &Action,
        preferences: LauncherRunPreferences,
        result: anyhow::Result<()>,
    ) -> Result<CommandOutcome, CommandError> {
        let stock = crate::dashboard::widgets::clipboard_history_widget_action(index);
        let command = Command::Clipboard(super::ClipboardCommand::Copy { index });
        if action != &stock.action || super::parse_action(action).ok() != Some(command.clone()) {
            return Err(CommandError::new("clipboard", "Invalid checked Dashboard clipboard copy"));
        }
        let invocation = CommandInvocation {
            command,
            original_action: stock.action,
            query_override: stock.query_override,
            source: ActivationSource::Dashboard,
        };
        let mut outcome = handle_checked_headless_effect(preferences, &invocation, result)?;
        if !preferences.clear_query_after_run {
            outcome.query = super::QueryPolicy::Set("cb list".into());
        }
        outcome.search = true;
        outcome.invalidate_results = true;
        Ok(outcome)
    }

    /// Settle a stock Random password copy without retaining or repeating the secret.
    pub fn complete_checked_generated_password_copy(
        &self,
        length: usize,
        action: &Action,
        source: ActivationSource,
        preferences: LauncherRunPreferences,
        result: Result<crate::platform::protected_clipboard::CopyStatus, crate::password_generator::LegacyPasswordCopyError>,
    ) -> Result<CommandOutcome, CommandError> {
        let command = Command::Clipboard(super::ClipboardCommand::CopyGeneratedPassword { length });
        if !matches!(source, ActivationSource::Enter | ActivationSource::Click)
            || crate::plugins::random::password_copy_action(length).as_ref() != Some(action)
            || super::parse_action(action).ok() != Some(command.clone())
        {
            return Err(CommandError::new("password", "Invalid checked password copy"));
        }
        let invocation = CommandInvocation {
            command,
            original_action: action.clone(),
            query_override: None,
            source,
        };
        crate::commands::handlers::checked_generated_password_copy_outcome(
            preferences,
            &invocation,
            result.map_err(|error| CommandError::new("password", error.to_string())),
        )
    }

    /// Apply the normal launcher outcome to an already checked clipboard text effect.
    pub fn complete_checked_clipboard_text(
        &self,
        text: String,
        original_action: &Action,
        source: ActivationSource,
        effect: anyhow::Result<()>,
        preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        let invocation = CommandInvocation {
            command: Command::Clipboard(super::ClipboardCommand::SetText { text }),
            original_action: original_action.clone(),
            query_override: None,
            source,
        };
        handle_checked_headless_effect(preferences, &invocation, effect)
    }

    /// Apply the normal History outcome to the exact completed checked replay.
    pub fn complete_checked_history_replay(
        &self,
        index: usize,
        original_action: &Action,
        source: ActivationSource,
        effect: anyhow::Result<()>,
        preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        if original_action.args.is_some() || original_action.action != format!("history:{index}") {
            return Err(CommandError::new(
                "history", "History result changed; search History again",
            ).with_gui_failure_policy());
        }
        let invocation = CommandInvocation {
            command: Command::Storage(super::StorageCommand::HistoryLaunch(index)),
            original_action: original_action.clone(),
            query_override: None,
            source,
        };
        handle_checked_headless_effect(preferences, &invocation, effect)
    }

    /// Finish a checked Dashboard replay against the exact original History entry.
    pub fn complete_checked_dashboard_history_replay(
        &self,
        entry: &crate::history::HistoryEntry,
        effect: anyhow::Result<()>,
        preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        let action = &entry.action;
        let command = super::parse_action(action)?;
        if !matches!(&command, Command::External(external)
            if external.namespace.is_none() && external.target == action.action && external.args == action.args)
        {
            return Err(CommandError::new("history", "Invalid checked recent command").with_gui_failure_policy());
        }
        let invocation = CommandInvocation {
            command,
            original_action: action.clone(),
            query_override: Some(entry.query.clone()),
            source: ActivationSource::Dashboard,
        };
        handle_checked_headless_effect(preferences, &invocation, effect)
    }

    /// Apply the normal Calculator outcome to a completed checked effect.
    pub fn complete_checked_calculator_result(
        &self,
        command: super::CalculatorCommand,
        original_action: &Action,
        source: ActivationSource,
        effect: anyhow::Result<()>,
        preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        let invocation = CommandInvocation {
            command: Command::Calculator(command),
            original_action: original_action.clone(),
            query_override: None,
            source,
        };
        handle_checked_headless_effect(preferences, &invocation, effect)
    }

    /// Settle only the exact checked browser row. Never re-dispatch through
    /// the legacy desktop-wide tab command.
    pub fn complete_checked_browser_switch(
        &self,
        receipt: &crate::plugins::browser_tabs::BrowserTabReceipt,
        action: &Action,
        source: ActivationSource,
        effect: anyhow::Result<()>,
        preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        if !matches!(source, ActivationSource::Enter | ActivationSource::Click) {
            return Err(CommandError::new("launcher", "Invalid checked browser tab"));
        }
        self.complete_browser_switch(receipt, action, source, effect, preferences)
    }

    /// Settle a Gesture's exact checked tab through the ordinary outcome policy.
    pub fn complete_checked_gesture_browser_switch(
        &self, receipt: &crate::plugins::browser_tabs::BrowserTabReceipt, action: &Action,
        source: ActivationSource, effect: anyhow::Result<()>, preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        if source != ActivationSource::Gesture {
            return Err(CommandError::new("launcher", "Invalid checked browser tab"));
        }
        self.complete_browser_switch(receipt, action, source, effect, preferences)
    }

    fn complete_browser_switch(
        &self, receipt: &crate::plugins::browser_tabs::BrowserTabReceipt, action: &Action,
        source: ActivationSource, effect: anyhow::Result<()>, preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        if receipt.action() != *action {
            return Err(CommandError::new("launcher", "Invalid checked browser tab"));
        }
        let Ok(command @ Command::BrowserTab(super::BrowserTabCommand::Switch(_))) = super::parse_action(action) else {
            return Err(CommandError::new("launcher", "Invalid browser tab identity"));
        };
        let invocation = CommandInvocation {
            command, original_action: action.clone(), query_override: None, source,
        };
        handle_checked_headless_effect(preferences, &invocation, effect)
    }

    /// Apply the normal launcher outcome to a checked window-switch effect.
    pub fn complete_checked_window_switch(
        &self,
        hwnd: isize,
        original_action: &Action,
        source: ActivationSource,
        effect: anyhow::Result<()>,
        preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        let invocation = CommandInvocation {
            command: Command::System(super::SystemCommand::WindowSwitch(hwnd)),
            original_action: original_action.clone(),
            query_override: None,
            source,
        };
        handle_checked_headless_effect(preferences, &invocation, effect)
    }

    /// Apply ordinary launcher policy once to the result of a checked close post.
    pub fn complete_checked_window_close(
        &self,
        hwnd: isize,
        original_action: &Action,
        source: ActivationSource,
        effect: anyhow::Result<()>,
        preferences: LauncherRunPreferences,
    ) -> Result<CommandOutcome, CommandError> {
        let invocation = CommandInvocation {
            command: Command::System(super::SystemCommand::WindowClose(hwnd)),
            original_action: original_action.clone(),
            query_override: None,
            source,
        };
        handle_checked_headless_effect(preferences, &invocation, effect)
    }

    /// Execute an external command through the shared launcher outcome policy.
    pub fn dispatch_external<H: ExternalCommandHost + ?Sized>(
        &self,
        command: &ExternalCommand,
        original_action: &Action,
        source: ActivationSource,
        query_override: Option<&str>,
        host: &mut H,
    ) -> Result<CommandOutcome, CommandError> {
        let invocation = CommandInvocation {
            command: Command::External(command.clone()),
            original_action: original_action.clone(),
            query_override: query_override.map(str::to_owned),
            source,
        };
        handle_external(host, command, &invocation)
    }

    pub fn dispatch(
        &self,
        invocation: &CommandInvocation,
        host: &mut dyn CommandHost,
    ) -> Result<CommandOutcome, CommandError> {
        self.dispatch_with_history_query(invocation, host, None)
    }

    pub fn dispatch_with_history_query(
        &self,
        invocation: &CommandInvocation,
        host: &mut dyn CommandHost,
        captured_history_query: Option<&str>,
    ) -> Result<CommandOutcome, CommandError> {
        tracing::debug!(
            domain = invocation.domain(),
            kind = invocation.kind_name(),
            source = invocation.source.label(),
            "dispatching typed command"
        );
        if let Some(outcome) = handle_simple_dialog(host, &invocation.command) {
            return Ok(outcome);
        }
        match &invocation.command {
            Command::Launcher(command) => Ok(handle_launcher(host, command)),
            Command::Radial(command) => handle_radial(host, command),
            Command::Query(command) => Ok(handle_query(command, invocation.source)),
            Command::Crop(command) => Ok(handle_crop(host, command)),
            Command::JsonUtility(command) => Ok(handle_json_utility(host, command)),
            Command::ZipExtractor(command) => {
                handle_zip_extractor(host, *command, invocation.source)
            }
            Command::XmlToolkit(command) => Ok(handle_xml_toolkit(host, *command)),
            Command::TableUtility(command) => Ok(handle_table_utility(host, *command)),
            Command::BatchRename(command) => Ok(handle_batch_rename(host, *command)),
            Command::SearchReplace(command) => Ok(handle_search_replace(host, *command)),
            Command::HotFolder(command) => handle_hotfolder(host, *command),
            Command::HashGenerator(command) => {
                handle_hash_generator(command, || host.open_hash_generator_dialog()).map_err(
                    |error| CommandError::new("hash_generator", error).with_gui_failure_policy(),
                )
            }
            Command::ColorPick(command) => handle_color_pick(host, command),
            Command::Ocr(command) => handle_ocr(host, command),
            Command::Calendar(command) => Ok(handle_calendar(host, command)),
            Command::Note(command) => handle_note(host, command, invocation),
            Command::Link(command) => handle_link(host, command),
            Command::Todo(command) => handle_todo(host, command, invocation),
            Command::MouseGesture(command) => handle_mouse_gesture(host, command),
            Command::MultiManager(command) => Ok(handle_multi_manager(host, command)),
            Command::FileSearch(command) => Ok(handle_file_search(host, command)),
            Command::Diff(command) => handle_diff(host, command),
            Command::Screenshot(command) => {
                handle_screenshot(host, command, invocation, captured_history_query)
            }
            Command::Pinboard(command) => handle_pinboard(host, command),
            Command::Recording(command) => handle_recording(host, *command),
            Command::ScreenDraw(command) => handle_screen_draw(host, command),
            Command::CoordinateTool(command) => handle_coordinate_tool(host, command),
            Command::ClipboardModify(command) => Ok(handle_clipboard_modify_with_history_query(
                host,
                command,
                invocation,
                captured_history_query,
            )),
            Command::Data(command) => handle_data(host, command),
            Command::PasteSequence(command) => {
                handle_paste_sequence(host, *command, invocation.source)
            }
            Command::ExplorerTabs(command) => host.stage_explorer_tabs(*command, invocation.source)
                .map(|()| CommandOutcome::default())
                .map_err(|error| CommandError::new("explorer_tabs", error).with_gui_failure_policy()),
            Command::Storage(
                super::StorageCommand::SnippetRun(_) | super::StorageCommand::InvalidSnippetRun,
            ) => handle_snippet_run(host, invocation, captured_history_query),
            Command::VirtualDesktop(super::VirtualDesktopCommand::Settings) => {
                host.open_settings_dialog();
                Ok(CommandOutcome::default())
            }
            Command::External(command) => handle_external(host, command, invocation),
            Command::Shell(_)
            | Command::Clipboard(_)
            | Command::Calculator(_)
            | Command::Storage(_)
            | Command::Timer(_)
            | Command::System(_)
            | Command::BrowserTab(_)
            | Command::Media(_)
            | Command::Layout(_)
            | Command::Macro(_)
            | Command::VirtualDesktop(_) => {
                handle_headless_gui_with_history_query(host, invocation, captured_history_query)
            }
            Command::Dialog(_) => unreachable!("dialog commands are handled before dispatch"),
        }
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn checked_virtual_desktop_windows_use_stock_completion_policy() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::actions::Action;
        use crate::commands::{ActivationSource, VirtualDesktopMoveWindowPayload, VirtualDesktopWindowPayload};
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: false };
        let actions = [
            Action { label: "Window".into(), desc: "Virtual Desktop".into(), action: "vd:activate-window".into(),
                args: serde_json::to_string(&VirtualDesktopWindowPayload { hwnd: 42 }).ok() },
            Action { label: "Window".into(), desc: "Virtual Desktop".into(), action: "vd:move-window".into(),
                args: serde_json::to_string(&VirtualDesktopMoveWindowPayload {
                    hwnd: 42, target: "00000001-0000-0000-0000-000000000000".into(), follow: true,
                }).ok() },
        ];
        let list = Action { label: "Window".into(), desc: "Virtual Desktop".into(),
            action: "vd:list".into(), args: None };
        let expected = CommandBus.complete_checked_virtual_desktop_action(&list, ActivationSource::Click, preferences, Ok(())).unwrap();
        for action in actions {
            assert_eq!(CommandBus.complete_checked_virtual_desktop_action(&action, ActivationSource::Click, preferences, Ok(())).unwrap(), expected);
            assert!(CommandBus.complete_checked_virtual_desktop_action(&action, ActivationSource::Gesture, preferences, Ok(())).is_err());
            assert!(CommandBus.complete_checked_virtual_desktop_action(&action, ActivationSource::Click, preferences, Err(anyhow::anyhow!("failed"))).is_err());
        }
    }
    #[::core::prelude::v1::test]
    fn gesture_desktop_completion_accepts_only_the_checked_guid_switch() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::actions::Action;
        use crate::commands::{ActivationSource, VirtualDesktopTargetPayload};
        use crate::virtual_desktop::VirtualDesktopId;
        let target = VirtualDesktopId::parse("00000003-0000-0000-0000-000000000000").unwrap();
        let action = Action { label: "Switch".into(), desc: "Virtual Desktop".into(), action: "vd:switch".into(),
            args: serde_json::to_string(&VirtualDesktopTargetPayload { target: target.to_string() }).ok() };
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: false };
        let ordinary = CommandBus.complete_checked_virtual_desktop_action(&action, ActivationSource::Enter, preferences, Ok(())).unwrap();
        assert_eq!(CommandBus.complete_checked_gesture_desktop_switch(&target, &action, ActivationSource::Gesture, preferences, Ok(())).unwrap(), ordinary);
        assert!(CommandBus.complete_checked_gesture_desktop_switch(&target, &action, ActivationSource::Click, preferences, Ok(())).is_err());
        assert!(CommandBus.complete_checked_gesture_desktop_switch(&target, &action, ActivationSource::Gesture, preferences, Err(anyhow::anyhow!("failed"))).is_err());
        let other = VirtualDesktopId::parse("00000002-0000-0000-0000-000000000000").unwrap();
        assert!(CommandBus.complete_checked_gesture_desktop_switch(&other, &action, ActivationSource::Gesture, preferences, Ok(())).is_err());
        for name in ["vd:next", "vd:previous", "vd:create", "vd:close-current"] {
            let other = Action { action: name.into(), args: None, ..action.clone() };
            assert!(CommandBus.complete_checked_gesture_desktop_switch(&target, &other, ActivationSource::Gesture, preferences, Ok(())).is_err());
        }
    }
    #[test]
    fn checked_system_action_rejects_forgery_and_failed_effects() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::ActivationSource;
        use crate::plugin::Plugin;
        let action = crate::plugins::system::SystemPlugin.search("sys lock").remove(0);
        let preferences = LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: true };
        assert!(CommandBus.complete_checked_system_action(&action, ActivationSource::Enter, preferences, Ok(())).is_ok());
        assert!(CommandBus.complete_checked_system_action(&action, ActivationSource::Enter, preferences, Err(anyhow::anyhow!("fixture failure"))).is_err());
        assert!(CommandBus.complete_checked_system_action(&action, ActivationSource::Gesture, preferences, Ok(())).is_err());
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(CommandBus.complete_checked_system_action(&forged, ActivationSource::Click, preferences, Ok(())).is_err());
    }
    #[::core::prelude::v1::test]
    fn dashboard_system_records_only_success_and_preserves_query() {
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, VisibilityPolicy};
        use crate::plugin::Plugin;
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        for action in crate::plugins::system::SystemPlugin.search("sys") {
            let outcome = CommandBus.complete_checked_system_action(&action, ActivationSource::Dashboard, preferences, Ok(())).unwrap();
            assert_eq!(outcome.history, HistoryPolicy::Record);
            assert_eq!(outcome.query, QueryPolicy::Keep);
            assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
            assert!(CommandBus.complete_checked_system_action(&action, ActivationSource::Dashboard, preferences, Err(anyhow::anyhow!("fixture"))).is_err());
            let mut forged = action;
            forged.desc.push('!');
            assert!(CommandBus.complete_checked_system_action(&forged, ActivationSource::Dashboard, preferences, Ok(())).is_err());
        }
    }
    #[::core::prelude::v1::test]
    fn dashboard_layout_records_only_exact_success() {
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy};
        use crate::plugins::layout::dashboard_restore_receipt;
        use crate::plugins::layouts_storage::LayoutStore;
        let store: LayoutStore = serde_json::from_str(r#"{"version":1,"layouts":[{"name":"Work"}]}"#).unwrap();
        let (action, receipt) = dashboard_restore_receipt(std::path::Path::new("layouts.json"),
            std::path::Path::new("resolved.json"), &store, 0).unwrap();
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: false, refocus: true };
        let outcome = CommandBus.complete_checked_dashboard_layout(&receipt, &action, ActivationSource::Dashboard, prefs, Ok(())).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert!(CommandBus.complete_checked_dashboard_layout(&receipt, &action, ActivationSource::Click, prefs, Ok(())).is_err());
        assert!(CommandBus.complete_checked_dashboard_layout(&receipt, &action, ActivationSource::Dashboard, prefs, Err(anyhow::anyhow!("failed"))).is_err());
        let mut forged = action;
        forged.action.push('!');
        assert!(CommandBus.complete_checked_dashboard_layout(&receipt, &forged, ActivationSource::Dashboard, prefs, Ok(())).is_err());
    }
    #[::core::prelude::v1::test]
    fn dashboard_layout_auxiliary_actions_use_checked_policy() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, QueryPolicy};
        use crate::plugins::layout::{dashboard_dry_run_receipt, dashboard_remove_receipt, dashboard_edit_receipt};
        let store: crate::plugins::layouts_storage::LayoutStore = serde_json::from_str(r#"{"version":1,"layouts":[{"name":"Work"}]}"#).unwrap();
        let path = std::path::Path::new("layouts.json"); let resolved = std::path::Path::new("resolved.json");
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: false, refocus: true };
        for (action, receipt) in [dashboard_dry_run_receipt(path, resolved, &store, 0).unwrap(),
            dashboard_remove_receipt(path, resolved, &store, 0).unwrap(), dashboard_edit_receipt(path, None, None, 1)] {
            let outcome = CommandBus.complete_checked_dashboard_layout(&receipt, &action, ActivationSource::Dashboard, prefs, Ok(())).unwrap();
            assert_eq!(outcome.query, QueryPolicy::Keep);
            assert!(CommandBus.complete_checked_dashboard_layout(&receipt, &action, ActivationSource::Click, prefs, Ok(())).is_err());
            assert!(CommandBus.complete_checked_dashboard_layout(&receipt, &action, ActivationSource::Dashboard, prefs, Err(anyhow::anyhow!("failed"))).is_err());
        }
    }
    #[test]
    fn data_folder_checked_completion_preserves_stock_policies() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, CommandOutcome};
        use crate::plugin::Plugin;
        let action = crate::plugins::data::DataPlugin.search("data folder").remove(0);
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let outcome = CommandBus.complete_checked_data_folder(&action, ActivationSource::Click, preferences, Ok(())).unwrap();
        assert_eq!(outcome, CommandOutcome { focus: true, ..CommandOutcome::default() });
        assert!(CommandBus.complete_checked_data_folder(&action, ActivationSource::Click, preferences, Err(anyhow::anyhow!("failed"))).is_err());
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(CommandBus.complete_checked_data_folder(&forged, ActivationSource::Click, preferences, Ok(())).is_err());
    }
    #[test]
    fn dashboard_recent_commands_completion_requires_original_external_action() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::actions::Action;
        use crate::commands::{HistoryPolicy, QueryPolicy};
        use crate::history::HistoryEntry;

        let mut entry = HistoryEntry {
            query: "Café prior command".into(),
            query_lc: String::new(),
            action: Action { label: "Report".into(), desc: "Project report".into(),
                action: if cfg!(windows) { r"C:\Reports\café.txt" } else { "/reports/café.txt" }.into(), args: None },
            source: None,
            timestamp: 7,
        };
        let preferences = LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: true };
        let outcome = CommandBus.complete_checked_dashboard_history_replay(&entry, Ok(()), preferences).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert!(CommandBus.complete_checked_dashboard_history_replay(&entry, Err(anyhow::anyhow!("stale history")), preferences).is_err());
        entry.action.action = "history:1".into();
        assert!(CommandBus.complete_checked_dashboard_history_replay(&entry, Ok(()), preferences).is_err());
    }

    #[test]
    fn checked_history_clear_requires_exact_row_and_committed_success() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, VisibilityPolicy};
        let action = crate::plugins::history::clear_action("hi clear").unwrap();
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let outcome = CommandBus.complete_checked_history_clear(&action, ActivationSource::Enter, prefs, Ok(())).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record); assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
        assert!(CommandBus.complete_checked_history_clear(&action, ActivationSource::Enter, prefs, Err(anyhow::anyhow!("stale"))).is_err());
        let mut forged = action.clone(); forged.label.push('!');
        assert!(CommandBus.complete_checked_history_clear(&forged, ActivationSource::Enter, prefs, Ok(())).is_err());
    }

    #[test]
    fn checked_tempfile_open_requires_exact_stock_row_and_success() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, VisibilityPolicy};
        let action = crate::plugins::tempfile::open_directory_action("tmp open").unwrap();
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let outcome = CommandBus.complete_checked_tempfile_open(&action, ActivationSource::Enter, prefs, Ok(())).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
        assert!(CommandBus.complete_checked_tempfile_open(&action, ActivationSource::Enter, prefs, Err(anyhow::anyhow!("cancelled"))).is_err());
        let mut changed = action.clone(); changed.label.push('!');
        assert!(CommandBus.complete_checked_tempfile_open(&changed, ActivationSource::Enter, prefs, Ok(())).is_err());
    }

    #[test]
    fn dashboard_tempfile_open_finalizer_requires_exact_open_receipt() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::actions::tempfiles::list_dashboard_checked_in;
        use crate::commands::HistoryPolicy;

        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("temp_Café.txt"), b"contents").unwrap();
        let (mut open, remove, _, _) = list_dashboard_checked_in(folder.path(), || true)
            .unwrap().remove(0).into_parts();
        let preferences = LauncherRunPreferences {
            clear_query_after_run: false,
            hide_after_run: false,
            refocus: true,
        };
        let outcome = CommandBus.complete_checked_dashboard_tempfile_open(&open, preferences, Ok(())).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert!(CommandBus.complete_checked_dashboard_tempfile_open(&open, preferences, Err(anyhow::anyhow!("changed file"))).is_err());
        assert!(CommandBus.complete_checked_dashboard_tempfile_open(&remove, preferences, Ok(())).is_err());
        open.action.label.push('!');
        assert!(CommandBus.complete_checked_dashboard_tempfile_open(&open, preferences, Ok(())).is_err());
    }

    #[test]
    fn checked_tempfile_new_uses_stock_success_policy_only_after_open() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, StorageCommand, VisibilityPolicy};
        let action = crate::actions::Action { label: "Create temp file".into(), desc: "Tempfile".into(), action: "tempfile:new".into(), args: None };
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let result = CommandBus.complete_checked_tempfile_new(StorageCommand::TempfileNew(None), &action, ActivationSource::Enter, true, prefs, Ok(())).unwrap();
        assert_eq!(result.query, QueryPolicy::Set("tmp new ".into()));
        assert_eq!(result.history, HistoryPolicy::Record);
        assert_eq!(result.visibility, VisibilityPolicy::Hide);
        assert!(CommandBus.complete_checked_tempfile_new(StorageCommand::TempfileNew(None), &action, ActivationSource::Enter, false, prefs, Err(anyhow::anyhow!("published but not opened"))).is_err());
        assert!(CommandBus.complete_checked_tempfile_new(StorageCommand::TempfileNew(Some("other".into())), &action, ActivationSource::Enter, false, prefs, Ok(())).is_err());
    }

    #[test]
    fn dashboard_recycle_clean_preserves_launcher_and_records_only_success() {
        use super::CommandBus;
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, VisibilityPolicy};
        use crate::plugin::Plugin as _;
        let action = crate::plugins::recycle::RecyclePlugin.search("rec").pop().unwrap();
        let outcome = CommandBus.complete_checked_dashboard_recycle_clean(&action, ActivationSource::Dashboard, Ok(())).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert!(CommandBus.complete_checked_dashboard_recycle_clean(&action, ActivationSource::Dashboard, Err(anyhow::anyhow!("failed"))).is_err());
        assert!(CommandBus.complete_checked_dashboard_recycle_clean(&action, ActivationSource::Enter, Ok(())).is_err());
        let mut forged = action;
        forged.label.push('!');
        assert!(CommandBus.complete_checked_dashboard_recycle_clean(&forged, ActivationSource::Dashboard, Ok(())).is_err());
    }

    #[test]
    fn dashboard_media_records_only_exact_success_without_changing_launcher() {
        use super::CommandBus;
        use crate::commands::{HistoryPolicy, MediaCommand, QueryPolicy, VisibilityPolicy};
        use crate::plugin::Plugin as _;
        let action = crate::plugins::media::MediaPlugin.search("media play").pop().unwrap();
        let outcome = CommandBus.complete_checked_dashboard_media_action(MediaCommand::Play, &action, Ok(())).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert!(CommandBus.complete_checked_dashboard_media_action(MediaCommand::Play, &action, Err(anyhow::anyhow!("failed"))).is_err());
        assert!(CommandBus.complete_checked_dashboard_media_action(MediaCommand::Pause, &action, Ok(())).is_err());
        let mut forged = action;
        forged.label.push('!');
        assert!(CommandBus.complete_checked_dashboard_media_action(MediaCommand::Play, &forged, Ok(())).is_err());
    }

    #[test]
    fn checked_recycle_clean_settles_only_the_actual_stock_shell_result() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, ToastPolicy, VisibilityPolicy};
        use crate::plugin::Plugin as _;
        let mut action = crate::plugins::recycle::RecyclePlugin.search("rec").pop().unwrap();
        for clear in [true, false] {
            let prefs = LauncherRunPreferences {
                clear_query_after_run: clear, hide_after_run: clear, refocus: true,
            };
            let outcome = CommandBus.complete_checked_recycle_clean(
                &action, ActivationSource::Enter, prefs, Ok(()),
            ).unwrap();
            assert_eq!(outcome.history, HistoryPolicy::Record);
            assert_eq!(outcome.toasts, vec![ToastPolicy::Success("Emptied Recycle Bin".into())]);
            assert_eq!(outcome.query, if clear { QueryPolicy::Set(String::new()) } else { QueryPolicy::Keep });
            assert_eq!(outcome.visibility, if clear { VisibilityPolicy::Hide } else { VisibilityPolicy::Keep });
            assert!(outcome.focus);
            let error = CommandBus.complete_checked_recycle_clean(
                &action, ActivationSource::Click, prefs, Err(anyhow::anyhow!("Shell failed")),
            ).unwrap_err();
            assert!(error.message.contains("Shell failed") && error.toast);
            assert!(CommandBus.complete_checked_recycle_clean(
                &action, ActivationSource::Dashboard, prefs, Ok(()),
            ).is_err());
        }
        action.label.push('!');
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        assert!(CommandBus.complete_checked_recycle_clean(
            &action, ActivationSource::Enter, prefs, Ok(()),
        ).is_err());
    }

    #[test]
    fn checked_tempfile_clear_applies_stock_policy_only_to_complete_success() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, VisibilityPolicy};
        use crate::actions::tempfiles::CheckedTempClearOutcome;
        let action = crate::plugins::tempfile::clear_action("tmp clear").unwrap();
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };

        let success = CommandBus.complete_checked_tempfile_clear(
            &action, ActivationSource::Enter, preferences,
            Ok(CheckedTempClearOutcome::Cleared { removed: 3 }),
        ).unwrap();
        assert_eq!(success.query, QueryPolicy::Set(String::new()));
        assert_eq!(success.visibility, VisibilityPolicy::Hide);
        assert_eq!(success.history, HistoryPolicy::Record);

        let partial = CommandBus.complete_checked_tempfile_clear(
            &action, ActivationSource::Enter, preferences,
            Ok(CheckedTempClearOutcome::Partial { removed: 2, reason: "1 new file was preserved".into() }),
        ).unwrap_err();
        assert!(partial.message.contains("Removed 2"));
        assert!(partial.message.contains("1 new file was preserved"));
        assert_eq!(partial.domain, "tempfile_clear_partial");

        let uncertain = CommandBus.complete_checked_tempfile_clear(
            &action, ActivationSource::Enter, preferences,
            Ok(CheckedTempClearOutcome::EffectUncertain { confirmed_removed: 1, reason: "name absence was not proven".into() }),
        ).unwrap_err();
        assert!(uncertain.message.contains("Confirmed 1"));
        assert!(uncertain.message.contains("name absence was not proven"));
        assert_eq!(uncertain.domain, "tempfile_clear_uncertain");

        let mut forged = action.clone();
        forged.label.push('!');
        assert!(CommandBus.complete_checked_tempfile_clear(
            &forged, ActivationSource::Enter, preferences,
            Ok(CheckedTempClearOutcome::Cleared { removed: 3 }),
        ).is_err());
    }

    #[test]
    fn checked_dashboard_timer_action_uses_stock_accounting_and_query() {
        use crate::plugins::timer_session::DashboardTimerAction;
        let preferences = LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: true };
        for operation in [DashboardTimerAction::Pause(2), DashboardTimerAction::Cancel(1)] {
            let action = operation.action();
            let outcome = CommandBus.complete_checked_dashboard_timer_action(operation, &action, preferences, Ok(())).unwrap();
            assert_eq!(outcome.query, crate::commands::QueryPolicy::Set(operation.query().into()));
            assert_eq!(outcome.history, crate::commands::HistoryPolicy::Record);
            assert_eq!(outcome.toasts, [crate::commands::ToastPolicy::Launched(action.label.clone())]);
            assert!(outcome.search && outcome.invalidate_results);
            assert!(CommandBus.complete_checked_dashboard_timer_action(operation, &action, preferences, Err(anyhow::anyhow!("stale"))).is_err());
            let mut forged = action;
            forged.label = "Other timer".into();
            assert!(CommandBus.complete_checked_dashboard_timer_action(operation, &forged, preferences, Ok(())).is_err());
        }
    }

    #[test]
    fn checked_stopwatch_search_action_refreshes_mutations_and_preserves_show_policy() {
        use crate::commands::{TimerCommand, ToastPolicy};
        let preferences = LauncherRunPreferences {
            clear_query_after_run: false,
            hide_after_run: false,
            refocus: true,
        };
        for (command, payload, label) in [
            (TimerCommand::StopwatchStart("Café".into()), "start:Café", "Start stopwatch Café"),
            (TimerCommand::StopwatchPause(42), "pause:42", "Pause stopwatch 42"),
            (TimerCommand::StopwatchResume(42), "resume:42", "Resume stopwatch 42"),
            (TimerCommand::StopwatchStop(42), "stop:42", "Stop stopwatch 42"),
            (TimerCommand::StopwatchShow(42), "show:42", "Café (00:00:01.23)"),
        ] {
            let action = Action {
                label: label.into(),
                desc: "Stopwatch".into(),
                action: format!("stopwatch:{payload}"),
                args: None,
            };
            let show = matches!(command, TimerCommand::StopwatchShow(_));
            let outcome = CommandBus.complete_checked_stopwatch_search_action(
                command.clone(), &action, ActivationSource::Enter, preferences, Ok(()),
            ).unwrap();
            assert_eq!(CommandBus.complete_checked_gesture_stopwatch_action(
                command.clone(), &action, ActivationSource::Gesture, preferences, Ok(())).unwrap(), outcome);
            assert!(CommandBus.complete_checked_stopwatch_search_action(
                command.clone(), &action, ActivationSource::Gesture, preferences, Ok(())).is_err());
            assert!(CommandBus.complete_checked_gesture_stopwatch_action(
                command.clone(), &action, ActivationSource::Enter, preferences, Ok(())).is_err());
            assert!(CommandBus.complete_checked_gesture_stopwatch_action(
                command.clone(), &action, ActivationSource::Gesture, preferences, Err(anyhow::anyhow!("stale"))).is_err());
            assert_eq!(outcome.history, HistoryPolicy::Record);
            assert_eq!(outcome.toasts, [ToastPolicy::Launched(label.into())]);
            assert_eq!(outcome.query, QueryPolicy::Keep);
            assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
            assert!(outcome.focus);
            assert_eq!(outcome.search, !show);
            assert_eq!(outcome.invalidate_results, !show);

            if show {
                let clear_and_hide = LauncherRunPreferences {
                    clear_query_after_run: true,
                    hide_after_run: true,
                    refocus: false,
                };
                let cleared = CommandBus.complete_checked_stopwatch_search_action(
                    command, &action, ActivationSource::Click, clear_and_hide, Ok(()),
                ).unwrap();
                assert_eq!(cleared.query, QueryPolicy::Set(String::new()));
                assert_eq!(cleared.visibility, VisibilityPolicy::Hide);
                assert!(cleared.search && cleared.invalidate_results);
            }
        }
    }

    #[test]
    fn checked_stopwatch_search_action_rejects_mismatch_and_propagates_failure() {
        use super::CommandBus;
        use crate::actions::Action;
        use crate::commands::{ActivationSource, HistoryPolicy, LauncherRunPreferences, TimerCommand};
        let preferences = LauncherRunPreferences {
            clear_query_after_run: false,
            hide_after_run: false,
            refocus: false,
        };
        let mut action = Action {
            label: "Pause stopwatch 42".into(),
            desc: "Stopwatch".into(),
            action: "stopwatch:pause:42".into(),
            args: None,
        };
        let complete = |command, action: &Action, source, result| {
            CommandBus.complete_checked_stopwatch_search_action(
                command, action, source, preferences, result,
            )
        };
        let pause = TimerCommand::StopwatchPause(42);
        let error = complete(
            pause.clone(), &action, ActivationSource::Click, Err(anyhow::anyhow!("already paused")),
        ).unwrap_err();
        assert!(error.toast && error.refocus);
        assert!(error.message.contains("already paused"));
        assert!(complete(TimerCommand::StopwatchPause(43), &action, ActivationSource::Click, Ok(())).is_err());
        assert!(complete(pause.clone(), &action, ActivationSource::Dashboard, Ok(())).is_err());
        action.args = Some("unexpected".into());
        assert!(complete(pause.clone(), &action, ActivationSource::Enter, Ok(())).is_err());
        action.args = None;
        action.desc = "Timer".into();
        assert!(complete(pause, &action, ActivationSource::Enter, Ok(())).is_err());

        action.action = "timer:pause:42".into();
        let timer = TimerCommand::Pause(42);
        assert!(CommandBus.complete_checked_timer_search_mutation(
            timer.clone(), &action, ActivationSource::Enter, preferences, Ok(()),
        ).is_ok());
        for source in [ActivationSource::RadialRelease, ActivationSource::RadialShortcut, ActivationSource::RadialHotstring] {
            let outcome = CommandBus.complete_checked_timer_search_mutation(
                timer.clone(), &action, source, preferences, Ok(()),
            ).unwrap();
            assert_eq!(outcome.history, HistoryPolicy::Record);
            assert!(CommandBus.complete_checked_timer_search_mutation(
                timer.clone(), &action, source, preferences, Err(anyhow::anyhow!("revoked")),
            ).is_err());
        }
        action.desc = "Stopwatch".into();
        assert!(complete(timer, &action, ActivationSource::Enter, Ok(())).is_err());
    }

    #[test]
    fn checked_gesture_timer_mutation_preserves_policy_and_rejects_other_commands() {
        use crate::commands::{ActivationSource, HistoryPolicy, LauncherRunPreferences, QueryPolicy, TimerCommand, VisibilityPolicy};
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        for (wire, command) in [("timer:pause:42", TimerCommand::Pause(42)), ("timer:resume:42", TimerCommand::Resume(42))] {
            let action = crate::actions::Action { label: "Timer".into(), desc: "Timer".into(), action: wire.into(), args: None };
            let outcome = CommandBus.complete_checked_gesture_timer_mutation(command.clone(), &action, ActivationSource::Gesture, preferences, Ok(())).unwrap();
            assert_eq!(outcome.history, HistoryPolicy::Record);
            assert_eq!(outcome.query, QueryPolicy::Set(String::new()));
            assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
            assert!(outcome.search && outcome.invalidate_results);
            assert!(CommandBus.complete_checked_gesture_timer_mutation(command, &action, ActivationSource::Enter, preferences, Ok(())).is_err());
        }
        let cancel = crate::actions::Action { label: "Cancel".into(), desc: "Timer".into(), action: "timer:cancel:42".into(), args: None };
        assert!(CommandBus.complete_checked_gesture_timer_mutation(TimerCommand::Cancel(42), &cancel, ActivationSource::Gesture, preferences, Ok(())).is_err());
        let pause = crate::actions::Action { action: "timer:pause:42".into(), ..cancel };
        assert!(CommandBus.complete_checked_gesture_timer_mutation(TimerCommand::Pause(43), &pause, ActivationSource::Gesture, preferences, Ok(())).is_err());
        assert!(CommandBus.complete_checked_gesture_timer_mutation(TimerCommand::Pause(42), &pause, ActivationSource::Gesture, preferences, Err(anyhow::anyhow!("revoked"))).is_err());
    }

    #[test]
    fn checked_timer_start_preserves_literal_stock_query_policy() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, TimerCommand, VisibilityPolicy};
        let action = crate::actions::Action { label: "Start timer".into(), desc: "Timer".into(), action: "timer:start:5m|tea".into(), args: None };
        let command = TimerCommand::Start { duration: "5m".into(), name: "tea".into() };
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let result = CommandBus.complete_checked_timer_start(command.clone(), &action, "timer add 5m tea", ActivationSource::Enter, true, prefs, Ok(())).unwrap();
        assert_eq!(result.query, QueryPolicy::Set("timer add ".into()));
        assert_eq!(result.history, HistoryPolicy::Record);
        assert_eq!(result.visibility, VisibilityPolicy::Hide);
        let uppercase = CommandBus.complete_checked_timer_start(command.clone(), &action, "Timer add 5m tea", ActivationSource::Enter, true, prefs, Ok(())).unwrap();
        assert_eq!(uppercase.query, QueryPolicy::Set(String::new()));
        assert!(CommandBus.complete_checked_timer_start(command.clone(), &action, "timer add", ActivationSource::Enter, true, prefs, Err(anyhow::anyhow!("revoked"))).is_err());
        assert!(CommandBus.complete_checked_timer_start(TimerCommand::Start { duration: "10m".into(), name: "tea".into() }, &action, "timer add", ActivationSource::Enter, true, prefs, Ok(())).is_err());
        let alarm_action = crate::actions::Action { label: "Alarm".into(), desc: "Timer".into(), action: "alarm:set:12:00|meeting".into(), args: None };
        let alarm = TimerCommand::AlarmSet { time: "12:00".into(), name: "meeting".into() };
        let result = CommandBus.complete_checked_timer_start(alarm, &alarm_action, "alarm set 12:00 meeting", ActivationSource::Enter, true, prefs, Ok(())).unwrap();
        assert_eq!(result.query, QueryPolicy::Set(String::new()));
        assert_eq!(result.visibility, VisibilityPolicy::Hide);
    }

    #[test]
    fn checked_tempfile_mutation_preserves_stock_outcome_and_rejects_mismatch() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, StorageCommand, VisibilityPolicy};
        let action = crate::actions::Action { label: "Remove owned.txt".into(), desc: "Tempfile".into(), action: "tempfile:remove:owned.txt".into(), args: None };
        let prefs = LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: true };
        let command = StorageCommand::TempfileRemove("owned.txt".into());
        let outcome = CommandBus.complete_checked_tempfile_mutation(command.clone(), &action, ActivationSource::Enter, Ok(()), prefs).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert!(outcome.search && outcome.invalidate_results && outcome.focus);
        assert!(CommandBus.complete_checked_tempfile_mutation(command.clone(), &action, ActivationSource::Click, Err(anyhow::anyhow!("changed")), prefs).is_err());
        assert!(CommandBus.complete_checked_tempfile_mutation(StorageCommand::TempfileRemove("other.txt".into()), &action, ActivationSource::Click, Ok(()), prefs).is_err());
    }
    #[test]
    fn checked_bookmark_completion_uses_stock_policy() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, StorageCommand, VisibilityPolicy};
        let action = crate::actions::Action { label: "Add bookmark".into(), desc: "Bookmark".into(), action: "bookmark:add:https://example.com".into(), args: None };
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let add = CommandBus.complete_checked_bookmark(StorageCommand::BookmarkAdd("https://example.com".into()), &action, ActivationSource::Enter, true, prefs, Ok(())).unwrap();
        assert_eq!(add.query, QueryPolicy::Set("bm add ".into())); assert_eq!(add.history, HistoryPolicy::Record);
        assert_eq!(add.visibility, VisibilityPolicy::Keep); assert!(add.search && add.invalidate_results);
        let remove = CommandBus.complete_checked_bookmark(StorageCommand::BookmarkRemove("https://example.com".into()), &action, ActivationSource::Click, false, prefs, Ok(())).unwrap();
        assert_eq!(remove.query, QueryPolicy::Set(String::new())); assert_eq!(remove.visibility, VisibilityPolicy::Keep);
    }

    #[test]
    fn checked_snippet_add_completion_uses_stock_history_clear_and_hide_policy() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, StorageCommand, VisibilityPolicy};
        let action = crate::actions::Action {
            label: "Add snippet alpha".into(), desc: "Snippet".into(),
            action: "snippet:add:alpha|body | with pipes".into(), args: None,
        };
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let command = StorageCommand::SnippetAdd { alias: "alpha".into(), text: "body | with pipes".into() };
        let outcome = CommandBus.complete_checked_snippet_add(
            command.clone(), &action, ActivationSource::Enter, true, prefs, Ok(()),
        ).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Set(String::new()));
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
        assert!(outcome.search && outcome.invalidate_results && outcome.focus);
        assert!(CommandBus.complete_checked_snippet_add(
            StorageCommand::SnippetAdd { alias: "other".into(), text: "body | with pipes".into() },
            &action, ActivationSource::Click, true, prefs, Ok(()),
        ).is_err());
    }

    #[test]
    fn checked_folder_completion_matches_stock_query_and_hide_policy() {
        use super::{CommandBus, LauncherRunPreferences};
        use crate::commands::{ActivationSource, HistoryPolicy, QueryPolicy, StorageCommand, VisibilityPolicy};
        let action = crate::actions::Action { label: "Add folder".into(), desc: "Folder".into(), action: "folder:add:owned".into(), args: None };
        let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let add = CommandBus.complete_checked_folder(StorageCommand::FolderAdd("owned".into()), &action, ActivationSource::Enter, true, prefs, Ok(())).unwrap();
        assert_eq!(add.query, QueryPolicy::Set("f add ".into()));
        assert_eq!(add.history, HistoryPolicy::Record); assert_eq!(add.visibility, VisibilityPolicy::Keep);
        assert!(add.search && add.invalidate_results);
        let remove = CommandBus.complete_checked_folder(StorageCommand::FolderRemove("owned".into()), &action, ActivationSource::Click, false, prefs, Ok(())).unwrap();
        assert_eq!(remove.query, QueryPolicy::Set(String::new()));
        assert_eq!(remove.history, HistoryPolicy::Record); assert_eq!(remove.visibility, VisibilityPolicy::Keep);
    }

    use super::*;
    use crate::actions::Action;
    use crate::commands::{
        ActivationSource, CalendarCommandHost, CoordinateToolCommand, CropCommandHost,
        DialogCommandHost, HeadlessCommandHost, HistoryPolicy, LauncherCommand,
        LauncherCommandHost, MultiManagerCommandHost, NoteCommandHost, PinboardCommandHost,
        QueryCommand, QueryPolicy, RadialCommandHost, TodoCommandHost, VisibilityPolicy,
    };
    use crate::gui::hotfolder_dispatch::{
        LauncherHotFolderActionAdapter, invoke_registered_action_from_catalog,
        pump_launcher_completions_with,
    };
    use crate::hotfolder::{
        ActionEnablement, HotFolderCandidateId, HotFolderExecutionPhase,
        HotFolderExternalActionRequest, HotFolderExternalEnableAuthorization,
        HotFolderExternalFileEvidence, HotFolderTerminalStatus, RuleAction, RuleId,
        bind_registered_launcher_action,
    };
    use crate::universal_actions::{ActionTarget, ResolvedActionTarget};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    #[test]
    fn checked_window_switch_completion_records_and_uses_normal_visibility_policy() {
        let action = Action { label: "Switch to Editor".into(), desc: "Windows".into(), action: "window:switch:42".into(), args: None };
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: false };
        let outcome = CommandBus.complete_checked_window_switch(42, &action, ActivationSource::Enter, Ok(()), preferences).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
        assert!(outcome.search);
        assert!(CommandBus.complete_checked_window_switch(42, &action, ActivationSource::Click, Err(anyhow::anyhow!("stale")), preferences).is_err());
    }

    #[test]
    fn checked_window_close_completion_uses_ordinary_policy_and_propagates_failure() {
        let action = Action { label: "Close Editor".into(), desc: "Windows".into(), action: "window:close:42".into(), args: None };
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let outcome = CommandBus.complete_checked_window_close(42, &action, ActivationSource::Click, Ok(()), preferences).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
        assert_eq!(outcome.query, QueryPolicy::Set(String::new()));
        assert!(outcome.search);
        let error = CommandBus.complete_checked_window_close(42, &action, ActivationSource::Enter, Err(anyhow::anyhow!("post failed")), preferences).unwrap_err();
        assert!(error.message.contains("post failed"));
    }

    #[test]
    fn checked_history_replay_keeps_outer_action_accounting() {
        let action = Action {
            label: "editor".into(), desc: "History".into(),
            action: "history:2".into(), args: None,
        };
        let preferences = LauncherRunPreferences {
            clear_query_after_run: true, hide_after_run: true, refocus: true,
        };
        let outcome = CommandBus.complete_checked_history_replay(
            2, &action, ActivationSource::Enter, Ok(()), preferences,
        ).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert!(matches!(&outcome.toasts[0], crate::commands::ToastPolicy::Launched(label) if label == "editor"));
        assert!(CommandBus.complete_checked_history_replay(
            2, &action, ActivationSource::Enter, Err(anyhow::anyhow!("stale")), preferences,
        ).is_err());
        assert!(CommandBus.complete_checked_history_replay(
            1, &action, ActivationSource::Enter, Ok(()), preferences,
        ).is_err());
    }

    #[test]
    fn calculator_scalar_completion_retains_launcher_outcome_policy() {
        let action = Action { label: "6 * 7 = 42".into(), desc: "Calculator".into(), action: "calc:42".into(), args: Some("6 * 7".into()) };
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let outcome = CommandBus.complete_checked_calculator_result(
            crate::commands::CalculatorCommand::CopyResult { result: "42".into(), expression: Some("6 * 7".into()) },
            &action, ActivationSource::Enter, Ok(()), preferences,
        ).unwrap();
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert!(matches!(&outcome.toasts[0], crate::commands::ToastPolicy::Launched(label) if label == "6 * 7 = 42"));
        let history = CommandBus.complete_checked_calculator_result(
            crate::commands::CalculatorCommand::CopyHistory { index: 2 },
            &action, ActivationSource::Enter, Ok(()), preferences,
        ).unwrap();
        assert_eq!(history.history, HistoryPolicy::Record);
        assert_eq!(history.visibility, VisibilityPolicy::Keep);
        assert!(matches!(&history.toasts[0], crate::commands::ToastPolicy::Launched(label) if label == "6 * 7 = 42"));
        assert!(CommandBus.complete_checked_calculator_result(
            crate::commands::CalculatorCommand::CopyHistory { index: 2 }, &action, ActivationSource::Enter,
            Err(anyhow::anyhow!("clipboard unavailable")), preferences,
        ).is_err());
    }

    #[derive(Default)]
    struct FakeHost {
        visible: bool,
        refocus: bool,
        clear_after_run: bool,
        hide_after_run: bool,
        headless_calls: usize,
        headless_failure: bool,
        protected_password_calls: Vec<usize>,
        protected_password_failure: bool,
        protected_password_status: Option<crate::platform::protected_clipboard::CopyStatus>,
        headless_commands: Vec<(Command, Action)>,
        dialog_calls: usize,
        settings_search_queries: Vec<String>,
        qr_calls: Vec<Option<String>>,
        crop_calls: usize,
        note_calls: usize,
        todo_calls: usize,
        file_search_calls: usize,
        diff_calls: usize,
        screenshot_calls: usize,
        pinboard_calls: Vec<&'static str>,
        recording_calls: Vec<crate::commands::RecordingCommand>,
        screen_draw_calls: Vec<crate::commands::ScreenDrawCommand>,
        coordinate_tool_calls: Vec<CoordinateToolCommand>,
        mouse_settings_calls: usize,
        clipboard_modify_calls: usize,
        clipboard_modify_metadata:
            Option<crate::clipboard_modify::coordinator::ImmediateRequestMetadata>,
        data_calls: Vec<&'static str>,
        color_pick_requests: usize,
        ocr_requests: usize,
        json_utility_intents: Vec<crate::commands::JsonUtilityIntent>,
        xml_toolkit_opens: usize,
        duplicate_finder_opens: usize,
        table_utility_profiles: Vec<crate::table_utility::TableUtilityProfile>,
        batch_rename_opens: usize,
        search_replace_opens: usize,
        hotfolder_commands: Vec<crate::commands::HotFolderCommand>,
        hash_generator_opens: usize,
        hash_generator_failure: bool,
        zip_extractor_opens: usize,
        radial_calls: usize,
    }

    impl LauncherCommandHost for FakeHost {
        fn launcher_is_visible(&self) -> bool {
            self.visible
        }

        fn open_mouse_settings(&mut self) -> Result<(), String> {
            self.mouse_settings_calls += 1;
            Ok(())
        }

        fn execute_coordinate_tool_command(
            &mut self,
            command: &CoordinateToolCommand,
        ) -> Result<Option<String>, String> {
            self.coordinate_tool_calls.push(command.clone());
            Ok(None)
        }
    }

    impl RadialCommandHost for FakeHost {
        fn radial_is_enabled(&self) -> bool {
            true
        }
        fn request_radial_control(
            &mut self,
            _: crate::radial::control::RadialControlRequest,
        ) -> Result<(), String> {
            self.radial_calls += 1;
            Ok(())
        }
        fn open_radial_editor(&mut self, _: bool) {}
    }

    impl DialogCommandHost for FakeHost {
        fn open_zip_extractor_dialog(&mut self) -> Result<(), String> {
            self.zip_extractor_opens += 1;
            Ok(())
        }

        fn open_qr_dialog(&mut self, initial_text: Option<&str>) {
            self.qr_calls.push(initial_text.map(str::to_owned));
        }
        fn open_regex_tester_dialog(&mut self) {}
        fn open_help_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_duplicate_finder_dialog(&mut self) {
            self.duplicate_finder_opens += 1;
        }
        fn open_timer_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_alarm_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_shell_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_bookmark_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_snippet_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_hash_generator_dialog(&mut self) -> Result<(), String> {
            self.hash_generator_opens += 1;
            if self.hash_generator_failure {
                Err("Hash Generator presentation failed".into())
            } else {
                Ok(())
            }
        }
        fn open_snippet_editor(&mut self, _: &str) {
            self.dialog_calls += 1;
        }
        fn open_favorite_dialog(&mut self, _: &str) {
            self.dialog_calls += 1;
        }
        fn open_legacy_macro_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_mkmacro_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_todo_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_clipboard_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_convert_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_tempfile_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_settings_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_settings_search(&mut self, query: &str) {
            self.settings_search_queries.push(query.to_owned());
        }
        fn open_dashboard_settings_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_theme_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_volume_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_brightness_dialog(&mut self) {
            self.dialog_calls += 1;
        }
        fn open_cpu_list_dialog(&mut self, _: usize) {
            self.dialog_calls += 1;
        }
    }

    impl CropCommandHost for FakeHost {
        fn crop_image(&mut self) {
            self.crop_calls += 1;
        }
        fn crop_screenshot(&mut self) {
            self.crop_calls += 1;
        }
    }
    impl CalendarCommandHost for FakeHost {
        fn calendar_dashboard_enabled(&self) -> bool {
            false
        }
        fn calendar_preserve_command(&self) -> bool {
            false
        }
        fn open_calendar_popover(&mut self, _: chrono::NaiveDate) {}
        fn refresh_calendar_cache(&mut self) {}
    }
    impl NoteCommandHost for FakeHost {
        fn open_notes_dialog(&mut self) {
            self.note_calls += 1;
        }
        fn open_note_graph_dialog(&mut self, _: Option<&str>) {}
        fn open_unused_note_assets_dialog(&mut self) {}
        fn open_note_panel(&mut self, _: &str, _: Option<&str>) {}
        fn open_note_tags(&mut self) {}
        fn open_note_link(&mut self, _: &str) {}
        fn wrap_note_plain_links(&mut self, _: &str) {}
        fn delete_note(&mut self, _: &str) {}
    }
    impl TodoCommandHost for FakeHost {
        fn open_todo_view(&mut self) {
            self.todo_calls += 1;
        }
        fn open_todo_editor(&mut self, _: usize) {
            self.todo_calls += 1;
        }
    }
    impl crate::commands::MouseGestureCommandHost for FakeHost {
        fn open_mouse_gesture_dialog(&mut self) {}
        fn open_mouse_gesture_add_dialog(&mut self) {}
        fn open_mouse_gesture_binding_dialog(&mut self) {}
        fn open_mouse_gesture_focus(
            &mut self,
            _: &crate::mouse_gestures::selection::GestureFocusArgs,
        ) {
        }
        fn open_mouse_gesture_settings_dialog(&mut self) {}
        fn set_mouse_gesture_enabled(
            &mut self,
            _: &crate::mouse_gestures::selection::GestureToggleArgs,
        ) -> Result<(), String> {
            Ok(())
        }
        fn mouse_gesture_launcher_should_refocus(&self) -> bool {
            false
        }
    }
    impl MultiManagerCommandHost for FakeHost {
        fn open_multi_manager(&mut self) {}
        fn open_multi_manager_settings(&mut self) {}
        fn multi_manager_save(&mut self) {}
        fn multi_manager_reload(&mut self) {}
        fn multi_manager_send_all_home(&mut self) {}
        fn multi_manager_start_manual_reconnect(&mut self) {}
        fn multi_manager_save_bindings(&mut self) {}
        fn multi_manager_restore_bindings(&mut self) {}
        fn multi_manager_import(&mut self) {}
        fn multi_manager_start_recapture_all(&mut self) {}
        fn multi_manager_toggle_workspace(&mut self, _: &str) {}
        fn multi_manager_send_home(&mut self, _: &str) {}
        fn multi_manager_send_target(&mut self, _: &str) {}
        fn multi_manager_start_capture(&mut self, _: &str) {}
        fn multi_manager_set_workspace_disabled(&mut self, _: &str, _: bool) {}
        fn multi_manager_launcher_should_refocus(&self) -> bool {
            false
        }
    }
    impl crate::commands::FileSearchCommandHost for FakeHost {
        fn open_file_search(&mut self) {
            self.file_search_calls += 1;
        }
        fn cancel_file_search(&mut self) {
            self.file_search_calls += 1;
        }
        fn set_file_search_mode(&mut self, _: &crate::file_search::actions::FileSearchModePayload) {
            self.file_search_calls += 1;
        }
        fn start_file_search(&mut self, _: &crate::file_search::actions::FileSearchStartPayload) {
            self.file_search_calls += 1;
        }
        fn report_file_search_action_error(&mut self, _: String) {
            self.file_search_calls += 1;
        }
    }
    impl crate::commands::DiffCommandHost for FakeHost {
        fn open_diff(&mut self, _: &crate::diff::query::DiffOpenPayload) -> Result<(), String> {
            self.diff_calls += 1;
            Ok(())
        }
    }
    impl crate::commands::ScreenshotCommandHost for FakeHost {
        fn capture_screenshot(
            &mut self,
            _: crate::commands::ScreenshotMode,
            _: crate::commands::ScreenshotDestination,
            _: crate::commands::ScreenshotMarkup,
        ) -> Result<crate::commands::ScreenshotCommandResult, String> {
            self.screenshot_calls += 1;
            Ok(crate::commands::ScreenshotCommandResult::Completed)
        }
        fn screenshot_launcher_should_refocus(&self) -> bool {
            false
        }
    }
    impl PinboardCommandHost for FakeHost {
        fn start_pinboard_capture(&mut self) -> Result<bool, String> {
            self.pinboard_calls.push("capture");
            Ok(true)
        }

        fn start_pinboard_live_capture(&mut self) -> Result<bool, String> {
            self.pinboard_calls.push("live");
            Ok(true)
        }

        fn open_pinboard_list(&mut self) -> Result<(), String> {
            self.pinboard_calls.push("list");
            Ok(())
        }
    }
    impl crate::commands::ScreenDrawCommandHost for FakeHost {
        fn execute_screen_draw_command(
            &mut self,
            command: crate::commands::ScreenDrawCommand,
        ) -> Result<(), String> {
            self.screen_draw_calls.push(command);
            Ok(())
        }
    }
    impl crate::commands::RecordingCommandHost for FakeHost {
        fn execute_recording_command(
            &mut self,
            command: crate::commands::RecordingCommand,
        ) -> Result<(), String> {
            self.recording_calls.push(command);
            Ok(())
        }
    }
    impl crate::commands::ColorPickCommandHost for FakeHost {
        fn start_color_pick(&mut self) -> Result<bool, String> {
            self.color_pick_requests += 1;
            Ok(true)
        }
    }
    impl crate::commands::OcrCommandHost for FakeHost {
        fn start_ocr_selection(&mut self) -> Result<bool, String> {
            self.ocr_requests += 1;
            Ok(true)
        }
    }
    impl crate::commands::JsonUtilityCommandHost for FakeHost {
        fn open_json_utility(&mut self, intent: crate::commands::JsonUtilityIntent) {
            self.json_utility_intents.push(intent);
        }
    }
    impl crate::commands::XmlToolkitCommandHost for FakeHost {
        fn open_xml_toolkit(&mut self) {
            self.xml_toolkit_opens += 1;
        }
    }
    impl crate::commands::TableUtilityCommandHost for FakeHost {
        fn open_table_utility(&mut self, profile: crate::table_utility::TableUtilityProfile) {
            self.table_utility_profiles.push(profile);
        }
    }
    impl crate::commands::BatchRenameCommandHost for FakeHost {
        fn open_batch_rename(&mut self) {
            self.batch_rename_opens += 1;
        }
    }
    impl crate::commands::SearchReplaceCommandHost for FakeHost {
        fn open_search_replace(&mut self) {
            self.search_replace_opens += 1;
        }
    }
    impl crate::commands::HotFolderCommandHost for FakeHost {
        fn execute_hotfolder_command(
            &mut self,
            command: crate::commands::HotFolderCommand,
        ) -> Result<(), String> {
            self.hotfolder_commands.push(command);
            Ok(())
        }
    }
    impl crate::commands::ClipboardModifyCommandHost for FakeHost {
        fn open_clipboard_modify(
            &mut self,
            _: crate::clipboard_modify::actions::ClipboardModifySectionPayload,
        ) {
            self.clipboard_modify_calls += 1;
        }
        fn undo_clipboard_modify(
            &mut self,
            _: &crate::commands::CommandInvocation,
            _: Option<&str>,
        ) -> Result<crate::commands::ClipboardModifyUndoSubmission, String> {
            self.clipboard_modify_calls += 1;
            Ok(crate::commands::ClipboardModifyUndoSubmission::Completed)
        }
        fn start_clipboard_modify(
            &mut self,
            _: crate::clipboard_modify::parser::ClipboardModifyIntent,
            metadata: crate::clipboard_modify::coordinator::ImmediateRequestMetadata,
        ) -> Result<(), String> {
            self.clipboard_modify_calls += 1;
            self.clipboard_modify_metadata = Some(metadata);
            Ok(())
        }
        fn clipboard_modify_hide_launcher_after_apply(&self) -> bool {
            false
        }
        fn report_clipboard_modify_action_error(&mut self, _: String) {
            self.clipboard_modify_calls += 1;
        }
    }
    impl crate::commands::DataCommandHost for FakeHost {
        fn open_data_dialog(
            &mut self,
            focus: crate::commands::DataDialogFocus,
        ) -> Result<(), String> {
            self.data_calls.push(match focus {
                crate::commands::DataDialogFocus::Overview => "dialog",
                crate::commands::DataDialogFocus::Health => "health",
            });
            Ok(())
        }
        fn request_data_backup(&mut self) -> Result<(), String> {
            self.data_calls.push("backup");
            Ok(())
        }
        fn open_data_folder(&mut self) -> Result<(), String> {
            self.data_calls.push("folder");
            Ok(())
        }
        fn stage_data_recovery(
            &mut self,
            _: &crate::commands::DataRecoveryCommand,
        ) -> Result<(), String> {
            self.data_calls.push("recovery");
            Ok(())
        }
        fn data_launcher_should_refocus(&self) -> bool {
            false
        }
    }
    #[test]
    fn legacy_password_dispatch_uses_private_effect_and_skips_retention() {
        use crate::commands::{ClipboardCommand, FavoriteLogPolicy, ToastPolicy};

        let mut host = FakeHost::default();
        let request = invocation(Command::Clipboard(ClipboardCommand::CopyGeneratedPassword {
            length: 12,
        }));
        let outcome = CommandBus.dispatch(&request, &mut host).unwrap();
        assert_eq!(host.protected_password_calls, vec![12]);
        assert_eq!(host.headless_calls, 0);
        assert_eq!(outcome.history, HistoryPolicy::Skip);
        assert_eq!(outcome.favorite_log, FavoriteLogPolicy::None);
        assert_eq!(
            outcome.toasts,
            vec![ToastPolicy::Success("Copied a password privately.".into())]
        );
        host.protected_password_failure = true;
        let failed = CommandBus.dispatch(&request, &mut host).unwrap_err();
        assert_eq!(host.protected_password_calls, vec![12, 12]);
        assert_eq!(host.headless_calls, 0);
        assert_eq!(failed.message, "Private copy was refused.");
        assert!(failed.favorite.is_none());
    }

    #[test]
    fn checked_password_copy_matches_stock_policy_and_rejects_forged_actions() {
        use crate::password_generator::LegacyPasswordCopyError;
        use crate::platform::protected_clipboard::{ClipboardError, CopyStatus};

        let action = crate::plugins::random::password_copy_action(12).unwrap();
        let command = Command::Clipboard(super::super::ClipboardCommand::CopyGeneratedPassword { length: 12 });
        let request = CommandInvocation {
            command,
            original_action: action.clone(),
            query_override: None,
            source: ActivationSource::Enter,
        };
        for status in [CopyStatus::AcceptedAndPersisted, CopyStatus::AcceptedButNotPersisted] {
            for clear in [false, true] {
                for hide in [false, true] {
                    for refocus in [false, true] {
                        let mut host = FakeHost {
                            clear_after_run: clear,
                            hide_after_run: hide,
                            refocus,
                            protected_password_status: Some(status),
                            ..FakeHost::default()
                        };
                        let preferences = LauncherRunPreferences {
                            clear_query_after_run: clear,
                            hide_after_run: hide,
                            refocus,
                        };
                        let stock = CommandBus.dispatch(&request, &mut host).unwrap();
                        let checked = CommandBus.complete_checked_generated_password_copy(
                            12, &action, ActivationSource::Enter, preferences, Ok(status),
                        ).unwrap();
                        assert_eq!(checked, stock);
                        assert_eq!(host.protected_password_calls, vec![12]);
                    }
                }
            }
        }
        let preferences = LauncherRunPreferences {
            clear_query_after_run: false, hide_after_run: false, refocus: false,
        };
        let failure = CommandBus.complete_checked_generated_password_copy(
            12, &action, ActivationSource::Click, preferences,
            Err(LegacyPasswordCopyError::Clipboard(ClipboardError::Busy)),
        ).unwrap_err();
        assert_eq!(failure.domain, "password");
        assert!(failure.toast && failure.refocus && failure.favorite.is_none());
        assert!(failure.message.contains("Run the same command again"));

        let mut forged = action.clone();
        forged.desc = "Other result".into();
        assert!(CommandBus.complete_checked_generated_password_copy(
            12, &forged, ActivationSource::Enter, preferences, Ok(CopyStatus::AcceptedAndPersisted),
        ).is_err());
        assert!(CommandBus.complete_checked_generated_password_copy(
            16, &action, ActivationSource::Enter, preferences, Ok(CopyStatus::AcceptedAndPersisted),
        ).is_err());
        assert!(CommandBus.complete_checked_generated_password_copy(
            12, &action, ActivationSource::Macro, preferences, Ok(CopyStatus::AcceptedAndPersisted),
        ).is_err());
        assert!(crate::plugins::random::password_copy_action(7).is_none());
    }

    impl HeadlessCommandHost for FakeHost {
        fn copy_generated_password(
            &mut self,
            length: usize,
        ) -> Result<crate::platform::protected_clipboard::CopyStatus, CommandError> {
            self.protected_password_calls.push(length);
            if self.protected_password_failure {
                return Err(CommandError::new("password", "Private copy was refused."));
            }
            Ok(self.protected_password_status.unwrap_or(crate::platform::protected_clipboard::CopyStatus::AcceptedAndPersisted))
        }

        fn execute_headless_command(
            &mut self,
            command: &Command,
            original_action: &Action,
        ) -> anyhow::Result<()> {
            self.headless_calls += 1;
            self.headless_commands
                .push((command.clone(), original_action.clone()));
            if self.headless_failure {
                anyhow::bail!("injected headless handler failure");
            }
            Ok(())
        }
        fn spawn_headless_command(&mut self, _: Command, _: Action) {}
        fn clear_query_after_run(&self) -> bool {
            self.clear_after_run
        }
        fn hide_after_run(&self) -> bool {
            self.hide_after_run
        }
        fn preserve_command(&self) -> bool {
            false
        }
        fn current_query(&self) -> &str {
            ""
        }
        fn launcher_should_refocus(&self) -> bool {
            self.refocus
        }
    }

    fn invocation(command: Command) -> CommandInvocation {
        CommandInvocation {
            command,
            original_action: Action {
                label: "x".into(),
                desc: "x".into(),
                action: "x".into(),
                args: None,
            },
            query_override: None,
            source: ActivationSource::Dashboard,
        }
    }

    #[test]
    fn pinboard_commands_dispatch_to_the_typed_gui_host() {
        let mut host = FakeHost::default();
        for command in [
            crate::commands::PinboardCommand::Capture,
            crate::commands::PinboardCommand::List,
            crate::commands::PinboardCommand::Live,
        ] {
            let outcome = CommandBus
                .dispatch(&invocation(Command::Pinboard(command)), &mut host)
                .unwrap();
            assert_eq!(outcome.visibility, crate::commands::VisibilityPolicy::Keep);
            assert!(!outcome.focus && !outcome.restore && !outcome.search);
        }
        assert_eq!(host.pinboard_calls, ["capture", "list", "live"]);
        assert_eq!(host.headless_calls, 0);
    }

    #[test]
    fn qr_bus_opens_once_with_exact_payload_and_skips_history() {
        for visible in [false, true] {
            let mut host = FakeHost {
                visible,
                refocus: visible,
                ..FakeHost::default()
            };
            let source = "  caf\u{e9}\n\u{1f512} ";
            let command = Command::Dialog(crate::commands::DialogCommand::Qr {
                initial_text: Some(source.into()),
            });
            let outcome = CommandBus
                .dispatch(&invocation(command), &mut host)
                .unwrap();
            assert_eq!(host.qr_calls, vec![Some(source.to_owned())]);
            assert_eq!(host.headless_calls, 0);
            assert_eq!(outcome.history, crate::commands::HistoryPolicy::Skip);
            assert_eq!(outcome.focus, visible);
        }
    }

    #[test]
    fn command_bus_routes_typed_and_headless_families() {
        let mut host = FakeHost::default();
        let launcher = CommandBus
            .dispatch(
                &invocation(Command::Launcher(LauncherCommand::Show { query: None })),
                &mut host,
            )
            .unwrap();
        assert_eq!(launcher.visibility, VisibilityPolicy::Show);

        let query = CommandBus
            .dispatch(
                &invocation(Command::Query(QueryCommand::Set {
                    query: "abc".into(),
                    argument: None,
                })),
                &mut host,
            )
            .unwrap();
        assert_eq!(query.query, QueryPolicy::Set("abc".into()));

        let radial = CommandBus
            .dispatch(
                &invocation(Command::Radial(crate::commands::RadialCommand::ShowDefault)),
                &mut host,
            )
            .unwrap();
        assert_eq!(
            radial,
            CommandOutcome {
                history: HistoryPolicy::Record,
                ..CommandOutcome::default()
            }
        );
        assert_eq!(host.radial_calls, 1);

        CommandBus
            .dispatch(
                &invocation(Command::Dialog(crate::commands::DialogCommand::Help)),
                &mut host,
            )
            .unwrap();
        CommandBus
            .dispatch(
                &invocation(Command::Crop(crate::commands::CropCommand::Screenshot)),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.dialog_calls, 1);
        assert_eq!(host.crop_calls, 1);

        let calendar = CommandBus
            .dispatch(
                &invocation(Command::Calendar(
                    crate::commands::CalendarCommand::Search {
                        input: "definitely-unmatched-calendar-query".into(),
                    },
                )),
                &mut host,
            )
            .unwrap();
        assert!(matches!(
            calendar.results,
            crate::commands::ResultsPolicy::Replace(_)
        ));

        CommandBus
            .dispatch(
                &invocation(Command::Note(crate::commands::NoteCommand::Dialog)),
                &mut host,
            )
            .unwrap();
        let linked_todo = CommandBus
            .dispatch(
                &invocation(Command::Link(crate::commands::LinkCommand::Open {
                    id: "link://todo/7".into(),
                })),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.note_calls, 1);
        CommandBus
            .dispatch(
                &invocation(Command::Todo(crate::commands::TodoCommand::View)),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.todo_calls, 1);
        assert_eq!(
            linked_todo.query,
            QueryPolicy::Set("todo links id:7".into())
        );

        CommandBus
            .dispatch(
                &invocation(Command::MouseGesture(
                    crate::commands::MouseGestureCommand::Dialog,
                )),
                &mut host,
            )
            .unwrap();

        CommandBus
            .dispatch(
                &invocation(Command::MultiManager(
                    crate::commands::MultiManagerCommand::Open,
                )),
                &mut host,
            )
            .unwrap();

        CommandBus
            .dispatch(
                &invocation(Command::FileSearch(
                    crate::commands::FileSearchCommand::Open,
                )),
                &mut host,
            )
            .unwrap();
        CommandBus
            .dispatch(
                &invocation(Command::Diff(crate::commands::DiffCommand::Open(
                    crate::diff::query::DiffOpenPayload {
                        left: None,
                        right: None,
                    },
                ))),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.file_search_calls, 1);
        assert_eq!(host.diff_calls, 1);

        CommandBus
            .dispatch(
                &invocation(Command::Screenshot(
                    crate::commands::ScreenshotCommand::UnknownMode {
                        raw: "future".into(),
                    },
                )),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.screenshot_calls, 1);

        let screen_draw = CommandBus
            .dispatch(
                &invocation(Command::ScreenDraw(
                    crate::commands::ScreenDrawCommand::Start,
                )),
                &mut host,
            )
            .unwrap();
        assert_eq!(
            host.screen_draw_calls,
            [crate::commands::ScreenDrawCommand::Start]
        );
        assert_eq!(screen_draw.visibility, VisibilityPolicy::Keep);
        assert_eq!(screen_draw.history, crate::commands::HistoryPolicy::Record);

        let coordinate = CommandBus
            .dispatch(
                &invocation(Command::CoordinateTool(CoordinateToolCommand::ToggleHud)),
                &mut host,
            )
            .unwrap();
        assert_eq!(
            host.coordinate_tool_calls,
            [CoordinateToolCommand::ToggleHud]
        );
        assert_eq!(coordinate, CommandOutcome::default());

        let settings = CommandBus
            .dispatch(
                &invocation(Command::CoordinateTool(CoordinateToolCommand::Settings)),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.mouse_settings_calls, 1);
        assert_eq!(
            host.coordinate_tool_calls,
            [CoordinateToolCommand::ToggleHud]
        );
        assert_eq!(settings, CommandOutcome::default());

        CommandBus
            .dispatch(
                &invocation(Command::ClipboardModify(
                    crate::commands::ClipboardModifyCommand::Open {
                        section:
                            crate::clipboard_modify::actions::ClipboardModifySectionPayload::Help,
                    },
                )),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.clipboard_modify_calls, 1);

        CommandBus
            .dispatch(
                &invocation(Command::Data(crate::commands::DataCommand::Backup)),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.data_calls, ["backup"]);

        CommandBus
            .dispatch(
                &invocation(Command::External(crate::commands::ExternalCommand {
                    target: "tool".into(),
                    args: None,
                    namespace: None,
                })),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.headless_calls, 1);
    }

    #[test]
    fn invalid_snippet_run_uses_the_typed_handler_without_headless_fallback() {
        let mut host = FakeHost::default();
        let error = CommandBus
            .dispatch(
                &invocation(Command::Storage(
                    super::super::StorageCommand::InvalidSnippetRun,
                )),
                &mut host,
            )
            .unwrap_err();

        assert!(error.message.contains("invalid snippet run action"));
        assert_eq!(host.headless_calls, 0);
    }

    #[test]
    fn json_utility_dispatch_opens_the_requested_mode_without_other_side_effects() {
        let mut host = FakeHost::default();
        let invocation = invocation(Command::JsonUtility(
            crate::commands::JsonUtilityCommand::Open {
                intent: crate::commands::JsonUtilityIntent::Minify,
            },
        ));

        let outcome = CommandBus.dispatch(&invocation, &mut host).unwrap();

        assert_eq!(
            host.json_utility_intents,
            [crate::commands::JsonUtilityIntent::Minify]
        );
        assert_eq!(host.clipboard_modify_calls, 0);
        assert!(host.data_calls.is_empty());
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.results, crate::commands::ResultsPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.history, HistoryPolicy::Skip);
    }

    #[test]
    fn zip_extractor_dispatch_is_once_session_only_and_rejects_automation() {
        let mut host = FakeHost::default();
        let outcome = CommandBus
            .dispatch(
                &invocation(Command::ZipExtractor(
                    crate::commands::ZipExtractorCommand::Open,
                )),
                &mut host,
            )
            .expect("interactive open dispatch");
        assert_eq!(host.zip_extractor_opens, 1);
        assert_eq!(outcome.history, HistoryPolicy::Skip);
        assert_eq!(outcome.query, QueryPolicy::Keep);

        for source in [ActivationSource::Macro, ActivationSource::HotFolder] {
            let mut automated = invocation(Command::ZipExtractor(
                crate::commands::ZipExtractorCommand::Open,
            ));
            automated.source = source;
            let error = CommandBus
                .dispatch(&automated, &mut host)
                .expect_err("automated routes must fail closed");
            assert_eq!(error.domain, "zip_extractor");
        }
        assert_eq!(host.zip_extractor_opens, 1);
    }

    #[test]
    fn table_command_opens_once_through_typed_host_and_requires_gui_headlessly() {
        let mut host = FakeHost::default();
        let table = CommandBus
            .dispatch(
                &invocation(Command::TableUtility(
                    crate::commands::TableUtilityCommand::Open {
                        profile: crate::table_utility::TableUtilityProfile::Table,
                    },
                )),
                &mut host,
            )
            .expect("typed Table Utility command");

        assert_eq!(
            host.table_utility_profiles,
            [crate::table_utility::TableUtilityProfile::Table]
        );
        assert_eq!(host.headless_calls, 0);
        assert_eq!(table, crate::commands::CommandOutcome::default());

        let action = Action {
            label: "Open Table Utility".into(),
            desc: String::new(),
            action: "table:open".into(),
            args: None,
        };
        let error = crate::commands::headless::execute(
            Command::TableUtility(crate::commands::TableUtilityCommand::Open {
                profile: crate::table_utility::TableUtilityProfile::Table,
            }),
            &action,
        )
        .expect_err("headless callers cannot open a window");
        assert!(error.to_string().contains("require the launcher interface"));
    }

    #[test]
    fn csv_route_opens_once_through_typed_host() {
        let mut host = FakeHost::default();
        let outcome = CommandBus
            .dispatch(
                &invocation(Command::TableUtility(
                    crate::commands::TableUtilityCommand::Open {
                        profile: crate::table_utility::TableUtilityProfile::Csv,
                    },
                )),
                &mut host,
            )
            .expect("typed CSV command");

        assert_eq!(
            host.table_utility_profiles,
            [crate::table_utility::TableUtilityProfile::Csv]
        );
        assert_eq!(host.headless_calls, 0);
        assert_eq!(outcome, crate::commands::CommandOutcome::default());
    }

    #[test]
    fn dff_command_opens_once_through_typed_host_and_requires_gui_headlessly() {
        let mut host = FakeHost::default();
        let action = Action {
            label: "Open Duplicate Finder".into(),
            desc: String::new(),
            action: "dff:open".into(),
            args: None,
        };
        let command = crate::commands::parse_action(&action).unwrap();
        let outcome = CommandBus
            .dispatch(&invocation(command), &mut host)
            .expect("the typed dialog command is routed to its owner");

        assert_eq!(host.duplicate_finder_opens, 1);
        assert_eq!(host.headless_calls, 0);
        assert_eq!(outcome, crate::commands::CommandOutcome::default());

        let error = crate::commands::headless::execute(
            crate::commands::parse_action(&action).unwrap(),
            &action,
        )
        .expect_err("headless execution cannot open Duplicate Finder");
        assert!(
            error
                .to_string()
                .contains("requires the launcher interface")
        );
    }

    #[test]
    fn hash_generator_dispatch_uses_the_dialog_host_without_other_side_effects() {
        let mut host = FakeHost::default();
        let invocation = invocation(Command::HashGenerator(
            crate::commands::HashGeneratorCommand::Open,
        ));

        let outcome = CommandBus.dispatch(&invocation, &mut host).unwrap();

        assert_eq!(host.hash_generator_opens, 1);
        assert_eq!(host.headless_calls, 0);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.results, crate::commands::ResultsPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.history, HistoryPolicy::Skip);
    }

    #[test]
    fn hash_generator_dispatch_surfaces_presentation_failure() {
        let mut host = FakeHost {
            hash_generator_failure: true,
            ..Default::default()
        };
        let invocation = invocation(Command::HashGenerator(
            crate::commands::HashGeneratorCommand::Open,
        ));

        let error = CommandBus.dispatch(&invocation, &mut host).unwrap_err();

        assert_eq!(host.hash_generator_opens, 1);
        assert_eq!(error.domain, "hash_generator");
        assert!(error.toast && error.refocus);
        assert!(error.message.contains("Hash Generator presentation failed"));
    }

    #[test]
    fn xml_toolkit_plugin_command_routes_once_through_the_typed_bus() {
        let mut manager = crate::plugin::PluginManager::new();
        manager.reload_from_dirs(
            &[],
            10,
            crate::settings::NetUnit::Auto,
            false,
            &std::collections::HashMap::new(),
            std::sync::Arc::new(Vec::new()),
        );

        let actions = manager.search_filtered("xml", None, None);
        let action = actions
            .into_iter()
            .find(|action| action.action == "xml:open")
            .expect("normal plugin construction registers the XML provider");
        assert!(
            action.args.is_none(),
            "the XML command carries no source payload"
        );
        assert!(
            manager
                .commands()
                .iter()
                .any(|command| command.action == "query:xml")
        );
        assert!(
            !manager
                .search_filtered("xmlfoo", None, None)
                .iter()
                .any(|action| action.action == "xml:open")
        );

        let invocation = crate::commands::parse_command(
            action,
            Some("must not become XML input".into()),
            crate::commands::ActivationSource::Dashboard,
        )
        .expect("the plugin wire action has a typed command");
        assert_eq!(
            invocation.command,
            Command::XmlToolkit(crate::commands::XmlToolkitCommand::Open)
        );
        let mut host = FakeHost::default();
        let outcome = CommandBus.dispatch(&invocation, &mut host).unwrap();
        assert_eq!(host.xml_toolkit_opens, 1);
        assert_eq!(host.headless_calls, 0);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(
            outcome.pending_query,
            crate::commands::PendingQueryPolicy::Keep
        );
        assert_eq!(outcome.results, crate::commands::ResultsPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.history, HistoryPolicy::Skip);
    }

    #[test]
    fn m8c_batch_rename_plugin_opens_through_the_typed_bus_without_a_root_payload() {
        let mut manager = crate::plugin::PluginManager::new_inert_for_test();
        manager.reload_from_dirs(
            &[],
            10,
            crate::settings::NetUnit::Auto,
            false,
            &std::collections::HashMap::new(),
            std::sync::Arc::new(Vec::new()),
        );

        let action = manager
            .search_filtered("rename", None, None)
            .into_iter()
            .find(|action| action.action == "rename:open")
            .expect("normal plugin construction registers the batch renamer");
        assert!(
            action.args.is_none(),
            "the command does not carry a root path"
        );
        assert!(action.desc.contains("extensions are protected"));
        assert!(action.desc.contains("safe Undo"));
        let plugin_description = manager
            .plugin_infos()
            .into_iter()
            .find(|(name, _, _)| name == "batch_rename")
            .map(|(_, description, _)| description)
            .expect("the built-in plugin is discoverable in plugin metadata");
        assert!(plugin_description.contains("explicit folder"));
        assert!(plugin_description.contains("extensions are protected by default"));
        let help = manager
            .commands()
            .into_iter()
            .find(|command| command.action == "query:rename")
            .expect("the plugin contributes a searchable help entry");
        assert!(help.desc.contains("explicit root"));
        assert!(help.desc.contains("extensions stay protected by default"));
        assert!(
            help.desc
                .contains("Apply rechecks stale sources and occupied names")
        );
        assert!(help.desc.contains("Existing files are never overwritten"));
        assert!(help.desc.contains("recovery receipt"));
        assert!(help.desc.contains("safe Undo"));
        assert!(
            !manager
                .search_filtered("rename-me", None, None)
                .iter()
                .any(|action| action.action == "rename:open")
        );

        let invocation = crate::commands::parse_command(
            action,
            Some("must not become a directory root".into()),
            crate::commands::ActivationSource::Dashboard,
        )
        .expect("the plugin wire action has a typed command");
        assert_eq!(
            invocation.command,
            Command::BatchRename(crate::commands::BatchRenameCommand::Open)
        );
        let mut host = FakeHost::default();
        let outcome = CommandBus.dispatch(&invocation, &mut host).unwrap();
        assert_eq!(host.batch_rename_opens, 1);
        assert_eq!(host.headless_calls, 0);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.results, crate::commands::ResultsPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.history, HistoryPolicy::Skip);
    }

    #[test]
    fn search_replace_plugin_opens_once_through_the_typed_bus_without_a_path_payload() {
        let mut manager = crate::plugin::PluginManager::new_inert_for_test();
        manager.reload_from_dirs(
            &[],
            10,
            crate::settings::NetUnit::Auto,
            false,
            &std::collections::HashMap::new(),
            std::sync::Arc::new(Vec::new()),
        );

        let action = manager
            .search_filtered("replace", None, None)
            .into_iter()
            .find(|action| action.action == "replace:open")
            .expect("normal plugin construction registers Search and Replace");
        assert!(
            action.args.is_none(),
            "the command carries no path or pattern"
        );
        assert!(
            manager
                .commands()
                .iter()
                .any(|command| command.action == "query:replace")
        );
        assert!(
            manager
                .plugin_names()
                .iter()
                .any(|name| name == "search_replace")
        );
        assert!(
            manager
                .search_filtered("replacefoo", None, None)
                .iter()
                .all(|action| action.action != "replace:open")
        );

        let invocation = crate::commands::parse_command(
            action,
            Some("must not become file content".into()),
            crate::commands::ActivationSource::Dashboard,
        )
        .expect("the plugin wire action has a typed command");
        assert_eq!(
            invocation.command,
            Command::SearchReplace(crate::commands::SearchReplaceCommand::Open)
        );
        let mut host = FakeHost::default();
        let outcome = CommandBus.dispatch(&invocation, &mut host).unwrap();
        assert_eq!(host.search_replace_opens, 1);
        assert_eq!(host.headless_calls, 0);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.results, crate::commands::ResultsPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.history, HistoryPolicy::Skip);
    }

    #[test]
    fn hotfolder_provider_and_payload_free_controls_use_the_typed_bus() {
        let mut manager = crate::plugin::PluginManager::new_inert_for_test();
        manager.reload_from_dirs(
            &[],
            10,
            crate::settings::NetUnit::Auto,
            false,
            &std::collections::HashMap::new(),
            std::sync::Arc::new(Vec::new()),
        );
        let open = manager
            .search_filtered("hotfolder", None, None)
            .into_iter()
            .find(|action| action.action == "hotfolder:open")
            .expect("production registration exposes the manager action");
        assert!(open.args.is_none());
        let help = manager
            .commands()
            .into_iter()
            .find(|action| action.action == "query:hotfolder")
            .expect("the provider contributes an in-app help entry");
        let normalized_help = help.desc.to_ascii_lowercase();
        for requirement in [
            "rules start disabled",
            "startup never scans or backfills",
            "test rule reads sample metadata only",
            "zero execution effects",
        ] {
            assert!(normalized_help.contains(requirement));
        }

        let mut host = FakeHost::default();
        let open_invocation =
            crate::commands::parse_command(open, None, ActivationSource::Enter).unwrap();
        assert_eq!(
            open_invocation.command,
            Command::HotFolder(crate::commands::HotFolderCommand::Open)
        );
        let outcome = CommandBus.dispatch(&open_invocation, &mut host).unwrap();
        assert_eq!(outcome.visibility, VisibilityPolicy::Show);
        assert_eq!(
            host.hotfolder_commands,
            vec![crate::commands::HotFolderCommand::Open]
        );

        for raw in ["hotfolder:pause", "hotfolder:resume"] {
            let invocation = crate::commands::parse_command(
                Action {
                    label: raw.into(),
                    desc: String::new(),
                    action: raw.into(),
                    args: None,
                },
                None,
                ActivationSource::Enter,
            )
            .unwrap();
            CommandBus.dispatch(&invocation, &mut host).unwrap();
        }
        assert_eq!(
            host.hotfolder_commands,
            vec![
                crate::commands::HotFolderCommand::Open,
                crate::commands::HotFolderCommand::Pause,
                crate::commands::HotFolderCommand::Resume,
            ]
        );
        assert_eq!(host.headless_calls, 0);
    }

    #[test]
    fn radial_captured_query_reaches_async_clipboard_modify_metadata() {
        let mut host = FakeHost::default();
        let invocation = invocation(Command::ClipboardModify(
            crate::commands::ClipboardModifyCommand::Execute {
                payload: Some(
                    crate::clipboard_modify::actions::ClipboardModifyActionPayload::ExecuteTemplate {
                        canonical_command: "cm template uppercase".into(),
                        name: "uppercase".into(),
                    },
                ),
                raw_argument: None,
                payload_error: None,
            },
        ));
        CommandBus
            .dispatch_with_history_query(&invocation, &mut host, Some("radial saved query"))
            .unwrap();

        let metadata = host
            .clipboard_modify_metadata
            .expect("async metadata reaches the clipboard host");
        assert_eq!(
            metadata.history_query.as_deref(),
            Some("radial saved query")
        );
        assert_eq!(metadata.query, "cm template uppercase");
        assert_eq!(metadata.source, ActivationSource::Dashboard);
        assert_eq!(
            metadata.root_policy,
            crate::universal_actions::RootLauncherPolicy::Legacy
        );
    }
    #[test]
    fn color_pick_dispatch_routes_once_without_clipboard_or_visibility_effects() {
        let mut host = FakeHost::default();
        let request = invocation(Command::ColorPick(crate::commands::ColorPickCommand::Pick));
        let outcome = CommandBus.dispatch(&request, &mut host).unwrap();
        assert_eq!(host.color_pick_requests, 1);
        assert_eq!(host.clipboard_modify_calls, 0);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.history, HistoryPolicy::Record);
    }
    #[test]
    fn ocr_dispatch_routes_once_to_gui_host_without_headless_or_clipboard_effects() {
        let mut host = FakeHost::default();
        let request = invocation(Command::Ocr(crate::commands::OcrCommand::Start));
        let outcome = CommandBus.dispatch(&request, &mut host).unwrap();
        assert_eq!(host.ocr_requests, 1);
        assert_eq!(host.headless_calls, 0);
        assert_eq!(host.clipboard_modify_calls, 0);
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(outcome.history, HistoryPolicy::Record);
    }

    fn registered_launcher_fixture() -> (ResolvedActionTarget, RuleAction) {
        let selected = Action {
            label: "Éditeur".into(),
            desc: "Application".into(),
            action: r"C:\Program Files\Éditeur\editor.exe".into(),
            args: Some("--open".into()),
        };
        let target = ResolvedActionTarget {
            target: ActionTarget::Generic {
                action: selected.clone(),
            },
            selected_action: selected,
            custom_action_index: None,
        };
        let binding =
            bind_registered_launcher_action(&target).expect("stable exact launcher binding");
        (target, binding)
    }

    fn launcher_request(action: RuleAction, operation_id: u128) -> HotFolderExternalActionRequest {
        let rule_fingerprint = match &action {
            RuleAction::RegisteredLauncherAction {
                configuration_fingerprint,
                ..
            }
            | RuleAction::MkMacro {
                configuration_fingerprint,
                ..
            } => configuration_fingerprint.clone(),
            RuleAction::Copy { .. } | RuleAction::Move { .. } | RuleAction::Rename { .. } => {
                unreachable!("fixture requests must be external")
            }
        };
        HotFolderExternalActionRequest {
            operation_id,
            candidate_id: HotFolderCandidateId::from_persisted(operation_id as u64),
            rule_id: RuleId::parse(format!("{operation_id:032x}")).expect("valid rule ID"),
            rule_fingerprint: rule_fingerprint.clone(),
            action,
            authorization: HotFolderExternalEnableAuthorization {
                store_revision: 1,
                epoch: 1,
                rule_fingerprint,
                enablement: ActionEnablement::StrongConfirmationRequired,
            },
            file: HotFolderExternalFileEvidence {
                path: PathBuf::from(r"C:\watch\résumé.txt"),
                root_identity: crate::file_operations::NativeFileIdentity::default(),
                parent_identity: crate::file_operations::NativeFileIdentity::default(),
                file_identity: crate::file_operations::NativeFileIdentity::default(),
                length: 19,
                modified: SystemTime::UNIX_EPOCH,
                sha256: None,
            },
        }
    }

    #[test]
    fn hotfolder_launcher_queue_revalidates_exact_target_and_uses_typed_bus() {
        let macro_store = Arc::new(crate::mkmacro::MkMacroStore::empty_for_test(
            std::env::temp_dir(),
        ));
        let (adapter, pump) =
            LauncherHotFolderActionAdapter::new(eframe::egui::Context::default(), macro_store);
        let (target, action) = registered_launcher_fixture();
        let entries = vec![target.clone()];
        let request = launcher_request(action.clone(), 144);

        let cancelled = adapter
            .enqueue_launcher_request(launcher_request(action.clone(), 145))
            .expect("pending launcher operation is queued");
        assert!(cancelled.cancel_if_pending());
        let mut cancelled_invocations = 0;
        pump_launcher_completions_with(&pump, |_| {
            cancelled_invocations += 1;
            unreachable!("a pending cancellation must not reach the launcher")
        });
        let cancelled_outcome = cancelled
            .receive_timeout(Duration::from_millis(1))
            .expect("pump completes the revoked request");
        assert_eq!(cancelled_outcome.status, HotFolderTerminalStatus::Cancelled);
        assert_eq!(cancelled_outcome.phase, HotFolderExecutionPhase::Admission);
        assert_eq!(cancelled_invocations, 0);

        let queued = adapter
            .enqueue_launcher_request(request.clone())
            .expect("exact launcher operation is queued");
        let mut host = FakeHost::default();
        let mut command_outcome = None;
        pump_launcher_completions_with(&pump, |pending| {
            invoke_registered_action_from_catalog(pending, &entries, |invocation| {
                assert_eq!(invocation.source, ActivationSource::HotFolder);
                assert_eq!(invocation.query_override, None);
                let outcome = CommandBus.dispatch(invocation, &mut host);
                command_outcome = outcome.as_ref().ok().cloned();
                outcome
            })
        });
        let completed = queued
            .receive_timeout(Duration::from_millis(1))
            .expect("typed bus result completes the queued request");
        assert_eq!(completed.operation_id, request.operation_id);
        assert_eq!(completed.status, HotFolderTerminalStatus::Success);
        assert_eq!(host.headless_calls, 1);
        assert_eq!(
            host.headless_commands,
            vec![(
                Command::External(crate::commands::ExternalCommand {
                    target: r"C:\Program Files\Éditeur\editor.exe".into(),
                    args: Some("--open".into()),
                    namespace: None,
                }),
                target.selected_action.clone(),
            )]
        );
        let command_outcome = command_outcome.expect("canonical CommandBus returned an outcome");
        assert_eq!(command_outcome.query, QueryPolicy::Keep);
        assert_eq!(command_outcome.visibility, VisibilityPolicy::Keep);

        let deleted = invoke_registered_action_from_catalog(&request, &[], |_| {
            unreachable!("a deleted target must be refused before typed dispatch")
        });
        assert_eq!(deleted.status, HotFolderTerminalStatus::Failure);
        assert_eq!(host.headless_calls, 1);

        let mut failing_host = FakeHost {
            headless_failure: true,
            ..FakeHost::default()
        };
        let failed = invoke_registered_action_from_catalog(&request, &entries, |invocation| {
            CommandBus.dispatch(invocation, &mut failing_host)
        });
        assert_eq!(failed.status, HotFolderTerminalStatus::Failure);
        assert_eq!(failing_host.headless_calls, 1);
        assert_eq!(failing_host.headless_commands, host.headless_commands);
        assert_eq!(request.file.path, PathBuf::from(r"C:\watch\résumé.txt"));
    }
}
