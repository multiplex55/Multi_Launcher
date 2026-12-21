//! Typed execution for callers that do not own a [`crate::gui::LauncherApp`].
//!
//! The canonical parser recognizes GUI protocols as well as commands that have
//! always been executable through [`crate::launcher::launch_action`]. This
//! module preserves that historical direct-call boundary: GUI-only commands
//! retain their former external fallback, while the static command families
//! execute without inspecting their wire strings again.

use crate::actions::Action;
use crate::password_generator::{SecretResult, generate_legacy_password};
use crate::platform::protected_clipboard::{ClipboardError, CopyStatus, RejectedSecretCopy, copy_secret};

use super::*;

pub(crate) fn execute(command: Command, original_action: &Action) -> anyhow::Result<()> {
    execute_with_external(command, original_action, &mut |target, args| {
        crate::actions::exec::launch(target, args)
    })
}

#[cfg(test)]
mod screen_draw_headless_tests {
    use super::*;

    #[test]
    fn clear_requires_the_launcher_interface_without_external_fallback() {
        let original = Action {
            label: "Clear Screen Draw".into(),
            desc: String::new(),
            action: "screen_draw:clear".into(),
            args: None,
        };
        let mut external_calls = Vec::new();
        let error = execute_with_external(
            Command::ScreenDraw(ScreenDrawCommand::Clear),
            &original,
            &mut |target, args| {
                external_calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("require the launcher interface"));
        assert!(external_calls.is_empty());
    }

    #[test]
    fn mouse_commands_require_the_launcher_interface_without_external_fallback() {
        let original = Action {
            label: "Copy Coordinates".into(),
            desc: String::new(),
            action: "mouse:coords:copy".into(),
            args: None,
        };
        let mut external_calls = Vec::new();
        let error = execute_with_external(
            Command::CoordinateTool(CoordinateToolCommand::Copy),
            &original,
            &mut |target, args| {
                external_calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            },
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("mouse commands require the launcher interface")
        );
        assert!(external_calls.is_empty());

        for (wire, command) in [
            ("mouse:halo:on", CoordinateToolCommand::SetHaloEnabled(true)),
            ("mouse:zoom:toggle", CoordinateToolCommand::ToggleZoom),
            ("mouse:effects:off", CoordinateToolCommand::EffectsOff),
        ] {
            let original = Action {
                label: wire.into(),
                desc: String::new(),
                action: wire.into(),
                args: None,
            };
            let error = execute_with_external(
                Command::CoordinateTool(command),
                &original,
                &mut |target, args| {
                    external_calls.push((target.to_owned(), args.map(str::to_owned)));
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("mouse commands require the launcher interface"),
                "{wire}: {error}"
            );
            assert!(external_calls.is_empty(), "{wire} fell back externally");
        }

        let original = Action {
            label: "Mouse Settings".into(),
            desc: String::new(),
            action: "mouse:settings".into(),
            args: None,
        };
        let error = execute_with_external(
            Command::CoordinateTool(CoordinateToolCommand::Settings),
            &original,
            &mut |target, args| {
                external_calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            },
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("mouse commands require the launcher interface")
        );
        assert!(external_calls.is_empty());
    }

    #[test]
    fn search_replace_requires_the_launcher_interface_without_external_fallback() {
        let original = Action {
            label: "Open Search and Replace".into(),
            desc: String::new(),
            action: "replace:open".into(),
            args: None,
        };
        let mut external_calls = Vec::new();
        let error = execute_with_external(
            Command::SearchReplace(SearchReplaceCommand::Open),
            &original,
            &mut |target, args| {
                external_calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("require the launcher interface"));
        assert!(external_calls.is_empty());
    }
}

#[cfg(test)]
mod settings_search_headless_tests {
    use super::*;

    #[test]
    fn settings_search_entry_requires_gui_without_external_fallback_or_query_leak() {
        for query in [Some("font size: \"Δelta\""), None, Some(" \t\u{2003}")] {
            let original = Action {
                label: "Search Settings".into(),
                desc: String::new(),
                action: "settings:search".into(),
                args: query.map(str::to_owned),
            };
            let command = crate::commands::parse_action(&original).unwrap();
            assert!(matches!(
                &command,
                Command::Dialog(DialogCommand::SettingsSearch { .. })
            ));

            let mut external_calls = Vec::new();
            let error = execute_with_external(command, &original, &mut |target, args| {
                external_calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            })
            .unwrap_err();

            let message = error.to_string();
            assert!(message.contains("requires the launcher interface"));
            if let Some(query) = query.filter(|query| !query.trim().is_empty()) {
                assert!(
                    !message.contains(query),
                    "headless rejection must not expose the search query"
                );
            }
            assert!(external_calls.is_empty());
        }
    }
}

#[cfg(test)]
mod screenshot_delay_headless_tests {
    use super::*;

    #[test]
    fn screenshot_delay_headless_routes_require_gui_without_capture_or_external_fallback() {
        for raw in [
            "screenshot:delay:3:window",
            "screenshot:delay:5:region_clip",
            "screenshot:cancel",
            "screenshot:delay:4:desktop",
            "screenshot:delay:3:unknown",
        ] {
            let original = Action {
                label: "Delayed screenshot".into(),
                desc: String::new(),
                action: raw.into(),
                args: Some("unused headless arguments".into()),
            };
            let command = crate::commands::parse_action(&original).unwrap();
            assert!(matches!(command, Command::Screenshot(_)), "{raw}");
            let mut external_calls = Vec::new();
            let error = execute_with_external(command, &original, &mut |target, args| {
                external_calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            })
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("Delayed screenshot capture requires the launcher interface"),
                "{raw}: {error}"
            );
            assert!(external_calls.is_empty(), "{raw} fell back externally");
        }
    }
}

#[cfg(test)]
mod image_compare_headless_tests {
    use super::*;

    #[test]
    fn imgdiff_headless_route_requires_gui_without_external_fallback() {
        let original = Action {
            label: "Open Image Comparison".into(),
            desc: String::new(),
            action: "imgdiff:open".into(),
            args: None,
        };
        let command = crate::commands::parse_action(&original).unwrap();
        assert_eq!(command, Command::Dialog(DialogCommand::ImageCompare));

        let mut external_calls = Vec::new();
        let error = execute_with_external(command, &original, &mut |target, args| {
            external_calls.push((target.to_owned(), args.map(str::to_owned)));
            Ok(())
        })
        .unwrap_err();

        assert!(
            error
                .to_string()
                .contains("Image comparison requires the launcher interface")
        );
        assert!(external_calls.is_empty());
    }
}

#[cfg(test)]
mod duplicate_finder_headless_tests {
    use super::*;

    #[test]
    fn dff_command_headless_requires_gui_without_external_fallback() {
        let original = Action {
            label: "Open Duplicate Finder".into(),
            desc: String::new(),
            action: "dff:open".into(),
            args: None,
        };
        let command = crate::commands::parse_action(&original).unwrap();
        assert_eq!(command, Command::Dialog(DialogCommand::DuplicateFinder));

        let mut external_calls = Vec::new();
        let error = execute_with_external(command, &original, &mut |target, args| {
            external_calls.push((target.to_owned(), args.map(str::to_owned)));
            Ok(())
        })
        .unwrap_err();

        assert!(
            error
                .to_string()
                .contains("Duplicate Finder requires the launcher interface")
        );
        assert!(external_calls.is_empty());
    }
}

#[cfg(test)]
mod activity_headless_tests {
    use super::*;

    #[test]
    fn downloads_triage_headless_requires_gui_without_external_fallback() {
        let original = Action { label: "Downloads Triage".into(), desc: String::new(), action: "downloads_triage:open".into(), args: None };
        let command = crate::commands::parse_action(&original).unwrap();
        assert_eq!(command, Command::Dialog(DialogCommand::DownloadsTriage));
        let mut external_calls = Vec::new();
        let error = execute_with_external(command, &original, &mut |target, args| {
            external_calls.push((target.to_owned(), args.map(str::to_owned)));
            Ok(())
        }).unwrap_err();
        assert!(error.to_string().contains("Downloads Triage requires the launcher interface"));
        assert!(external_calls.is_empty());
    }

    #[test]
    fn file_operations_headless_requires_gui_without_external_fallback() {
        let original = Action {
            label: "Open File Operations Center".into(),
            desc: String::new(),
            action: "file_operations:open".into(),
            args: None,
        };
        let command = crate::commands::parse_action(&original).unwrap();
        assert_eq!(command, Command::Dialog(DialogCommand::FileOperationsCenter));
        let mut external_calls = Vec::new();
        let error = execute_with_external(command, &original, &mut |target, args| {
            external_calls.push((target.to_owned(), args.map(str::to_owned)));
            Ok(())
        }).unwrap_err();
        assert!(error.to_string().contains("File Operations Center requires the launcher interface"));
        assert!(external_calls.is_empty());
    }

    #[test]
    fn activity_headless_route_requires_gui_without_external_fallback() {
        let original = Action {
            label: "Open Activity".into(),
            desc: String::new(),
            action: "activity:open".into(),
            args: None,
        };
        let command = crate::commands::parse_action(&original).unwrap();
        assert_eq!(command, Command::Dialog(DialogCommand::Activity));

        let mut external_calls = Vec::new();
        let error = execute_with_external(command, &original, &mut |target, args| {
            external_calls.push((target.to_owned(), args.map(str::to_owned)));
            Ok(())
        })
        .unwrap_err();

        assert!(
            error
                .to_string()
                .contains("Activity requires the launcher interface")
        );
        assert!(external_calls.is_empty());
    }
}

#[cfg(test)]
mod csv_route_headless_tests {
    use super::*;

    #[test]
    fn csv_route_requires_launcher_without_external_fallback() {
        let original = Action {
            label: "Open CSV Utility".into(),
            desc: String::new(),
            action: "csv:open".into(),
            args: None,
        };
        let command = crate::commands::parse_action(&original).unwrap();
        assert_eq!(
            command,
            Command::TableUtility(TableUtilityCommand::Open {
                profile: crate::table_utility::TableUtilityProfile::Csv,
            })
        );

        let mut external_calls = Vec::new();
        let error = execute_with_external(command, &original, &mut |target, args| {
            external_calls.push((target.to_owned(), args.map(str::to_owned)));
            Ok(())
        })
        .unwrap_err();

        assert!(
            error
                .to_string()
                .contains("Table Utility commands require the launcher interface")
        );
        assert!(external_calls.is_empty());
    }
}

fn execute_with_external(
    command: Command,
    original_action: &Action,
    external: &mut dyn FnMut(&str, Option<&str>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    if crate::plugins::missing::is_status_action(&original_action.action) {
        return Ok(());
    }
    match command {
        Command::Todo(TodoCommand::Compatibility { .. })
        | Command::Timer(
            TimerCommand::InvalidCancel | TimerCommand::InvalidPause | TimerCommand::InvalidResume,
        )
        | Command::System(SystemCommand::InvalidCpuList)
        | Command::BrowserTab(BrowserTabCommand::InvalidSwitch)
        | Command::Storage(StorageCommand::InvalidTempfileAlias) => {
            external(&original_action.action, original_action.args.as_deref())
        }
        Command::Storage(StorageCommand::InvalidSnippetRun) => {
            anyhow::bail!("invalid snippet run action")
        }
        Command::Storage(StorageCommand::SnippetRun(alias)) => {
            let entry = crate::plugins::snippets::resolve_snippet(&alias)?;
            let text = headless_snippet_text(&entry).map_err(anyhow::Error::msg)?;
            crate::actions::clipboard::set_text(text)
        }
        Command::Shell(command) => execute_shell(command),
        Command::Clipboard(command) => execute_clipboard(command),
        Command::Calculator(command) => execute_calculator(command),
        Command::Storage(command) => execute_storage(command, original_action),
        Command::Timer(command) => execute_timer(command, original_action),
        Command::System(command) => execute_system(command, original_action),
        Command::BrowserTab(command) => execute_browser_tab(command, original_action),
        Command::Media(command) => execute_media(command),
        Command::Layout(command) => execute_layout(command),
        Command::Macro(command) => execute_macro(command),
        Command::Todo(command) => execute_todo(command, original_action),
        Command::Note(NoteCommand::Reload) => reload_notes(),
        Command::Note(_) => execute_external(original_action),
        Command::ClipboardModify(command) => execute_clipboard_modify(command, original_action),
        Command::Screenshot(command) => execute_screenshot(command, original_action),
        Command::Pinboard(_) => anyhow::bail!("pinboard commands require the launcher interface"),
        Command::Recording(_) => {
            anyhow::bail!("screen recording commands require the launcher interface")
        }
        Command::Data(_) => anyhow::bail!("data commands require the launcher interface"),
        Command::PasteSequence(_) => {
            anyhow::bail!("paste sequence commands require the launcher interface")
        }
        Command::ExplorerTabs(_) => {
            anyhow::bail!("Explorer Tabs commands require the launcher interface")
        }
        Command::ColorPick(_) => {
            anyhow::bail!("screen color picking requires the launcher interface")
        }
        Command::Ocr(_) => {
            anyhow::bail!("screen region OCR requires the launcher interface")
        }
        Command::Dialog(DialogCommand::SettingsSearch { .. }) => {
            anyhow::bail!("Settings search requires the launcher interface")
        }
        Command::Dialog(DialogCommand::ImageCompare) => {
            anyhow::bail!("Image comparison requires the launcher interface")
        }
        Command::Dialog(DialogCommand::DuplicateFinder) => {
            anyhow::bail!("Duplicate Finder requires the launcher interface")
        }
        Command::Dialog(DialogCommand::FolderSize) => {
            anyhow::bail!("Folder Size requires the launcher interface")
        }
        Command::Dialog(DialogCommand::FileLock { .. }) => {
            anyhow::bail!("File Lock Inspector requires the launcher interface")
        }
        Command::Dialog(DialogCommand::NotificationInbox) => {
            anyhow::bail!("The Notification Inbox requires the launcher interface")
        }
        Command::Dialog(DialogCommand::DownloadsTriage) => {
            anyhow::bail!("Downloads Triage requires the launcher interface")
        }
        Command::Dialog(DialogCommand::FileOperationsCenter) => {
            anyhow::bail!("File Operations Center requires the launcher interface")
        }
        Command::Dialog(DialogCommand::Activity) => {
            anyhow::bail!("Activity requires the launcher interface")
        }
        Command::Dialog(DialogCommand::Qr { .. }) => {
            anyhow::bail!("QR Generator requires the launcher interface")
        }
        Command::Dialog(DialogCommand::RegexTester) => {
            anyhow::bail!("Regex Tester requires the launcher interface")
        }
        Command::Dialog(DialogCommand::CalculationPad) => {
            anyhow::bail!("Calculation Pad requires the launcher interface")
        }
        Command::Dialog(DialogCommand::DateTimeStudio) => {
            anyhow::bail!("Date & Time Studio requires the launcher interface")
        }
        Command::Dialog(DialogCommand::DiagramStudio) => {
            anyhow::bail!("Diagram Studio requires the launcher interface")
        }
        Command::Dialog(DialogCommand::PasswordGenerator) => {
            anyhow::bail!("Password Generator requires the launcher interface")
        }
        Command::Dialog(DialogCommand::MarkdownStudio) => {
            anyhow::bail!("Markdown Studio requires the launcher interface")
        }
        Command::JsonUtility(_) => {
            anyhow::bail!("JSON utility commands require the launcher interface")
        }
        Command::ZipExtractor(_) => {
            anyhow::bail!("ZIP extraction requires the launcher interface")
        }
        Command::HashGenerator(_) => {
            anyhow::bail!("Hash Generator commands require the launcher interface")
        }
        Command::XmlToolkit(_) => {
            anyhow::bail!("XML Toolkit commands require the launcher interface")
        }
        Command::TableUtility(_) => {
            anyhow::bail!("Table Utility commands require the launcher interface")
        }
        Command::BatchRename(_) => {
            anyhow::bail!("Batch Renamer commands require the launcher interface")
        }
        Command::SearchReplace(_) => {
            anyhow::bail!("Search and Replace commands require the launcher interface")
        }
        Command::HotFolder(_) => {
            anyhow::bail!("Hot Folder commands require the launcher interface")
        }
        Command::Radial(_) => anyhow::bail!("radial commands require the launcher interface"),
        Command::ScreenDraw(_) => {
            anyhow::bail!("screen draw commands require the launcher interface")
        }
        Command::CoordinateTool(_) => {
            anyhow::bail!("mouse commands require the launcher interface")
        }
        Command::VirtualDesktop(command) => execute_virtual_desktop(command, original_action),
        Command::External(command) => external(&command.target, command.args.as_deref()),

        // These families require LauncherApp state. Before the typed parser
        // recognized them, direct launch_action callers passed their original
        // protocol string to the OS launcher, so retain that entry-point
        // behavior until their GUI handlers migrate to the command bus.
        Command::Launcher(_)
        | Command::Query(_)
        | Command::Dialog(_)
        | Command::Calendar(_)
        | Command::Link(_)
        | Command::MouseGesture(_)
        | Command::MultiManager(_)
        | Command::FileSearch(_)
        | Command::Diff(_)
        | Command::Crop(_) => external(&original_action.action, original_action.args.as_deref()),
    }
}

fn headless_snippet_text(entry: &crate::plugins::snippets::SnippetEntry) -> Result<&str, String> {
    match crate::plugins::snippets::prepare_snippet_run(entry).map_err(|error| error.to_string())? {
        crate::plugins::snippets::SnippetRunMode::Plain => Ok(&entry.text),
        crate::plugins::snippets::SnippetRunMode::SystemOnly(_)
        | crate::plugins::snippets::SnippetRunMode::Prompted(_) => {
            Err("snippet context and prompted fields require the launcher interface".into())
        }
    }
}

#[cfg(test)]
mod xml_toolkit_headless_tests {
    use super::*;

    #[test]
    fn xml_toolkit_plugin_command_requires_the_launcher_interface() {
        let original = Action {
            label: "Open XML Toolkit".into(),
            desc: String::new(),
            action: "xml:open".into(),
            args: None,
        };
        let mut external_calls = Vec::new();
        let error = execute_with_external(
            Command::XmlToolkit(XmlToolkitCommand::Open),
            &original,
            &mut |target, args| {
                external_calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            },
        )
        .unwrap_err();

        assert!(error.to_string().contains("require the launcher interface"));
        assert!(external_calls.is_empty());
    }
}

#[cfg(test)]
mod pinboard_headless_tests {
    use super::*;

    #[test]
    fn pinboard_is_explicitly_gui_only_and_never_uses_external_fallback() {
        for (wire, command, expected_error) in [
            (
                "pinboard:capture",
                PinboardCommand::Capture,
                "pinboard commands require the launcher interface",
            ),
            (
                "pinboard:live",
                PinboardCommand::Live,
                "pinboard commands require the launcher interface",
            ),
        ] {
            let original = Action {
                label: "Pinboard action".into(),
                desc: String::new(),
                action: wire.into(),
                args: None,
            };
            let mut external_calls = Vec::new();
            let error = execute_with_external(
                Command::Pinboard(command),
                &original,
                &mut |target, args| {
                    external_calls.push((target.to_owned(), args.map(str::to_owned)));
                    Ok(())
                },
            )
            .unwrap_err();

            assert!(error.to_string().contains(expected_error));
            assert!(external_calls.is_empty());
        }
    }
}

#[cfg(test)]
mod snippet_headless_tests {
    use super::*;
    use crate::plugins::snippets::{SnippetEntry, SnippetFieldDefinition};

    #[test]
    fn plain_literals_are_available_and_prompted_snippets_require_launcher_ui() {
        let plain = SnippetEntry {
            alias: "plain".into(),
            text: "{{literal}}\r\n秘密".into(),
            hide_contents: false,
            prompt_for_fields: false,
            fields: Vec::new(),
            tags: Vec::new(),
        };
        assert_eq!(headless_snippet_text(&plain).unwrap(), plain.text);

        let prompted = SnippetEntry {
            alias: "prompted".into(),
            text: "private {{name}}".into(),
            hide_contents: true,
            prompt_for_fields: true,
            fields: vec![SnippetFieldDefinition::new("name")],
            tags: Vec::new(),
        };
        let error = headless_snippet_text(&prompted).unwrap_err();
        assert!(error.contains("require the launcher interface"));
        assert!(!error.contains("private"));
    }

    #[test]
    fn invalid_snippet_run_never_falls_through_to_external_execution() {
        let original = Action {
            label: "Bad snippet".into(),
            desc: "Snippet".into(),
            action: "snippet:run:%GG".into(),
            args: None,
        };
        let mut external_calls = Vec::new();
        let error = execute_with_external(
            Command::Storage(StorageCommand::InvalidSnippetRun),
            &original,
            &mut |target, args| {
                external_calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("invalid snippet run action"));
        assert!(external_calls.is_empty());
    }
}

#[cfg(test)]
mod json_utility_headless_tests {
    use super::*;

    #[test]
    fn json_utility_reports_that_a_launcher_interface_is_required() {
        let original = Action {
            label: "Format JSON".into(),
            desc: String::new(),
            action: "json_utility:format".into(),
            args: None,
        };
        let mut external_calls = Vec::new();
        let error = execute_with_external(
            Command::JsonUtility(JsonUtilityCommand::Open {
                intent: JsonUtilityIntent::Format,
            }),
            &original,
            &mut |target, args| {
                external_calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            },
        )
        .unwrap_err();

        assert!(error.to_string().contains("require the launcher interface"));
        assert!(external_calls.is_empty());
    }
}

fn execute_virtual_desktop(
    command: VirtualDesktopCommand,
    _original: &Action,
) -> anyhow::Result<()> {
    execute_virtual_desktop_inner(command, None)
}

pub(crate) fn execute_virtual_desktop_with_catalog(
    command: VirtualDesktopCommand,
    _original: &Action,
    catalog: std::sync::Arc<crate::window_catalog::WindowCatalog>,
) -> anyhow::Result<()> {
    let result = execute_virtual_desktop_inner(command, Some(std::sync::Arc::clone(&catalog)));
    if result.is_ok() {
        catalog.invalidate_desktop_memberships();
    }
    result
}

fn execute_virtual_desktop_inner(
    command: VirtualDesktopCommand,
    catalog: Option<std::sync::Arc<crate::window_catalog::WindowCatalog>>,
) -> anyhow::Result<()> {
    use crate::virtual_desktop::{
        AdjacentDirection, VirtualDesktopSelector, VirtualDesktopService,
    };
    use crate::window_activation::{WindowActivationRequest, activate_window};
    let service = VirtualDesktopService;
    let selector = |raw: &str| VirtualDesktopSelector::parse(raw);
    match command {
        VirtualDesktopCommand::List | VirtualDesktopCommand::Current => {
            service.snapshot().map(|_| ()).map_err(Into::into)
        }
        VirtualDesktopCommand::Switch { target } => {
            service.switch(&selector(&target)?).map_err(Into::into)
        }
        VirtualDesktopCommand::SwitchNext => service
            .switch_adjacent(AdjacentDirection::Next)
            .map(|_| ())
            .map_err(Into::into),
        VirtualDesktopCommand::SwitchPrevious => service
            .switch_adjacent(AdjacentDirection::Previous)
            .map(|_| ())
            .map_err(Into::into),
        VirtualDesktopCommand::Create => service.create().map(|_| ()).map_err(Into::into),
        VirtualDesktopCommand::CloseCurrent => service.close_current().map_err(Into::into),
        VirtualDesktopCommand::Rename { target, name } => service
            .rename(&selector(&target)?, &name)
            .map_err(Into::into),
        VirtualDesktopCommand::ActivateWindow { hwnd } => {
            activate_window(WindowActivationRequest::follow_window(hwnd)).map_err(Into::into)
        }
        VirtualDesktopCommand::MoveWindow {
            hwnd,
            target,
            follow,
        } => move_window(hwnd, &target, follow),
        VirtualDesktopCommand::MoveActiveWindow { target, follow } => {
            let hwnd = crate::active_window::resolve_previous_active_window()
                .map_err(anyhow::Error::msg)?;
            move_window(hwnd, &target, follow)
        }
        VirtualDesktopCommand::Launch(payload) => {
            let catalog = catalog.ok_or_else(|| {
                anyhow::anyhow!(
                    "virtual desktop launch discovery requires the launcher service host"
                )
            })?;
            crate::virtual_desktop::launch::launch_on_desktop(&payload, catalog)
        }
        VirtualDesktopCommand::BindWorkspace { .. }
        | VirtualDesktopCommand::UnbindWorkspace { .. } => {
            anyhow::bail!("workspace desktop bindings require the launcher interface")
        }
        VirtualDesktopCommand::Settings => {
            anyhow::bail!("virtual desktop settings require the launcher interface")
        }
        VirtualDesktopCommand::Invalid { action, error } => {
            anyhow::bail!("invalid virtual desktop action {action}: {error}")
        }
    }
}

fn move_window(hwnd: usize, target: &str, follow: bool) -> anyhow::Result<()> {
    use crate::virtual_desktop::{VirtualDesktopSelector, VirtualDesktopService};
    let service = VirtualDesktopService;
    let snapshot = service.snapshot()?;
    let target = snapshot
        .resolve(&VirtualDesktopSelector::parse(target)?)?
        .clone();
    #[cfg(windows)]
    service.move_window_to_desktop(windows::Win32::Foundation::HWND(hwnd as *mut _), &target.id)?;
    #[cfg(not(windows))]
    anyhow::bail!("Window movement is available only on Windows");
    if follow {
        service.switch_to_id(&target.id)?;
        crate::window_activation::activate_window(
            crate::window_activation::WindowActivationRequest::follow_window(hwnd),
        )?;
    }
    Ok(())
}

fn execute_shell(command: ShellCommand) -> anyhow::Result<()> {
    use crate::actions::shell;
    match command {
        ShellCommand::Dialog => shell::run("dialog", false),
        ShellCommand::TaskManager => execute_task_manager(),
        ShellCommand::Run { command, keep_open } => shell::run(&command, keep_open),
        ShellCommand::Add { name, args } => shell::add(&name, &args),
        ShellCommand::Remove { name } => shell::remove(&name),
    }
}

/// Launch only the stock Task Manager command using the configured terminal.
pub fn execute_task_manager() -> anyhow::Result<()> {
    crate::actions::shell::run("taskmgr", false)
}

fn execute_clipboard(command: ClipboardCommand) -> anyhow::Result<()> {
    execute_clipboard_with_password_copy(command, copy_secret)
}

fn execute_clipboard_with_password_copy(
    command: ClipboardCommand,
    publish: impl FnOnce(&SecretResult) -> Result<CopyStatus, ClipboardError>,
) -> anyhow::Result<()> {
    use crate::actions::clipboard;
    match command {
        ClipboardCommand::Dialog => clipboard::set_text("dialog"),
        ClipboardCommand::Clear => clipboard::clear_history(),
        ClipboardCommand::Copy { index } => clipboard::copy_entry(index),
        ClipboardCommand::SetText { text } => clipboard::set_text(&text),
        ClipboardCommand::CopyGeneratedPassword { length } => {
            let result = generate_legacy_password(length)?;
            publish(&result)
                .map(|_| ())
                .map_err(|error| RejectedSecretCopy::new(error, result).into())
        }
    }
}

fn execute_calculator(command: CalculatorCommand) -> anyhow::Result<()> {
    match command {
        CalculatorCommand::CopyResult { result, expression } => {
            crate::actions::calc::copy_result(&result, expression.as_deref())
        }
        CalculatorCommand::CopyHistory { index } => {
            crate::actions::calc::copy_history_result(index)
        }
    }
}

fn execute_storage(command: StorageCommand, original: &Action) -> anyhow::Result<()> {
    use crate::actions::{bookmarks, folders, history, snippets, tempfiles};
    match command {
        StorageCommand::BookmarkAdd(url) => bookmarks::add(&url),
        StorageCommand::BookmarkRemove(url) => bookmarks::remove(&url),
        StorageCommand::FolderAdd(path) => folders::add(&path),
        StorageCommand::FolderRemove(path) => folders::remove(&path),
        StorageCommand::HistoryClear => history::clear(),
        StorageCommand::HistoryLaunch(index) => history::launch_index(index),
        StorageCommand::SnippetAdd { alias, text } => snippets::add(&alias, &text),
        StorageCommand::SnippetRun(_) | StorageCommand::InvalidSnippetRun => {
            unreachable!("snippet runs are handled before generic storage execution")
        }
        StorageCommand::SnippetEdit(_) => Ok(()),
        StorageCommand::SnippetRemove(alias) => snippets::remove(&alias),
        StorageCommand::FavoriteAdd {
            label,
            command,
            args,
        } => crate::actions::fav::add(&label, &command, args.as_deref()),
        StorageCommand::FavoriteRemove(label) => crate::actions::fav::remove(&label),
        StorageCommand::TempfileNew(alias) => tempfiles::new(alias.as_deref()),
        StorageCommand::TempfileOpen => tempfiles::open_dir(),
        StorageCommand::TempfileOpenFile(path) => tempfiles::open_file(&path),
        StorageCommand::TempfileClear => tempfiles::clear(),
        StorageCommand::TempfileRemove(path) => tempfiles::remove(&path),
        StorageCommand::TempfileAlias { path, alias } => tempfiles::set_alias(&path, &alias),
        StorageCommand::InvalidTempfileAlias => execute_external(original),
        StorageCommand::RecycleClean => {
            crate::actions::system::recycle_clean();
            Ok(())
        }
        StorageCommand::BookmarkDialog
        | StorageCommand::SnippetDialog
        | StorageCommand::FavoriteDialog(_)
        | StorageCommand::TempfileDialog => execute_external(original),
    }
}

fn execute_timer(command: TimerCommand, original: &Action) -> anyhow::Result<()> {
    use crate::actions::{stopwatch, timer};
    match command {
        TimerCommand::TimerDialog
        | TimerCommand::AlarmDialog
        | TimerCommand::InvalidCancel
        | TimerCommand::InvalidPause
        | TimerCommand::InvalidResume => execute_external(original),
        TimerCommand::Cancel(id) => timer::cancel_checked(id),
        TimerCommand::Pause(id) => timer::pause_checked(id),
        TimerCommand::Resume(id) => timer::resume_checked(id),
        TimerCommand::Start { duration, name } => timer::start(&duration, &name),
        TimerCommand::AlarmSet { time, name } => timer::set_alarm(&time, &name),
        TimerCommand::StopwatchPause(id) => stopwatch::pause_checked(id),
        TimerCommand::StopwatchResume(id) => stopwatch::resume_checked(id),
        TimerCommand::StopwatchStop(id) => stopwatch::stop_checked(id),
        TimerCommand::StopwatchStart(name) => effect(|| stopwatch::start(&name)),
        TimerCommand::StopwatchShow(_) => Ok(()),
    }
}

/// Execute the same Keys operation used by the ordinary system command path.
pub fn execute_keys(spec: &str) -> anyhow::Result<()> {
    crate::actions::keys::send(spec)
}

/// Execute Keys while the caller's destination and authority remain current.
pub fn execute_keys_checked(spec: &str, current: impl Fn() -> bool) -> anyhow::Result<()> {
    crate::actions::keys::send_checked(spec, current)
}

fn execute_system(command: SystemCommand, original: &Action) -> anyhow::Result<()> {
    use crate::actions::system;
    match command {
        SystemCommand::Shutdown => system::run_system("shutdown"),
        SystemCommand::Reboot => system::run_system("reboot"),
        SystemCommand::Lock => system::run_system("lock"),
        SystemCommand::Logoff => system::run_system("logoff"),
        SystemCommand::Unknown(command) => system::run_system(&command),
        SystemCommand::ProcessKill(pid) => effect(|| system::process_kill(pid)),
        SystemCommand::ProcessSwitch(pid) => effect(|| system::process_switch(pid)),
        SystemCommand::WindowSwitch(hwnd) => effect(|| system::window_switch(hwnd)),
        SystemCommand::WindowClose(hwnd) => effect(|| system::window_close(hwnd)),
        SystemCommand::Brightness(value) => effect(|| system::set_brightness(value)),
        SystemCommand::Volume(value) => effect(|| system::set_volume(value)),
        SystemCommand::ProcessVolume { pid, level } => {
            effect(|| system::set_process_volume(pid, level))
        }
        SystemCommand::ProcessToggleMute(pid) => effect(|| system::toggle_process_mute(pid)),
        SystemCommand::MuteActive => effect(system::mute_active_window),
        SystemCommand::ToggleMute => effect(system::toggle_system_mute),
        SystemCommand::PowerPlan(guid) => system::set_power_plan(&guid),
        SystemCommand::Keys(spec) => execute_keys(&spec),
        SystemCommand::BrightnessDialog
        | SystemCommand::VolumeDialog
        | SystemCommand::CpuList(_)
        | SystemCommand::InvalidCpuList => execute_external(original),
    }
}

fn execute_browser_tab(command: BrowserTabCommand, original: &Action) -> anyhow::Result<()> {
    match command {
        BrowserTabCommand::Switch(ids) => {
            crate::actions::system::browser_tab_switch(&ids);
            Ok(())
        }
        BrowserTabCommand::InvalidSwitch => execute_external(original),
        BrowserTabCommand::Cache => {
            crate::plugins::browser_tabs::rebuild_cache();
            Ok(())
        }
        BrowserTabCommand::Clear => {
            crate::plugins::browser_tabs::clear_cache();
            Ok(())
        }
    }
}

pub fn execute_media(command: MediaCommand) -> anyhow::Result<()> {
    match command {
        MediaCommand::Play => crate::actions::media::play(),
        MediaCommand::Pause => crate::actions::media::pause(),
        MediaCommand::Next => crate::actions::media::next(),
        MediaCommand::Previous => crate::actions::media::prev(),
    }
}

fn execute_layout(command: LayoutCommand) -> anyhow::Result<()> {
    use crate::actions::layout;
    match command {
        LayoutCommand::Save { name, flags } => layout::save_layout(&name, flags.as_deref()),
        LayoutCommand::Load { name, flags } => layout::load_layout(&name, flags.as_deref()),
        LayoutCommand::Show { name, flags } => layout::show_layout(&name, flags.as_deref()),
        LayoutCommand::Remove { name, flags } => layout::remove_layout(&name, flags.as_deref()),
        LayoutCommand::List { flags } => layout::list_layouts(flags.as_deref()),
        LayoutCommand::Edit => layout::edit_layouts(),
    }
}

fn execute_macro(command: MacroCommand) -> anyhow::Result<()> {
    match command {
        MacroCommand::LegacyDialog => crate::plugins::macros::run_macro("dialog"),
        MacroCommand::MkDialog => Ok(()),
        MacroCommand::RunLegacy(name) => crate::plugins::macros::run_macro(&name),
        MacroCommand::MkRun(id) => crate::mkmacro::runtime::run_with_source(
            id,
            crate::mkmacro::InvocationSource::LauncherCommand,
        ),
        MacroCommand::MkPause => crate::mkmacro::runtime::pause(),
        MacroCommand::MkResume => crate::mkmacro::runtime::resume(),
        MacroCommand::MkStop => crate::mkmacro::runtime::stop(),
        MacroCommand::MkRecord => anyhow::bail!("recording requires a target macro"),
        MacroCommand::MkRecordStop => crate::mkmacro::runtime::record_stop_for_review(),
        MacroCommand::Invalid { raw } => anyhow::bail!("invalid mkmacro action: {raw}"),
    }
}

fn execute_todo(command: TodoCommand, original: &Action) -> anyhow::Result<()> {
    use crate::actions::todo;
    match command {
        TodoCommand::Add {
            text,
            priority,
            tags,
            refs,
            ..
        } => todo::add(&text, priority, &tags, &refs),
        TodoCommand::SetPriority { index, priority } => todo::set_priority(index, priority),
        TodoCommand::SetTags { index, tags } => todo::set_tags(index, &tags),
        TodoCommand::Remove { index } => todo::remove(index),
        TodoCommand::Done { index } => todo::mark_done(index),
        TodoCommand::Clear => todo::clear_done(),
        TodoCommand::Export => todo::export().map(|_| ()),
        TodoCommand::Dialog
        | TodoCommand::View
        | TodoCommand::Edit { .. }
        | TodoCommand::Compatibility { .. } => execute_external(original),
    }
}

fn execute_clipboard_modify(
    command: ClipboardModifyCommand,
    original: &Action,
) -> anyhow::Result<()> {
    match command {
        ClipboardModifyCommand::Execute {
            payload: Some(payload),
            ..
        } => {
            use crate::clipboard_modify::actions::ClipboardModifyActionPayload;
            use crate::clipboard_modify::parser::ClipboardModifyIntent;
            let intent = match payload {
                ClipboardModifyActionPayload::ExecuteAdHocStages { stages, .. } => {
                    ClipboardModifyIntent::Stages(stages)
                }
                ClipboardModifyActionPayload::ExecuteTemplate { name, .. } => {
                    ClipboardModifyIntent::ApplyTemplate { name }
                }
                ClipboardModifyActionPayload::ExecuteSavedPipeline { name, .. } => {
                    ClipboardModifyIntent::ApplySavedPipeline { name }
                }
                ClipboardModifyActionPayload::Undo => ClipboardModifyIntent::Undo,
                ClipboardModifyActionPayload::OpenDialogSection { .. } => {
                    return Err(crate::clipboard_modify::clipboard::ClipboardError::Config(
                        "open-dialog payload cannot be executed".into(),
                    )
                    .into());
                }
            };
            let cancellation = std::sync::atomic::AtomicBool::new(false);
            crate::clipboard_modify::runtime::execute_intent(
                intent,
                &crate::clipboard_modify::store::shared_default_catalog(),
                &cancellation,
            )?;
            Ok(())
        }
        ClipboardModifyCommand::Execute {
            payload_error: Some(error),
            ..
        } => Err(crate::clipboard_modify::clipboard::ClipboardError::Config(error).into()),
        ClipboardModifyCommand::Execute { raw_argument, .. } => {
            crate::clipboard_modify::runtime::execute_action_args(
                raw_argument.as_deref(),
                &crate::clipboard_modify::store::shared_default_catalog(),
            )?;
            Ok(())
        }
        ClipboardModifyCommand::Undo { .. } => {
            crate::clipboard_modify::runtime::undo()?;
            Ok(())
        }
        ClipboardModifyCommand::Open { .. } | ClipboardModifyCommand::Error { .. } => {
            execute_external(original)
        }
    }
}

fn execute_screenshot(command: ScreenshotCommand, original: &Action) -> anyhow::Result<()> {
    match command {
        ScreenshotCommand::Schedule { .. }
        | ScreenshotCommand::CancelDelayed
        | ScreenshotCommand::InvalidDelayed { .. } => {
            anyhow::bail!("Delayed screenshot capture requires the launcher interface")
        }
        ScreenshotCommand::Capture {
            mode,
            destination,
            compatibility: ScreenshotCompatibility::Shared,
            ..
        } => {
            use crate::actions::screenshot::Mode;
            let mode = match mode {
                ScreenshotMode::Window => Mode::Window,
                ScreenshotMode::Region => Mode::Region,
                ScreenshotMode::Desktop => Mode::Desktop,
            };
            let clipboard = destination == ScreenshotDestination::Clipboard;
            crate::actions::screenshot::capture(mode, clipboard).map(|_| ())
        }
        ScreenshotCommand::Capture {
            compatibility: ScreenshotCompatibility::GuiOnly,
            ..
        }
        | ScreenshotCommand::UnknownMode { .. } => execute_external(original),
    }
}

fn reload_notes() -> anyhow::Result<()> {
    crate::plugins::note::load_notes()?;
    crate::plugins::note::refresh_cache()?;
    Ok(())
}

fn execute_external(action: &Action) -> anyhow::Result<()> {
    crate::actions::exec::launch(&action.action, action.args.as_deref())
}

fn effect(f: impl FnOnce()) -> anyhow::Result<()> {
    f();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(raw: &str) -> Action {
        Action {
            label: String::new(),
            desc: String::new(),
            action: raw.into(),
            args: None,
        }
    }

    #[test]
    fn migrated_volume_power_and_todo_cases_use_owned_commands() {
        assert_eq!(
            crate::commands::parse_action(&action("volume:pid_toggle_mute:42")).unwrap(),
            Command::System(SystemCommand::ProcessToggleMute(42))
        );
        assert_eq!(
            crate::commands::parse_action(&action("volume:toggle_mute")).unwrap(),
            Command::System(SystemCommand::ToggleMute)
        );
        assert_eq!(
            crate::commands::parse_action(&action("power:plan:set:balanced")).unwrap(),
            Command::System(SystemCommand::PowerPlan("balanced".into()))
        );

        let payload = crate::plugins::todo::TodoAddActionPayload {
            text: "ship | release, notes now".into(),
            priority: 9,
            tags: vec!["team|alpha,beta".into(), "has space".into()],
            refs: Vec::new(),
        };
        let encoded = crate::plugins::todo::encode_todo_add_action_payload(&payload).unwrap();
        assert_eq!(
            crate::commands::parse_action(&action(&format!("todo:add:{encoded}"))).unwrap(),
            Command::Todo(TodoCommand::Add {
                text: payload.text,
                priority: payload.priority,
                tags: payload.tags,
                refs: payload.refs,
                toast_text: encoded,
            })
        );
    }

    #[test]
    fn migrated_plan_cases_preserve_external_args_and_static_routing() {
        let mut external = action("notepad.exe");
        external.args = Some("foo.txt".into());
        assert_eq!(
            crate::commands::parse_action(&external).unwrap(),
            Command::External(ExternalCommand {
                target: "notepad.exe".into(),
                args: Some("foo.txt".into()),
                namespace: None,
            })
        );
        assert_eq!(
            crate::commands::parse_action(&action("volume:toggle_mute")).unwrap(),
            Command::System(SystemCommand::ToggleMute)
        );
    }

    #[test]
    fn intentional_headless_no_ops_succeed() {
        for command in [
            Command::Timer(TimerCommand::StopwatchShow(1)),
            Command::Storage(StorageCommand::SnippetEdit("hello".into())),
            Command::Macro(MacroCommand::MkDialog),
        ] {
            execute(command, &action("unused")).unwrap();
        }
    }

    #[test]
    fn stale_timer_and_stopwatch_commands_report_instead_of_succeeding() {
        let stale = u64::MAX - 100;
        for command in [
            TimerCommand::Cancel(stale),
            TimerCommand::Pause(stale),
            TimerCommand::Resume(stale),
            TimerCommand::StopwatchPause(stale),
            TimerCommand::StopwatchResume(stale),
            TimerCommand::StopwatchStop(stale),
        ] {
            let error = execute_timer(command, &action("unused")).unwrap_err();
            assert!(error.to_string().contains("no longer available"));
        }
    }

    #[test]
    fn invalid_timer_start_and_alarm_commands_preserve_checked_errors() {
        for command in [
            TimerCommand::Start {
                duration: "0s".into(),
                name: "zero".into(),
            },
            TimerCommand::AlarmSet {
                time: "2025-02-30 12:00".into(),
                name: "invalid date".into(),
            },
        ] {
            assert!(execute_timer(command, &action("unused")).is_err());
        }
    }

    #[test]
    fn external_and_gui_fallbacks_forward_the_expected_arguments() {
        let mut original = action("query:notes");
        original.args = Some("original args".into());
        let gui_command = crate::commands::parse_action(&original).unwrap();
        let mut calls = Vec::new();
        execute_with_external(gui_command, &original, &mut |target, args| {
            calls.push((target.to_string(), args.map(str::to_string)));
            Ok(())
        })
        .unwrap();

        let mut external_action = action("tool.exe");
        external_action.args = Some("--flag value".into());
        let external_command = crate::commands::parse_action(&external_action).unwrap();
        execute_with_external(external_command, &external_action, &mut |target, args| {
            calls.push((target.to_string(), args.map(str::to_string)));
            Ok(())
        })
        .unwrap();

        assert_eq!(
            calls,
            [
                ("query:notes".into(), Some("original args".into())),
                ("tool.exe".into(), Some("--flag value".into())),
            ]
        );
    }

    #[test]
    fn data_commands_never_fall_back_to_raw_headless_execution() {
        let original = action("data:backup");
        let command = crate::commands::parse_action(&original).unwrap();
        let mut calls = Vec::new();
        let error = execute_with_external(command, &original, &mut |target, args| {
            calls.push((target.to_owned(), args.map(str::to_owned)));
            Ok(())
        })
        .unwrap_err();
        assert!(error.to_string().contains("require the launcher interface"));
        assert!(calls.is_empty());
    }

    #[test]
    fn dialog_prefix_quirks_remain_typed_non_external_commands() {
        assert_eq!(
            crate::commands::parse_action(&action("shell:dialog")).unwrap(),
            Command::Shell(ShellCommand::Dialog)
        );
        assert_eq!(
            crate::commands::parse_action(&action("clipboard:dialog")).unwrap(),
            Command::Clipboard(ClipboardCommand::Dialog)
        );
    }

    #[test]
    fn malformed_compatibility_commands_keep_headless_external_fallback() {
        for raw in [
            "todo:add:bad",
            "todo:remove:bad",
            "todo:edit:bad",
            "timer:cancel:bad",
            "tab:switch:bad",
            "sysinfo:cpu_list:bad",
            "tempfile:alias:bad",
        ] {
            let original = action(raw);
            let command = crate::commands::parse_action(&original).unwrap();
            let mut calls = Vec::new();
            execute_with_external(command, &original, &mut |target, args| {
                calls.push((target.to_string(), args.map(str::to_string)));
                Ok(())
            })
            .unwrap();
            assert_eq!(calls, [(raw.into(), None)], "{raw}");
        }
    }

    #[test]
    fn target_repair_ui_missing_status_rows_never_reach_external_activation() {
        for raw in [
            "missing:status:checking",
            "missing:status:uncertain",
            "missing:status:unavailable",
            "missing:status:complete-query",
            "missing:status:complete",
        ] {
            let original = action(raw);
            let command = crate::commands::parse_action(&original).unwrap();
            let mut calls = Vec::new();
            execute_with_external(command, &original, &mut |target, args| {
                calls.push((target.to_owned(), args.map(str::to_owned)));
                Ok(())
            })
            .unwrap();
            assert!(
                calls.is_empty(),
                "informational {raw} rows are not launchable"
            );
        }
    }

    #[test]
    fn malformed_virtual_desktop_actions_never_fall_back_to_external_launch() {
        let original = action("vd:switch");
        let command = crate::commands::parse_action(&original).unwrap();
        let mut calls = Vec::new();
        let error = execute_with_external(command, &original, &mut |target, args| {
            calls.push((target.to_owned(), args.map(str::to_owned)));
            Ok(())
        })
        .unwrap_err();
        assert!(error.to_string().contains("invalid virtual desktop action"));
        assert!(calls.is_empty());
    }
    #[test]
    fn invalid_mkmacro_facade_error_keeps_legacy_wording() {
        let raw = "mkmacro:future";
        let error = crate::launcher::launch_action(&action(raw)).unwrap_err();
        assert_eq!(error.to_string(), format!("invalid mkmacro action: {raw}"));
    }

    #[test]
    fn clipboard_modify_action_args_take_precedence_over_legacy_suffix() {
        let mut original = action("clipboard_modify:execute:cm lower");
        original.args = Some("cm upper".into());
        assert!(matches!(
            crate::commands::parse_action(&original).unwrap(),
            Command::ClipboardModify(ClipboardModifyCommand::Execute {
                raw_argument: Some(raw),
                ..
            }) if raw == "cm upper"
        ));
    }
    #[test]
    fn clipboard_modify_suffix_is_already_typed() {
        let parsed =
            crate::commands::parse_action(&action("clipboard_modify:execute:cm upper")).unwrap();
        assert!(matches!(
            parsed,
            Command::ClipboardModify(ClipboardModifyCommand::Execute {
                raw_argument: Some(raw),
                ..
            }) if raw == "cm upper"
        ));
    }
    #[test]
    fn color_pick_headless_requires_ui_without_external_side_effect() {
        let original = action("color:pick");
        let command = crate::commands::parse_action(&original).unwrap();
        let mut called = false;
        let error = execute_with_external(command, &original, &mut |_, _| {
            called = true;
            Ok(())
        })
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "screen color picking requires the launcher interface"
        );
        assert!(!called);
    }
    #[test]
    fn ocr_headless_requires_ui_without_external_launch() {
        let original = action("ocr:start");
        let command = crate::commands::parse_action(&original).unwrap();
        let mut called = false;
        let error = execute_with_external(command, &original, &mut |_, _| {
            called = true;
            Ok(())
        })
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "screen region OCR requires the launcher interface"
        );
        assert!(!called);
    }
}

#[cfg(test)]
mod regex_tester_headless_tests {
    use super::*;
    #[test]
    fn regex_tester_requires_gui_without_external_fallback() {
        let original = Action {
            label: "Regex".into(),
            desc: String::new(),
            action: "regex:open".into(),
            args: Some("ignored".into()),
        };
        let mut calls = 0;
        let error = execute_with_external(
            Command::Dialog(DialogCommand::RegexTester),
            &original,
            &mut |_, _| {
                calls += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("requires the launcher interface")
        );
        assert_eq!(calls, 0);
    }
}

#[cfg(test)]
mod calculation_pad_headless_tests {
    use super::*;

    #[test]
    fn calculation_pad_requires_the_launcher_interface_without_external_fallback() {
        let original = Action {
            label: "Calculation Pad".into(),
            desc: String::new(),
            action: "calc:pad".into(),
            args: None,
        };
        let mut calls = 0;
        let error = execute_with_external(
            Command::Dialog(DialogCommand::CalculationPad),
            &original,
            &mut |_, _| {
                calls += 1;
                Ok(())
            },
        )
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            "Calculation Pad requires the launcher interface"
        );
        assert_eq!(calls, 0);
    }
}

#[cfg(test)]
mod folder_size_headless_tests {
    use super::*;

    #[test]
    fn folder_size_command_requires_the_launcher_interface() {
        let original = Action {
            label: "Open Folder Size".into(),
            desc: String::new(),
            action: "foldersize:open".into(),
            args: None,
        };
        let mut external_calls = 0;
        let error = execute_with_external(
            Command::Dialog(DialogCommand::FolderSize),
            &original,
            &mut |_, _| {
                external_calls += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Folder Size requires the launcher interface"
        );
        assert_eq!(external_calls, 0);
    }
}

#[cfg(test)]
mod file_lock_headless_tests {
    use super::*;
    use crate::actions::Action;

    #[test]
    fn file_lock_ui_route_requires_the_launcher_without_external_fallback() {
        let action = Action {
            label: "Inspect File Users".into(),
            desc: String::new(),
            action: "filelock:open".into(),
            args: Some(r"C:\Users\Jay\file.txt".into()),
        };
        let mut external_calls = 0;
        let error = execute_with_external(
            Command::Dialog(DialogCommand::FileLock {
                path: Some(std::path::PathBuf::from(r"C:\Users\Jay\file.txt")),
            }),
            &action,
            &mut |_, _| {
                external_calls += 1;
                Ok(())
            },
        )
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            "File Lock Inspector requires the launcher interface"
        );
        assert_eq!(external_calls, 0);
    }
}

#[cfg(test)]
mod date_time_studio_headless_tests {
    use super::*;

    #[test]
    fn date_time_studio_requires_the_launcher_interface_without_external_fallback() {
        let original = Action {
            label: "Date & Time Studio".into(),
            desc: String::new(),
            action: "date:studio".into(),
            args: None,
        };
        let mut calls = 0;
        let error = execute_with_external(
            Command::Dialog(DialogCommand::DateTimeStudio),
            &original,
            &mut |_, _| {
                calls += 1;
                Ok(())
            },
        )
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            "Date & Time Studio requires the launcher interface"
        );
        assert_eq!(calls, 0);
    }
}

#[cfg(test)]
mod diagram_studio_headless_tests {
    use super::*;

