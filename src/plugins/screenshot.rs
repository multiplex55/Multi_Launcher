use crate::actions::Action;
use crate::plugin::Plugin;
use crate::settings::Settings;
use eframe::egui;
use rfd::FileDialog;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Return the directory used to store screenshots.
///
/// The path is loaded from `settings.json` if available. When no directory is
/// configured, a `MultiLauncher_Screenshots` folder in the current working
/// directory is used.
pub fn screenshot_dir() -> PathBuf {
    if let Ok(s) = Settings::load("settings.json")
        && let Some(dir) = s.screenshot_dir
    {
        return PathBuf::from(dir);
    }
    std::env::current_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("MultiLauncher_Screenshots")
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize, Clone)]
pub struct ScreenshotPluginSettings {
    pub screenshot_dir: String,
    pub screenshot_save_file: bool,
    pub screenshot_auto_save: bool,
    pub screenshot_use_editor: bool,
}

impl Default for ScreenshotPluginSettings {
    fn default() -> Self {
        Self {
            screenshot_dir: screenshot_dir().to_string_lossy().to_string(),
            screenshot_save_file: true,
            screenshot_auto_save: true,
            screenshot_use_editor: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScreenshotLaunchOutcome {
    Completed,
    Cancelled,
}

/// Deliver a raw capture when the Screenshot Editor is disabled.
pub fn deliver_without_editor(
    image: image::RgbaImage,
    destination: crate::commands::ScreenshotDestination,
    save_clipboard_file: bool,
    directory: impl FnOnce() -> PathBuf,
) -> anyhow::Result<()> {
    deliver_without_editor_using(
        &image,
        destination,
        save_clipboard_file,
        |image| {
            let mut clipboard = arboard::Clipboard::new()?;
            clipboard.set_image(arboard::ImageData {
                width: image.width() as usize,
                height: image.height() as usize,
                bytes: std::borrow::Cow::Borrowed(image.as_raw()),
            })?;
            Ok(())
        },
        |image| {
            let dir = directory();
            std::fs::create_dir_all(&dir)?;
            let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
            let path = dir.join(format!("multi_launcher_{timestamp}.png"));
            image.save(&path)?;
            Ok(path)
        },
        |path| open::that(path).map_err(Into::into),
    )
}

fn deliver_without_editor_using(
    image: &image::RgbaImage,
    destination: crate::commands::ScreenshotDestination,
    save_clipboard_file: bool,
    copy: impl FnOnce(&image::RgbaImage) -> anyhow::Result<()>,
    save: impl FnOnce(&image::RgbaImage) -> anyhow::Result<PathBuf>,
    open_file: impl FnOnce(&std::path::Path) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    use crate::commands::ScreenshotDestination;

    match destination {
        ScreenshotDestination::Clipboard => {
            copy(image)?;
            if save_clipboard_file {
                save(image)?;
            }
        }
        ScreenshotDestination::Editor => {
            let path = save(image)?;
            open_file(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod delivery_tests {
    use super::deliver_without_editor_using;
    use crate::commands::ScreenshotDestination::{Clipboard, Editor};
    use std::{cell::RefCell, path::PathBuf};

    #[test]
    fn screenshot_raw_delivery_orders_clipboard_and_file_effects() {
        let image = image::RgbaImage::from_pixel(2, 1, image::Rgba([10, 20, 30, 40]));
        let path = PathBuf::from("captured.png");
        for (destination, save_clipboard_file, copy_fails, expected) in [
            (Clipboard, false, false, &["copy"][..]),
            (Clipboard, true, false, &["copy", "save"][..]),
            (Clipboard, true, true, &["copy"][..]),
            (Editor, false, false, &["save", "open"][..]),
        ] {
            let effects = RefCell::new(Vec::new());
            let result = deliver_without_editor_using(
                &image,
                destination,
                save_clipboard_file,
                |copied| {
                    assert_eq!(copied, &image);
                    effects.borrow_mut().push("copy");
                    anyhow::ensure!(!copy_fails, "fixture clipboard refused the write");
                    Ok(())
                },
                |saved| {
                    assert_eq!(saved, &image);
                    effects.borrow_mut().push("save");
                    Ok(path.clone())
                },
                |opened| {
                    assert_eq!(opened, path.as_path());
                    effects.borrow_mut().push("open");
                    Ok(())
                },
            );
            assert_eq!(result.is_err(), copy_fails);
            assert_eq!(effects.into_inner(), expected);
        }
    }
}

pub fn launch_editor(
    app: &mut crate::gui::LauncherApp,
    mode: crate::actions::screenshot::Mode,
    clip: bool,
    tool: crate::gui::MarkupTool,
) -> anyhow::Result<ScreenshotLaunchOutcome> {
    let img = match crate::actions::screenshot::capture_raw(mode) {
        Ok(img) => img,
        Err(err) if crate::actions::screenshot::is_cancel_or_timeout(&err) => {
            return Ok(ScreenshotLaunchOutcome::Cancelled);
        }
        Err(err) => return Err(err),
    };
    deliver_captured_image(app, img, clip, tool)
}

/// Applies screenshot destination settings after pixel acquisition has
/// completed. Delayed capture calls this only on the GUI thread and only for
/// the still-current request generation.
pub(crate) fn deliver_captured_image(
    app: &mut crate::gui::LauncherApp,
    img: image::RgbaImage,
    clip: bool,
    tool: crate::gui::MarkupTool,
) -> anyhow::Result<ScreenshotLaunchOutcome> {
    use crate::commands::ScreenshotDestination;

    if app.get_screenshot_use_editor() {
        app.open_screenshot_editor(img, clip, tool);
    } else {
        let destination = if clip {
            ScreenshotDestination::Clipboard
        } else {
            ScreenshotDestination::Editor
        };
        deliver_without_editor(
            img,
            destination,
            app.get_screenshot_save_file(),
            screenshot_dir,
        )?;
    }
    Ok(ScreenshotLaunchOutcome::Completed)
}

pub struct ScreenshotPlugin;

impl Plugin for ScreenshotPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        let Some(suffix) = crate::common::strip_prefix_ci(query.trim(), "ss") else {
            return Vec::new();
        };
        let suffix = suffix.trim();
        let mut tokens = suffix.split_whitespace();
        match tokens.next() {
            Some(command) if command.eq_ignore_ascii_case("cancel") => {
                return if tokens.next().is_none() {
                    vec![Action {
                        label: "Cancel delayed screenshot".into(),
                        desc: "Screenshot".into(),
                        action: "screenshot:cancel".into(),
                        args: None,
                    }]
                } else {
                    Vec::new()
                };
            }
            Some(command) if command.eq_ignore_ascii_case("delay") => {
                let delay = match tokens.next() {
                    None => None,
                    Some("3") => Some(("3", "3 seconds")),
                    Some("5") => Some(("5", "5 seconds")),
                    Some("10") => Some(("10", "10 seconds")),
                    Some(_) => return Vec::new(),
                };
                if tokens.next().is_some() {
                    return Vec::new();
                }
                return delayed_actions(delay);
            }
            _ => {}
        }
        let mut actions = vec![
            Action {
                label: "Screenshot active window".into(),
                desc: "Screenshot".into(),
                action: "screenshot:window".into(),
                args: None,
            },
            Action {
                label: "Screenshot region".into(),
                desc: "Screenshot".into(),
                action: "screenshot:region".into(),
                args: None,
            },
            Action {
                label: "Screenshot region (markup pen)".into(),
                desc: "Screenshot".into(),
                action: "screenshot:region_markup".into(),
                args: None,
            },
            Action {
                label: "Screenshot desktop".into(),
                desc: "Screenshot".into(),
                action: "screenshot:desktop".into(),
                args: None,
            },
            Action {
                label: "Screenshot active window to clipboard".into(),
                desc: "Screenshot".into(),
                action: "screenshot:window_clip".into(),
                args: None,
            },
            Action {
                label: "Screenshot region to clipboard".into(),
                desc: "Screenshot".into(),
                action: "screenshot:region_clip".into(),
                args: None,
            },
            Action {
                label: "Screenshot desktop to clipboard".into(),
                desc: "Screenshot".into(),
                action: "screenshot:desktop_clip".into(),
                args: None,
            },
        ];
        actions.extend(delayed_actions(None));
        actions.push(Action {
            label: "Cancel delayed screenshot".into(),
            desc: "Screenshot".into(),
            action: "screenshot:cancel".into(),
            args: None,
        });
        actions
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Take screenshots with optional editor (prefix: `ss`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "shot".into(),
                desc: "Screenshot".into(),
                action: "query:ss ".into(),
                args: None,
            },
            Action {
                label: "shot clip".into(),
                desc: "Screenshot".into(),
                action: "query:ss clip".into(),
                args: None,
            },
            Action {
                label: "shot region markup".into(),
                desc: "Screenshot".into(),
                action: "screenshot:region_markup".into(),
                args: None,
            },
            Action {
                label: "shot delay".into(),
                desc: "Screenshot".into(),
                action: "query:ss delay".into(),
                args: None,
            },
            Action {
                label: "shot cancel".into(),
                desc: "Screenshot".into(),
                action: "query:ss cancel".into(),
                args: None,
            },
        ]
    }

    fn default_settings(&self) -> Option<serde_json::Value> {
        serde_json::to_value(ScreenshotPluginSettings::default()).ok()
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, value: &mut serde_json::Value) {
        let mut cfg: ScreenshotPluginSettings =
            serde_json::from_value(value.clone()).unwrap_or_default();
        ui.label("Screenshot directory");
        let response = ui.add(
            egui::TextEdit::singleline(&mut cfg.screenshot_dir).desired_width(ui.available_width()),
        );
        crate::settings_editor::render::observe_scoped_settings_navigation_response(
            ui,
            &response,
            "plugin.screenshot.directory",
            crate::gui::jump_mode::TargetKind::TextEntry,
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button("Browse").clicked()
                && let Some(dir) = FileDialog::new().pick_folder()
            {
                cfg.screenshot_dir = dir.display().to_string();
            }
        });
        let response = ui.checkbox(
            &mut cfg.screenshot_save_file,
            "Save file when copying screenshot",
        );
        crate::settings_editor::render::observe_scoped_settings_navigation_response(
            ui,
            &response,
            "plugin.screenshot.save_file",
            crate::gui::jump_mode::TargetKind::Checkbox,
        );
        let response = ui.checkbox(&mut cfg.screenshot_use_editor, "Enable screenshot editor");
        crate::settings_editor::render::observe_scoped_settings_navigation_response(
            ui,
            &response,
            "plugin.screenshot.use_editor",
            crate::gui::jump_mode::TargetKind::Checkbox,
        );
        let response = ui.checkbox(&mut cfg.screenshot_auto_save, "Auto-save after editing");
        crate::settings_editor::render::observe_scoped_settings_navigation_response(
            ui,
            &response,
            "plugin.screenshot.auto_save",
            crate::gui::jump_mode::TargetKind::Checkbox,
        );
        if let Ok(v) = serde_json::to_value(&cfg) {
            *value = v;
        }
    }
}

fn delayed_actions(delay: Option<(&str, &str)>) -> Vec<Action> {
    const DELAYS: [(&str, &str); 3] =
        [("3", "3 seconds"), ("5", "5 seconds"), ("10", "10 seconds")];
    const CAPTURES: [(&str, &str); 7] = [
        ("window", "active window"),
        ("region", "region"),
        ("region_markup", "region (markup pen)"),
        ("desktop", "desktop"),
        ("window_clip", "active window to clipboard"),
        ("region_clip", "region to clipboard"),
        ("desktop_clip", "desktop to clipboard"),
    ];
    let delays: Vec<(&str, &str)> = match delay {
        Some(delay) => vec![delay],
        None => DELAYS.to_vec(),
    };
    delays
        .iter()
        .flat_map(|(wire_delay, description)| {
            CAPTURES.iter().map(move |(capture, label)| Action {
                label: format!("Screenshot {label} in {description}"),
                desc: "Screenshot".into(),
                action: format!("screenshot:delay:{wire_delay}:{capture}"),
                args: None,
            })
        })
        .collect()
}
