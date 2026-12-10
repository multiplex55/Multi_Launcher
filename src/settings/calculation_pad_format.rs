//! Checked persistence for Calculation Pad result formatting.
use super::*;
use crate::settings::{
    CalculationPadDisplayPreferences, CalculationPadExactMode, CalculationPadNumberMode,
};
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalculationPadResultFormat {
    pub number_mode: CalculationPadNumberMode,
    pub exact_mode: CalculationPadExactMode,
    pub decimal_places: u8,
    pub group_digits: bool,
    pub percent: bool,
}
impl From<CalculationPadDisplayPreferences> for CalculationPadResultFormat {
    fn from(value: CalculationPadDisplayPreferences) -> Self {
        Self {
            number_mode: value.number_mode,
            exact_mode: value.exact_mode,
            decimal_places: value.decimal_places,
            group_digits: value.group_digits,
            percent: value.percent,
        }
    }
}

/// The Calculation Pad source-editor preferences owned by source presentation.
///
/// Keeping this projection separate from result formatting lets each editor
/// save update only its own keys while merging concurrent changes to the other
/// Calculation Pad display preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalculationPadSourceDisplay {
    pub line_numbers: bool,
    pub word_wrap: bool,
}

/// The source-pane split whose saved ratio is being edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalculationPadSplitAxis {
    Wide,
    Stacked,
}

impl CalculationPadSplitAxis {
    fn key(self) -> &'static str {
        match self {
            Self::Wide => "wide_source_ratio",
            Self::Stacked => "stacked_source_ratio",
        }
    }

    fn ratio(self, display: CalculationPadDisplayPreferences) -> f32 {
        match self {
            Self::Wide => display.wide_source_ratio,
            Self::Stacked => display.stacked_source_ratio,
        }
    }
}

impl From<CalculationPadDisplayPreferences> for CalculationPadSourceDisplay {
    fn from(value: CalculationPadDisplayPreferences) -> Self {
        Self {
            line_numbers: value.line_numbers,
            word_wrap: value.word_wrap,
        }
    }
}

/// Whether the Calculation Pad View menu shows document resource usage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalculationPadDocumentUsage {
    pub show_document_usage: bool,
}

impl From<CalculationPadDisplayPreferences> for CalculationPadDocumentUsage {
    fn from(value: CalculationPadDisplayPreferences) -> Self {
        Self {
            show_document_usage: value.show_document_usage,
        }
    }
}

/// Whether Calculation Pad shows the active call's parameter hint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalculationPadParameterHints {
    pub enabled: bool,
}

impl From<CalculationPadDisplayPreferences> for CalculationPadParameterHints {
    fn from(value: CalculationPadDisplayPreferences) -> Self {
        Self {
            enabled: value.parameter_hints,
        }
    }
}

/// Whether Calculation Pad offers source completions while editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalculationPadCompletion {
    pub enabled: bool,
}

impl From<CalculationPadDisplayPreferences> for CalculationPadCompletion {
    fn from(value: CalculationPadDisplayPreferences) -> Self {
        Self {
            enabled: value.completion,
        }
    }
}

/// Whether Calculation Pad inserts matching delimiters around typed selections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalculationPadAutoCloseDelimiters {
    pub enabled: bool,
}

impl From<CalculationPadDisplayPreferences> for CalculationPadAutoCloseDelimiters {
    fn from(value: CalculationPadDisplayPreferences) -> Self {
        Self {
            enabled: value.auto_close_delimiters,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadFormatSnapshot {
    pub display: CalculationPadDisplayPreferences,
    path: PathBuf,
    raw: Option<String>,
    owned: Option<[Option<String>; 5]>,
    positional: bool,
}
const FORMAT_KEYS: [&str; 5] = [
    "number_mode",
    "exact_mode",
    "decimal_places",
    "group_digits",
    "percent",
];
fn same_baseline(
    expected: &CalculationPadFormatSnapshot,
    actual: &CalculationPadFormatSnapshot,
) -> bool {
    expected.path == actual.path
        && expected.positional == actual.positional
        && CalculationPadResultFormat::from(expected.display)
            == CalculationPadResultFormat::from(actual.display)
        && match (&expected.owned, &actual.owned) {
            (Some(left), Some(right)) => left == right,
            (None, None) => expected.raw == actual.raw,
            _ => false,
        }
}
#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadFormatAcknowledgement {
    pub snapshot: CalculationPadFormatSnapshot,
    pub persisted: bool,
}
#[derive(Debug)]
pub enum CalculationPadFormatError {
    Canceled,
    Conflict,
    InvalidPrecision,
    Store(String),
    CommittedUnverified(String),
}
impl std::fmt::Display for CalculationPadFormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Canceled => f.write_str("Calculation Pad format save was canceled"),
            Self::Conflict => {
                f.write_str("Calculation Pad display settings changed; reload before saving")
            }
            Self::InvalidPrecision => f.write_str("Decimal places must be between 0 and 15"),
            Self::Store(error) => f.write_str(error),
            Self::CommittedUnverified(error) => write!(
                f,
                "Calculation Pad format was saved but could not be verified: {error}"
            ),
        }
    }
}
impl std::error::Error for CalculationPadFormatError {}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadSourceDisplaySnapshot {
    pub display: CalculationPadSourceDisplay,
    path: PathBuf,
    raw: Option<String>,
    owned: Option<[Option<String>; 2]>,
    positional: bool,
}

/// Checked baseline for one Calculation Pad source-pane split ratio.
#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadSplitSnapshot {
    pub axis: CalculationPadSplitAxis,
    pub ratio: f32,
    path: PathBuf,
    raw: Option<String>,
    owned: Option<Option<String>>,
    positional: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct CalculationPadDisplayBooleanSnapshot {
    value: bool,
    path: PathBuf,
    raw: Option<String>,
    owned: Option<Option<String>>,
    positional: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadDocumentUsageSnapshot {
    pub display: CalculationPadDocumentUsage,
    baseline: CalculationPadDisplayBooleanSnapshot,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadParameterHintsSnapshot {
    pub display: CalculationPadParameterHints,
    baseline: CalculationPadDisplayBooleanSnapshot,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadCompletionSnapshot {
    pub display: CalculationPadCompletion,
    baseline: CalculationPadDisplayBooleanSnapshot,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadAutoCloseDelimitersSnapshot {
    pub display: CalculationPadAutoCloseDelimiters,
    baseline: CalculationPadDisplayBooleanSnapshot,
}

const SOURCE_DISPLAY_KEYS: [&str; 2] = ["line_numbers", "word_wrap"];
const DOCUMENT_USAGE_KEY: &str = "show_document_usage";
const PARAMETER_HINTS_KEY: &str = "parameter_hints";
const COMPLETION_KEY: &str = "completion";
const AUTO_CLOSE_DELIMITERS_KEY: &str = "auto_close_delimiters";

#[derive(Clone, Copy)]
enum CalculationPadDisplayBooleanField {
    DocumentUsage,
    ParameterHints,
    Completion,
    AutoCloseDelimiters,
}

impl CalculationPadDisplayBooleanField {
    fn key(self) -> &'static str {
        match self {
            Self::DocumentUsage => DOCUMENT_USAGE_KEY,
            Self::ParameterHints => PARAMETER_HINTS_KEY,
            Self::Completion => COMPLETION_KEY,
            Self::AutoCloseDelimiters => AUTO_CLOSE_DELIMITERS_KEY,
        }
    }

    fn value(self, display: CalculationPadDisplayPreferences) -> bool {
        match self {
            Self::DocumentUsage => display.show_document_usage,
            Self::ParameterHints => display.parameter_hints,
            Self::Completion => display.completion,
            Self::AutoCloseDelimiters => display.auto_close_delimiters,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::DocumentUsage => "Calculation Pad document usage visibility",
            Self::ParameterHints => "Calculation Pad parameter hints",
            Self::Completion => "Calculation Pad completion",
            Self::AutoCloseDelimiters => "Calculation Pad auto-close delimiters",
        }
    }
}

fn same_source_display_baseline(
    expected: &CalculationPadSourceDisplaySnapshot,
    actual: &CalculationPadSourceDisplaySnapshot,
) -> bool {
    expected.path == actual.path
        && expected.positional == actual.positional
        && expected.display == actual.display
        && match (&expected.owned, &actual.owned) {
            (Some(left), Some(right)) => left == right,
            (None, None) => expected.raw == actual.raw,
            _ => false,
        }
}

fn same_split_baseline(
    expected: &CalculationPadSplitSnapshot,
    actual: &CalculationPadSplitSnapshot,
) -> bool {
    expected.path == actual.path
        && expected.axis == actual.axis
        && expected.positional == actual.positional
        && expected.ratio == actual.ratio
        && match (&expected.owned, &actual.owned) {
            (Some(left), Some(right)) => left == right,
            (None, None) => expected.raw == actual.raw,
            _ => false,
        }
}

fn same_display_boolean_baseline(
    expected: &CalculationPadDisplayBooleanSnapshot,
    actual: &CalculationPadDisplayBooleanSnapshot,
) -> bool {
    expected.path == actual.path
        && expected.positional == actual.positional
        && expected.value == actual.value
        && match (&expected.owned, &actual.owned) {
            (Some(left), Some(right)) => left == right,
            (None, None) => expected.raw == actual.raw,
            _ => false,
        }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadSourceDisplayAcknowledgement {
    pub snapshot: CalculationPadSourceDisplaySnapshot,
    pub persisted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadSplitAcknowledgement {
    pub snapshot: CalculationPadSplitSnapshot,
    pub persisted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadDocumentUsageAcknowledgement {
    pub snapshot: CalculationPadDocumentUsageSnapshot,
    pub persisted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadParameterHintsAcknowledgement {
    pub snapshot: CalculationPadParameterHintsSnapshot,
    pub persisted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadCompletionAcknowledgement {
    pub snapshot: CalculationPadCompletionSnapshot,
    pub persisted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalculationPadAutoCloseDelimitersAcknowledgement {
    pub snapshot: CalculationPadAutoCloseDelimitersSnapshot,
    pub persisted: bool,
}

#[derive(Debug)]
pub enum CalculationPadSourceDisplayError {
    Canceled,
    Conflict,
    Store(String),
    CommittedUnverified(String),
}

impl std::fmt::Display for CalculationPadSourceDisplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Canceled => f.write_str("Calculation Pad source display save was canceled"),
            Self::Conflict => f.write_str(
                "Calculation Pad source display settings changed; reload before saving",
            ),
            Self::Store(error) => f.write_str(error),
            Self::CommittedUnverified(error) => write!(
                f,
                "Calculation Pad source display was saved but could not be verified: {error}"
            ),
        }
    }
}

impl std::error::Error for CalculationPadSourceDisplayError {}

#[derive(Debug)]
pub enum CalculationPadSplitError {
    Canceled,
    Conflict,
    InvalidRatio,
    Store(String),
    CommittedUnverified(String),
}

impl std::fmt::Display for CalculationPadSplitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Canceled => f.write_str("Calculation Pad split ratio save was canceled"),
            Self::Conflict => {
                f.write_str("Calculation Pad split ratio changed; reload before saving")
            }
            Self::InvalidRatio => f.write_str("Calculation Pad split ratio is outside its valid range"),
            Self::Store(error) => f.write_str(error),
            Self::CommittedUnverified(error) => write!(
                f,
                "Calculation Pad split ratio was saved but could not be verified: {error}"
            ),
        }
    }
}

impl std::error::Error for CalculationPadSplitError {}

#[derive(Debug)]
pub enum CalculationPadDocumentUsageError {
    Canceled,
    Conflict,
    Store(String),
    CommittedUnverified(String),
}

impl std::fmt::Display for CalculationPadDocumentUsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Canceled => {
                f.write_str("Calculation Pad document usage visibility save was canceled")
            }
            Self::Conflict => f.write_str(
                "Calculation Pad document usage visibility changed; reload before saving",
            ),
            Self::Store(error) => f.write_str(error),
            Self::CommittedUnverified(error) => write!(
                f,
                "Calculation Pad document usage visibility was saved but could not be verified: {error}"
            ),
        }
    }
}

