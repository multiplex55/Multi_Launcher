use crate::actions::Action;
use crate::clipboard_modify::actions::{
    ClipboardModifyActionPayload, ClipboardModifySectionPayload,
};
use crate::file_search::actions::{FileSearchModePayload, FileSearchStartPayload};
use crate::mouse_gestures::selection::{GestureFocusArgs, GestureToggleArgs};
use crate::plugins::note::NoteNewPayload;

use super::*;

pub fn parse_command(
    action: Action,
    query_override: Option<String>,
    source: ActivationSource,
) -> Result<CommandInvocation, CommandError> {
    let command = parse_action(&action)?;
    Ok(CommandInvocation {
        command,
        original_action: action,
        query_override,
        source,
    })
}

#[cfg(test)]
mod screen_draw_parser_tests {
    use super::*;

    fn action(raw: &str) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: None,
        }
    }

    #[test]
    fn every_screen_draw_wire_action_has_one_typed_representation() {
        let cases = [
            ("screen_draw:start", ScreenDrawCommand::Start),
            ("screen_draw:toolbar", ScreenDrawCommand::OpenToolbar),
            ("screen_draw:new_capture", ScreenDrawCommand::NewCapture),
            ("screen_draw:ghost", ScreenDrawCommand::Ghost),
            ("screen_draw:done", ScreenDrawCommand::Done),
            ("screen_draw:clear", ScreenDrawCommand::Clear),
            ("screen_draw:close", ScreenDrawCommand::Close),
        ];
        for (raw, expected) in cases {
            let parsed = parse_action(&action(raw)).unwrap();
            assert_eq!(parsed, Command::ScreenDraw(expected));
            assert_eq!(parsed.domain(), "screen_draw");
            assert_eq!(parsed.kind_name(), expected.kind_name());
        }
    }

    #[test]
    fn unknown_screen_draw_wire_action_keeps_external_compatibility() {
        assert!(matches!(
            parse_action(&action("screen_draw:future")).unwrap(),
            Command::External(ExternalCommand { target, .. }) if target == "screen_draw:future"
        ));
    }
}

#[cfg(test)]
mod recording_parser_tests {
    use super::*;

    fn action(raw: &str, args: Option<&str>) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: args.map(str::to_owned),
        }
    }

    #[test]
    fn recording_namespace_parses_only_open_and_stop() {
        for (raw, expected) in [
            ("record:open", RecordingCommand::Open),
            ("RECORD:OPEN", RecordingCommand::Open),
            ("Record:Stop", RecordingCommand::Stop),
        ] {
            let parsed = parse_action(&action(raw, None)).unwrap();
            assert_eq!(parsed, Command::Recording(expected));
            assert_eq!(parsed.domain(), "recording");
            assert_eq!(parsed.kind_name(), expected.kind_name());
        }
        assert!(parse_action(&action("record:start", None)).is_err());
        assert!(parse_action(&action("record:stop", Some("payload"))).is_err());
        assert!(matches!(
            parse_action(&action("recording:open", None)).unwrap(),
            Command::External(_)
        ));
    }
}

#[cfg(test)]
mod brightness_legacy_protocol_tests {
    use super::*;

    fn action(raw: &str) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: None,
        }
    }

    #[test]
    fn brightness_legacy_protocol_preserves_raw_integer_and_dialog() {
        assert_eq!(
            parse_action(&action("brightness:dialog")).unwrap(),
            Command::System(SystemCommand::BrightnessDialog)
        );
        assert_eq!(
            parse_action(&action("brightness:set:50")).unwrap(),
            Command::System(SystemCommand::Brightness(50_u32))
        );
        assert_eq!(
            parse_action(&action("brightness:set:137")).unwrap(),
            Command::System(SystemCommand::Brightness(137_u32)),
            "the legacy wire integer remains a raw u32 even above the plugin's 0–100 input range"
        );
    }
}

#[cfg(test)]
mod pinboard_parser_tests {
    use super::*;

    fn action(raw: &str, args: Option<&str>) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: args.map(str::to_owned),
        }
    }

    #[test]
    fn pinboard_namespace_is_exact_typed_and_payload_free() {
        for (raw, expected) in [
            ("pinboard:capture", PinboardCommand::Capture),
            ("pinboard:list", PinboardCommand::List),
            ("pinboard:live", PinboardCommand::Live),
        ] {
            let parsed = parse_action(&action(raw, None)).unwrap();
            assert_eq!(parsed, Command::Pinboard(expected.clone()));
            assert_eq!(parsed.domain(), "pinboard");
            assert_eq!(parsed.kind_name(), expected.kind_name());
        }

        for raw in [
            "pinboard:future",
            "pinboard:capture:extra",
            "pinboard: list",
        ] {
            assert!(matches!(
                parse_action(&action(raw, None)).unwrap(),
                Command::Pinboard(PinboardCommand::Unknown { raw: parsed })
                    if parsed == raw.strip_prefix("pinboard:").unwrap()
            ));
        }

        for args in [Some(""), Some("payload")] {
            for raw in ["pinboard:capture", "pinboard:list", "pinboard:live"] {
                let error = parse_action(&action(raw, args)).unwrap_err();
                assert_eq!(error.domain, "pinboard");
                assert!(error.message.contains("do not accept"));
                assert!(error.toast && error.refocus);
            }
        }

        assert!(matches!(
            parse_action(&action("Pinboard:capture", None)).unwrap(),
            Command::External(_)
        ));
        assert!(matches!(
            parse_action(&action("pinboard", None)).unwrap(),
            Command::External(_)
        ));
    }
}

#[cfg(test)]
mod ocr_parser_tests {
    use super::*;
    #[test]
    fn ocr_start_is_exact_typed_action_with_invocation_metadata() {
        let action = |raw: &str| Action {
            label: "OCR Screen Region".into(),
            desc: String::new(),
            action: raw.into(),
            args: None,
        };
        let invocation = parse_command(
            action("ocr:start"),
            Some("saved query".into()),
            ActivationSource::Dashboard,
        )
        .unwrap();
        assert_eq!(invocation.command, Command::Ocr(OcrCommand::Start));
        assert_eq!(invocation.command.domain(), "ocr");
        assert_eq!(invocation.command.kind_name(), "start");
        assert_eq!(invocation.source, ActivationSource::Dashboard);
        assert_eq!(invocation.query_override.as_deref(), Some("saved query"));
        for raw in [
            "ocr",
            "ocr:future",
            "ocr:start:extra",
            "OCR:start",
            "ocr: start",
        ] {
            assert!(
                !matches!(parse_action(&action(raw)).unwrap(), Command::Ocr(_)),
                "{raw}"
            );
        }
    }
}

#[cfg(test)]
mod json_utility_parser_tests {
    use super::*;

    fn action(raw: &str) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: None,
        }
    }

    #[test]
    fn color_pick_parser_exact_family_and_metadata() {
        let invocation = parse_command(
            action("color:pick"),
            Some("saved query".into()),
            ActivationSource::Dashboard,
        )
        .unwrap();
        assert_eq!(
            invocation.command,
            Command::ColorPick(ColorPickCommand::Pick)
        );
        assert_eq!(invocation.query_override.as_deref(), Some("saved query"));
        assert_eq!(invocation.command.domain(), "color_pick");
        assert_eq!(invocation.command.kind_name(), "pick");
        for raw in [
            "color:picker",
            "color:pick:extra",
            "colorpick",
            "color:#ff0000",
        ] {
            assert!(!matches!(
                parse_action(&action(raw)).unwrap(),
                Command::ColorPick(_)
            ));
        }
    }

    #[test]
    fn json_utility_actions_parse_to_typed_open_intents() {
        for (wire, intent) in [
            ("json_utility:open", JsonUtilityIntent::General),
            ("json_utility:format", JsonUtilityIntent::Format),
            ("json_utility:minify", JsonUtilityIntent::Minify),
        ] {
            let command = parse_action(&action(wire)).unwrap();
            assert_eq!(
                command,
                Command::JsonUtility(JsonUtilityCommand::Open { intent })
            );
            assert_eq!(command.domain(), "json_utility");
            assert_eq!(command.kind_name(), "open");
        }
    }

    #[test]
    fn json_utility_invocation_retains_query_metadata() {
        let invocation = parse_command(
            action("json_utility:format"),
            Some("saved launcher query".into()),
            ActivationSource::Dashboard,
        )
        .unwrap();

        assert_eq!(
            invocation.command,
            Command::JsonUtility(JsonUtilityCommand::Open {
                intent: JsonUtilityIntent::Format
            })
        );
        assert_eq!(
            invocation.query_override.as_deref(),
            Some("saved launcher query")
        );
        assert_eq!(invocation.source, ActivationSource::Dashboard);
    }
}

#[cfg(test)]
mod radial_parser_tests {
    use super::*;