    #[test]
    fn diagram_studio_requires_the_launcher_interface_without_external_fallback() {
        let original = Action {
            label: "Diagram Studio".into(),
            desc: String::new(),
            action: "diagram:studio".into(),
            args: None,
        };
        let mut calls = 0;
        let error = execute_with_external(
            Command::Dialog(DialogCommand::DiagramStudio),
            &original,
            &mut |_, _| {
                calls += 1;
                Ok(())
            },
        )
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            "Diagram Studio requires the launcher interface"
        );
        assert_eq!(calls, 0);
    }
}

#[cfg(test)]
mod qr_headless_tests {
    use super::*;
    #[test]
    fn qr_headless_rejects_without_external_execution() {
        let original = Action {
            label: String::new(),
            desc: String::new(),
            action: "qr:open".into(),
            args: Some("secret".into()),
        };
        let mut calls = 0;
        let error = execute_with_external(
            Command::Dialog(DialogCommand::Qr {
                initial_text: original.args.clone(),
            }),
            &original,
            &mut |_, _| {
                calls += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(calls, 0);
        assert!(
            error
                .to_string()
                .contains("requires the launcher interface")
        );
        assert!(!error.to_string().contains("secret"));
    }
}

#[cfg(test)]
mod zip_extractor_headless_tests {
    use super::*;

    #[test]
    fn zip_command_refuses_headless_without_external_launch() {
        let original = Action {
            label: String::new(),
            desc: String::new(),
            action: "zip:open".into(),
            args: None,
        };
        let mut calls = 0;
        let error = execute_with_external(
            Command::ZipExtractor(crate::commands::ZipExtractorCommand::Open),
            &original,
            &mut |_, _| {
                calls += 1;
                Ok(())
            },
        )
        .expect_err("ZIP extraction requires the launcher interface");
        assert_eq!(calls, 0);
        assert!(
            error
                .to_string()
                .contains("requires the launcher interface")
        );
    }
}

#[cfg(test)]
mod markdown_studio_headless_tests {
    use super::*;

    #[test]
    fn markdown_studio_requires_the_launcher_interface_without_external_fallback() {
        let original = Action {
            label: "Markdown Studio".into(),
            desc: String::new(),
            action: "markdown:studio".into(),
            args: None,
        };
        let mut calls = 0;
        let error = execute_with_external(
            Command::Dialog(DialogCommand::MarkdownStudio),
            &original,
            &mut |_, _| {
                calls += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Markdown Studio requires the launcher interface"
        );
        assert_eq!(calls, 0);
    }
}

#[cfg(test)]
mod password_headless_tests {
    use super::*;
    #[test]
    fn password_headless_uses_the_protected_writer_for_saved_queries() {
        use crate::plugin::Plugin;
        use crate::plugins::random::RandomPlugin;

        let action = RandomPlugin::from_seed(7).search("rand pw 12").pop().unwrap();
        let Command::Clipboard(command) = crate::commands::parse_action(&action).unwrap() else {
            panic!("expected a typed clipboard command");
        };
        execute_clipboard_with_password_copy(command.clone(), |result| {
            assert_eq!(result.expose().len(), 12);
            assert!(result.expose().bytes().all(|byte| byte.is_ascii_alphanumeric()));
            Ok(CopyStatus::AcceptedAndPersisted)
        })
        .unwrap();

        let mut attempted = None;
        let error = execute_clipboard_with_password_copy(command, |result| {
            attempted = Some(result.id());
            Err(ClipboardError::Busy)
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "The clipboard is busy.");
        let rejected = error.downcast::<RejectedSecretCopy>().unwrap();
        assert_eq!(Some(rejected.result_id()), attempted);
        assert_eq!(format!("{rejected:?}"), "RejectedSecretCopy { error: Busy, .. }");
    }
}