impl std::error::Error for CalculationPadDocumentUsageError {}

#[derive(Debug)]
pub enum CalculationPadParameterHintsError {
    Canceled,
    Conflict,
    Store(String),
    CommittedUnverified(String),
}

impl std::fmt::Display for CalculationPadParameterHintsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Canceled => f.write_str("Calculation Pad parameter hints save was canceled"),
            Self::Conflict => f.write_str(
                "Calculation Pad parameter hints changed; reload before saving",
            ),
            Self::Store(error) => f.write_str(error),
            Self::CommittedUnverified(error) => write!(
                f,
                "Calculation Pad parameter hints were saved but could not be verified: {error}"
            ),
        }
    }
}

impl std::error::Error for CalculationPadParameterHintsError {}

#[derive(Debug)]
pub enum CalculationPadCompletionError {
    Canceled,
    Conflict,
    Store(String),
    CommittedUnverified(String),
}

impl std::fmt::Display for CalculationPadCompletionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Canceled => f.write_str("Calculation Pad completion save was canceled"),
            Self::Conflict => f.write_str(
                "Calculation Pad completion setting changed; reload before saving",
            ),
            Self::Store(error) => f.write_str(error),
            Self::CommittedUnverified(error) => write!(
                f,
                "Calculation Pad completion setting was saved but could not be verified: {error}"
            ),
        }
    }
}

impl std::error::Error for CalculationPadCompletionError {}

#[derive(Debug)]
pub enum CalculationPadAutoCloseDelimitersError {
    Canceled,
    Conflict,
    Store(String),
    CommittedUnverified(String),
}

impl std::fmt::Display for CalculationPadAutoCloseDelimitersError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Canceled => {
                f.write_str("Calculation Pad auto-close delimiters save was canceled")
            }
            Self::Conflict => f.write_str(
                "Calculation Pad auto-close delimiters setting changed; reload before saving",
            ),
            Self::Store(error) => f.write_str(error),
            Self::CommittedUnverified(error) => write!(
                f,
                "Calculation Pad auto-close delimiters setting was saved but could not be verified: {error}"
            ),
        }
    }
}

impl std::error::Error for CalculationPadAutoCloseDelimitersError {}

enum Root {
    Object(RawSettingsObject),
    Positional(Vec<Box<serde_json::value::RawValue>>),
}

#[derive(Debug)]
enum CheckedCommitError {
    Canceled,
    Conflict,
    Store(String),
    CommittedUnverified(String),
}

#[derive(Debug)]
enum DisplayBooleanSaveError {
    Canceled,
    Conflict,
    Store(String),
    CommittedUnverified(String),
}

impl From<CheckedCommitError> for DisplayBooleanSaveError {
    fn from(error: CheckedCommitError) -> Self {
        match error {
            CheckedCommitError::Canceled => Self::Canceled,
            CheckedCommitError::Conflict => Self::Conflict,
            CheckedCommitError::Store(error) => Self::Store(error),
            CheckedCommitError::CommittedUnverified(error) => Self::CommittedUnverified(error),
        }
    }
}

impl From<CheckedCommitError> for CalculationPadFormatError {
    fn from(error: CheckedCommitError) -> Self {
        match error {
            CheckedCommitError::Canceled => Self::Canceled,
            CheckedCommitError::Conflict => Self::Conflict,
            CheckedCommitError::Store(error) => Self::Store(error),
            CheckedCommitError::CommittedUnverified(error) => Self::CommittedUnverified(error),
        }
    }
}

impl From<CheckedCommitError> for CalculationPadSourceDisplayError {
    fn from(error: CheckedCommitError) -> Self {
        match error {
            CheckedCommitError::Canceled => Self::Canceled,
            CheckedCommitError::Conflict => Self::Conflict,
            CheckedCommitError::Store(error) => Self::Store(error),
            CheckedCommitError::CommittedUnverified(error) => Self::CommittedUnverified(error),
        }
    }
}

impl From<CheckedCommitError> for CalculationPadSplitError {
    fn from(error: CheckedCommitError) -> Self {
        match error {
            CheckedCommitError::Canceled => Self::Canceled,
            CheckedCommitError::Conflict => Self::Conflict,
            CheckedCommitError::Store(error) => Self::Store(error),
            CheckedCommitError::CommittedUnverified(error) => Self::CommittedUnverified(error),
        }
    }
}

impl From<DisplayBooleanSaveError> for CalculationPadDocumentUsageError {
    fn from(error: DisplayBooleanSaveError) -> Self {
        match error {
            DisplayBooleanSaveError::Canceled => Self::Canceled,
            DisplayBooleanSaveError::Conflict => Self::Conflict,
            DisplayBooleanSaveError::Store(error) => Self::Store(error),
            DisplayBooleanSaveError::CommittedUnverified(error) => Self::CommittedUnverified(error),
        }
    }
}

impl From<DisplayBooleanSaveError> for CalculationPadParameterHintsError {
    fn from(error: DisplayBooleanSaveError) -> Self {
        match error {
            DisplayBooleanSaveError::Canceled => Self::Canceled,
            DisplayBooleanSaveError::Conflict => Self::Conflict,
            DisplayBooleanSaveError::Store(error) => Self::Store(error),
            DisplayBooleanSaveError::CommittedUnverified(error) => Self::CommittedUnverified(error),
        }
    }
}

impl From<DisplayBooleanSaveError> for CalculationPadCompletionError {
    fn from(error: DisplayBooleanSaveError) -> Self {
        match error {
            DisplayBooleanSaveError::Canceled => Self::Canceled,
            DisplayBooleanSaveError::Conflict => Self::Conflict,
            DisplayBooleanSaveError::Store(error) => Self::Store(error),
            DisplayBooleanSaveError::CommittedUnverified(error) => Self::CommittedUnverified(error),
        }
    }
}

impl From<DisplayBooleanSaveError> for CalculationPadAutoCloseDelimitersError {
    fn from(error: DisplayBooleanSaveError) -> Self {
        match error {
            DisplayBooleanSaveError::Canceled => Self::Canceled,
            DisplayBooleanSaveError::Conflict => Self::Conflict,
            DisplayBooleanSaveError::Store(error) => Self::Store(error),
            DisplayBooleanSaveError::CommittedUnverified(error) => {
                Self::CommittedUnverified(error)
            }
        }
    }
}

fn serialize_display_group(
    root: &mut Root,
    position: usize,
    fields: &[(String, Box<serde_json::value::RawValue>)],
    group: Box<serde_json::value::RawValue>,
) -> anyhow::Result<Vec<u8>> {
    match root {
        Root::Object(map) => {
            map.insert("calculation_pad_display".into(), group);
        }
        Root::Positional(values) => {
            while values.len() <= position {
                values.push(fields[values.len()].1.clone());
            }
            values[position] = group;
        }
    }
    match root {
        Root::Object(map) => Ok(serde_json::to_vec(map)?),
        Root::Positional(values) => Ok(serde_json::to_vec(values)?),
    }
}