    fn action(raw: &str) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: None,
        }
    }

    #[test]
    fn radial_commands_parse_display_and_serde_round_trip() {
        let cases = [
            ("radial", RadialCommand::ShowDefault),
            (
                "radial show Work Menu",
                RadialCommand::Show("Work Menu".into()),
            ),
            ("radial close", RadialCommand::Close),
            ("radial edit", RadialCommand::Edit),
            ("radial skins", RadialCommand::Skins),
        ];
        for (wire, expected) in cases {
            assert_eq!(
                parse_action(&action(wire)).unwrap(),
                Command::Radial(expected.clone())
            );
            assert_eq!(expected.to_string(), wire);
            let encoded = serde_json::to_string(&expected).unwrap();
            assert_eq!(
                serde_json::from_str::<RadialCommand>(&encoded).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn malformed_radial_commands_report_clear_typed_errors() {
        for raw in ["radial show", "radial show   "] {
            let error = parse_action(&action(raw)).unwrap_err();
            assert_eq!(error.domain, "radial");
            assert!(error.message.contains("requires a menu ID or name"));
        }
        assert!(
            parse_action(&action("radial future"))
                .unwrap_err()
                .message
                .contains("unknown radial command")
        );
    }
}

pub fn parse_action(action: &Action) -> Result<Command, CommandError> {
    let s = action.action.as_str();
    if s.get(..9)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("password:"))
    {
        let invalid = || {
            CommandError::new("clipboard", "Invalid password generation command")
                .with_gui_failure_policy()
        };
        if action.args.is_some() {
            return Err(invalid());
        }
        if s == "password:generator" {
            return Ok(Command::Dialog(DialogCommand::PasswordGenerator));
        }
        let raw = s.strip_prefix("password:copy:").ok_or_else(invalid)?;
        if raw.is_empty() || raw.len() > 3 || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid());
        }
        let length = raw.parse::<usize>().map_err(|_| invalid())?;
        if !crate::password_generator::PASSWORD_LENGTH_RANGE.contains(&length) {
            return Err(invalid());
        }
        return Ok(Command::Clipboard(ClipboardCommand::CopyGeneratedPassword {
            length,
        }));
    }
    if s.get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("zip:"))
    {
        if s[4..].eq_ignore_ascii_case("open") && action.args.is_none() {
            return Ok(Command::ZipExtractor(ZipExtractorCommand::Open));
        }
        return Err(CommandError::new(
            "zip_extractor",
            if action.args.is_some() {
                "ZIP Extractor commands do not accept a path or content payload"
            } else {
                "Unknown ZIP Extractor command"
            },
        )
        .with_gui_failure_policy());
    }
    if let Some(raw) = s.strip_prefix("pinboard:") {
        if action.args.is_some() {
            return Err(CommandError::new(
                "pinboard",
                "Pinboard commands do not accept a path or content payload",
            )
            .with_gui_failure_policy());
        }
        let command = match raw {
            "capture" => PinboardCommand::Capture,
            "list" => PinboardCommand::List,
            "live" => PinboardCommand::Live,
            _ => PinboardCommand::Unknown { raw: raw.into() },
        };
        return Ok(Command::Pinboard(command));
    }
    if s.get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("record:"))
    {
        if action.args.is_some() {
            return Err(CommandError::new(
                "recording",
                "Screen recording commands do not accept a payload",
            )
            .with_gui_failure_policy());
        }
        let command = match s[7..].to_ascii_lowercase().as_str() {
            "open" => RecordingCommand::Open,
            "stop" => RecordingCommand::Stop,
            _ => {
                return Err(
                    CommandError::new("recording", "Unknown screen recording command")
                        .with_gui_failure_policy(),
                );
            }
        };
        return Ok(Command::Recording(command));
    }
    if s == "qr:open" {
        return Ok(Command::Dialog(DialogCommand::Qr {
            initial_text: action.args.clone(),
        }));
    }
    if s.starts_with("qr:") {
        return Err(CommandError::new("qr", "Unknown QR command").with_gui_failure_policy());
    }

    if s == "radial" {
        return Ok(Command::Radial(RadialCommand::ShowDefault));
    }
    if let Some(rest) = s.strip_prefix("radial ") {
        return parse_radial(rest).map(Command::Radial);
    }

    if let Some(command) = parse_paste_sequence(s) {
        return Ok(Command::PasteSequence(command));
    }

    if s.get(.."explorertabs".len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("explorertabs"))
        && (s.len() == "explorertabs".len()
            || s.as_bytes().get("explorertabs".len()) == Some(&b':'))
    {
        if action.args.is_some() {
            return Err(CommandError::new(
                "explorer_tabs",
                "Explorer Tabs commands do not accept a payload"
            )
            .with_gui_failure_policy());
        }
        let command = match s {
            "explorertabs" | "explorertabs:open" => ExplorerTabsCommand::Open,
            "explorertabs:cancel" => ExplorerTabsCommand::Cancel,
            _ if s.starts_with("explorertabs:run:") => {
                let raw = &s["explorertabs:run:".len()..];
                let id = raw
                    .parse::<u64>()
                    .ok()
                    .and_then(crate::explorer_tabs::FolderListId::from_raw)
                    .filter(|id| id.get().to_string() == raw)
                    .ok_or_else(|| {
                        CommandError::new("explorer_tabs", "Invalid saved folder-list ID")
                            .with_gui_failure_policy()
                    })?;
                ExplorerTabsCommand::Run(id)
            }
            _ => return Err(CommandError::new("explorer_tabs", "Unknown Explorer Tabs command")
                .with_gui_failure_policy()),
        };
        return Ok(Command::ExplorerTabs(command));
    }

    if s.starts_with("vd:") {
        return Ok(Command::VirtualDesktop(parse_virtual_desktop(action)));
    }

    if s.starts_with("data:") {
        return Ok(Command::Data(parse_data(action)));
    }

    if let Some(command) = parse_mouse_wire(action) {
        return Ok(Command::CoordinateTool(command));
    }

    if let Some(command) = parse_screen_draw(s) {
        return Ok(Command::ScreenDraw(command));
    }
    if s == "ocr:start" {
        return Ok(Command::Ocr(OcrCommand::Start));
    }

    if s == "color:pick" {
        return Ok(Command::ColorPick(ColorPickCommand::Pick));
    }
    if s == "xml:open" {
        return Ok(Command::XmlToolkit(XmlToolkitCommand::Open));
    }
    if s.starts_with("table:") {
        if s == "table:open" && action.args.is_none() {
            return Ok(Command::TableUtility(TableUtilityCommand::Open {
                profile: crate::table_utility::TableUtilityProfile::Table,
            }));
        }
        return Err(CommandError::new(
            "table_utility",
            if action.args.is_some() {
                "Table Utility commands do not accept a path or content payload"
            } else {
                "unknown Table Utility command"
            },
        )
        .with_gui_failure_policy());
    }
    if s.starts_with("csv:") {
        if s == "csv:open" && action.args.is_none() {
            return Ok(Command::TableUtility(TableUtilityCommand::Open {
                profile: crate::table_utility::TableUtilityProfile::Csv,
            }));
        }
        return Err(CommandError::new(
            "table_utility",
            if action.args.is_some() {
                "CSV commands do not accept a path or content payload"
            } else {
                "unknown CSV command"
            },
        )
        .with_gui_failure_policy());
    }
    if s.starts_with("imgdiff:") {
        if s == "imgdiff:open" && action.args.is_none() {
            return Ok(Command::Dialog(DialogCommand::ImageCompare));
        }
        return Err(CommandError::new(
            "image_compare",
            if action.args.is_some() {
                "Image comparison does not accept a path or content payload"
            } else {
                "unknown image comparison command"
            },
        )
        .with_gui_failure_policy());
    }
    if s.starts_with("dff:") {
        if s == "dff:open" && action.args.is_none() {
            return Ok(Command::Dialog(DialogCommand::DuplicateFinder));
        }
        return Err(CommandError::new(
            "duplicate_finder",
            if action.args.is_some() {
                "Duplicate Finder does not accept a path or content payload"
            } else {
                "unknown Duplicate Finder command"
            },
        )
        .with_gui_failure_policy());
    }
    if s.starts_with("foldersize:") {
        if s == "foldersize:open" && action.args.is_none() {
            return Ok(Command::Dialog(DialogCommand::FolderSize));
        }
        return Err(CommandError::new(
            "folder_size",
            if action.args.is_some() {
                "Folder Size does not accept a path or content payload"
            } else {
                "unknown Folder Size command"
            },
        )
        .with_gui_failure_policy());
    }
    if s.starts_with("filelock:") {
        if s == "filelock:open" {
            let path = match action.args.as_deref() {
                None => None,
                Some(value)
                    if !value.is_empty()
                        && !value.contains('\0')
                        && value.encode_utf16().count().saturating_add(1)
                            <= crate::file_lock::MAX_FILE_LOCK_PATH_UTF16_UNITS =>
                {
                    Some(std::path::PathBuf::from(value))
                }
                Some(_) => {
                    return Err(CommandError::new(
                        "file_lock",
                        "File Lock Inspector path must be non-empty, bounded, and contain no NUL",
                    )
                    .with_gui_failure_policy());
                }
            };
            return Ok(Command::Dialog(DialogCommand::FileLock { path }));
        }
        return Err(CommandError::new(
            "file_lock",
            if action.args.is_some() {
                "File Lock Inspector only supports filelock:open with an optional literal path"
            } else {
                "unknown File Lock Inspector command"
            },
        )
        .with_gui_failure_policy());
    }
    if s.starts_with("notification_inbox:") {
        if s == "notification_inbox:open" && action.args.is_none() {
            return Ok(Command::Dialog(DialogCommand::NotificationInbox));
        }
        let error = if action.args.is_some() {
            "The Notification Inbox accepts no command payload"
        } else {
            "Unknown Notification Inbox command"
        };
        return Err(CommandError::new("notification_inbox", error).with_gui_failure_policy());
    }
    if s.starts_with("downloads_triage:") {
        if s == "downloads_triage:open" && action.args.is_none() {
            return Ok(Command::Dialog(DialogCommand::DownloadsTriage));
        }
        return Err(CommandError::new("downloads_triage", if action.args.is_some() {
            "Downloads Triage does not accept a path or content payload"
        } else { "unknown Downloads Triage command" }).with_gui_failure_policy());
    }
    if s.starts_with("file_operations:") {
        if s == "file_operations:open" && action.args.is_none() {
            return Ok(Command::Dialog(DialogCommand::FileOperationsCenter));
        }
        return Err(CommandError::new("file_operations", if action.args.is_some() {
            "File Operations Center does not accept a path or content payload"
        } else {
            "unknown File Operations Center command"
        }).with_gui_failure_policy());
    }
    if s.starts_with("activity:") {
        if s == "activity:open" && action.args.is_none() {
            return Ok(Command::Dialog(DialogCommand::Activity));
        }
        return Err(CommandError::new(
            "activity",
            if action.args.is_some() {
                "Activity does not accept a path or content payload"
            } else {
                "unknown Activity command"
            },
        )
        .with_gui_failure_policy());
    }
    if s.starts_with("hotfolder:") {
        let command = match (s, action.args.is_none()) {
            ("hotfolder:open", true) => Some(HotFolderCommand::Open),
            ("hotfolder:pause", true) => Some(HotFolderCommand::Pause),
            ("hotfolder:resume", true) => Some(HotFolderCommand::Resume),
            _ => None,
        };
        return command.map(Command::HotFolder).ok_or_else(|| {
            CommandError::new(
                "hotfolder",
                if action.args.is_some() {
                    "Hot Folder commands do not accept a path or content payload"
                } else {
                    "unknown Hot Folder command"
                },
            )
            .with_gui_failure_policy()
        });
    }
    if s == "rename:open" {
        return Ok(Command::BatchRename(BatchRenameCommand::Open));
    }
    if s.starts_with("replace:") {
        if s == "replace:open" && action.args.is_none() {
            return Ok(Command::SearchReplace(SearchReplaceCommand::Open));
        }
        let message = if action.args.is_some() {
            "replace:open does not accept a path or content payload"
        } else {
            "unknown Search and Replace command"
        };
        return Err(CommandError::new("search_replace", message).with_gui_failure_policy());
    }
    if let Some(command) = parse_json_utility(s) {
        return Ok(Command::JsonUtility(command));
    }
    if s == "hash:open" {
        return Ok(Command::HashGenerator(HashGeneratorCommand::Open));
    }

    // These protocols bypass query-override application in the existing activation path.
    if let Some(command) = parse_clipboard_modify(action) {
        return Ok(Command::ClipboardModify(command));
    }
    if let Some(command) = parse_file_search(s) {
        return Ok(Command::FileSearch(command));
    }
    if let Some(encoded) = s.strip_prefix(crate::diff::query::OPEN_PREFIX) {
        let command = match crate::diff::query::decode_payload(encoded) {
            Ok(payload) => DiffCommand::Open(payload),
            Err(error) => DiffCommand::Invalid {
                raw: s.to_string(),
                error,
            },
        };
        return Ok(Command::Diff(command));
    }

    let command = match s {
        "launcher:toggle" => Command::Launcher(LauncherCommand::Toggle),
        "launcher:show" => Command::Launcher(LauncherCommand::Show {
            query: action.args.clone(),
        }),
        "launcher:hide" => Command::Launcher(LauncherCommand::Hide),
        "launcher:focus" => Command::Launcher(LauncherCommand::Focus),
        "launcher:restore" => Command::Launcher(LauncherCommand::Restore),
        _ if s.starts_with("queryexec:") => Command::Query(QueryCommand::ExecuteFirst {
            query: s[10..].to_string(),
        }),
        _ if s.starts_with("query:") => Command::Query(QueryCommand::Set {
            query: s[6..].to_string(),
            argument: json_string_field(action.args.as_deref(), "query"),
        }),
        "regex:open" => Command::Dialog(DialogCommand::RegexTester),
        "calc:pad" => Command::Dialog(DialogCommand::CalculationPad),
        "date:studio" => Command::Dialog(DialogCommand::DateTimeStudio),
        "diagram:studio" => Command::Dialog(DialogCommand::DiagramStudio),
        "markdown:studio" => Command::Dialog(DialogCommand::MarkdownStudio),
        "help:show" => Command::Dialog(DialogCommand::Help),
        "timer:dialog:timer" => Command::Timer(TimerCommand::TimerDialog),
        "timer:dialog:alarm" => Command::Timer(TimerCommand::AlarmDialog),
        "shell:dialog" => Command::Shell(ShellCommand::Dialog),
        "shell:taskmgr" => Command::Shell(ShellCommand::TaskManager),
        "note:dialog" => Command::Note(NoteCommand::Dialog),
        "note:graph_dialog" => Command::Note(NoteCommand::GraphDialog {
            args: action.args.clone(),
        }),
        "note:unused_assets" => Command::Note(NoteCommand::UnusedAssets),
        "bookmark:dialog" => Command::Storage(StorageCommand::BookmarkDialog),
        "snippet:dialog" => Command::Storage(StorageCommand::SnippetDialog),
        "macro:dialog" => Command::Macro(MacroCommand::LegacyDialog),
        "mkmacro:dialog" => Command::Macro(MacroCommand::MkDialog),
        "todo:dialog" => Command::Todo(TodoCommand::Dialog),
        "todo:view" => Command::Todo(TodoCommand::View),
        "clipboard:dialog" => Command::Clipboard(ClipboardCommand::Dialog),
        "convert:panel" => Command::Dialog(DialogCommand::Convert),
        "tempfile:dialog" => Command::Storage(StorageCommand::TempfileDialog),
        "settings:dialog" => Command::Dialog(DialogCommand::Settings),
        "settings:search" => Command::Dialog(DialogCommand::SettingsSearch {
            query: action.args.clone().unwrap_or_default(),
        }),
        "dashboard:settings" => Command::Dialog(DialogCommand::DashboardSettings),
        "theme:dialog" => Command::Dialog(DialogCommand::Theme),
        "volume:dialog" => Command::System(SystemCommand::VolumeDialog),
        "brightness:dialog" => Command::System(SystemCommand::BrightnessDialog),
        "calendar:open" => Command::Calendar(CalendarCommand::Open {
            view: "default".into(),
        }),
        "calendar:upcoming" => Command::Calendar(CalendarCommand::Upcoming),
        "note:templates_disabled" => Command::Note(NoteCommand::TemplatesDisabled),
        "note:tags" => Command::Note(NoteCommand::Tags),
        "note:reload" => Command::Note(NoteCommand::Reload),
        "mg:dialog" => Command::MouseGesture(MouseGestureCommand::Dialog),
        "mg:dialog:add" => Command::MouseGesture(MouseGestureCommand::Add),
        "mg:dialog:binding" => Command::MouseGesture(MouseGestureCommand::Binding),
        "mg:dialog:settings" => Command::MouseGesture(MouseGestureCommand::Settings),
        "mg:dialog:focus" => Command::MouseGesture(MouseGestureCommand::Focus {
            args: decode_json_args::<GestureFocusArgs>(action.args.as_deref()),
        }),
        "mg:toggle" => Command::MouseGesture(MouseGestureCommand::Toggle {
            args: decode_json_args::<GestureToggleArgs>(action.args.as_deref()),
        }),
        "mm:open" => Command::MultiManager(MultiManagerCommand::Open),
        "mm:settings" => Command::MultiManager(MultiManagerCommand::Settings),
        "mm:save" => Command::MultiManager(MultiManagerCommand::Save),
        "mm:reload" => Command::MultiManager(MultiManagerCommand::Reload),
        "mm:send-all-home" => Command::MultiManager(MultiManagerCommand::SendAllHome),
        "mm:reconnect" => Command::MultiManager(MultiManagerCommand::Reconnect),
        "mm:save-bindings" => Command::MultiManager(MultiManagerCommand::SaveBindings),
        "mm:restore-bindings" => Command::MultiManager(MultiManagerCommand::RestoreBindings),
        "mm:import" => Command::MultiManager(MultiManagerCommand::Import),
        "mm:recapture-all" => Command::MultiManager(MultiManagerCommand::RecaptureAll),
        "crop:image" => Command::Crop(CropCommand::Image),
        "crop:screenshot" => Command::Crop(CropCommand::Screenshot),
        _ => return parse_prefixed(action),
    };
    Ok(command)
}

#[cfg(test)]
mod settings_search_entry_parser_tests {
    use super::*;

    fn action(raw: &str, args: Option<&str>) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: args.map(str::to_owned),
        }
    }

    #[test]
    fn settings_search_entry_parser_keeps_typed_query_and_legacy_dialogs() {
        let query = "  font: \"Δelta\"\tlauncher  ";
        let parsed = parse_action(&action("settings:search", Some(query))).unwrap();
        assert_eq!(
            parsed,
            Command::Dialog(DialogCommand::SettingsSearch {
                query: query.to_owned()
            })
        );
        assert_eq!(parsed.kind_name(), "settings_search");

        for args in [None, Some(" \t\u{2003}")] {
            assert_eq!(
                parse_action(&action("settings:search", args)).unwrap(),
                Command::Dialog(DialogCommand::SettingsSearch {
                    query: args.unwrap_or_default().to_owned()
                })
            );
        }
        assert_eq!(
            parse_action(&action("settings:dialog", None)).unwrap(),
            Command::Dialog(DialogCommand::Settings)
        );
        assert_eq!(
            parse_action(&action("dashboard:settings", None)).unwrap(),
            Command::Dialog(DialogCommand::DashboardSettings)
        );
        assert_eq!(
            parse_action(&action("theme:dialog", None)).unwrap(),
            Command::Dialog(DialogCommand::Theme)
        );
        assert!(matches!(
            parse_action(&action("settings:search:font", Some(query))).unwrap(),
            Command::External(_)
        ));
    }
}

fn parse_paste_sequence(raw: &str) -> Option<PasteSequenceCommand> {
    Some(match raw {
        "paste" | "paste:open" => PasteSequenceCommand::Open,
        "paste:start" => PasteSequenceCommand::Start,
        "paste:next" => PasteSequenceCommand::Next,
        "paste:cancel" => PasteSequenceCommand::Cancel,
        _ if raw.starts_with("paste:run:") => raw[10..]
            .parse::<u64>()
            .ok()
            .and_then(crate::paste_sequence::SequenceId::from_raw)
            .map(PasteSequenceCommand::Run)
            .unwrap_or(PasteSequenceCommand::InvalidRun),
        _ if raw.starts_with("paste:") => return None,
        _ => return None,
    })
}

fn parse_radial(input: &str) -> Result<RadialCommand, CommandError> {
    let input = input.trim();
    match input {
        "close" => Ok(RadialCommand::Close),
        "edit" => Ok(RadialCommand::Edit),
        "skins" => Ok(RadialCommand::Skins),
        "show" => Err(CommandError::new(
            "radial",
            "`radial show` requires a menu ID or name",
        )),
        _ if input.starts_with("show ") => {
            let target = input[5..].trim();
            if target.is_empty() {
                Err(CommandError::new(
                    "radial",
                    "`radial show` requires a menu ID or name",
                ))
            } else {
                Ok(RadialCommand::Show(target.to_owned()))
            }
        }
        _ => Err(CommandError::new(
            "radial",
            format!("unknown radial command `{input}`"),
        )),
    }
}

fn parse_screen_draw(action: &str) -> Option<ScreenDrawCommand> {
    Some(match action {
        "screen_draw:start" => ScreenDrawCommand::Start,
        "screen_draw:toolbar" => ScreenDrawCommand::OpenToolbar,
        "screen_draw:new_capture" => ScreenDrawCommand::NewCapture,
        "screen_draw:ghost" => ScreenDrawCommand::Ghost,
        "screen_draw:done" => ScreenDrawCommand::Done,
        "screen_draw:clear" => ScreenDrawCommand::Clear,
        "screen_draw:close" => ScreenDrawCommand::Close,
        _ => return None,
    })
}

/// Parse the private, colon-delimited action protocol emitted by the built-in
/// Mouse plugin. Malformed controls in the recognized namespace remain typed
/// invalid operations instead of falling through to external launch.
pub(crate) fn parse_mouse_wire(action: &Action) -> Option<CoordinateToolCommand> {
    let (family, operation) = action.action.split_once(':')?;
    if !family.eq_ignore_ascii_case("mouse") {
        return None;
    }

    let invalid = |error: String| CoordinateToolCommand::Invalid {
        raw: action.action.clone(),
        error,
    };
    if action.args.is_some() {
        return Some(invalid(
            "mouse controls do not accept action arguments".into(),
        ));
    }

    let normalized = operation
        .split(':')
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    let tokens = normalized.iter().map(String::as_str).collect::<Vec<_>>();
    let command = match tokens.as_slice() {
        ["settings"] => Ok(CoordinateToolCommand::Settings),
        ["help"] => Ok(CoordinateToolCommand::Help),
        ["coords", ..] => parse_coord_operation(&tokens[1..]),
        ["crosshair", ..] => parse_crosshair_operation(&tokens[1..]),
        ["halo", ..] => parse_halo_operation(&tokens[1..]),
        ["zoom", ..] => parse_zoom_operation(&tokens[1..]),
        ["click", ..] => parse_click_operation(&tokens[1..]),
        ["effects", ..] => parse_effects_operation(&tokens[1..]),
        [] => Err("mouse command is missing".into()),
        [operation, ..] => Err(format!("unknown mouse command `{operation}`")),
    };
    Some(command.unwrap_or_else(invalid))
}

