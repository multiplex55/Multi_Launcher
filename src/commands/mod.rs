//! Owned command-domain model and the single side-effect-free action parser.

mod bus;
mod error;
pub(crate) mod headless;
mod host;
mod model;
mod outcome;
mod parser;

pub mod handlers;

pub use bus::{CommandBus, LauncherRunPreferences, normalize_outcome_for_root_policy};
pub use headless::{execute_keys, execute_keys_checked, execute_media, execute_task_manager};
pub use error::CommandError;
pub use host::{
    BatchRenameCommandHost, CalendarCommandHost, ClipboardModifyCommandHost,
    ClipboardModifyUndoSubmission, ColorPickCommandHost, CommandHost, CropCommandHost,
    DataCommandHost, DialogCommandHost, DiffCommandHost, ExternalCommandHost,
    FileSearchCommandHost, HeadlessCommandHost, HotFolderCommandHost, JsonUtilityCommandHost,
    LauncherCommandHost, MouseGestureCommandHost, MultiManagerCommandHost, NoteCommandHost,
    OcrCommandHost, PinboardCommandHost, RadialCommandHost, RecordingCommandHost,
    ScreenDrawCommandHost, ScreenshotCommandHost, ScreenshotCommandResult,
    SearchReplaceCommandHost, SnippetPromptIntent, TableUtilityCommandHost, TodoCommandHost,
    XmlToolkitCommandHost,
};
pub use model::*;
pub use outcome::*;
pub(crate) use parser::parse_mouse_wire;
pub use parser::{parse_action, parse_command};