fn commit_checked_candidate(
    path: &Path,
    original_bytes: &Option<Vec<u8>>,
    candidate: &[u8],
    token: Option<&SettingsBooleanSaveToken>,
    active: impl Fn() -> bool,
    superseded_message: &'static str,
) -> Result<(), CheckedCommitError> {
    let claimed = std::cell::Cell::new(false);
    let canceled = std::cell::Cell::new(false);
    let conflict = std::cell::Cell::new(false);
    let final_check = || {
        if !active() || (!claimed.get() && token.is_some_and(|t| !t.begin_irrevocable_commit())) {
            canceled.set(true);
            return false;
        }
        claimed.set(true);
        if !active() {
            canceled.set(true);
            return false;
        }
        if source(path).ok().as_ref() != Some(original_bytes) {
            conflict.set(true);
            return false;
        }
        true
    };
    let result: anyhow::Result<()> = if original_bytes.is_some() {
        crate::common::atomic_file::save_atomic_if(path, candidate, final_check)
    } else {
        (|| {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let mut staged = tempfile::NamedTempFile::new_in(parent)?;
            staged.write_all(candidate)?;
            staged.flush()?;
            staged.as_file().sync_all()?;
            anyhow::ensure!(final_check(), "{}", superseded_message);
            staged.persist_noclobber(path).map_err(|e| e.error)?;
            Ok(())
        })()
    };
    if let Err(error) = result {
        if canceled.get() {
            return Err(CheckedCommitError::Canceled);
        }
        if conflict.get() || source(path).ok().as_ref() != Some(original_bytes) {
            return Err(CheckedCommitError::Conflict);
        }
        return Err(CheckedCommitError::Store(error.to_string()));
    }
    if source(path).ok().flatten().as_deref() != Some(candidate) {
        return Err(CheckedCommitError::CommittedUnverified(
            "Settings readback differs or is unavailable".into(),
        ));
    }
    Ok(())
}