fn parse_coord_operation(tokens: &[&str]) -> Result<CoordinateToolCommand, String> {
    use crate::coordinate_tool::{CoordinateOffset, CoordinateSpace, HudDetail};

    match tokens {
        ["toggle"] => Ok(CoordinateToolCommand::ToggleHud),
        ["on"] => Ok(CoordinateToolCommand::SetHudEnabled(true)),
        ["off"] => Ok(CoordinateToolCommand::SetHudEnabled(false)),
        ["space", space] if space.eq_ignore_ascii_case("desktop") => {
            Ok(CoordinateToolCommand::SetSpace(CoordinateSpace::Desktop))
        }
        ["space", space] if space.eq_ignore_ascii_case("monitor") => {
            Ok(CoordinateToolCommand::SetSpace(CoordinateSpace::Monitor))
        }
        ["space", space] if space.eq_ignore_ascii_case("client") => Ok(
            CoordinateToolCommand::SetSpace(CoordinateSpace::ForegroundClient),
        ),
        [detail] if detail.eq_ignore_ascii_case("compact") => {
            Ok(CoordinateToolCommand::SetHudDetail(HudDetail::Compact))
        }
        [detail] if detail.eq_ignore_ascii_case("detailed") => {
            Ok(CoordinateToolCommand::SetHudDetail(HudDetail::Detailed))
        }
        ["offset", x, y] => {
            let x = parse_bounded_integer(x, -512, 512, "mouse coords offset x")?;
            let y = parse_bounded_integer(y, -512, 512, "mouse coords offset y")?;
            Ok(CoordinateToolCommand::SetOffset(CoordinateOffset::new(
                x, y,
            )))
        }
        ["freeze"] => Ok(CoordinateToolCommand::Freeze),
        ["unfreeze"] => Ok(CoordinateToolCommand::Unfreeze),
        ["copy"] => Ok(CoordinateToolCommand::Copy),
        ["pick"] => Ok(CoordinateToolCommand::Pick),
        ["cancel"] => Ok(CoordinateToolCommand::Cancel),
        ["help"] => Ok(CoordinateToolCommand::HudHelp),
        [operation, ..] if operation.eq_ignore_ascii_case("space") => {
            Err("mouse coords space must be desktop, monitor, or client".into())
        }
        [operation, ..] if operation.eq_ignore_ascii_case("offset") => {
            Err("mouse coords offset requires signed x and y values in the range -512..512".into())
        }
        [operation, ..] => Err(format!("unknown mouse coords command `{operation}`")),
        [] => Err("mouse coords command is missing".into()),
    }
}

fn parse_crosshair_operation(tokens: &[&str]) -> Result<CoordinateToolCommand, String> {
    match tokens {
        ["toggle"] => Ok(CoordinateToolCommand::ToggleCrosshair),
        ["on"] => Ok(CoordinateToolCommand::SetCrosshairEnabled(true)),
        ["off"] => Ok(CoordinateToolCommand::SetCrosshairEnabled(false)),
        ["color", value] => parse_crosshair_color(value),
        ["thickness", value] => Ok(CoordinateToolCommand::SetCrosshairThickness(
            parse_bounded_integer(value, 1, 16, "mouse crosshair thickness")?,
        )),
        ["length", value] => Ok(CoordinateToolCommand::SetCrosshairLength(
            parse_bounded_integer(value, 2, 256, "mouse crosshair length")?,
        )),
        ["gap", value] => Ok(CoordinateToolCommand::SetCrosshairGap(
            parse_bounded_integer(value, 0, 128, "mouse crosshair gap")?,
        )),
        ["opacity", value] => {
            let opacity = value
                .parse::<f32>()
                .ok()
                .filter(|value| value.is_finite() && (0.1..=1.0).contains(value))
                .ok_or_else(|| {
                    "mouse crosshair opacity must be in the range 0.1..1.0".to_string()
                })?;
            Ok(CoordinateToolCommand::SetCrosshairOpacity(opacity))
        }
        ["guides", state] => {
            parse_toggle(state, "mouse crosshair guides").map(CoordinateToolCommand::SetGuides)
        }
        ["contrast", state] => {
            parse_toggle(state, "mouse crosshair contrast").map(CoordinateToolCommand::SetContrast)
        }
        ["help"] => Ok(CoordinateToolCommand::CrosshairHelp),
        [operation, ..] if operation.eq_ignore_ascii_case("color") => {
            Err("mouse crosshair color requires #rrggbb".into())
        }
        [operation, ..] if operation.eq_ignore_ascii_case("thickness") => {
            Err("mouse crosshair thickness must be in the range 1..16".into())
        }
        [operation, ..] if operation.eq_ignore_ascii_case("length") => {
            Err("mouse crosshair length must be in the range 2..256".into())
        }
        [operation, ..] if operation.eq_ignore_ascii_case("gap") => {
            Err("mouse crosshair gap requires one integer in the range 0..128".into())
        }
        [operation, ..] if operation.eq_ignore_ascii_case("opacity") => {
            Err("mouse crosshair opacity must be in the range 0.1..1.0".into())
        }
        [operation, ..] if operation.eq_ignore_ascii_case("guides") => {
            Err("mouse crosshair guides must be on or off".into())
        }
        [operation, ..] if operation.eq_ignore_ascii_case("contrast") => {
            Err("mouse crosshair contrast must be on or off".into())
        }
        [operation, ..] => Err(format!("unknown mouse crosshair command `{operation}`")),
        [] => Err("mouse crosshair command is missing".into()),
    }
}

fn parse_halo_operation(tokens: &[&str]) -> Result<CoordinateToolCommand, String> {
    match tokens {
        ["toggle"] => Ok(CoordinateToolCommand::ToggleHalo),
        ["on"] => Ok(CoordinateToolCommand::SetHaloEnabled(true)),
        ["off"] => Ok(CoordinateToolCommand::SetHaloEnabled(false)),
        ["help"] => Ok(CoordinateToolCommand::HaloHelp),
        ["toggle" | "on" | "off" | "help", ..] => {
            Err("mouse halo toggle, on, off, and help do not take arguments".into())
        }
        [operation, ..] => Err(format!("unknown mouse halo command `{operation}`")),
        [] => Err("mouse halo command is missing; use toggle, on, off, or help".into()),
    }
}

fn parse_zoom_operation(tokens: &[&str]) -> Result<CoordinateToolCommand, String> {
    match tokens {
        ["toggle"] => Ok(CoordinateToolCommand::ToggleZoom),
        ["on"] => Ok(CoordinateToolCommand::SetZoomEnabled(true)),
        ["off"] => Ok(CoordinateToolCommand::SetZoomEnabled(false)),
        ["help"] => Ok(CoordinateToolCommand::ZoomHelp),
        ["toggle" | "on" | "off" | "help", ..] => {
            Err("mouse zoom toggle, on, off, and help do not take arguments".into())
        }
        [operation, ..] => Err(format!("unknown mouse zoom command `{operation}`")),
        [] => Err("mouse zoom command is missing; use toggle, on, off, or help".into()),
    }
}

fn parse_click_operation(tokens: &[&str]) -> Result<CoordinateToolCommand, String> {
    match tokens {
        ["toggle"] => Ok(CoordinateToolCommand::ToggleClick),
        ["on"] => Ok(CoordinateToolCommand::SetClickEnabled(true)),
        ["off"] => Ok(CoordinateToolCommand::SetClickEnabled(false)),
        ["settings"] => Ok(CoordinateToolCommand::Settings),
        ["help"] => Ok(CoordinateToolCommand::ClickHelp),
        ["toggle" | "on" | "off" | "settings" | "help", ..] => {
            Err("mouse click toggle, on, off, settings, and help do not take arguments".into())
        }
        [operation, ..] => Err(format!("unknown mouse click command `{operation}`")),
        [] => Err("mouse click command is missing; use toggle, on, off, settings, or help".into()),
    }
}

fn parse_effects_operation(tokens: &[&str]) -> Result<CoordinateToolCommand, String> {
    match tokens {
        ["off"] => Ok(CoordinateToolCommand::EffectsOff),
        ["off", ..] => Err("mouse effects off does not take arguments".into()),
        [] => Err("mouse effects command is missing; use off".into()),
        [operation, ..] => Err(format!("unknown mouse effects command `{operation}`")),
    }
}

fn parse_bounded_integer(
    value: &str,
    minimum: i32,
    maximum: i32,
    label: &str,
) -> Result<i32, String> {
    value
        .parse::<i32>()
        .ok()
        .filter(|value| (minimum..=maximum).contains(value))
        .ok_or_else(|| format!("{label} must be in the range {minimum}..{maximum}"))
}

fn parse_crosshair_color(value: &str) -> Result<CoordinateToolCommand, String> {
    use crate::coordinate_tool::CrosshairColor;

    let hex = value
        .strip_prefix('#')
        .ok_or_else(|| "mouse crosshair color must use #rrggbb format".to_string())?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("mouse crosshair color must use #rrggbb format".into());
    }
    let parse =
        |start| u8::from_str_radix(&hex[start..start + 2], 16).map_err(|error| error.to_string());
    Ok(CoordinateToolCommand::SetCrosshairColor(
        CrosshairColor::new(parse(0)?, parse(2)?, parse(4)?),
    ))
}

fn parse_toggle(value: &str, label: &str) -> Result<bool, String> {
    if value.eq_ignore_ascii_case("on") {
        Ok(true)
    } else if value.eq_ignore_ascii_case("off") {
        Ok(false)
    } else {
        Err(format!("{label} must be on or off"))
    }
}

fn parse_json_utility(action: &str) -> Option<JsonUtilityCommand> {
    let intent = match action {
        "json_utility:open" => JsonUtilityIntent::General,
        "json_utility:format" => JsonUtilityIntent::Format,
        "json_utility:minify" => JsonUtilityIntent::Minify,
        _ => return None,
    };
    Some(JsonUtilityCommand::Open { intent })
}

fn parse_virtual_desktop(action: &Action) -> VirtualDesktopCommand {
    fn payload<T: serde::de::DeserializeOwned>(action: &Action) -> Result<T, String> {
        let raw = action
            .args
            .as_deref()
            .ok_or_else(|| "missing JSON action payload".to_string())?;
        serde_json::from_str(raw).map_err(|error| format!("invalid JSON action payload: {error}"))
    }
    let result = match action.action.as_str() {
        "vd:list" => Ok(VirtualDesktopCommand::List),
        "vd:current" => Ok(VirtualDesktopCommand::Current),
        "vd:next" => Ok(VirtualDesktopCommand::SwitchNext),
        "vd:previous" => Ok(VirtualDesktopCommand::SwitchPrevious),
        "vd:create" => Ok(VirtualDesktopCommand::Create),
        "vd:close-current" => Ok(VirtualDesktopCommand::CloseCurrent),
        "vd:settings" => Ok(VirtualDesktopCommand::Settings),
        "vd:switch" => payload::<VirtualDesktopTargetPayload>(action)
            .map(|p| VirtualDesktopCommand::Switch { target: p.target }),
        "vd:rename" => {
            payload::<VirtualDesktopRenamePayload>(action).map(|p| VirtualDesktopCommand::Rename {
                target: p.target,
                name: p.name,
            })
        }
        "vd:activate-window" => payload::<VirtualDesktopWindowPayload>(action)
            .map(|p| VirtualDesktopCommand::ActivateWindow { hwnd: p.hwnd }),
        "vd:move-window" => payload::<VirtualDesktopMoveWindowPayload>(action).map(|p| {
            VirtualDesktopCommand::MoveWindow {
                hwnd: p.hwnd,
                target: p.target,
                follow: p.follow,
            }
        }),
        "vd:move-active" => payload::<VirtualDesktopMoveActivePayload>(action).map(|p| {
            VirtualDesktopCommand::MoveActiveWindow {
                target: p.target,
                follow: p.follow,
            }
        }),
        "vd:launch" => {
            payload::<VirtualDesktopLaunchPayload>(action).map(VirtualDesktopCommand::Launch)
        }
        "vd:bind-workspace" => payload::<VirtualDesktopWorkspacePayload>(action).and_then(|p| {
            p.target
                .map(|target| VirtualDesktopCommand::BindWorkspace {
                    workspace_id: p.workspace_id,
                    target,
                    cached_name: p.cached_name,
                })
                .ok_or_else(|| "workspace binding requires a desktop target".into())
        }),
        "vd:unbind-workspace" => payload::<VirtualDesktopWorkspacePayload>(action).map(|p| {
            VirtualDesktopCommand::UnbindWorkspace {
                workspace_id: p.workspace_id,
            }
        }),
        other => Err(format!("unknown virtual desktop action: {other}")),
    };
    let result = result.and_then(|command| {
        let static_action = matches!(
            command,
            VirtualDesktopCommand::List
                | VirtualDesktopCommand::Current
                | VirtualDesktopCommand::SwitchNext
                | VirtualDesktopCommand::SwitchPrevious
                | VirtualDesktopCommand::Create
                | VirtualDesktopCommand::CloseCurrent
                | VirtualDesktopCommand::Settings
        );
        if static_action && action.args.is_some() {
            return Err("this action does not accept an argument payload".into());
        }
        match &command {
            VirtualDesktopCommand::Switch { target }
            | VirtualDesktopCommand::MoveActiveWindow { target, .. }
                if target.trim().is_empty() =>
            {
                Err("desktop target cannot be empty".into())
            }
            VirtualDesktopCommand::MoveWindow { target, .. } if target.trim().is_empty() => {
                Err("desktop target cannot be empty".into())
            }
            VirtualDesktopCommand::Rename { target, name }
                if target.trim().is_empty() || name.trim().is_empty() =>
            {
                Err("desktop target and name cannot be empty".into())
            }
            VirtualDesktopCommand::ActivateWindow { hwnd }
            | VirtualDesktopCommand::MoveWindow { hwnd, .. }
                if *hwnd == 0 =>
            {
                Err("window handle cannot be zero".into())
            }
            VirtualDesktopCommand::Launch(payload)
                if payload.target.trim().is_empty()
                    || payload.application.trim().is_empty()
                    || payload.timeout_ms == 0 =>
            {
                Err("launch target, application, and timeout must be valid".into())
            }
            VirtualDesktopCommand::BindWorkspace {
                workspace_id,
                target,
                ..
            } if workspace_id.trim().is_empty() || target.trim().is_empty() => {
                Err("workspace id and desktop target cannot be empty".into())
            }
            VirtualDesktopCommand::UnbindWorkspace { workspace_id }
                if workspace_id.trim().is_empty() =>
            {
                Err("workspace id cannot be empty".into())
            }
            _ => Ok(command),
        }
    });
    result.unwrap_or_else(|error| VirtualDesktopCommand::Invalid {
        action: action.action.clone(),
        error,
    })
}

fn parse_data(action: &Action) -> DataCommand {
    let raw = action.action.as_str();
    if action.args.is_some() {
        return DataCommand::Invalid {
            raw: raw.to_owned(),
            error: format!("{raw} does not accept action arguments"),
        };
    }
    match raw {
        "data:dialog" => DataCommand::Dialog,
        "data:health" => DataCommand::Health,
        "data:backup" => DataCommand::Backup,
        "data:folder" => DataCommand::OpenFolder,
        _ => DataCommand::Invalid {
            raw: raw.to_owned(),
            error: format!("invalid data action: {raw}"),
        },
    }
}

fn parse_prefixed(action: &Action) -> Result<Command, CommandError> {
    let s = action.action.as_str();
    macro_rules! tail {
        ($prefix:literal) => {
            s.strip_prefix($prefix).map(str::to_string)
        };
    }

    if let Some(view) = tail!("calendar:open:") {
        return Ok(Command::Calendar(CalendarCommand::Open { view }));
    }
    if let Some(reference) = tail!("calendar:jump:") {
        return Ok(Command::Calendar(CalendarCommand::Jump { reference }));
    }
    if let Some(input) = tail!("calendar:add:") {
        return Ok(Command::Calendar(CalendarCommand::Add { input }));
    }
    if let Some(input) = tail!("calendar:search:") {
        return Ok(Command::Calendar(CalendarCommand::Search { input }));
    }
    if let Some(input) = tail!("calendar:snooze:") {
        return Ok(Command::Calendar(CalendarCommand::Snooze { input }));
    }
    if let Some(slug) = tail!("note:open:") {
        return Ok(Command::Note(NoteCommand::Open { slug }));
    }
    if let Some(encoded) = s.strip_prefix(crate::plugins::note::NOTE_NEW_JSON_PREFIX) {
        let payload = match crate::plugins::note::decode_note_new_payload(encoded) {
            Ok(payload) => payload,
            Err(error) => {
                return Ok(Command::Note(NoteCommand::MalformedNew {
                    raw: s.to_string(),
                    args: action.args.clone(),
                    error: format!("malformed new-note payload: {error}"),
                }));
            }
        };
        if let Err(error) = validate_note_new(&payload) {
            return Ok(Command::Note(NoteCommand::MalformedNew {
                raw: s.to_string(),
                args: action.args.clone(),
                error: error.message,
            }));
        }
        return Ok(Command::Note(NoteCommand::New {
            slug: payload.slug,
            template: payload.template,
        }));
    }
    if let Some(raw) = s.strip_prefix("note:new:") {
        let slug = match urlencoding::decode(raw.trim()) {
            Ok(slug) => slug.into_owned(),
            Err(_) => {
                return Ok(Command::Note(NoteCommand::MalformedNew {
                    raw: s.to_string(),
                    args: action.args.clone(),
                    error: format!("malformed action: {s}"),
                }));
            }
        };
        let payload = NoteNewPayload {
            slug,
            template: json_string_field(action.args.as_deref(), "template"),
        };
        if let Err(error) = validate_note_new(&payload) {
            return Ok(Command::Note(NoteCommand::MalformedNew {
                raw: s.to_string(),
                args: action.args.clone(),
                error: error.message,
            }));
        }
        return Ok(Command::Note(NoteCommand::New {
            slug: payload.slug,
            template: payload.template,
        }));
    }
    if let Some(link) = tail!("note:link:") {
        return Ok(Command::Note(NoteCommand::OpenLink { link }));
    }
    if let Some(slug) = tail!("note:meta:wrap-links:") {
        return Ok(Command::Note(NoteCommand::WrapLinks { slug }));
    }
    if let Some(slug) = tail!("note:remove:") {
        return Ok(Command::Note(NoteCommand::Remove { slug }));
    }
    if let Some(id) = tail!("link:open:") {
        return Ok(Command::Link(LinkCommand::Open { id }));
    }
    if let Some(raw_index) = s.strip_prefix("todo:edit:") {
        return Ok(Command::Todo(match raw_index.parse::<usize>() {
            Ok(index) => TodoCommand::Edit { index },
            Err(_) => TodoCommand::Compatibility {
                kind: TodoCompatibilityKind::Edit,
            },
        }));
    }
    if let Some(cmd) = parse_todo(s) {
        return Ok(Command::Todo(cmd));
    }
    if let Some(label) = tail!("fav:dialog:") {
        return Ok(Command::Storage(StorageCommand::FavoriteDialog(label)));
    }
    if let Some(raw_count) = s.strip_prefix("sysinfo:cpu_list:") {
        return Ok(Command::System(match raw_count.parse::<usize>() {
            Ok(count) => SystemCommand::CpuList(count),
            Err(_) => SystemCommand::InvalidCpuList,
        }));
    }
    if let Some(v) = parse_multi_manager(s) {
        return Ok(Command::MultiManager(v));
    }
    if let Some(v) = parse_screenshot(s) {
        return Ok(Command::Screenshot(v));
    }
    if let Some(v) = parse_shell(s) {
        return Ok(Command::Shell(v));
    }
    if let Some(v) = parse_clipboard(s) {
        return Ok(Command::Clipboard(v));
    }
    if let Some(v) = parse_calculator(action) {
        return Ok(Command::Calculator(v));
    }
    if let Some(v) = parse_storage(s) {
        return Ok(Command::Storage(v));
    }
    if let Some(v) = parse_timer(s) {
        return Ok(Command::Timer(v));
    }
    if let Some(v) = parse_system(s) {
        return Ok(Command::System(v));
    }
    if let Some(v) = parse_tab(s) {
        return Ok(Command::BrowserTab(v));
    }
    if let Some(v) = parse_media(s) {
        return Ok(Command::Media(v));
    }
    if let Some(v) = parse_layout(s) {
        return Ok(Command::Layout(v));
    }
    if let Some(v) = parse_macro(s)? {
        return Ok(Command::Macro(v));
    }
    Ok(Command::External(ExternalCommand {
        target: s.to_string(),
        args: action.args.clone(),
        namespace: s.starts_with("fav:").then_some(ExternalNamespace::Favorite),
    }))
}

fn parse_clipboard_modify(action: &Action) -> Option<ClipboardModifyCommand> {
    let s = action.action.as_str();
    if !s.starts_with("clipboard_modify:") {
        return None;
    }
    if s == "clipboard_modify:error" {
        return Some(ClipboardModifyCommand::Error {
            message: action.desc.clone(),
        });
    }
    if s == "clipboard_modify:open" || s.starts_with("clipboard_modify:open:") {
        let decoded = action.args.as_deref().map(
            crate::clipboard_modify::actions::decode_action_payload::<ClipboardModifyActionPayload>,
        );
        let section = match decoded.and_then(Result::ok) {
            Some(ClipboardModifyActionPayload::OpenDialogSection { section }) => section,
            _ if s.ends_with(":templates") => ClipboardModifySectionPayload::Templates,
            _ if s.ends_with(":saved-pipelines") => ClipboardModifySectionPayload::SavedPipelines,
            _ if s.ends_with(":manage-templates") => ClipboardModifySectionPayload::ManageTemplates,
            _ if s.ends_with(":manage-pipelines") => ClipboardModifySectionPayload::ManagePipelines,
            _ if s.ends_with(":help") => ClipboardModifySectionPayload::Help,
            _ => ClipboardModifySectionPayload::Modify,
        };
        return Some(ClipboardModifyCommand::Open { section });
    }
    if s == "clipboard_modify:undo" || s.starts_with("clipboard_modify:undo:") {
        return Some(ClipboardModifyCommand::Undo {
            raw_argument: action
                .args
                .clone()
                .or_else(|| s.strip_prefix("clipboard_modify:undo:").map(str::to_string)),
        });
    }
    if s == "clipboard_modify:execute" || s.starts_with("clipboard_modify:execute:") {
        let raw_argument = action.args.clone().or_else(|| {
            s.strip_prefix("clipboard_modify:execute:")
                .map(str::to_string)
        });
        let decoded = crate::clipboard_modify::runtime::decode_execute_payload_for_gui(
            raw_argument.as_deref().unwrap_or(""),
        );
        let (payload, payload_error) = match decoded {
            Ok(payload) => (Some(payload), None),
            Err(error) => (None, Some(error)),
        };
        return Some(ClipboardModifyCommand::Execute {
            payload,
            raw_argument,
            payload_error,
        });
    }
    None
}

fn parse_file_search(s: &str) -> Option<FileSearchCommand> {
    use crate::file_search::actions::{
        CANCEL_ACTION, MODE_PREFIX, OPEN_ACTION, START_PREFIX, decode_action_payload,
    };
    if s == OPEN_ACTION {
        Some(FileSearchCommand::Open)
    } else if s == CANCEL_ACTION {
        Some(FileSearchCommand::Cancel)
    } else if let Some(encoded) = s.strip_prefix(MODE_PREFIX) {
        let payload = match decode_action_payload::<FileSearchModePayload>(encoded).and_then(|p| {
            p.validate()?;
            Ok(p)
        }) {
            Ok(payload) => FileSearchCommand::SetMode(payload),
            Err(error) => FileSearchCommand::Invalid {
                raw: s.to_string(),
                error,
            },
        };
        Some(payload)
    } else if let Some(encoded) = s.strip_prefix(START_PREFIX) {
        let payload = match decode_action_payload::<FileSearchStartPayload>(encoded).and_then(|p| {
            p.validate()?;
            Ok(p)
        }) {
            Ok(payload) => FileSearchCommand::Start(payload),
            Err(error) => FileSearchCommand::Invalid {
                raw: s.to_string(),
                error,
            },
        };
        Some(payload)
    } else {
        None
    }
}

fn parse_todo(s: &str) -> Option<TodoCommand> {
    if let Some(rest) = s.strip_prefix("todo:add:") {
        if let Some(p) = crate::plugins::todo::decode_todo_add_action_payload(rest) {
            return Some(TodoCommand::Add {
                text: p.text,
                priority: p.priority,
                tags: p.tags,
                refs: p.refs,
                toast_text: rest.to_string(),
            });
        }
        let mut parts = rest.splitn(3, '|');
        if let (Some(text), Some(priority), Some(tags)) = (parts.next(), parts.next(), parts.next())
            && let Ok(priority) = priority.parse::<u8>()
        {
            return Some(TodoCommand::Add {
                text: text.into(),
                priority,
                tags: tags
                    .split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
                    .collect(),
                refs: Vec::new(),
                toast_text: text.to_string(),
            });
        }
        return Some(TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::Add {
                toast_text: rest.split('|').next().unwrap_or_default().to_string(),
            },
        });
    }
    if let Some(rest) = s.strip_prefix("todo:pset:") {
        if let Some((idx, p)) = rest.split_once('|')
            && let (Ok(index), Ok(priority)) = (idx.parse(), p.parse())
        {
            return Some(TodoCommand::SetPriority { index, priority });
        }
        return Some(TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::SetPriority,
        });
    }
    if let Some(rest) = s.strip_prefix("todo:tag:") {
        if let Some(p) = crate::plugins::todo::decode_todo_tag_action_payload(rest) {
            return Some(TodoCommand::SetTags {
                index: p.idx,
                tags: p.tags,
            });
        }
        return Some(TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::SetTags,
        });
    }
    if let Some(raw) = s.strip_prefix("todo:remove:") {
        return Some(match raw.parse() {
            Ok(index) => TodoCommand::Remove { index },
            Err(_) => TodoCommand::Compatibility {
                kind: TodoCompatibilityKind::Remove,
            },
        });
    }
    if let Some(raw) = s.strip_prefix("todo:done:") {
        return Some(match raw.parse() {
            Ok(index) => TodoCommand::Done { index },
            Err(_) => TodoCommand::Compatibility {
                kind: TodoCompatibilityKind::Done,
            },
        });
    }
    match s {
        "todo:clear" => Some(TodoCommand::Clear),
        "todo:export" => Some(TodoCommand::Export),
        _ => None,
    }
}

fn parse_multi_manager(s: &str) -> Option<MultiManagerCommand> {
    for (prefix, ctor) in [
        ("mm:toggle:", MultiManagerCommand::Toggle as fn(String) -> _),
        ("mm:home:", MultiManagerCommand::Home),
        ("mm:target:", MultiManagerCommand::Target),
        ("mm:capture:", MultiManagerCommand::Capture),
        ("mm:disable:", MultiManagerCommand::Disable),
        ("mm:enable:", MultiManagerCommand::Enable),
    ] {
        if let Some(v) = s.strip_prefix(prefix) {
            return Some(ctor(v.into()));
        }
    }
    None
}

fn parse_screenshot(s: &str) -> Option<ScreenshotCommand> {
    let raw = s.strip_prefix("screenshot:")?;
    use ScreenshotDestination as D;
    use ScreenshotMarkup as K;
    use ScreenshotMode as M;
    if raw == "cancel" {
        return Some(ScreenshotCommand::CancelDelayed);
    }
    if raw.starts_with("delay") || raw.starts_with("cancel:") {
        let Some((delay_raw, capture_raw)) =
            raw.strip_prefix("delay:").and_then(|v| v.split_once(':'))
        else {
            return Some(ScreenshotCommand::InvalidDelayed { raw: raw.into() });
        };
        let delay = match delay_raw {
            "3" => crate::commands::ScreenshotDelay::ThreeSeconds,
            "5" => crate::commands::ScreenshotDelay::FiveSeconds,
            "10" => crate::commands::ScreenshotDelay::TenSeconds,
            _ => return Some(ScreenshotCommand::InvalidDelayed { raw: raw.into() }),
        };
        let Some((mode, destination, markup, _compatibility)) =
            parse_screenshot_capture(capture_raw)
        else {
            return Some(ScreenshotCommand::InvalidDelayed { raw: raw.into() });
        };
        return Some(ScreenshotCommand::Schedule {
            delay,
            mode,
            destination,
            markup,
        });
    }
    let Some((mode, destination, markup, compatibility)) = parse_screenshot_capture(raw) else {
        return Some(ScreenshotCommand::UnknownMode { raw: raw.into() });
    };
    Some(ScreenshotCommand::Capture {
        mode,
        destination,
        markup,
        compatibility,
    })
}

fn parse_screenshot_capture(
    raw: &str,
) -> Option<(
    ScreenshotMode,
    ScreenshotDestination,
    ScreenshotMarkup,
    ScreenshotCompatibility,
)> {
    use ScreenshotDestination as D;
    use ScreenshotMarkup as K;
    use ScreenshotMode as M;
    let known = match raw {
        "window" => (M::Window, D::Editor, K::Rectangle),
        "region" => (M::Region, D::Editor, K::Rectangle),
        "region_markup" => (M::Region, D::Editor, K::Pen),
        "desktop" => (M::Desktop, D::Editor, K::Rectangle),
        "window_clip" => (M::Window, D::Clipboard, K::Rectangle),
        "region_clip" => (M::Region, D::Clipboard, K::Rectangle),
        "desktop_clip" => (M::Desktop, D::Clipboard, K::Rectangle),
        _ => return None,
    };
    Some((
        known.0,
        known.1,
        known.2,
        if raw == "region_markup" {
            ScreenshotCompatibility::GuiOnly
        } else {
            ScreenshotCompatibility::Shared
        },
    ))
}

fn parse_shell(s: &str) -> Option<ShellCommand> {
    if let Some(rest) = s.strip_prefix("shell:add:")
        && let Some((name, args)) = rest.split_once('|')
    {
        return Some(ShellCommand::Add {
            name: name.into(),
            args: args.into(),
        });
    }
    if let Some(name) = s.strip_prefix("shell:remove:") {
        return Some(ShellCommand::Remove { name: name.into() });
    }
    if let Some(command) = s.strip_prefix("shell_keep:") {
        return Some(ShellCommand::Run {
            command: command.into(),
            keep_open: true,
        });
    }
    s.strip_prefix("shell:").map(|command| ShellCommand::Run {
        command: command.into(),
        keep_open: false,
    })
}

fn parse_clipboard(s: &str) -> Option<ClipboardCommand> {
    let rest = s.strip_prefix("clipboard:")?;
    if rest == "clear" {
        Some(ClipboardCommand::Clear)
    } else if let Some(index) = rest.strip_prefix("copy:").and_then(|v| v.parse().ok()) {
        Some(ClipboardCommand::Copy { index })
    } else {
        Some(ClipboardCommand::SetText { text: rest.into() })
    }
}