fn source(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn parse_root(bytes: Option<&[u8]>) -> anyhow::Result<Root> {
    match bytes {
        None => Ok(Root::Object(RawSettingsObject::new())),
        Some(v) if v.iter().all(u8::is_ascii_whitespace) => {
            Ok(Root::Object(RawSettingsObject::new()))
        }
        Some(v) if v.iter().copied().find(|b| !b.is_ascii_whitespace()) == Some(b'[') => {
            Ok(Root::Positional(serde_json::from_slice(v)?))
        }
        Some(v) => Ok(Root::Object(super::omni_preferences::unique_object(
            std::str::from_utf8(v)?,
        )?)),
    }
}
fn inspect(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &Root,
) -> anyhow::Result<(
    CalculationPadFormatSnapshot,
    usize,
    Vec<(String, Box<serde_json::value::RawValue>)>,
)> {
    let settings = parse_effective_settings(path, bytes.unwrap_or_default())?;
    let fields = super::omni_preferences::ordered_fields(&settings)?;
    let position = fields
        .iter()
        .position(|(key, _)| key == "calculation_pad_display")
        .ok_or_else(|| anyhow::anyhow!("Settings schema has no Calculation Pad display"))?;
    let raw = match root {
        Root::Object(map) => map.get("calculation_pad_display"),
        Root::Positional(values) => values.get(position),
    }
    .map(|v| v.get().to_owned());
    let owned = match &raw {
        None => Some(std::array::from_fn(|_| None)),
        Some(raw) => super::omni_preferences::unique_object(raw)
            .ok()
            .map(|object| {
                std::array::from_fn(|index| {
                    object
                        .get(FORMAT_KEYS[index])
                        .map(|value| value.get().to_owned())
                })
            }),
    };
    Ok((
        CalculationPadFormatSnapshot {
            display: settings.calculation_pad_display,
            path: path.to_owned(),
            raw,
            owned,
            positional: matches!(root, Root::Positional(_)),
        },
        position,
        fields,
    ))
}

fn inspect_source_display(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &Root,
) -> anyhow::Result<(
    CalculationPadSourceDisplaySnapshot,
    usize,
    Vec<(String, Box<serde_json::value::RawValue>)>,
)> {
    let (format_snapshot, position, fields) = inspect(path, bytes, root)?;
    let owned = match &format_snapshot.raw {
        None => Some(std::array::from_fn(|_| None)),
        Some(raw) => super::omni_preferences::unique_object(raw)
            .ok()
            .map(|object| {
                std::array::from_fn(|index| {
                    object
                        .get(SOURCE_DISPLAY_KEYS[index])
                        .map(|value| value.get().to_owned())
                })
            }),
    };
    Ok((
        CalculationPadSourceDisplaySnapshot {
            display: CalculationPadSourceDisplay::from(format_snapshot.display),
            path: format_snapshot.path,
            raw: format_snapshot.raw,
            owned,
            positional: format_snapshot.positional,
        },
        position,
        fields,
    ))
}

fn inspect_split(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &Root,
    axis: CalculationPadSplitAxis,
) -> anyhow::Result<(
    CalculationPadSplitSnapshot,
    usize,
    Vec<(String, Box<serde_json::value::RawValue>)>,
)> {
    let (format_snapshot, position, fields) = inspect(path, bytes, root)?;
    let owned = match &format_snapshot.raw {
        None => Some(None),
        Some(raw) => super::omni_preferences::unique_object(raw)
            .ok()
            .map(|object| {
                object
                    .get(axis.key())
                    .map(|value| value.get().to_owned())
            }),
    };
    Ok((
        CalculationPadSplitSnapshot {
            axis,
            ratio: axis.ratio(format_snapshot.display),
            path: format_snapshot.path,
            raw: format_snapshot.raw,
            owned,
            positional: format_snapshot.positional,
        },
        position,
        fields,
    ))
}

fn inspect_display_boolean(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &Root,
    field: CalculationPadDisplayBooleanField,
) -> anyhow::Result<(CalculationPadDisplayBooleanSnapshot, usize, Vec<(String, Box<serde_json::value::RawValue>)>)> {
    let (format_snapshot, position, fields) = inspect(path, bytes, root)?;
    let owned = match &format_snapshot.raw {
        None => Some(None),
        Some(raw) => super::omni_preferences::unique_object(raw)
            .ok()
            .map(|object| {
                object
                    .get(field.key())
                    .map(|value| value.get().to_owned())
            }),
    };
    Ok((
        CalculationPadDisplayBooleanSnapshot {
            value: field.value(format_snapshot.display),
            path: format_snapshot.path,
            raw: format_snapshot.raw,
            owned,
            positional: format_snapshot.positional,
        },
        position,
        fields,
    ))
}

fn inspect_document_usage(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &Root,
) -> anyhow::Result<(
    CalculationPadDocumentUsageSnapshot,
    usize,
    Vec<(String, Box<serde_json::value::RawValue>)>,
)> {
    let (baseline, position, fields) = inspect_display_boolean(
        path,
        bytes,
        root,
        CalculationPadDisplayBooleanField::DocumentUsage,
    )?;
    Ok((
        CalculationPadDocumentUsageSnapshot {
            display: CalculationPadDocumentUsage {
                show_document_usage: baseline.value,
            },
            baseline,
        },
        position,
        fields,
    ))
}

fn inspect_parameter_hints(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &Root,
) -> anyhow::Result<(
    CalculationPadParameterHintsSnapshot,
    usize,
    Vec<(String, Box<serde_json::value::RawValue>)>,
)> {
    let (baseline, position, fields) = inspect_display_boolean(
        path,
        bytes,
        root,
        CalculationPadDisplayBooleanField::ParameterHints,
    )?;
    Ok((
        CalculationPadParameterHintsSnapshot {
            display: CalculationPadParameterHints {
                enabled: baseline.value,
            },
            baseline,
        },
        position,
        fields,
    ))
}

fn inspect_completion(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &Root,
) -> anyhow::Result<(
    CalculationPadCompletionSnapshot,
    usize,
    Vec<(String, Box<serde_json::value::RawValue>)>,
)> {
    let (baseline, position, fields) = inspect_display_boolean(
        path,
        bytes,
        root,
        CalculationPadDisplayBooleanField::Completion,
    )?;
    Ok((
        CalculationPadCompletionSnapshot {
            display: CalculationPadCompletion {
                enabled: baseline.value,
            },
            baseline,
        },
        position,
        fields,
    ))
}

fn inspect_auto_close_delimiters(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &Root,
) -> anyhow::Result<(
    CalculationPadAutoCloseDelimitersSnapshot,
    usize,
    Vec<(String, Box<serde_json::value::RawValue>)>,
)> {
    let (baseline, position, fields) = inspect_display_boolean(
        path,
        bytes,
        root,
        CalculationPadDisplayBooleanField::AutoCloseDelimiters,
    )?;
    Ok((
        CalculationPadAutoCloseDelimitersSnapshot {
            display: CalculationPadAutoCloseDelimiters {
                enabled: baseline.value,
            },
            baseline,
        },
        position,
        fields,
    ))
}

impl Settings {
    pub fn calculation_pad_format_snapshot(
        path: impl AsRef<Path>,
    ) -> Result<CalculationPadFormatSnapshot, CalculationPadFormatError> {
        let path = path.as_ref();
        let _guard = transaction_guard();
        let bytes = source(path).map_err(|e| CalculationPadFormatError::Store(e.to_string()))?;
        let root = parse_root(bytes.as_deref())
            .map_err(|e| CalculationPadFormatError::Store(e.to_string()))?;
        inspect(path, bytes.as_deref(), &root)
            .map(|v| v.0)
            .map_err(|e| CalculationPadFormatError::Store(e.to_string()))
    }
    pub fn save_calculation_pad_format_checked(
        path: impl AsRef<Path>,
        baseline: &CalculationPadFormatSnapshot,
        desired: CalculationPadResultFormat,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadFormatAcknowledgement, CalculationPadFormatError> {
        save(path.as_ref(), baseline, desired, None, current)
    }

    pub fn calculation_pad_source_display_snapshot(
        path: impl AsRef<Path>,
    ) -> Result<CalculationPadSourceDisplaySnapshot, CalculationPadSourceDisplayError> {
        let path = path.as_ref();
        let _guard = transaction_guard();
        let bytes = source(path)
            .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?;
        let root = parse_root(bytes.as_deref())
            .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?;
        inspect_source_display(path, bytes.as_deref(), &root)
            .map(|v| v.0)
            .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))
    }

    pub fn save_calculation_pad_source_display_checked(
        path: impl AsRef<Path>,
        baseline: &CalculationPadSourceDisplaySnapshot,
        desired: CalculationPadSourceDisplay,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadSourceDisplayAcknowledgement, CalculationPadSourceDisplayError> {
        save_source_display(path.as_ref(), baseline, desired, None, current)
    }

    pub fn calculation_pad_split_snapshot(
        path: impl AsRef<Path>,
        axis: CalculationPadSplitAxis,
    ) -> Result<CalculationPadSplitSnapshot, CalculationPadSplitError> {
        let path = path.as_ref();
        let _guard = transaction_guard();
        let bytes = source(path).map_err(|error| CalculationPadSplitError::Store(error.to_string()))?;
        let root = parse_root(bytes.as_deref())
            .map_err(|error| CalculationPadSplitError::Store(error.to_string()))?;
        inspect_split(path, bytes.as_deref(), &root, axis)
            .map(|value| value.0)
            .map_err(|error| CalculationPadSplitError::Store(error.to_string()))
    }

    pub fn save_calculation_pad_split_checked(
        path: impl AsRef<Path>,
        baseline: &CalculationPadSplitSnapshot,
        desired_ratio: f32,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadSplitAcknowledgement, CalculationPadSplitError> {
        save_split(path.as_ref(), baseline, desired_ratio, None, current)
    }

    pub fn calculation_pad_document_usage_snapshot(
        path: impl AsRef<Path>,
    ) -> Result<CalculationPadDocumentUsageSnapshot, CalculationPadDocumentUsageError> {
        let path = path.as_ref();
        let _guard = transaction_guard();
        let bytes = source(path)
            .map_err(|e| CalculationPadDocumentUsageError::Store(e.to_string()))?;
        let root = parse_root(bytes.as_deref())
            .map_err(|e| CalculationPadDocumentUsageError::Store(e.to_string()))?;
        inspect_document_usage(path, bytes.as_deref(), &root)
            .map(|value| value.0)
            .map_err(|e| CalculationPadDocumentUsageError::Store(e.to_string()))
    }

    pub fn save_calculation_pad_document_usage_checked(
        path: impl AsRef<Path>,
        baseline: &CalculationPadDocumentUsageSnapshot,
        desired: CalculationPadDocumentUsage,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadDocumentUsageAcknowledgement, CalculationPadDocumentUsageError> {
        save_document_usage(path.as_ref(), baseline, desired, None, current)
    }

    pub fn calculation_pad_parameter_hints_snapshot(
        path: impl AsRef<Path>,
    ) -> Result<CalculationPadParameterHintsSnapshot, CalculationPadParameterHintsError> {
        let path = path.as_ref();
        let _guard = transaction_guard();
        let bytes = source(path)
            .map_err(|error| CalculationPadParameterHintsError::Store(error.to_string()))?;
        let root = parse_root(bytes.as_deref())
            .map_err(|error| CalculationPadParameterHintsError::Store(error.to_string()))?;
        inspect_parameter_hints(path, bytes.as_deref(), &root)
            .map(|value| value.0)
            .map_err(|error| CalculationPadParameterHintsError::Store(error.to_string()))
    }

    pub fn save_calculation_pad_parameter_hints_checked(
        path: impl AsRef<Path>,
        baseline: &CalculationPadParameterHintsSnapshot,
        desired: CalculationPadParameterHints,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadParameterHintsAcknowledgement, CalculationPadParameterHintsError> {
        save_parameter_hints(path.as_ref(), baseline, desired, None, current)
    }

    pub fn calculation_pad_completion_snapshot(
        path: impl AsRef<Path>,
    ) -> Result<CalculationPadCompletionSnapshot, CalculationPadCompletionError> {
        let path = path.as_ref();
        let _guard = transaction_guard();
        let bytes = source(path)
            .map_err(|error| CalculationPadCompletionError::Store(error.to_string()))?;
        let root = parse_root(bytes.as_deref())
            .map_err(|error| CalculationPadCompletionError::Store(error.to_string()))?;
        inspect_completion(path, bytes.as_deref(), &root)
            .map(|value| value.0)
            .map_err(|error| CalculationPadCompletionError::Store(error.to_string()))
    }

    pub fn save_calculation_pad_completion_checked(
        path: impl AsRef<Path>,
        baseline: &CalculationPadCompletionSnapshot,
        desired: CalculationPadCompletion,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadCompletionAcknowledgement, CalculationPadCompletionError> {
        save_completion(path.as_ref(), baseline, desired, None, current)
    }

    pub fn calculation_pad_auto_close_delimiters_snapshot(
        path: impl AsRef<Path>,
    ) -> Result<
        CalculationPadAutoCloseDelimitersSnapshot,
        CalculationPadAutoCloseDelimitersError,
    > {
        let path = path.as_ref();
        let _guard = transaction_guard();
        let bytes = source(path)
            .map_err(|error| CalculationPadAutoCloseDelimitersError::Store(error.to_string()))?;
        let root = parse_root(bytes.as_deref()).map_err(|error| {
            CalculationPadAutoCloseDelimitersError::Store(error.to_string())
        })?;
        inspect_auto_close_delimiters(path, bytes.as_deref(), &root)
            .map(|value| value.0)
            .map_err(|error| CalculationPadAutoCloseDelimitersError::Store(error.to_string()))
    }

    pub fn save_calculation_pad_auto_close_delimiters_checked(
        path: impl AsRef<Path>,
        baseline: &CalculationPadAutoCloseDelimitersSnapshot,
        desired: CalculationPadAutoCloseDelimiters,
        current: impl Fn() -> bool,
    ) -> Result<
        CalculationPadAutoCloseDelimitersAcknowledgement,
        CalculationPadAutoCloseDelimitersError,
    > {
        save_auto_close_delimiters(path.as_ref(), baseline, desired, None, current)
    }

    pub(crate) fn save_calculation_pad_source_display_cancellable(
        path: &Path,
        baseline: &CalculationPadSourceDisplaySnapshot,
        desired: CalculationPadSourceDisplay,
        token: &SettingsBooleanSaveToken,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadSourceDisplayAcknowledgement, CalculationPadSourceDisplayError> {
        if !token.mark_waiting_for_settings() {
            return Err(CalculationPadSourceDisplayError::Canceled);
        }
        save_source_display(path, baseline, desired, Some(token), current)
    }

    pub(crate) fn save_calculation_pad_split_cancellable(
        path: &Path,
        baseline: &CalculationPadSplitSnapshot,
        desired_ratio: f32,
        token: &SettingsBooleanSaveToken,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadSplitAcknowledgement, CalculationPadSplitError> {
        if !token.mark_waiting_for_settings() {
            return Err(CalculationPadSplitError::Canceled);
        }
        save_split(path, baseline, desired_ratio, Some(token), current)
    }

    pub(crate) fn save_calculation_pad_document_usage_cancellable(
        path: &Path,
        baseline: &CalculationPadDocumentUsageSnapshot,
        desired: CalculationPadDocumentUsage,
        token: &SettingsBooleanSaveToken,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadDocumentUsageAcknowledgement, CalculationPadDocumentUsageError> {
        if !token.mark_waiting_for_settings() {
            return Err(CalculationPadDocumentUsageError::Canceled);
        }
        save_document_usage(path, baseline, desired, Some(token), current)
    }

    pub(crate) fn save_calculation_pad_parameter_hints_cancellable(
        path: &Path,
        baseline: &CalculationPadParameterHintsSnapshot,
        desired: CalculationPadParameterHints,
        token: &SettingsBooleanSaveToken,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadParameterHintsAcknowledgement, CalculationPadParameterHintsError> {
        if !token.mark_waiting_for_settings() {
            return Err(CalculationPadParameterHintsError::Canceled);
        }
        save_parameter_hints(path, baseline, desired, Some(token), current)
    }

    pub(crate) fn save_calculation_pad_completion_cancellable(
        path: &Path,
        baseline: &CalculationPadCompletionSnapshot,
        desired: CalculationPadCompletion,
        token: &SettingsBooleanSaveToken,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadCompletionAcknowledgement, CalculationPadCompletionError> {
        if !token.mark_waiting_for_settings() {
            return Err(CalculationPadCompletionError::Canceled);
        }
        save_completion(path, baseline, desired, Some(token), current)
    }

    pub(crate) fn save_calculation_pad_auto_close_delimiters_cancellable(
        path: &Path,
        baseline: &CalculationPadAutoCloseDelimitersSnapshot,
        desired: CalculationPadAutoCloseDelimiters,
        token: &SettingsBooleanSaveToken,
        current: impl Fn() -> bool,
    ) -> Result<
        CalculationPadAutoCloseDelimitersAcknowledgement,
        CalculationPadAutoCloseDelimitersError,
    > {
        if !token.mark_waiting_for_settings() {
            return Err(CalculationPadAutoCloseDelimitersError::Canceled);
        }
        save_auto_close_delimiters(path, baseline, desired, Some(token), current)
    }

    pub(crate) fn save_calculation_pad_format_cancellable(
        path: &Path,
        baseline: &CalculationPadFormatSnapshot,
        desired: CalculationPadResultFormat,
        token: &SettingsBooleanSaveToken,
        current: impl Fn() -> bool,
    ) -> Result<CalculationPadFormatAcknowledgement, CalculationPadFormatError> {
        if !token.mark_waiting_for_settings() {
            return Err(CalculationPadFormatError::Canceled);
        }
        save(path, baseline, desired, Some(token), current)
    }
}
fn save(
    path: &Path,
    baseline: &CalculationPadFormatSnapshot,
    desired: CalculationPadResultFormat,
    token: Option<&SettingsBooleanSaveToken>,
    current: impl Fn() -> bool,
) -> Result<CalculationPadFormatAcknowledgement, CalculationPadFormatError> {
    let _guard = transaction_guard();
    let active = || current() && !token.is_some_and(SettingsBooleanSaveToken::is_canceled);
    if desired.decimal_places > 15 {
        return Err(CalculationPadFormatError::InvalidPrecision);
    }
    if !active() {
        return Err(CalculationPadFormatError::Canceled);
    }
    let bytes = source(path).map_err(|e| CalculationPadFormatError::Store(e.to_string()))?;
    let mut root = parse_root(bytes.as_deref())
        .map_err(|e| CalculationPadFormatError::Store(e.to_string()))?;
    let (actual, position, fields) = inspect(path, bytes.as_deref(), &root)
        .map_err(|e| CalculationPadFormatError::Store(e.to_string()))?;
    if !same_baseline(baseline, &actual) {
        return Err(CalculationPadFormatError::Conflict);
    }
    if CalculationPadResultFormat::from(actual.display) == desired {
        if !active() {
            return Err(CalculationPadFormatError::Canceled);
        }
        if source(path).ok().as_ref() != Some(&bytes) {
            return Err(CalculationPadFormatError::Conflict);
        }
        return Ok(CalculationPadFormatAcknowledgement {
            snapshot: actual,
            persisted: false,
        });
    }
    let mut group = match &actual.raw {
        None => RawSettingsObject::new(),
        Some(raw) => super::omni_preferences::unique_object(raw).map_err(|e| {
            CalculationPadFormatError::Store(format!(
                "Calculation Pad display must be an unambiguous object: {e}"
            ))
        })?,
    };
    let old = CalculationPadResultFormat::from(actual.display);
    macro_rules! set_changed {
        ($field:ident) => {
            if old.$field != desired.$field {
                group.insert(
                    stringify!($field).into(),
                    serde_json::value::to_raw_value(&desired.$field)
                        .map_err(|e| CalculationPadFormatError::Store(e.to_string()))?,
                );
            }
        };
    }
    set_changed!(number_mode);
    set_changed!(exact_mode);
    set_changed!(decimal_places);
    set_changed!(group_digits);
    set_changed!(percent);
    let group = serde_json::value::to_raw_value(&group)
        .map_err(|e| CalculationPadFormatError::Store(e.to_string()))?;
    let candidate = serialize_display_group(&mut root, position, &fields, group)
        .map_err(|e| CalculationPadFormatError::Store(e.to_string()))?;
    let (expected, _, _) = inspect(path, Some(&candidate), &root)
        .map_err(|e| CalculationPadFormatError::Store(e.to_string()))?;
    if CalculationPadResultFormat::from(expected.display) != desired {
        return Err(CalculationPadFormatError::Store(
            "Calculation Pad format failed round trip".into(),
        ));
    }
    commit_checked_candidate(
        path,
        &bytes,
        &candidate,
        token,
        active,
        "Calculation Pad format save superseded",
    )
    .map_err(CalculationPadFormatError::from)?;
    Ok(CalculationPadFormatAcknowledgement {
        snapshot: expected,
        persisted: true,
    })
}

fn save_source_display(
    path: &Path,
    baseline: &CalculationPadSourceDisplaySnapshot,
    desired: CalculationPadSourceDisplay,
    token: Option<&SettingsBooleanSaveToken>,
    current: impl Fn() -> bool,
) -> Result<CalculationPadSourceDisplayAcknowledgement, CalculationPadSourceDisplayError> {
    let _guard = transaction_guard();
    let active = || current() && !token.is_some_and(SettingsBooleanSaveToken::is_canceled);
    if !active() {
        return Err(CalculationPadSourceDisplayError::Canceled);
    }
    let bytes = source(path).map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?;
    let mut root = parse_root(bytes.as_deref())
        .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?;
    let (actual, position, fields) = inspect_source_display(path, bytes.as_deref(), &root)
        .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?;
    if !same_source_display_baseline(baseline, &actual) {
        return Err(CalculationPadSourceDisplayError::Conflict);
    }
    if actual.display == desired {
        if !active() {
            return Err(CalculationPadSourceDisplayError::Canceled);
        }
        if source(path).ok().as_ref() != Some(&bytes) {
            return Err(CalculationPadSourceDisplayError::Conflict);
        }
        return Ok(CalculationPadSourceDisplayAcknowledgement {
            snapshot: actual,
            persisted: false,
        });
    }

    let mut group = match &actual.raw {
        None => RawSettingsObject::new(),
        Some(raw) => super::omni_preferences::unique_object(raw).map_err(|e| {
            CalculationPadSourceDisplayError::Store(format!(
                "Calculation Pad display must be an unambiguous object: {e}"
            ))
        })?,
    };
    if actual.display.line_numbers != desired.line_numbers {
        group.insert(
            "line_numbers".into(),
            serde_json::value::to_raw_value(&desired.line_numbers)
                .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?,
        );
    }
    if actual.display.word_wrap != desired.word_wrap {
        group.insert(
            "word_wrap".into(),
            serde_json::value::to_raw_value(&desired.word_wrap)
                .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?,
        );
    }
    let group = serde_json::value::to_raw_value(&group)
        .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?;
    let candidate = serialize_display_group(&mut root, position, &fields, group)
        .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?;
    let (expected, _, _) = inspect_source_display(path, Some(&candidate), &root)
        .map_err(|e| CalculationPadSourceDisplayError::Store(e.to_string()))?;
    if expected.display != desired {
        return Err(CalculationPadSourceDisplayError::Store(
            "Calculation Pad source display failed round trip".into(),
        ));
    }

    commit_checked_candidate(
        path,
        &bytes,
        &candidate,
        token,
        active,
        "Calculation Pad source display save superseded",
    )
    .map_err(CalculationPadSourceDisplayError::from)?;
    Ok(CalculationPadSourceDisplayAcknowledgement {
        snapshot: expected,
        persisted: true,
    })
}

fn save_split(
    path: &Path,
    baseline: &CalculationPadSplitSnapshot,
    desired_ratio: f32,
    token: Option<&SettingsBooleanSaveToken>,
    current: impl Fn() -> bool,
) -> Result<CalculationPadSplitAcknowledgement, CalculationPadSplitError> {
    let _guard = transaction_guard();
    let active = || current() && !token.is_some_and(SettingsBooleanSaveToken::is_canceled);
    if !active() {
        return Err(CalculationPadSplitError::Canceled);
    }
    let bytes = source(path).map_err(|error| CalculationPadSplitError::Store(error.to_string()))?;
    let mut root = parse_root(bytes.as_deref())
        .map_err(|error| CalculationPadSplitError::Store(error.to_string()))?;
    let (actual, position, fields) =
        inspect_split(path, bytes.as_deref(), &root, baseline.axis)
            .map_err(|error| CalculationPadSplitError::Store(error.to_string()))?;
    if !same_split_baseline(baseline, &actual) {
        return Err(CalculationPadSplitError::Conflict);
    }
    if actual.ratio == desired_ratio {
        if !active() {
            return Err(CalculationPadSplitError::Canceled);
        }
        if source(path).ok().as_ref() != Some(&bytes) {
            return Err(CalculationPadSplitError::Conflict);
        }
        return Ok(CalculationPadSplitAcknowledgement {
            snapshot: actual,
            persisted: false,
        });
    }

    // Round trip through the settings model below so its stock range/default
    // sanitization remains the authority for both split axes.
    let desired_value = serde_json::value::to_raw_value(&desired_ratio)
        .map_err(|_| CalculationPadSplitError::InvalidRatio)?;
    let mut group = match &actual.raw {
        None => RawSettingsObject::new(),
        Some(raw) => super::omni_preferences::unique_object(raw).map_err(|error| {
            CalculationPadSplitError::Store(format!(
                "Calculation Pad display must be an unambiguous object: {error}"
            ))
        })?,
    };
    group.insert(actual.axis.key().into(), desired_value);
    let group = serde_json::value::to_raw_value(&group)
        .map_err(|error| CalculationPadSplitError::Store(error.to_string()))?;
    let candidate = serialize_display_group(&mut root, position, &fields, group)
        .map_err(|error| CalculationPadSplitError::Store(error.to_string()))?;
    let (expected, _, _) =
        inspect_split(path, Some(&candidate), &root, actual.axis)
            .map_err(|error| CalculationPadSplitError::Store(error.to_string()))?;
    if expected.ratio != desired_ratio {
        return Err(CalculationPadSplitError::InvalidRatio);
    }

    commit_checked_candidate(
        path,
        &bytes,
        &candidate,
        token,
        active,
        "Calculation Pad split ratio save superseded",
    )
    .map_err(CalculationPadSplitError::from)?;
    Ok(CalculationPadSplitAcknowledgement {
        snapshot: expected,
        persisted: true,
    })
}

fn save_document_usage(
    path: &Path,
    baseline: &CalculationPadDocumentUsageSnapshot,
    desired: CalculationPadDocumentUsage,
    token: Option<&SettingsBooleanSaveToken>,
    current: impl Fn() -> bool,
) -> Result<CalculationPadDocumentUsageAcknowledgement, CalculationPadDocumentUsageError> {
    if baseline.display.show_document_usage != baseline.baseline.value {
        return Err(CalculationPadDocumentUsageError::Conflict);
    }
    let (baseline, persisted) = save_display_boolean(
        path,
        &baseline.baseline,
        CalculationPadDisplayBooleanField::DocumentUsage,
        desired.show_document_usage,
        token,
        current,
    )
    .map_err(CalculationPadDocumentUsageError::from)?;
    Ok(CalculationPadDocumentUsageAcknowledgement {
        snapshot: CalculationPadDocumentUsageSnapshot {
            display: CalculationPadDocumentUsage {
                show_document_usage: baseline.value,
            },
            baseline,
        },
        persisted,
    })
}

fn save_parameter_hints(
    path: &Path,
    baseline: &CalculationPadParameterHintsSnapshot,
    desired: CalculationPadParameterHints,
    token: Option<&SettingsBooleanSaveToken>,
    current: impl Fn() -> bool,
) -> Result<CalculationPadParameterHintsAcknowledgement, CalculationPadParameterHintsError> {
    if baseline.display.enabled != baseline.baseline.value {
        return Err(CalculationPadParameterHintsError::Conflict);
    }
    let (baseline, persisted) = save_display_boolean(
        path,
        &baseline.baseline,
        CalculationPadDisplayBooleanField::ParameterHints,
        desired.enabled,
        token,
        current,
    )
    .map_err(CalculationPadParameterHintsError::from)?;
    Ok(CalculationPadParameterHintsAcknowledgement {
        snapshot: CalculationPadParameterHintsSnapshot {
            display: CalculationPadParameterHints {
                enabled: baseline.value,
            },
            baseline,
        },
        persisted,
    })
}

fn save_completion(
    path: &Path,
    baseline: &CalculationPadCompletionSnapshot,
    desired: CalculationPadCompletion,
    token: Option<&SettingsBooleanSaveToken>,
    current: impl Fn() -> bool,
) -> Result<CalculationPadCompletionAcknowledgement, CalculationPadCompletionError> {
    if baseline.display.enabled != baseline.baseline.value {
        return Err(CalculationPadCompletionError::Conflict);
    }
    let (baseline, persisted) = save_display_boolean(
        path,
        &baseline.baseline,
        CalculationPadDisplayBooleanField::Completion,
        desired.enabled,
        token,
        current,
    )
    .map_err(CalculationPadCompletionError::from)?;
    Ok(CalculationPadCompletionAcknowledgement {
        snapshot: CalculationPadCompletionSnapshot {
            display: CalculationPadCompletion {
                enabled: baseline.value,
            },
            baseline,
        },
        persisted,
    })
}

fn save_auto_close_delimiters(
    path: &Path,
    baseline: &CalculationPadAutoCloseDelimitersSnapshot,
    desired: CalculationPadAutoCloseDelimiters,
    token: Option<&SettingsBooleanSaveToken>,
    current: impl Fn() -> bool,
) -> Result<
    CalculationPadAutoCloseDelimitersAcknowledgement,
    CalculationPadAutoCloseDelimitersError,
> {
    if baseline.display.enabled != baseline.baseline.value {
        return Err(CalculationPadAutoCloseDelimitersError::Conflict);
    }
    let (baseline, persisted) = save_display_boolean(
        path,
        &baseline.baseline,
        CalculationPadDisplayBooleanField::AutoCloseDelimiters,
        desired.enabled,
        token,
        current,
    )
    .map_err(CalculationPadAutoCloseDelimitersError::from)?;
    Ok(CalculationPadAutoCloseDelimitersAcknowledgement {
        snapshot: CalculationPadAutoCloseDelimitersSnapshot {
            display: CalculationPadAutoCloseDelimiters {
                enabled: baseline.value,
            },
            baseline,
        },
        persisted,
    })
}

fn save_display_boolean(
    path: &Path,
    baseline: &CalculationPadDisplayBooleanSnapshot,
    field: CalculationPadDisplayBooleanField,
    desired: bool,
    token: Option<&SettingsBooleanSaveToken>,
    current: impl Fn() -> bool,
) -> Result<(CalculationPadDisplayBooleanSnapshot, bool), DisplayBooleanSaveError> {
    let _guard = transaction_guard();
    let active = || current() && !token.is_some_and(SettingsBooleanSaveToken::is_canceled);
    if !active() {
        return Err(DisplayBooleanSaveError::Canceled);
    }
    let bytes = source(path)
        .map_err(|error| DisplayBooleanSaveError::Store(error.to_string()))?;
    let mut root = parse_root(bytes.as_deref())
        .map_err(|error| DisplayBooleanSaveError::Store(error.to_string()))?;
    let (actual, position, fields) =
        inspect_display_boolean(path, bytes.as_deref(), &root, field)
            .map_err(|error| DisplayBooleanSaveError::Store(error.to_string()))?;
    if !same_display_boolean_baseline(baseline, &actual) {
        return Err(DisplayBooleanSaveError::Conflict);
    }
    if actual.value == desired {
        if !active() {
            return Err(DisplayBooleanSaveError::Canceled);
        }
        if source(path).ok().as_ref() != Some(&bytes) {
            return Err(DisplayBooleanSaveError::Conflict);
        }
        return Ok((actual, false));
    }

    let mut group = match &actual.raw {
        None => RawSettingsObject::new(),
        Some(raw) => super::omni_preferences::unique_object(raw).map_err(|error| {
            DisplayBooleanSaveError::Store(format!(
                "Calculation Pad display must be an unambiguous object: {error}"
            ))
        })?,
    };
    group.insert(
        field.key().into(),
        serde_json::value::to_raw_value(&desired)
            .map_err(|error| DisplayBooleanSaveError::Store(error.to_string()))?,
    );
    let group = serde_json::value::to_raw_value(&group)
        .map_err(|error| DisplayBooleanSaveError::Store(error.to_string()))?;
    let candidate = serialize_display_group(&mut root, position, &fields, group)
        .map_err(|error| DisplayBooleanSaveError::Store(error.to_string()))?;
    let (expected, _, _) = inspect_display_boolean(path, Some(&candidate), &root, field)
        .map_err(|error| DisplayBooleanSaveError::Store(error.to_string()))?;
    if expected.value != desired {
        return Err(DisplayBooleanSaveError::Store(format!(
            "{} failed round trip",
            field.label()
        )));
    }

    commit_checked_candidate(
        path,
        &bytes,
        &candidate,
        token,
        active,
        if matches!(field, CalculationPadDisplayBooleanField::DocumentUsage) {
            "Calculation Pad document usage visibility save superseded"
        } else {
            "Calculation Pad parameter hints save superseded"
        },
    )
    .map_err(DisplayBooleanSaveError::from)?;
    Ok((expected, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_format_save_preserves_display_and_opaque_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"unknown":{"large":123456789012345678901234567890},"calculation_pad_display":{"word_wrap":true,"opaque":{"duplicate":1,"duplicate":2},"decimal_places":3}}"#).unwrap();
        let baseline = Settings::calculation_pad_format_snapshot(&path).unwrap();
        std::fs::write(&path, br#"{"unknown":{"large":123456789012345678901234567890},"calculation_pad_display":{"word_wrap":false,"opaque":{"duplicate":1,"duplicate":2},"decimal_places":3}}"#).unwrap();
        let mut desired = CalculationPadResultFormat::from(baseline.display);
        desired.number_mode = CalculationPadNumberMode::Fixed;
        let ack = Settings::save_calculation_pad_format_checked(&path, &baseline, desired, || true)
            .unwrap();
        assert!(ack.persisted && !ack.snapshot.display.word_wrap);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("123456789012345678901234567890"));
        assert!(text.contains(r#""duplicate":1,"duplicate":2"#));
        assert!(text.contains(r#""decimal_places":3"#));
        assert!(matches!(
            Settings::save_calculation_pad_format_checked(&path, &baseline, desired, || true),
            Err(CalculationPadFormatError::Conflict)
        ));
    }
    #[test]
    fn late_settings_change_refuses_commit_and_preserves_competitor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"{}").unwrap();
        let baseline = Settings::calculation_pad_format_snapshot(&path).unwrap();
        let mut desired = CalculationPadResultFormat::from(baseline.display);
        desired.percent = true;
        let calls = std::cell::Cell::new(0);
        let result =
            Settings::save_calculation_pad_format_checked(&path, &baseline, desired, || {
                calls.set(calls.get() + 1);
                if calls.get() == 3 {
                    std::fs::write(&path, br#"{"foreign":true}"#).unwrap();
                }
                true
            });
        assert!(matches!(result, Err(CalculationPadFormatError::Conflict)));
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"foreign":true}"#);
    }
    #[test]
    fn absent_display_can_merge_new_unowned_display_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"{}").unwrap();
        let baseline = Settings::calculation_pad_format_snapshot(&path).unwrap();
        std::fs::write(&path, br#"{"calculation_pad_display":{"word_wrap":true}}"#).unwrap();
        let mut desired = CalculationPadResultFormat::from(baseline.display);
        desired.percent = true;
        let ack = Settings::save_calculation_pad_format_checked(&path, &baseline, desired, || true)
            .unwrap();
        assert!(ack.snapshot.display.word_wrap && ack.snapshot.display.percent);
    }
    #[test]
    fn positional_format_preserves_prefix_and_noop_cancel_do_not_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.show_inline_errors = false;
        let fields = super::super::omni_preferences::ordered_fields(&settings).unwrap();
        let position = fields
            .iter()
            .position(|(name, _)| name == "calculation_pad_display")
            .unwrap();
        let original: Vec<_> = fields.iter().map(|(_, value)| value.clone()).collect();
        let bytes = serde_json::to_vec(&original).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        assert!(parse_effective_settings(&path, &bytes).is_ok());
        let baseline = Settings::calculation_pad_format_snapshot(&path).unwrap();
        let mut desired = CalculationPadResultFormat::from(baseline.display);
        assert!(
            !Settings::save_calculation_pad_format_checked(&path, &baseline, desired, || true)
                .unwrap()
                .persisted
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        desired.percent = true;
        assert!(matches!(
            Settings::save_calculation_pad_format_checked(&path, &baseline, desired, || false),
            Err(CalculationPadFormatError::Canceled)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        Settings::save_calculation_pad_format_checked(&path, &baseline, desired, || true).unwrap();
        let result: Vec<Box<serde_json::value::RawValue>> =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(result.len(), original.len());
        for (index, (actual, expected)) in result.iter().zip(&original).enumerate() {
            if index != position {
                assert_eq!(actual.get(), expected.get(), "unowned position {index}");
            }
        }
    }

    #[test]
    fn split_ratio_save_merges_sibling_axis_and_unrelated_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"foreign":{"keep":123456789012345678901234567890},"calculation_pad_display":{"wide_source_ratio":0.5,"stacked_source_ratio":0.48,"number_mode":"Auto","line_numbers":true,"opaque":{"duplicate":1,"duplicate":2}}}"#,
        )
        .unwrap();
        let baseline =
            Settings::calculation_pad_split_snapshot(&path, CalculationPadSplitAxis::Wide)
                .unwrap();
        assert_eq!(baseline.ratio, 0.5);

        // A newer stacked-axis/editor change must survive the wide-axis release.
        std::fs::write(
            &path,
            br#"{"foreign":{"keep":123456789012345678901234567890,"later":true},"calculation_pad_display":{"wide_source_ratio":0.5,"stacked_source_ratio":0.4,"number_mode":"Fixed","line_numbers":false,"word_wrap":true,"opaque":{"duplicate":1,"duplicate":2},"extension":{"keep":"yes"}}}"#,
        )
        .unwrap();

        let acknowledgement =
            Settings::save_calculation_pad_split_checked(&path, &baseline, 0.625, || true)
                .unwrap();
        assert!(acknowledgement.persisted);
        assert_eq!(acknowledgement.snapshot.axis, CalculationPadSplitAxis::Wide);
        assert_eq!(acknowledgement.snapshot.ratio, 0.625);
        let stacked =
            Settings::calculation_pad_split_snapshot(&path, CalculationPadSplitAxis::Stacked)
                .unwrap();
        assert!((stacked.ratio - 0.4).abs() < f32::EPSILON);

        let saved_bytes = std::fs::read(&path).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_split_checked(
                &path,
                &acknowledgement.snapshot,
                0.99,
                || true,
            ),
            Err(CalculationPadSplitError::InvalidRatio)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), saved_bytes);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("123456789012345678901234567890"));
        assert!(text.contains(r#""later":true"#));
        assert!(text.contains(r#""number_mode":"Fixed""#));
        assert!(text.contains(r#""line_numbers":false"#));
        assert!(text.contains(r#""word_wrap":true"#));
        assert!(text.contains(r#""extension":{"keep":"yes"}"#));
        assert!(text.contains(r#""duplicate":1,"duplicate":2"#));
    }

    #[test]
    fn split_ratio_save_rejects_a_stale_exact_owned_field() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"wide_source_ratio":0.500,"stacked_source_ratio":0.48}}"#,
        )
        .unwrap();
        let baseline =
            Settings::calculation_pad_split_snapshot(&path, CalculationPadSplitAxis::Wide)
                .unwrap();
        assert_eq!(baseline.ratio, 0.5);

        // This is numerically the same value, but it is not the exact owned
        // field baseline that the user began editing.
        let competitor = br#"{"calculation_pad_display":{"wide_source_ratio":0.5,"stacked_source_ratio":0.48}}"#;
        std::fs::write(&path, competitor).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_split_checked(&path, &baseline, 0.625, || true),
            Err(CalculationPadSplitError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), competitor);
    }

    #[test]
    fn source_display_save_merges_result_editor_and_opaque_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"unknown":{"large":123456789012345678901234567890},"calculation_pad_display":{"line_numbers":true,"word_wrap":false,"number_mode":"Auto","completion":true,"parameter_hints":true,"opaque":{"duplicate":1,"duplicate":2}}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_source_display_snapshot(&path).unwrap();
        std::fs::write(
            &path,
            br#"{"unknown":{"large":123456789012345678901234567890,"later":true},"calculation_pad_display":{"line_numbers":true,"word_wrap":false,"number_mode":"Fixed","completion":false,"parameter_hints":false,"opaque":{"duplicate":1,"duplicate":2},"editor_extension":{"mode":"compact"}}}"#,
        )
        .unwrap();

        let desired = CalculationPadSourceDisplay {
            line_numbers: false,
            word_wrap: true,
        };
        let acknowledgement = Settings::save_calculation_pad_source_display_checked(
            &path,
            &baseline,
            desired,
            || true,
        )
        .unwrap();
        assert!(acknowledgement.persisted);
        assert_eq!(acknowledgement.snapshot.display, desired);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("123456789012345678901234567890"));
        assert!(text.contains(r#""later":true"#));
        assert!(text.contains(r#""number_mode":"Fixed""#));
        assert!(text.contains(r#""completion":false"#));
        assert!(text.contains(r#""parameter_hints":false"#));
        assert!(text.contains(r#""editor_extension":{"mode":"compact"}"#));
        assert!(text.contains(r#""duplicate":1,"duplicate":2"#));
        assert!(text.contains(r#""line_numbers":false"#));
        assert!(text.contains(r#""word_wrap":true"#));
    }

    #[test]
    fn source_display_save_rejects_a_stale_owned_field_without_overwriting_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"line_numbers":true,"word_wrap":false,"number_mode":"Auto"}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_source_display_snapshot(&path).unwrap();
        let competitor =
            br#"{"calculation_pad_display":{"line_numbers":false,"word_wrap":false,"number_mode":"Auto"}}"#;
        std::fs::write(&path, competitor).unwrap();

        let result = Settings::save_calculation_pad_source_display_checked(
            &path,
            &baseline,
            CalculationPadSourceDisplay {
                line_numbers: false,
                word_wrap: false,
            },
            || true,
        );
        assert!(matches!(
            result,
            Err(CalculationPadSourceDisplayError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), competitor);
    }

    #[test]
    fn positional_source_display_save_preserves_every_other_setting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.show_inline_errors = false;
        let fields = super::super::omni_preferences::ordered_fields(&settings).unwrap();
        let position = fields
            .iter()
            .position(|(name, _)| name == "calculation_pad_display")
            .unwrap();
        let original: Vec<_> = fields.iter().map(|(_, value)| value.clone()).collect();
        let bytes = serde_json::to_vec(&original).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let baseline = Settings::calculation_pad_source_display_snapshot(&path).unwrap();

        let desired = CalculationPadSourceDisplay {
            line_numbers: false,
            word_wrap: baseline.display.word_wrap,
        };
        let acknowledgement = Settings::save_calculation_pad_source_display_checked(
            &path,
            &baseline,
            desired,
            || true,
        )
        .unwrap();
        assert!(acknowledgement.persisted);
        assert_eq!(acknowledgement.snapshot.display, desired);

        let result: Vec<Box<serde_json::value::RawValue>> =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(result.len(), original.len());
        for (index, (actual, expected)) in result.iter().zip(&original).enumerate() {
            if index != position {
                assert_eq!(actual.get(), expected.get(), "unowned position {index}");
            }
        }
    }

    #[test]
    fn parameter_hints_save_merges_other_display_and_opaque_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"unknown":{"large":123456789012345678901234567890},"calculation_pad_display":{"parameter_hints":true,"show_document_usage":true,"line_numbers":true,"word_wrap":false,"number_mode":"Auto","completion":true,"opaque":{"duplicate":1,"duplicate":2}}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_parameter_hints_snapshot(&path).unwrap();
        assert!(baseline.display.enabled);
        std::fs::write(
            &path,
            br#"{"unknown":{"large":123456789012345678901234567890,"later":true},"calculation_pad_display":{"parameter_hints":true,"show_document_usage":false,"line_numbers":false,"word_wrap":true,"number_mode":"Fixed","completion":false,"opaque":{"duplicate":1,"duplicate":2},"editor_extension":{"mode":"compact"}}}"#,
        )
        .unwrap();

        let acknowledgement = Settings::save_calculation_pad_parameter_hints_checked(
            &path,
            &baseline,
            CalculationPadParameterHints { enabled: false },
            || true,
        )
        .unwrap();
        assert!(acknowledgement.persisted);
        assert!(!acknowledgement.snapshot.display.enabled);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("123456789012345678901234567890"));
        assert!(text.contains(r#""later":true"#));
        assert!(text.contains(r#""show_document_usage":false"#));
        assert!(text.contains(r#""line_numbers":false"#));
        assert!(text.contains(r#""word_wrap":true"#));
        assert!(text.contains(r#""number_mode":"Fixed""#));
        assert!(text.contains(r#""completion":false"#));
        assert!(text.contains(r#""editor_extension":{"mode":"compact"}"#));
        assert!(text.contains(r#""duplicate":1,"duplicate":2"#));
        assert!(text.contains(r#""parameter_hints":false"#));
    }

    #[test]
    fn parameter_hints_save_rejects_stale_and_ambiguous_raw_baselines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"parameter_hints":true,"line_numbers":true}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_parameter_hints_snapshot(&path).unwrap();
        let competitor = br#"{"calculation_pad_display":{"parameter_hints":false,"line_numbers":false}}"#;
        std::fs::write(&path, competitor).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_parameter_hints_checked(
                &path,
                &baseline,
                CalculationPadParameterHints { enabled: false },
                || true,
            ),
            Err(CalculationPadParameterHintsError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), competitor);

        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"parameter_hints":false,"parameter_hints":false}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_parameter_hints_snapshot(&path).unwrap();
        assert!(!baseline.display.enabled);
        let ambiguous_competitor = br#"{"calculation_pad_display":{"parameter_hints":false,"parameter_hints":false,"legacy_extension":true}}"#;
        std::fs::write(&path, ambiguous_competitor).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_parameter_hints_checked(
                &path,
                &baseline,
                CalculationPadParameterHints { enabled: false },
                || true,
            ),
            Err(CalculationPadParameterHintsError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), ambiguous_competitor);
    }

    #[test]
    fn completion_save_merges_other_display_and_opaque_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"foreign":true,"calculation_pad_display":{"completion":true,"parameter_hints":true,"show_document_usage":true,"line_numbers":true,"word_wrap":false,"number_mode":"Auto","opaque":{"duplicate":1,"duplicate":2}}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_completion_snapshot(&path).unwrap();
        assert!(baseline.display.enabled);
        std::fs::write(
            &path,
            br#"{"foreign":true,"later":true,"calculation_pad_display":{"completion":true,"parameter_hints":false,"show_document_usage":false,"line_numbers":false,"word_wrap":true,"number_mode":"Fixed","opaque":{"duplicate":1,"duplicate":2},"editor_extension":{"mode":"compact"}}}"#,
        )
        .unwrap();

        let desired = CalculationPadCompletion { enabled: false };
        let acknowledgement = Settings::save_calculation_pad_completion_checked(
            &path,
            &baseline,
            desired,
            || true,
        )
        .unwrap();
        assert!(acknowledgement.persisted);
        assert_eq!(acknowledgement.snapshot.display, desired);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""foreign":true"#));
        assert!(text.contains(r#""later":true"#));
        assert!(text.contains(r#""completion":false"#));
        assert!(text.contains(r#""parameter_hints":false"#));
        assert!(text.contains(r#""show_document_usage":false"#));
        assert!(text.contains(r#""line_numbers":false"#));
        assert!(text.contains(r#""word_wrap":true"#));
        assert!(text.contains(r#""number_mode":"Fixed""#));
        assert!(text.contains(r#""editor_extension":{"mode":"compact"}"#));
        assert!(text.contains(r#""duplicate":1,"duplicate":2"#));
    }

    #[test]
    fn completion_save_rejects_stale_and_ambiguous_raw_baselines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"completion":true,"parameter_hints":true}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_completion_snapshot(&path).unwrap();
        let stale = br#"{"calculation_pad_display":{"completion":false,"parameter_hints":false}}"#;
        std::fs::write(&path, stale).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_completion_checked(
                &path,
                &baseline,
                CalculationPadCompletion { enabled: false },
                || true,
            ),
            Err(CalculationPadCompletionError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), stale);

        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"completion":false,"completion":false}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_completion_snapshot(&path).unwrap();
        assert!(!baseline.display.enabled);
        let changed_ambiguous =
            br#"{"calculation_pad_display":{"completion":false,"completion":false,"extension":true}}"#;
        std::fs::write(&path, changed_ambiguous).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_completion_checked(
                &path,
                &baseline,
                CalculationPadCompletion { enabled: false },
                || true,
            ),
            Err(CalculationPadCompletionError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), changed_ambiguous);
    }

    #[test]
    fn auto_close_delimiters_save_preserves_siblings_and_default_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"foreign":true,"calculation_pad_display":{"completion":false,"parameter_hints":true,"word_wrap":false,"number_mode":"Auto","opaque":{"duplicate":1,"duplicate":2}}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_auto_close_delimiters_snapshot(&path).unwrap();
        assert!(!baseline.display.enabled);
        std::fs::write(
            &path,
            br#"{"foreign":true,"later":true,"calculation_pad_display":{"completion":true,"parameter_hints":false,"word_wrap":true,"number_mode":"Fixed","opaque":{"duplicate":1,"duplicate":2},"editor_extension":{"mode":"compact"}}}"#,
        )
        .unwrap();

        let desired = CalculationPadAutoCloseDelimiters { enabled: true };
        let acknowledgement = Settings::save_calculation_pad_auto_close_delimiters_checked(
            &path,
            &baseline,
            desired,
            || true,
        )
        .unwrap();
        assert!(acknowledgement.persisted);
        assert_eq!(acknowledgement.snapshot.display, desired);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""foreign":true"#));
        assert!(text.contains(r#""later":true"#));
        assert!(text.contains(r#""auto_close_delimiters":true"#));
        assert!(text.contains(r#""completion":true"#));
        assert!(text.contains(r#""parameter_hints":false"#));
        assert!(text.contains(r#""word_wrap":true"#));
        assert!(text.contains(r#""number_mode":"Fixed""#));
        assert!(text.contains(r#""editor_extension":{"mode":"compact"}"#));
        assert!(text.contains(r#""duplicate":1,"duplicate":2"#));
    }

    #[test]
    fn auto_close_delimiters_save_rejects_stale_and_ambiguous_raw_baselines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"auto_close_delimiters":true,"completion":true}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_auto_close_delimiters_snapshot(&path).unwrap();
        let stale =
            br#"{"calculation_pad_display":{"auto_close_delimiters":false,"completion":false}}"#;
        std::fs::write(&path, stale).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_auto_close_delimiters_checked(
                &path,
                &baseline,
                CalculationPadAutoCloseDelimiters { enabled: false },
                || true,
            ),
            Err(CalculationPadAutoCloseDelimitersError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), stale);

        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"auto_close_delimiters":false,"auto_close_delimiters":false}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_auto_close_delimiters_snapshot(&path).unwrap();
        assert!(!baseline.display.enabled);
        let changed_ambiguous = br#"{"calculation_pad_display":{"auto_close_delimiters":false,"auto_close_delimiters":false,"extension":true}}"#;
        std::fs::write(&path, changed_ambiguous).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_auto_close_delimiters_checked(
                &path,
                &baseline,
                CalculationPadAutoCloseDelimiters { enabled: false },
                || true,
            ),
            Err(CalculationPadAutoCloseDelimitersError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), changed_ambiguous);
    }

    #[test]
    fn document_usage_save_merges_other_display_and_opaque_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"unknown":{"large":123456789012345678901234567890},"calculation_pad_display":{"show_document_usage":true,"line_numbers":true,"word_wrap":false,"number_mode":"Auto","completion":true,"parameter_hints":true,"opaque":{"duplicate":1,"duplicate":2}}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_document_usage_snapshot(&path).unwrap();
        std::fs::write(
            &path,
            br#"{"unknown":{"large":123456789012345678901234567890,"later":true},"calculation_pad_display":{"show_document_usage":true,"line_numbers":false,"word_wrap":true,"number_mode":"Fixed","completion":false,"parameter_hints":false,"opaque":{"duplicate":1,"duplicate":2},"editor_extension":{"mode":"compact"}}}"#,
        )
        .unwrap();

        let desired = CalculationPadDocumentUsage {
            show_document_usage: false,
        };
        let acknowledgement = Settings::save_calculation_pad_document_usage_checked(
            &path,
            &baseline,
            desired,
            || true,
        )
        .unwrap();
        assert!(acknowledgement.persisted);
        assert_eq!(acknowledgement.snapshot.display, desired);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("123456789012345678901234567890"));
        assert!(text.contains(r#""later":true"#));
        assert!(text.contains(r#""line_numbers":false"#));
        assert!(text.contains(r#""word_wrap":true"#));
        assert!(text.contains(r#""number_mode":"Fixed""#));
        assert!(text.contains(r#""completion":false"#));
        assert!(text.contains(r#""parameter_hints":false"#));
        assert!(text.contains(r#""editor_extension":{"mode":"compact"}"#));
        assert!(text.contains(r#""duplicate":1,"duplicate":2"#));
        assert!(text.contains(r#""show_document_usage":false"#));
    }

    #[test]
    fn document_usage_save_rejects_stale_owned_value_and_honors_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"show_document_usage":true,"line_numbers":true}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_document_usage_snapshot(&path).unwrap();
        let competitor =
            br#"{"calculation_pad_display":{"show_document_usage":false,"line_numbers":false}}"#;
        std::fs::write(&path, competitor).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_document_usage_checked(
                &path,
                &baseline,
                CalculationPadDocumentUsage {
                    show_document_usage: true,
                },
                || true,
            ),
            Err(CalculationPadDocumentUsageError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), competitor);

        let baseline = Settings::calculation_pad_document_usage_snapshot(&path).unwrap();
        assert!(matches!(
            Settings::save_calculation_pad_document_usage_checked(
                &path,
                &baseline,
                CalculationPadDocumentUsage {
                    show_document_usage: true,
                },
                || false,
            ),
            Err(CalculationPadDocumentUsageError::Canceled)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), competitor);

        let mut altered_projection = Settings::calculation_pad_document_usage_snapshot(&path).unwrap();
        altered_projection.display.show_document_usage = true;
        assert!(matches!(
            Settings::save_calculation_pad_document_usage_checked(
                &path,
                &altered_projection,
                CalculationPadDocumentUsage {
                    show_document_usage: true,
                },
                || true,
            ),
            Err(CalculationPadDocumentUsageError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), competitor);
    }

    #[test]
    fn ambiguous_document_usage_baseline_compares_raw_group_before_noop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"calculation_pad_display":{"show_document_usage":false,"show_document_usage":false}}"#,
        )
        .unwrap();
        let baseline = Settings::calculation_pad_document_usage_snapshot(&path).unwrap();
        assert!(!baseline.display.show_document_usage);

        let competitor = br#"{"calculation_pad_display":{"show_document_usage":false,"show_document_usage":false,"legacy_extension":true}}"#;
        std::fs::write(&path, competitor).unwrap();
        let result = Settings::save_calculation_pad_document_usage_checked(
            &path,
            &baseline,
            CalculationPadDocumentUsage {
                show_document_usage: false,
            },
            || true,
        );
        assert!(matches!(
            result,
            Err(CalculationPadDocumentUsageError::Conflict)
        ));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), competitor);
    }

    #[test]
    fn positional_document_usage_save_preserves_every_other_setting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.show_inline_errors = false;
        let fields = super::super::omni_preferences::ordered_fields(&settings).unwrap();
        let position = fields
            .iter()
            .position(|(name, _)| name == "calculation_pad_display")
            .unwrap();
        let original: Vec<_> = fields.iter().map(|(_, value)| value.clone()).collect();
        let bytes = serde_json::to_vec(&original).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let baseline = Settings::calculation_pad_document_usage_snapshot(&path).unwrap();

        let desired = CalculationPadDocumentUsage {
            show_document_usage: !baseline.display.show_document_usage,
        };
        let acknowledgement = Settings::save_calculation_pad_document_usage_checked(
            &path,
            &baseline,
            desired,
            || true,
        )
        .unwrap();
        assert!(acknowledgement.persisted);
        assert_eq!(acknowledgement.snapshot.display, desired);

        let result: Vec<Box<serde_json::value::RawValue>> =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(result.len(), original.len());
        for (index, (actual, expected)) in result.iter().zip(&original).enumerate() {
            if index != position {
                assert_eq!(actual.get(), expected.get(), "unowned position {index}");
            }
        }
    }
}