fn parse_calculator(a: &Action) -> Option<CalculatorCommand> {
    if let Some(index) = a
        .action
        .strip_prefix("calc:history:")
        .and_then(|v| v.parse().ok())
    {
        return Some(CalculatorCommand::CopyHistory { index });
    }
    a.action
        .strip_prefix("calc:")
        .map(|result| CalculatorCommand::CopyResult {
            result: result.into(),
            expression: a.args.clone(),
        })
}

fn parse_storage(s: &str) -> Option<StorageCommand> {
    macro_rules! map {
        ($p:literal, $v:path) => {
            if let Some(x) = s.strip_prefix($p) {
                return Some($v(x.into()));
            }
        };
    }
    map!("bookmark:add:", StorageCommand::BookmarkAdd);
    map!("bookmark:remove:", StorageCommand::BookmarkRemove);
    map!("folder:add:", StorageCommand::FolderAdd);
    map!("folder:remove:", StorageCommand::FolderRemove);
    if s.starts_with("snippet:run:") {
        return Some(
            match crate::plugins::snippets::decode_snippet_run_action(s) {
                Some(alias) => StorageCommand::SnippetRun(alias),
                None => StorageCommand::InvalidSnippetRun,
            },
        );
    }
    map!("snippet:remove:", StorageCommand::SnippetRemove);
    map!("snippet:edit:", StorageCommand::SnippetEdit);
    map!("fav:remove:", StorageCommand::FavoriteRemove);
    map!("tempfile:remove:", StorageCommand::TempfileRemove);
    if s == "history:clear" {
        return Some(StorageCommand::HistoryClear);
    }
    if let Some(i) = s.strip_prefix("history:").and_then(|v| v.parse().ok()) {
        return Some(StorageCommand::HistoryLaunch(i));
    }
    if let Some(rest) = s.strip_prefix("snippet:add:")
        && let Some((alias, text)) = rest.split_once('|')
    {
        return Some(StorageCommand::SnippetAdd {
            alias: alias.into(),
            text: text.into(),
        });
    }
    if let Some(rest) = s.strip_prefix("fav:add:") {
        let mut p = rest.splitn(3, '|');
        return Some(StorageCommand::FavoriteAdd {
            label: p.next().unwrap_or("").into(),
            command: p.next().unwrap_or("").into(),
            args: p.next().map(str::to_string),
        });
    }
    if let Some(alias) = s.strip_prefix("tempfile:new:") {
        return Some(StorageCommand::TempfileNew(Some(alias.into())));
    }
    if s == "tempfile:new" {
        return Some(StorageCommand::TempfileNew(None));
    }
    if s == "tempfile:open" {
        return Some(StorageCommand::TempfileOpen);
    }
    if let Some(path) = s.strip_prefix("tempfile:open:") {
        return Some(StorageCommand::TempfileOpenFile(path.into()));
    }
    if s == "tempfile:clear" {
        return Some(StorageCommand::TempfileClear);
    }
    if let Some(rest) = s.strip_prefix("tempfile:alias:") {
        return Some(match rest.split_once('|') {
            Some((path, alias)) => StorageCommand::TempfileAlias {
                path: path.into(),
                alias: alias.into(),
            },
            None => StorageCommand::InvalidTempfileAlias,
        });
    }
    (s == "recycle:clean").then_some(StorageCommand::RecycleClean)
}

fn parse_timer(s: &str) -> Option<TimerCommand> {
    macro_rules! id {
        ($p:literal,$v:path) => {
            if let Some(x) = s.strip_prefix($p).and_then(|v| v.parse().ok()) {
                return Some($v(x));
            }
        };
    }
    for (prefix, invalid) in [
        ("timer:cancel:", TimerCommand::InvalidCancel),
        ("timer:pause:", TimerCommand::InvalidPause),
        ("timer:resume:", TimerCommand::InvalidResume),
    ] {
        if let Some(raw) = s.strip_prefix(prefix) {
            return Some(match raw.parse() {
                Ok(id) => match invalid {
                    TimerCommand::InvalidCancel => TimerCommand::Cancel(id),
                    TimerCommand::InvalidPause => TimerCommand::Pause(id),
                    TimerCommand::InvalidResume => TimerCommand::Resume(id),
                    _ => unreachable!(),
                },
                Err(_) => invalid,
            });
        }
    }
    id!("stopwatch:pause:", TimerCommand::StopwatchPause);
    id!("stopwatch:resume:", TimerCommand::StopwatchResume);
    id!("stopwatch:stop:", TimerCommand::StopwatchStop);
    id!("stopwatch:show:", TimerCommand::StopwatchShow);
    if let Some(rest) = s.strip_prefix("timer:start:") {
        let (duration, name) = rest.split_once('|').unwrap_or((rest, ""));
        return Some(TimerCommand::Start {
            duration: duration.into(),
            name: name.into(),
        });
    }
    if let Some(rest) = s.strip_prefix("alarm:set:") {
        let (time, name) = rest.split_once('|').unwrap_or((rest, ""));
        return Some(TimerCommand::AlarmSet {
            time: time.into(),
            name: name.into(),
        });
    }
    s.strip_prefix("stopwatch:start:")
        .map(|v| TimerCommand::StopwatchStart(v.into()))
}

fn parse_system(s: &str) -> Option<SystemCommand> {
    if let Some(v) = s.strip_prefix("system:") {
        return Some(match v {
            "shutdown" => SystemCommand::Shutdown,
            "reboot" => SystemCommand::Reboot,
            "lock" => SystemCommand::Lock,
            "logoff" => SystemCommand::Logoff,
            _ => SystemCommand::Unknown(v.into()),
        });
    }
    macro_rules! n {
        ($p:literal,$t:ty,$v:path) => {
            if let Some(x) = s.strip_prefix($p).and_then(|v| v.parse::<$t>().ok()) {
                return Some($v(x));
            }
        };
    }
    n!("process:kill:", u32, SystemCommand::ProcessKill);
    n!("process:switch:", u32, SystemCommand::ProcessSwitch);
    n!("window:switch:", isize, SystemCommand::WindowSwitch);
    n!("window:close:", isize, SystemCommand::WindowClose);
    n!("brightness:set:", u32, SystemCommand::Brightness);
    n!("volume:set:", u32, SystemCommand::Volume);
    n!(
        "volume:pid_toggle_mute:",
        u32,
        SystemCommand::ProcessToggleMute
    );
    if let Some(rest) = s.strip_prefix("volume:pid:")
        && let Some((pid, level)) = rest.split_once(':')
        && let (Ok(pid), Ok(level)) = (pid.parse(), level.parse())
    {
        return Some(SystemCommand::ProcessVolume { pid, level });
    }
    if s == "volume:mute_active" {
        return Some(SystemCommand::MuteActive);
    }
    if s == "volume:toggle_mute" {
        return Some(SystemCommand::ToggleMute);
    }
    if let Some(v) = s.strip_prefix("power:plan:set:") {
        return Some(SystemCommand::PowerPlan(v.into()));
    }
    s.strip_prefix("keys:")
        .map(|v| SystemCommand::Keys(v.into()))
}

fn parse_tab(s: &str) -> Option<BrowserTabCommand> {
    if let Some(rest) = s.strip_prefix("tab:switch:") {
        let ids = rest
            .split('_')
            .filter_map(|v| v.parse().ok())
            .collect::<Vec<_>>();
        return Some(if ids.is_empty() {
            BrowserTabCommand::InvalidSwitch
        } else {
            BrowserTabCommand::Switch(ids)
        });
    }
    match s {
        "tab:cache" => Some(BrowserTabCommand::Cache),
        "tab:clear" => Some(BrowserTabCommand::Clear),
        _ => None,
    }
}
fn parse_media(s: &str) -> Option<MediaCommand> {
    match s {
        "media:play" => Some(MediaCommand::Play),
        "media:pause" => Some(MediaCommand::Pause),
        "media:next" => Some(MediaCommand::Next),
        "media:prev" => Some(MediaCommand::Previous),
        _ => None,
    }
}
fn parse_layout(s: &str) -> Option<LayoutCommand> {
    fn fields(rest: &str) -> (String, Option<String>) {
        let (n, f) = rest.split_once('|').unwrap_or((rest, ""));
        (n.into(), (!f.is_empty()).then(|| f.into()))
    }
    for (p, c) in [
        ("layout:save:", 0),
        ("layout:load:", 1),
        ("layout:show:", 2),
        ("layout:rm:", 3),
    ] {
        if let Some(r) = s.strip_prefix(p) {
            let (n, flags) = fields(r);
            return Some(match c {
                0 => LayoutCommand::Save { name: n, flags },
                1 => LayoutCommand::Load { name: n, flags },
                2 => LayoutCommand::Show { name: n, flags },
                _ => LayoutCommand::Remove { name: n, flags },
            });
        }
    }
    if let Some(rest) = s.strip_prefix("layout:list") {
        if rest.is_empty() {
            return Some(LayoutCommand::List { flags: None });
        }
        if let Some(f) = rest.strip_prefix('|') {
            return Some(LayoutCommand::List {
                flags: (!f.is_empty()).then(|| f.into()),
            });
        }
    }
    (s == "layout:edit").then_some(LayoutCommand::Edit)
}
fn parse_macro(s: &str) -> Result<Option<MacroCommand>, CommandError> {
    let v = match s {
        "mkmacro:pause" => Some(MacroCommand::MkPause),
        "mkmacro:resume" => Some(MacroCommand::MkResume),
        "mkmacro:stop" => Some(MacroCommand::MkStop),
        "mkmacro:record" => Some(MacroCommand::MkRecord),
        "mkmacro:record-stop" => Some(MacroCommand::MkRecordStop),
        _ => None,
    };
    if v.is_some() {
        return Ok(v);
    }
    if let Some(raw) = s.strip_prefix("mkmacro:run:") {
        return Ok(Some(match raw.parse::<u64>() {
            Ok(id) if id != 0 => MacroCommand::MkRun(id),
            _ => MacroCommand::Invalid { raw: s.into() },
        }));
    }
    if s.starts_with("mkmacro:") {
        return Ok(Some(MacroCommand::Invalid { raw: s.into() }));
    }
    Ok(s.strip_prefix("macro:")
        .map(|v| MacroCommand::RunLegacy(v.into())))
}

fn decode_json_args<T: serde::de::DeserializeOwned>(raw: Option<&str>) -> Option<T> {
    raw.and_then(|v| serde_json::from_str(v).ok())
}
fn json_string_field(raw: Option<&str>, field: &str) -> Option<String> {
    raw.and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok())
        .and_then(|v| v.get(field).and_then(|v| v.as_str()).map(str::to_string))
}
fn validate_note_new(p: &NoteNewPayload) -> Result<(), CommandError> {
    if p.slug.is_empty()
        || p.slug.chars().any(char::is_whitespace)
        || p.slug.contains(':')
        || p.template.as_deref().is_some_and(|v| v.trim().is_empty())
    {
        Err(CommandError::new("note", "malformed note action"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard_modify::actions::{
        encode_action_payload as encode_cm, execute_template_payload,
    };
    use crate::file_search::actions::{
        encode_action_payload as encode_fs, mode_action_payload, start_action_payload,
    };
    use crate::file_search::model::SearchKind;

    fn action(value: &str) -> Action {
        Action {
            label: "label".into(),
            desc: "desc".into(),
            action: value.into(),
            args: None,
        }
    }
    fn parse(value: &str) -> CommandInvocation {
        parse_command(action(value), None, ActivationSource::Enter).unwrap()
    }
    fn parse_with_args(value: &str, args: &str) -> CommandInvocation {
        let mut action = action(value);
        action.args = Some(args.into());
        parse_command(action, None, ActivationSource::Click).unwrap()
    }

    #[test]
    fn metadata_is_stable_across_every_command_domain() {
        let cases = [
            ("launcher:toggle", "launcher", "toggle"),
            ("hotfolder:open", "hotfolder", "open"),
            ("hotfolder:pause", "hotfolder", "pause"),
            ("hotfolder:resume", "hotfolder", "resume"),
            ("data:dialog", "data", "dialog"),
            ("query:abc", "query", "set"),
            ("help:show", "dialog", "help"),
            ("calendar:open", "calendar", "open"),
            ("note:open:a", "note", "open"),
            ("link:open:note:a", "link", "open"),
            ("todo:done:1", "todo", "done"),
            ("mg:dialog", "mouse_gesture", "dialog"),
            ("mm:open", "multi_manager", "open"),
            ("file_search:open", "file_search", "open"),
            ("clipboard_modify:open", "clipboard_modify", "open"),
            ("screenshot:window", "screenshot", "capture"),
            ("shell:dir", "shell", "run"),
            ("clipboard:text", "clipboard", "set_text"),
            ("calc:4", "calculator", "copy_result"),
            ("history:clear", "storage", "history_clear"),
            ("timer:cancel:1", "timer", "cancel"),
            ("system:shutdown", "system", "shutdown"),
            ("tab:cache", "browser_tab", "cache"),
            ("media:play", "media", "play"),
            ("layout:edit", "layout", "edit"),
            ("macro:name", "macro", "run_legacy"),
            ("crop:image", "crop", "image"),
            ("https://example.com", "external", "launch"),
        ];
        for (raw, domain, kind) in cases {
            let parsed = parse(raw);
            assert_eq!(
                (parsed.domain(), parsed.kind_name()),
                (domain, kind),
                "{raw}"
            );
        }
        let diff = crate::diff::query::encode_payload(&crate::diff::query::DiffOpenPayload {
            left: None,
            right: None,
        })
        .unwrap();
        let parsed = parse(&format!("diff:open:{diff}"));
        assert_eq!((parsed.domain(), parsed.kind_name()), ("diff", "open"));
    }

    #[test]
    fn hotfolder_commands_are_payload_free_and_closed_over_supported_controls() {
        for raw in ["hotfolder:open", "hotfolder:pause", "hotfolder:resume"] {
            assert!(matches!(parse(raw).command, Command::HotFolder(_)));
        }
        let mut payload = action("hotfolder:open");
        payload.args = Some("C:\\private\\file.txt".into());
        assert!(
            parse_action(&payload)
                .unwrap_err()
                .message
                .contains("do not accept a path or content payload")
        );
        assert!(
            parse_action(&action("hotfolder:enable"))
                .unwrap_err()
                .message
                .contains("unknown Hot Folder command")
        );
    }

    #[test]
    fn data_actions_parse_to_their_own_domain_and_preserve_invocation_metadata() {
        for (raw, expected) in [
            ("data:dialog", DataCommand::Dialog),
            ("data:health", DataCommand::Health),
            ("data:backup", DataCommand::Backup),
            ("data:folder", DataCommand::OpenFolder),
        ] {
            assert_eq!(parse(raw).command, Command::Data(expected));
        }

        let invocation = parse_command(
            action("data:health"),
            Some("dashboard override".into()),
            ActivationSource::Dashboard,
        )
        .unwrap();
        assert_eq!(
            invocation.query_override.as_deref(),
            Some("dashboard override")
        );
        assert_eq!(invocation.source, ActivationSource::Dashboard);
        assert_eq!(invocation.domain(), "data");
        assert_eq!(invocation.kind_name(), "health");
    }

    #[test]
    fn data_namespace_rejects_arguments_and_has_no_raw_recovery_protocol() {
        assert!(matches!(
            parse_with_args("data:backup", "unexpected").command,
            Command::Data(DataCommand::Invalid { raw, error })
                if raw == "data:backup" && error.contains("does not accept")
        ));
        for raw in [
            "data:restore:Settings:snapshot-1",
            "data:reset:Settings",
            "data:future",
        ] {
            assert!(matches!(
                parse(raw).command,
                Command::Data(DataCommand::Invalid { raw: parsed, .. }) if parsed == raw
            ));
        }
    }

    #[test]
    fn invocation_retains_original_action_override_and_source() {
        let original = Action {
            label: "L".into(),
            desc: "D".into(),
            action: "file_search:open".into(),
            args: Some("A".into()),
        };
        let got = parse_command(
            original.clone(),
            Some("override".into()),
            ActivationSource::Dashboard,
        )
        .unwrap();
        assert_eq!(got.original_action, original);
        assert_eq!(got.query_override.as_deref(), Some("override"));
        assert_eq!(got.source, ActivationSource::Dashboard);
        assert!(matches!(
            got.command,
            Command::FileSearch(FileSearchCommand::Open)
        ));
    }

    #[test]
    fn parse_action_is_a_direct_side_effect_free_boundary() {
        let original = action("launcher:hide");
        assert_eq!(
            parse_action(&original).unwrap(),
            Command::Launcher(LauncherCommand::Hide)
        );
        assert_eq!(original.action, "launcher:hide");
    }

    #[test]
    fn action_json_shape_and_round_trip_are_unchanged() {
        let original = Action {
            label: "L".into(),
            desc: "D".into(),
            action: "app.exe".into(),
            args: Some("--x".into()),
        };
        let json = serde_json::to_value(&original).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"label":"L","desc":"D","action":"app.exe","args":"--x"})
        );
        assert_eq!(serde_json::from_value::<Action>(json).unwrap(), original);
        let no_args = serde_json::to_value(action("noop")).unwrap();
        assert!(no_args.get("args").is_none());
    }

    #[test]
    fn preserves_delimiters_and_action_args() {
        assert!(
            matches!(parse("shell:add:name|a|b").command,Command::Shell(ShellCommand::Add{name,args}) if name=="name"&&args=="a|b")
        );
        assert!(
            matches!(parse("timer:start:5m|tea|later").command,Command::Timer(TimerCommand::Start{duration,name}) if duration=="5m"&&name=="tea|later")
        );
        assert!(
            matches!(parse("fav:add:L|cmd|--a|--b").command,Command::Storage(StorageCommand::FavoriteAdd{label,command,args}) if label=="L"&&command=="cmd"&&args.as_deref()==Some("--a|--b"))
        );
        assert!(
            matches!(parse_with_args("calc:42","1+41").command,Command::Calculator(CalculatorCommand::CopyResult{result,expression}) if result=="42"&&expression.as_deref()==Some("1+41"))
        );
        assert!(
            matches!(parse_with_args("C:\\app.exe","--flag").command,Command::External(ExternalCommand{target,args,namespace: None}) if target=="C:\\app.exe"&&args.as_deref()==Some("--flag"))
        );
    }

    #[test]
    fn external_fallback_retains_parser_classified_favorite_namespace() {
        assert!(matches!(
            parse("fav:future:payload").command,
            Command::External(ExternalCommand {
                namespace: Some(ExternalNamespace::Favorite),
                ..
            })
        ));
        assert!(matches!(
            parse("plain-tool").command,
            Command::External(ExternalCommand {
                namespace: None,
                ..
            })
        ));
        assert!(matches!(
            parse("fav:remove:7").command,
            Command::Storage(StorageCommand::FavoriteRemove(_))
        ));
    }

    #[test]
    fn query_args_are_typed_but_invalid_json_keeps_plain_query() {
        assert!(
            matches!(parse_with_args("query:note links",r#"{"query":"alpha"}"#).command,Command::Query(QueryCommand::Set{query,argument}) if query=="note links"&&argument.as_deref()==Some("alpha"))
        );
        assert!(matches!(
            parse_with_args("query:q", "bad").command,
            Command::Query(QueryCommand::Set { argument: None, .. })
        ));
        assert!(
            matches!(parse("queryexec:q").command,Command::Query(QueryCommand::ExecuteFirst{query}) if query=="q")
        );
    }

    #[test]
    fn todo_supports_encoded_legacy_and_typed_malformed_payloads() {
        let encoded = crate::plugins::todo::encode_todo_add_action_payload(
            &crate::plugins::todo::TodoAddActionPayload {
                text: "a|b".into(),
                priority: 2,
                tags: vec!["x,y".into()],
                refs: vec![],
            },
        )
        .unwrap();
        assert!(
            matches!(parse(&format!("todo:add:{encoded}")).command,Command::Todo(TodoCommand::Add{text,tags,toast_text,..}) if text=="a|b"&&tags==["x,y"]&&toast_text==encoded)
        );
        assert!(
            matches!(parse("todo:add:legacy|3| a, b ,, ").command,Command::Todo(TodoCommand::Add{text,priority,tags,toast_text,..}) if text=="legacy"&&priority==3&&tags==["a","b"]&&toast_text=="legacy")
        );
        assert_eq!(
            parse("todo:add:broken").command,
            Command::Todo(TodoCommand::Compatibility {
                kind: TodoCompatibilityKind::Add {
                    toast_text: "broken".into(),
                },
            })
        );
        let tag = crate::plugins::todo::encode_todo_tag_action_payload(
            &crate::plugins::todo::TodoTagActionPayload {
                idx: 7,
                tags: vec!["one,two".into()],
            },
        )
        .unwrap();
        assert!(
            matches!(parse(&format!("todo:tag:{tag}")).command,Command::Todo(TodoCommand::SetTags{index:7,tags}) if tags==["one,two"])
        );
    }

    #[test]
    fn note_supports_encoded_and_legacy_forms_and_rejects_malformed_claims() {
        let encoded = crate::plugins::note::encode_note_new_payload(&NoteNewPayload {
            slug: "alpha".into(),
            template: Some("daily".into()),
        })
        .unwrap();
        assert!(
            matches!(parse(&encoded).command,Command::Note(NoteCommand::New{slug,template}) if slug=="alpha"&&template.as_deref()==Some("daily"))
        );
        assert!(
            matches!(parse_with_args("note:new:hello%2Dworld",r#"{"template":"weekly"}"#).command,Command::Note(NoteCommand::New{slug,template}) if slug=="hello-world"&&template.as_deref()==Some("weekly"))
        );
        assert!(
            matches!(parse("note:new:bad slug").command, Command::Note(NoteCommand::MalformedNew { raw, .. }) if raw == "note:new:bad slug")
        );
        assert!(
            matches!(parse("note:new-json:not-base64").command, Command::Note(NoteCommand::MalformedNew { error, .. }) if error.contains("malformed new-note payload"))
        );
        assert!(matches!(
            parse("note:template:create").command,
            Command::External(_)
        ));
    }

    #[test]
    fn structured_file_search_and_diff_payloads_decode_or_error() {
        let mode = encode_fs(&mode_action_payload(SearchKind::Content)).unwrap();
        assert!(matches!(
            parse(&format!("file_search:mode:{mode}")).command,
            Command::FileSearch(FileSearchCommand::SetMode(_))
        ));
        let start = encode_fs(&start_action_payload(
            SearchKind::Filename,
            Some("C:/tmp".into()),
            "needle".into(),
        ))
        .unwrap();
        assert!(
            matches!(parse(&format!("file_search:start:{start}")).command,Command::FileSearch(FileSearchCommand::Start(FileSearchStartPayload{text,..})) if text=="needle")
        );
        let invalid = parse_command(
            action("file_search:start:bad"),
            Some("kept".into()),
            ActivationSource::Enter,
        )
        .unwrap();
        assert_eq!(invalid.query_override.as_deref(), Some("kept"));
        assert!(
            matches!(invalid.command, Command::FileSearch(FileSearchCommand::Invalid { raw, .. }) if raw == "file_search:start:bad")
        );
        assert!(
            matches!(parse("diff:open:bad").command, Command::Diff(DiffCommand::Invalid { raw, .. }) if raw == "diff:open:bad")
        );
    }

    #[test]
    fn clipboard_modify_preserves_gui_and_headless_compatibility_metadata() {
        let payload = execute_template_payload("email".into());
        let encoded = encode_cm(&payload).unwrap();
        assert!(
            matches!(parse_with_args("clipboard_modify:execute",&encoded).command,Command::ClipboardModify(ClipboardModifyCommand::Execute{payload:Some(ClipboardModifyActionPayload::ExecuteTemplate{name,..}),raw_argument:Some(raw),payload_error:None}) if name=="email"&&raw==encoded)
        );
        assert!(
            matches!(parse("clipboard_modify:execute:cm upper").command,Command::ClipboardModify(ClipboardModifyCommand::Execute{payload:None,raw_argument:Some(raw),payload_error:Some(_)}) if raw=="cm upper")
        );
        assert!(matches!(
            parse_with_args("clipboard_modify:execute", "bad").command,
            Command::ClipboardModify(ClipboardModifyCommand::Execute {
                payload: None,
                payload_error: Some(_),
                raw_argument: Some(_)
            })
        ));
        assert!(matches!(
            parse("clipboard_modify:open:templates").command,
            Command::ClipboardModify(ClipboardModifyCommand::Open {
                section: ClipboardModifySectionPayload::Templates
            })
        ));
    }

    #[test]
    fn mouse_gesture_malformed_args_preserve_historical_fallbacks() {
        assert!(matches!(
            parse_with_args("mg:dialog:focus", "bad").command,
            Command::MouseGesture(MouseGestureCommand::Focus { args: None })
        ));
        assert!(matches!(
            parse_with_args("mg:toggle", "bad").command,
            Command::MouseGesture(MouseGestureCommand::Toggle { args: None })
        ));
    }

    #[test]
    fn screenshot_represents_gui_headless_unknown_mode_difference() {
        assert!(matches!(
            parse("screenshot:region_markup").command,
            Command::Screenshot(ScreenshotCommand::Capture {
                mode: ScreenshotMode::Region,
                destination: ScreenshotDestination::Editor,
                markup: ScreenshotMarkup::Pen,
                compatibility: ScreenshotCompatibility::GuiOnly,
            })
        ));
        assert!(matches!(
            parse("screenshot:window").command,
            Command::Screenshot(ScreenshotCommand::Capture {
                compatibility: ScreenshotCompatibility::Shared,
                ..
            })
        ));
        assert!(
            matches!(parse("screenshot:future").command,Command::Screenshot(ScreenshotCommand::UnknownMode{raw}) if raw=="future")
        );
    }

    #[test]
    fn screenshot_delay_choices_are_typed_and_malformed_reserved_values_do_not_fallback() {
        for (raw, expected) in [
            ("screenshot:delay:3:window", ScreenshotDelay::ThreeSeconds),
            (
                "screenshot:delay:5:region_clip",
                ScreenshotDelay::FiveSeconds,
            ),
            ("screenshot:delay:10:desktop", ScreenshotDelay::TenSeconds),
        ] {
            assert!(
                matches!(
                    parse(raw).command,
                    Command::Screenshot(ScreenshotCommand::Schedule { delay, .. }) if delay == expected
                ),
                "{raw}"
            );
        }
        for raw in [
            "screenshot:delay",
            "screenshot:delay:0:window",
            "screenshot:delay:4:window",
            "screenshot:delay:3:future",
            "screenshot:delay:3:window:extra",
            "screenshot:cancel:extra",
        ] {
            assert!(
                matches!(
                    parse(raw).command,
                    Command::Screenshot(ScreenshotCommand::InvalidDelayed { .. })
                ),
                "{raw}"
            );
        }
        assert!(matches!(
            parse("screenshot:cancel").command,
            Command::Screenshot(ScreenshotCommand::CancelDelayed)
        ));
        assert!(matches!(
            parse("screenshot:window").command,
            Command::Screenshot(ScreenshotCommand::Capture { .. })
        ));
        assert!(matches!(
            parse("screenshot:future").command,
            Command::Screenshot(ScreenshotCommand::UnknownMode { .. })
        ));
    }

    #[test]
    fn malformed_legacy_protocols_keep_typed_compatibility_provenance() {
        assert!(matches!(
            parse("mkmacro:run:9").command,
            Command::Macro(MacroCommand::MkRun(9))
        ));
        for raw in ["mkmacro:run:0", "mkmacro:run:nope", "mkmacro:future"] {
            assert_eq!(
                parse(raw).command,
                Command::Macro(MacroCommand::Invalid { raw: raw.into() })
            );
        }
        for (raw, kind) in [
            (
                "todo:add:bad",
                TodoCompatibilityKind::Add {
                    toast_text: "bad".into(),
                },
            ),
            ("todo:pset:bad", TodoCompatibilityKind::SetPriority),
            ("todo:tag:bad", TodoCompatibilityKind::SetTags),
            ("todo:remove:bad", TodoCompatibilityKind::Remove),
            ("todo:done:bad", TodoCompatibilityKind::Done),
            ("todo:edit:bad", TodoCompatibilityKind::Edit),
        ] {
            assert_eq!(
                parse(raw).command,
                Command::Todo(TodoCommand::Compatibility { kind }),
                "{raw}"
            );
        }
        assert_eq!(
            parse("timer:cancel:nope").command,
            Command::Timer(TimerCommand::InvalidCancel)
        );
        assert_eq!(
            parse("timer:pause:nope").command,
            Command::Timer(TimerCommand::InvalidPause)
        );
        assert_eq!(
            parse("timer:resume:nope").command,
            Command::Timer(TimerCommand::InvalidResume)
        );
        assert_eq!(
            parse("tab:switch:nope").command,
            Command::BrowserTab(BrowserTabCommand::InvalidSwitch)
        );
        assert_eq!(
            parse("sysinfo:cpu_list:nope").command,
            Command::System(SystemCommand::InvalidCpuList)
        );
        assert_eq!(
            parse("tempfile:alias:missing-delimiter").command,
            Command::Storage(StorageCommand::InvalidTempfileAlias)
        );
    }

    #[test]
    fn numeric_and_delimited_protocols_match_legacy_partial_parse_rules() {
        assert!(
            matches!(parse("tab:switch:1_bad_3").command,Command::BrowserTab(BrowserTabCommand::Switch(ids)) if ids==[1,3])
        );
        assert!(
            matches!(parse("clipboard:copy:nope").command,Command::Clipboard(ClipboardCommand::SetText{text}) if text=="copy:nope")
        );
        assert!(
            matches!(parse("layout:list|one,two").command,Command::Layout(LayoutCommand::List{flags:Some(v)}) if v=="one,two")
        );
        assert!(
            matches!(parse("shell:add:missing-delimiter").command,Command::Shell(ShellCommand::Run{command,..}) if command=="add:missing-delimiter")
        );
    }

    #[test]
    fn exact_launcher_calendar_note_and_todo_variants_are_owned() {
        for (raw, expected) in [
            ("launcher:toggle", LauncherCommand::Toggle),
            ("launcher:hide", LauncherCommand::Hide),
            ("launcher:focus", LauncherCommand::Focus),
            ("launcher:restore", LauncherCommand::Restore),
        ] {
            assert_eq!(parse(raw).command, Command::Launcher(expected));
        }
        assert_eq!(
            parse_with_args("launcher:show", "todo list").command,
            Command::Launcher(LauncherCommand::Show {
                query: Some("todo list".into())
            })
        );
        for (raw, expected) in [
            (
                "calendar:open:week",
                CalendarCommand::Open {
                    view: "week".into(),
                },
            ),
            (
                "calendar:jump:tomorrow",
                CalendarCommand::Jump {
                    reference: "tomorrow".into(),
                },
            ),
            (
                "calendar:add:tea tomorrow",
                CalendarCommand::Add {
                    input: "tea tomorrow".into(),
                },
            ),
            (
                "calendar:search:project x",
                CalendarCommand::Search {
                    input: "project x".into(),
                },
            ),
            (
                "calendar:snooze:10m event-1",
                CalendarCommand::Snooze {
                    input: "10m event-1".into(),
                },
            ),
        ] {
            assert_eq!(parse(raw).command, Command::Calendar(expected));
        }
        assert_eq!(
            parse("note:dialog").command,
            Command::Note(NoteCommand::Dialog)
        );
        assert_eq!(
            parse("note:unused_assets").command,
            Command::Note(NoteCommand::UnusedAssets)
        );
        assert_eq!(parse("note:tags").command, Command::Note(NoteCommand::Tags));
        assert_eq!(
            parse("note:link:https://x").command,
            Command::Note(NoteCommand::OpenLink {
                link: "https://x".into()
            })
        );
        assert_eq!(
            parse("note:meta:wrap-links:a").command,
            Command::Note(NoteCommand::WrapLinks { slug: "a".into() })
        );
        assert_eq!(
            parse("note:remove:a").command,
            Command::Note(NoteCommand::Remove { slug: "a".into() })
        );
        assert_eq!(
            parse("todo:dialog").command,
            Command::Todo(TodoCommand::Dialog)
        );
        assert_eq!(parse("todo:view").command, Command::Todo(TodoCommand::View));
        assert_eq!(
            parse("todo:edit:8").command,
            Command::Todo(TodoCommand::Edit { index: 8 })
        );
        assert_eq!(
            parse("todo:pset:8|2").command,
            Command::Todo(TodoCommand::SetPriority {
                index: 8,
                priority: 2
            })
        );
        assert_eq!(
            parse("todo:remove:8").command,
            Command::Todo(TodoCommand::Remove { index: 8 })
        );
        assert_eq!(
            parse("todo:clear").command,
            Command::Todo(TodoCommand::Clear)
        );
        assert_eq!(
            parse("todo:export").command,
            Command::Todo(TodoCommand::Export)
        );
    }

    #[test]
    fn exact_manager_storage_timer_system_and_layout_variants_are_owned() {
        for (raw, expected) in [
            ("mm:toggle:a", MultiManagerCommand::Toggle("a".into())),
            ("mm:home:a", MultiManagerCommand::Home("a".into())),
            ("mm:target:a", MultiManagerCommand::Target("a".into())),
            ("mm:capture:a", MultiManagerCommand::Capture("a".into())),
            ("mm:disable:a", MultiManagerCommand::Disable("a".into())),
            ("mm:enable:a", MultiManagerCommand::Enable("a".into())),
        ] {
            assert_eq!(parse(raw).command, Command::MultiManager(expected));
        }
        assert_eq!(
            parse("bookmark:add:https://x").command,
            Command::Storage(StorageCommand::BookmarkAdd("https://x".into()))
        );
        assert_eq!(
            parse("history:4").command,
            Command::Storage(StorageCommand::HistoryLaunch(4))
        );
        assert_eq!(
            parse("snippet:add:a|b|c").command,
            Command::Storage(StorageCommand::SnippetAdd {
                alias: "a".into(),
                text: "b|c".into()
            })
        );
        let alias = " edge : a|b%\n秘密";
        let action = crate::plugins::snippets::snippet_run_action(alias);
        assert_eq!(
            parse(&action).command,
            Command::Storage(StorageCommand::SnippetRun(alias.into()))
        );
        for malformed in [
            "snippet:run:",
            "snippet:run:%",
            "snippet:run:%GG",
            "snippet:run:%C3%28",
        ] {
            assert_eq!(
                parse(malformed).command,
                Command::Storage(StorageCommand::InvalidSnippetRun)
            );
        }
        assert_eq!(
            parse("tempfile:alias:C:/x|alias").command,
            Command::Storage(StorageCommand::TempfileAlias {
                path: "C:/x".into(),
                alias: "alias".into()
            })
        );
        assert_eq!(
            parse("timer:pause:7").command,
            Command::Timer(TimerCommand::Pause(7))
        );
        assert_eq!(
            parse("timer:resume:7").command,
            Command::Timer(TimerCommand::Resume(7))
        );
        assert_eq!(
            parse("alarm:set:08:00|work").command,
            Command::Timer(TimerCommand::AlarmSet {
                time: "08:00".into(),
                name: "work".into()
            })
        );
        assert_eq!(
            parse("alarm:set:2d 07:30|morning meeting").command,
            Command::Timer(TimerCommand::AlarmSet {
                time: "2d 07:30".into(),
                name: "morning meeting".into()
            })
        );
        assert_eq!(
            parse("alarm:set:2024-01-31 05:15|early shift").command,
            Command::Timer(TimerCommand::AlarmSet {
                time: "2024-01-31 05:15".into(),
                name: "early shift".into()
            })
        );
        assert_eq!(
            parse("stopwatch:show:7").command,
            Command::Timer(TimerCommand::StopwatchShow(7))
        );
        assert!(
            matches!(parse("timer:show:7").command, Command::External(ExternalCommand { target, .. }) if target == "timer:show:7")
        );
        for (raw, expected) in [
            ("system:shutdown", SystemCommand::Shutdown),
            ("system:reboot", SystemCommand::Reboot),
            ("system:lock", SystemCommand::Lock),
            ("system:logoff", SystemCommand::Logoff),
            ("system:future", SystemCommand::Unknown("future".into())),
        ] {
            assert_eq!(parse(raw).command, Command::System(expected));
        }
        assert_eq!(
            parse("volume:pid:42:75").command,
            Command::System(SystemCommand::ProcessVolume { pid: 42, level: 75 })
        );
        assert_eq!(
            parse("layout:save:name|x").command,
            Command::Layout(LayoutCommand::Save {
                name: "name".into(),
                flags: Some("x".into())
            })
        );
        assert_eq!(
            parse("layout:load:name").command,
            Command::Layout(LayoutCommand::Load {
                name: "name".into(),
                flags: None
            })
        );
        assert_eq!(
            parse("layout:rm:name|x").command,
            Command::Layout(LayoutCommand::Remove {
                name: "name".into(),
                flags: Some("x".into())
            })
        );
    }

    #[test]
    fn special_families_win_before_query_override_without_consuming_it() {
        let payload = crate::diff::query::encode_payload(&crate::diff::query::DiffOpenPayload {
            left: Some("a".into()),
            right: None,
        })
        .unwrap();
        for raw in [
            "file_search:open".to_string(),
            format!("diff:open:{payload}"),
            "clipboard_modify:undo".to_string(),
        ] {
            let invocation = parse_command(
                action(&raw),
                Some("preserve me".into()),
                ActivationSource::Gesture,
            )
            .unwrap();
            assert_eq!(invocation.query_override.as_deref(), Some("preserve me"));
            assert!(matches!(
                invocation.command,
                Command::FileSearch(_) | Command::Diff(_) | Command::ClipboardModify(_)
            ));
        }
    }

    #[test]
    fn every_virtual_desktop_protocol_is_typed_and_malformed_payloads_stay_internal() {
        let payloads = [
            ("vd:list", None),
            ("vd:current", None),
            ("vd:next", None),
            ("vd:previous", None),
            ("vd:create", None),
            ("vd:close-current", None),
            ("vd:settings", None),
            ("vd:switch", Some(r#"{"target":"Work | Focus"}"#)),
            ("vd:rename", Some(r#"{"target":"2","name":"Code: A | B"}"#)),
            ("vd:activate-window", Some(r#"{"hwnd":42}"#)),
            (
                "vd:move-window",
                Some(r#"{"hwnd":42,"target":"3","follow":true}"#),
            ),
            (
                "vd:move-active",
                Some(r#"{"target":"Gaming","follow":false}"#),
            ),
            (
                "vd:launch",
                Some(
                    r#"{"target":"3","application":"C:\\Program Files\\App.exe","args":"--name a | b","follow":true,"timeout_ms":10000}"#,
                ),
            ),
            (
                "vd:bind-workspace",
                Some(
                    r#"{"workspace_id":"stable-id","target":"550e8400-e29b-41d4-a716-446655440000","cached_name":"Work"}"#,
                ),
            ),
            (
                "vd:unbind-workspace",
                Some(r#"{"workspace_id":"stable-id"}"#),
            ),
        ];
        for (raw, args) in payloads {
            let mut action = action(raw);
            action.args = args.map(str::to_owned);
            assert!(
                matches!(parse_action(&action).unwrap(), Command::VirtualDesktop(command) if !matches!(command, VirtualDesktopCommand::Invalid { .. })),
                "{raw}"
            );
        }

        for (raw, args) in [
            ("vd:switch", None),
            ("vd:launch", Some("not json")),
            ("vd:unknown", None),
            ("vd:list", Some("{}")),
            ("vd:bind-workspace", Some(r#"{"workspace_id":"stable-id"}"#)),
            (
                "vd:move-window",
                Some(r#"{"hwnd":42,"target":"","follow":false}"#),
            ),
        ] {
            let mut action = action(raw);
            action.args = args.map(str::to_owned);
            assert!(
                matches!(
                    parse_action(&action).unwrap(),
                    Command::VirtualDesktop(VirtualDesktopCommand::Invalid { .. })
                ),
                "{raw}"
            );
        }
    }
}

#[cfg(test)]
mod regex_tester_parser_tests {
    use super::*;
    #[test]
    fn regex_tester_open_is_exact_and_arguments_remain_metadata() {
        let action = Action {
            label: "Regex".into(),
            desc: String::new(),
            action: "regex:open".into(),
            args: Some("not an inline pattern".into()),
        };
        let invocation = parse_command(
            action.clone(),
            Some("saved query".into()),
            ActivationSource::Enter,
        )
        .unwrap();
        assert_eq!(
            invocation.command,
            Command::Dialog(DialogCommand::RegexTester)
        );
        assert_eq!(invocation.original_action, action);
        assert_eq!(invocation.query_override.as_deref(), Some("saved query"));
        for raw in ["regex:open:extra", "regex:open extra", "regex:unknown"] {
            let mut malformed = action.clone();
            malformed.action = raw.into();
            assert!(!matches!(
                parse_action(&malformed),
                Ok(Command::Dialog(DialogCommand::RegexTester))
            ));
        }
    }
}

#[cfg(test)]
mod calculation_pad_parser_tests {
    use super::*;

    fn action(raw: &str) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: None,
        }
    }

    #[test]
    fn calculation_pad_opener_has_one_exact_typed_route() {
        let parsed = parse_action(&action("calc:pad")).unwrap();
        assert_eq!(parsed, Command::Dialog(DialogCommand::CalculationPad));
        assert_eq!(parsed.domain(), "dialog");
        assert_eq!(parsed.kind_name(), "calculation_pad");

        // Non-opener calc payloads retain the existing result-copy protocol.
        assert_eq!(
            parse_action(&action("calc:pad:extra")).unwrap(),
            Command::Calculator(CalculatorCommand::CopyResult {
                result: "pad:extra".into(),
                expression: None,
            })
        );
    }
}

#[cfg(test)]
mod date_time_studio_parser_tests {
    use super::*;

    #[test]
    fn date_time_studio_has_one_exact_typed_route() {
        let action = Action {
            label: "Date & Time Studio".into(),
            desc: String::new(),
            action: "date:studio".into(),
            args: None,
        };
        let parsed = parse_action(&action).unwrap();
        assert_eq!(parsed, Command::Dialog(DialogCommand::DateTimeStudio));
        assert_eq!(parsed.kind_name(), "date_time_studio");
    }
}

#[cfg(test)]
mod diagram_studio_parser_tests {
    use super::*;

    #[test]
    fn diagram_studio_has_one_exact_typed_route() {
        let action = Action {
            label: "Diagram Studio".into(),
            desc: String::new(),
            action: "diagram:studio".into(),
            args: None,
        };
        let parsed = parse_action(&action).unwrap();
        assert_eq!(parsed, Command::Dialog(DialogCommand::DiagramStudio));
        assert_eq!(parsed.kind_name(), "diagram_studio");
    }
}

#[cfg(test)]
mod qr_parser_tests {
    use super::*;
    #[test]
    fn qr_parser_transports_optional_plain_text_exactly() {
        for args in [
            None,
            Some(""),
            Some("  caf\u{e9}\n\u{1f512} "),
            Some("{broken JSON"),
            Some("42"),
        ] {
            let action = Action {
                label: String::new(),
                desc: String::new(),
                action: "qr:open".into(),
                args: args.map(str::to_owned),
            };
            assert_eq!(
                parse_action(&action).unwrap(),
                Command::Dialog(DialogCommand::Qr {
                    initial_text: args.map(str::to_owned)
                })
            );
        }
    }
    #[test]
    fn qr_unknown_protocol_errors_never_echo_payloads() {
        let action = Action {
            label: "secret".into(),
            desc: String::new(),
            action: "qr:future:secret".into(),
            args: Some("secret".into()),
        };
        let error = parse_action(&action).unwrap_err();
        assert_eq!(error.domain, "qr");
        assert_eq!(error.message, "Unknown QR command");
        assert!(!format!("{error:?}").contains("secret"));
    }
}

#[cfg(test)]
mod mouse_command_parser_tests {
    use super::*;

    fn parse(action: &str) -> CoordinateToolCommand {
        let action = Action {
            label: String::new(),
            desc: String::new(),
            action: action.into(),
            args: None,
        };
        match parse_action(&action).unwrap() {
            Command::CoordinateTool(command) => command,
            other => panic!("expected coordinate command, got {other:?}"),
        }
    }

    #[test]
    fn control_tokens_are_case_insensitive_and_typed() {
        assert_eq!(parse("MoUsE:SeTtInGs"), CoordinateToolCommand::Settings);
        assert_eq!(parse("MOUSE:HELP"), CoordinateToolCommand::Help);
        assert_eq!(parse("mouse:coords:help"), CoordinateToolCommand::HudHelp);
        assert_eq!(
            parse("mouse:crosshair:help"),
            CoordinateToolCommand::CrosshairHelp
        );
        assert_eq!(
            parse("MoUsE:CoOrDs:ToGgLe"),
            CoordinateToolCommand::ToggleHud
        );
        assert_eq!(parse("MoUsE:CoOrDs:PiCk"), CoordinateToolCommand::Pick);
        assert_eq!(parse("mouse:coords:CANCEL"), CoordinateToolCommand::Cancel);
        assert_eq!(
            parse("mouse:coords:space:CLIENT"),
            CoordinateToolCommand::SetSpace(
                crate::coordinate_tool::CoordinateSpace::ForegroundClient,
            )
        );
        assert_eq!(
            parse("mouse:coords:offset:-512:+512"),
            CoordinateToolCommand::SetOffset(crate::coordinate_tool::CoordinateOffset::new(
                -512, 512
            ),)
        );
        assert_eq!(
            parse("mouse:crosshair:color:#Aa00fF"),
            CoordinateToolCommand::SetCrosshairColor(crate::coordinate_tool::CrosshairColor::new(
                0xaa, 0x00, 0xff
            ),)
        );
        assert_eq!(
            parse("MOUSE:CROSSHAIR:opacity:0.5"),
            CoordinateToolCommand::SetCrosshairOpacity(0.5)
        );
        assert_eq!(
            parse("MOUSE:CROSSHAIR:GAP:0"),
            CoordinateToolCommand::SetCrosshairGap(0)
        );
        assert_eq!(
            parse("mouse:crosshair:gap:16"),
            CoordinateToolCommand::SetCrosshairGap(16)
        );
        assert_eq!(
            parse("mouse:crosshair:gap:128"),
            CoordinateToolCommand::SetCrosshairGap(128)
        );
        assert_eq!(
            parse("MOUSE:HALO:TOGGLE"),
            CoordinateToolCommand::ToggleHalo
        );
        assert_eq!(
            parse("mouse:halo:on"),
            CoordinateToolCommand::SetHaloEnabled(true)
        );
        assert_eq!(
            parse("MoUsE:HaLo:OfF"),
            CoordinateToolCommand::SetHaloEnabled(false)
        );
        assert_eq!(parse("mouse:halo:help"), CoordinateToolCommand::HaloHelp);
        assert_eq!(
            parse("mouse:zoom:toggle"),
            CoordinateToolCommand::ToggleZoom
        );
        assert_eq!(
            parse("MOUSE:ZOOM:ON"),
            CoordinateToolCommand::SetZoomEnabled(true)
        );
        assert_eq!(
            parse("mouse:zoom:off"),
            CoordinateToolCommand::SetZoomEnabled(false)
        );
        assert_eq!(parse("mouse:zoom:help"), CoordinateToolCommand::ZoomHelp);
        assert_eq!(
            parse("MOUSE:CLICK:TOGGLE"),
            CoordinateToolCommand::ToggleClick
        );
        assert_eq!(
            parse("mouse:click:on"),
            CoordinateToolCommand::SetClickEnabled(true)
        );
        assert_eq!(
            parse("mouse:click:off"),
            CoordinateToolCommand::SetClickEnabled(false)
        );
        assert_eq!(
            parse("mouse:click:settings"),
            CoordinateToolCommand::Settings
        );
        assert_eq!(parse("mouse:click:help"), CoordinateToolCommand::ClickHelp);
        assert_eq!(
            parse("MoUsE:EfFeCtS:OfF"),
            CoordinateToolCommand::EffectsOff
        );
        assert_eq!(
            CoordinateToolCommand::SetCrosshairGap(16).kind_name(),
            "set_crosshair_gap"
        );
        assert_eq!(CoordinateToolCommand::ToggleHalo.kind_name(), "toggle_halo");
        assert_eq!(
            CoordinateToolCommand::SetHaloEnabled(true).kind_name(),
            "set_halo_enabled"
        );
        assert_eq!(CoordinateToolCommand::ToggleZoom.kind_name(), "toggle_zoom");
        assert_eq!(
            CoordinateToolCommand::SetZoomEnabled(true).kind_name(),
            "set_zoom_enabled"
        );
        assert_eq!(
            CoordinateToolCommand::ToggleClick.kind_name(),
            "toggle_click"
        );
        assert_eq!(
            CoordinateToolCommand::SetClickEnabled(true).kind_name(),
            "set_click_enabled"
        );
        assert_eq!(CoordinateToolCommand::EffectsOff.kind_name(), "effects_off");
        assert_eq!(
            parse("mouse:crosshair:guides:OFF"),
            CoordinateToolCommand::SetGuides(false)
        );
        assert_eq!(
            Command::CoordinateTool(parse("mouse:settings")).domain(),
            "mouse"
        );
    }

    #[test]
    fn malformed_coordinate_controls_remain_typed_and_never_external() {
        for raw in [
            "mouse:coords:offset:513:0",
            "mouse:coords:offset:1",
            "mouse:coords:space:virtual",
            "mouse:crosshair:thickness:0",
            "mouse:crosshair:length:257",
            "mouse:crosshair:gap",
            "mouse:crosshair:gap:1:2",
            "mouse:crosshair:gap:-1",
            "mouse:crosshair:gap:129",
            "mouse:crosshair:gap:1.5",
            "mouse:crosshair:gap:NaN",
            "mouse:crosshair:gap:Infinity",
            "mouse:crosshair:gap:2147483648",
            "mouse:crosshair:opacity:NaN",
            "mouse:crosshair:color:red",
            "mouse:crosshair:guides:maybe",
            "mouse:coords:pick:extra",
            "mouse:coords:cancel:extra",
            "mouse:settings:extra",
            "mouse:unknown",
            "mouse:halo",
            "mouse:halo:toggle:extra",
            "mouse:halo:on:extra",
            "mouse:halo:radius:60",
            "mouse:halo:strength:0.4",
            "mouse:halo:help:extra",
            "mouse:zoom",
            "mouse:zoom:off:extra",
            "mouse:zoom:factor:2",
            "mouse:zoom:diameter:160",
            "mouse:zoom:help:extra",
            "mouse:click",
            "mouse:click:toggle:extra",
            "mouse:click:on:extra",
            "mouse:click:off:extra",
            "mouse:click:settings:extra",
            "mouse:click:help:extra",
            "mouse:click:unknown",
            "mouse:effects",
            "mouse:effects:on",
            "mouse:effects:off:extra",
        ] {
            assert!(
                matches!(parse(raw), CoordinateToolCommand::Invalid { .. }),
                "{raw}"
            );
        }
        for raw in ["coord:copy", "crosshair:on", "mousex:coords:copy"] {
            let lookalike = Action {
                label: String::new(),
                desc: String::new(),
                action: raw.into(),
                args: None,
            };
            assert!(
                matches!(parse_action(&lookalike).unwrap(), Command::External(_)),
                "{raw}"
            );
        }

        let action_with_args = Action {
            label: String::new(),
            desc: String::new(),
            action: "mouse:halo:on".into(),
            args: Some("unexpected".into()),
        };
        assert!(matches!(
            parse_action(&action_with_args).unwrap(),
            Command::CoordinateTool(CoordinateToolCommand::Invalid { .. })
        ));
    }

    #[test]
    fn malformed_crosshair_gaps_explain_the_required_value_and_range() {
        for raw in [
            "mouse:crosshair:gap",
            "mouse:crosshair:gap:1:2",
            "mouse:crosshair:gap:-1",
            "mouse:crosshair:gap:129",
            "mouse:crosshair:gap:1.5",
            "mouse:crosshair:gap:NaN",
            "mouse:crosshair:gap:Infinity",
            "mouse:crosshair:gap:2147483648",
        ] {
            let CoordinateToolCommand::Invalid { error, .. } = parse(raw) else {
                panic!("{raw} should be rejected");
            };
            assert!(error.contains("mouse crosshair gap"), "{error}");
            assert!(error.contains("0..128"), "{error}");
        }
    }
}

#[cfg(test)]
mod paste_sequence_parser_tests {
    use super::*;

    fn action(raw: &str) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: None,
        }
    }

    #[test]
    fn paste_sequence_commands_are_typed_and_run_actions_carry_only_ids() {
        assert_eq!(
            parse_action(&action("paste")).unwrap(),
            Command::PasteSequence(PasteSequenceCommand::Open)
        );
        assert_eq!(
            parse_action(&action("paste:next")).unwrap(),
            Command::PasteSequence(PasteSequenceCommand::Next)
        );
        assert_eq!(
            parse_action(&action("paste:cancel")).unwrap(),
            Command::PasteSequence(PasteSequenceCommand::Cancel)
        );
        assert_eq!(
            parse_action(&action("paste:run:42")).unwrap(),
            Command::PasteSequence(PasteSequenceCommand::Run(
                crate::paste_sequence::SequenceId::from_raw(42).unwrap()
            ))
        );
        assert_eq!(
            parse_action(&action("paste:run:0")).unwrap(),
            Command::PasteSequence(PasteSequenceCommand::InvalidRun)
        );
        assert_eq!(
            parse_action(&action("paste:run:not-an-id")).unwrap(),
            Command::PasteSequence(PasteSequenceCommand::InvalidRun)
        );
    }

    #[test]
    fn imgdiff_open_is_typed_and_its_reserved_namespace_fails_closed() {
        assert_eq!(
            parse_action(&action("imgdiff:open")).unwrap(),
            Command::Dialog(DialogCommand::ImageCompare)
        );
        for (raw, args) in [
            ("imgdiff:open", Some("C:\\private\\image.png")),
            ("imgdiff:future", None),
        ] {
            let error = parse_action(&Action {
                label: "image comparison".into(),
                desc: String::new(),
                action: raw.into(),
                args: args.map(str::to_owned),
            })
            .unwrap_err();
            assert_eq!(error.domain, "image_compare");
            assert!(error.toast && error.refocus);
        }
        assert!(matches!(
            parse_action(&action("imgdiffusion:open")).unwrap(),
            Command::External(_)
        ));
    }
}

#[cfg(test)]
mod csv_route_parser_tests {
    use super::*;

    fn action(raw: &str, args: Option<&str>) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: args.map(str::to_owned),
        }
    }

    #[test]
    fn csv_command_is_typed_and_reserved_routes_fail_closed() {
        assert_eq!(
            parse_action(&action("csv:open", None)).unwrap(),
            Command::TableUtility(TableUtilityCommand::Open {
                profile: crate::table_utility::TableUtilityProfile::Csv,
            })
        );
        assert_eq!(
            parse_action(&action("table:open", None)).unwrap(),
            Command::TableUtility(TableUtilityCommand::Open {
                profile: crate::table_utility::TableUtilityProfile::Table,
            })
        );

        for (raw, args) in [
            ("csv:open", Some("C:\\private\\table.csv")),
            ("csv:export", None),
            ("csv:open:again", None),
        ] {
            let error = parse_action(&action(raw, args)).unwrap_err();
            assert_eq!(error.domain, "table_utility");
            assert!(error.toast && error.refocus);
        }
        assert!(matches!(
            parse_action(&action("csvwhatever:open", None)).unwrap(),
            Command::External(_)
        ));
    }
}

#[cfg(test)]
mod duplicate_finder_route_parser_tests {
    use super::*;

    fn action(raw: &str, args: Option<&str>) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: args.map(str::to_owned),
        }
    }

    #[test]
    fn dff_command_is_typed_and_its_reserved_namespace_fails_closed() {
        assert_eq!(
            parse_action(&action("dff:open", None)).unwrap(),
            Command::Dialog(DialogCommand::DuplicateFinder)
        );

        for (raw, args) in [
            ("dff:open", Some("C:\\private\\folder")),
            ("dff:scan", None),
            ("dff:open:again", None),
        ] {
            let error = parse_action(&action(raw, args)).unwrap_err();
            assert_eq!(error.domain, "duplicate_finder");
            assert!(error.toast && error.refocus);
        }
        assert!(matches!(
            parse_action(&action("dffusion:open", None)).unwrap(),
            Command::External(_)
        ));
    }
}

#[cfg(test)]
mod zip_extractor_route_tests {
    use super::*;

    fn action(raw: &str, args: Option<&str>) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: args.map(str::to_owned),
        }
    }

    #[test]
    fn zip_namespace_is_exact_and_rejects_payloads_without_external_fallback() {
        assert_eq!(
            parse_action(&action("zip:open", None)).unwrap(),
            Command::ZipExtractor(ZipExtractorCommand::Open)
        );
        assert_eq!(
            parse_action(&action("ZIP:OPEN", None)).unwrap(),
            Command::ZipExtractor(ZipExtractorCommand::Open)
        );

        for (raw, args) in [
            ("zip:open", Some("C:\\private\\archive.zip")),
            ("zip:extract", None),
            ("zip:open:again", None),
            ("ZIP:OPEN", Some("private archive text")),
        ] {
            let error = parse_action(&action(raw, args)).unwrap_err();
            assert_eq!(error.domain, "zip_extractor");
            assert!(error.toast && error.refocus);
            assert!(!error.message.contains("private"));
        }
        assert!(matches!(
            parse_action(&action("zipper:open", None)).unwrap(),
            Command::External(_)
        ));
    }
}

#[cfg(test)]
mod markdown_studio_parser_tests {
    use super::*;

    #[test]
    fn markdown_studio_has_one_exact_typed_route() {
        let action = Action {
            label: "Markdown Studio".into(),
            desc: String::new(),
            action: "markdown:studio".into(),
            args: None,
        };
        let parsed = parse_action(&action).unwrap();
        assert_eq!(parsed, Command::Dialog(DialogCommand::MarkdownStudio));
        assert_eq!(parsed.domain(), "dialog");
        assert_eq!(parsed.kind_name(), "markdown_studio");
    }
}

#[cfg(test)]
mod file_lock_ui_command_tests {
    use super::*;
    use crate::actions::Action;

    fn action(args: Option<String>) -> Action {
        Action {
            label: "File Lock Inspector".into(),
            desc: String::new(),
            action: "filelock:open".into(),
            args,
        }
    }

    #[test]
    fn file_lock_ui_open_route_preserves_the_literal_path_without_touching_disk() {
        let path = r"C:\Users\Jay\One Drive\資料 雪.txt";
        assert_eq!(
            parse_action(&action(Some(path.to_owned()))).unwrap(),
            Command::Dialog(DialogCommand::FileLock {
                path: Some(std::path::PathBuf::from(path)),
            })
        );
        assert_eq!(
            parse_action(&action(None)).unwrap(),
            Command::Dialog(DialogCommand::FileLock { path: None })
        );
    }

    #[test]
    fn file_lock_ui_open_rejects_malformed_literal_path_payloads() {
        let too_long = "x".repeat(crate::file_lock::MAX_FILE_LOCK_PATH_UTF16_UNITS);
        for value in [String::new(), "bad\0path".to_owned(), too_long] {
            let error = parse_action(&action(Some(value))).unwrap_err();
            assert_eq!(error.domain, "file_lock");
            assert!(error.to_string().contains("path"));
        }

        let unknown = Action {
            label: "unknown".into(),
            desc: String::new(),
            action: "filelock:future".into(),
            args: None,
        };
        assert_eq!(parse_action(&unknown).unwrap_err().domain, "file_lock");
    }
}

#[cfg(test)]
mod explorer_tabs_parser_tests {
    use super::*;
    fn action(raw: &str, args: Option<&str>) -> Action {
        Action {
            label: raw.into(),
            desc: String::new(),
            action: raw.into(),
            args: args.map(str::to_owned)
        }
    }
    #[test]
    fn explorer_tabs_commands_are_typed_and_malformed_reserved_routes_fail_closed() {
        assert_eq!(
            parse_action(&action("explorertabs:open", None)).unwrap(),
            Command::ExplorerTabs(ExplorerTabsCommand::Open)
        );
        assert_eq!(
            parse_action(&action("explorertabs:cancel", None)).unwrap(),
            Command::ExplorerTabs(ExplorerTabsCommand::Cancel)
        );
        assert_eq!(
            parse_action(&action("explorertabs:run:42", None)).unwrap(),
            Command::ExplorerTabs(ExplorerTabsCommand::Run(
                crate::explorer_tabs::FolderListId::from_raw(42).unwrap()
            ))
        );
        for invalid in [
            "explorertabs:run:0", "explorertabs:run:01", "explorertabs:run:1:extra",
            "explorertabs:unknown", "EXPLORERTABS:run:0", "ExplorerTabs:unknown"
        ] {
            assert!(parse_action(&action(invalid, None)).is_err());
        }
        assert!(parse_action(&action("explorertabs:open", Some("extra"))).is_err());
    }
}

#[cfg(test)]
mod password_command_tests {
    use super::*;
    fn action(wire: &str, args: Option<&str>) -> Action {
        Action { label: String::new(), desc: String::new(), action: wire.into(), args: args.map(str::to_owned) }
    }
    #[test]
    fn password_wire_is_strict_and_literal_clipboard_is_preserved() {
        for (wire, length) in [("password:copy:8", 8), ("password:copy:256", 256)] {
            let parsed = parse_action(&action(wire,None)).unwrap();
            assert_eq!(parsed, Command::Clipboard(ClipboardCommand::CopyGeneratedPassword { length }));
            assert_eq!(parsed.kind_name(), "copy_generated_password");
        }
        for wire in ["password:copy:", "password:copy:7", "password:copy:257", "password:copy:+8", "password:copy:８", "password:copy:999999999999999999999999", "password:other:8", "PASSWORD:copy:8"] {
            let error = parse_action(&action(wire,None)).unwrap_err();
            assert_eq!(error.message, "Invalid password generation command");
        }
        assert_eq!(parse_action(&action("password:copy:8",Some("secret"))).unwrap_err().message, "Invalid password generation command");
        assert_eq!(parse_action(&action("clipboard:password:copy:8",None)).unwrap(), Command::Clipboard(ClipboardCommand::SetText { text:"password:copy:8".into() }));
    }
}
