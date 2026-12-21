//! Shared presentation and checked navigation for the hotkey directory.
use super::directory::{EditDestination, Entry, EntryId, Snapshot, Source, Status};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DirectorySort {
    #[default]
    Owner,
    Status,
    Conflicts,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyDirectoryEditRequest {
    /// Global inventory serial at the time the user selected the row.
    pub publication: u64,
    pub source: Source,
    pub entry_id: EntryId,
    /// Revision of the owning source snapshot, distinct from both the global
    /// inventory serial and the candidate's owner-specific source revision.
    pub source_publication_revision: u64,
    /// Revision identifying the source owner's current row data.
    pub source_revision: u64,
    pub owner: crate::hotkey::directory::Owner,
    pub destination: EditDestination,
}

pub fn entry_is_editable(entry: &Entry) -> bool {
    entry.status != Status::Unavailable
        && !matches!(entry.edit.as_ref(), Some(EditDestination::ScreenDraw(_)))
        && entry.edit.is_some()
}

pub fn status_label(entry: &Entry) -> String {
    match entry.status {
        Status::Active { .. } => format!("Active · {}", route_label(entry)),
        Status::Pending { .. } => format!("Pending · {}", route_label(entry)),
        Status::Disabled => "Disabled".into(),
        Status::Invalid => "Invalid".into(),
        Status::Conflict => "Conflict".into(),
        Status::Unsupported => "Unsupported".into(),
        Status::OmittedByPrecedence => "Omitted by precedence".into(),
        Status::Unavailable => "Unavailable".into(),
        Status::Unknown => format!("Unknown · {}", route_label(entry)),
    }
}

pub fn route_label(entry: &Entry) -> &'static str {
    match entry.route {
        crate::hotkey::directory::RouteKind::LegacyPolling => "legacy route",
        crate::hotkey::directory::RouteKind::SharedHook => "shared hook",
        crate::hotkey::directory::RouteKind::MacroPolling => "macro route",
        crate::hotkey::directory::RouteKind::Radial => "radial route",
        crate::hotkey::directory::RouteKind::Local => "local route",
        crate::hotkey::directory::RouteKind::Gesture => "gesture route",
    }
}

pub fn reason_text(entry: &Entry) -> Option<&'static str> {
    entry.reason.map(|reason| match reason {
        crate::hotkey::directory::Reason::InvalidChord => "The configured shortcut is invalid.",
        crate::hotkey::directory::Reason::InvalidScope => "The configured scope is invalid.",
        crate::hotkey::directory::Reason::RouteNotAcknowledged => {
            "The route is not acknowledged by its runtime owner."
        }
        crate::hotkey::directory::Reason::RuntimeRestorationUncertain => {
            "Runtime restoration is uncertain; no active route is claimed."
        }
        crate::hotkey::directory::Reason::OwnerDisabled => "The owning feature is disabled.",
        crate::hotkey::directory::Reason::OwnerUnavailable => {
            "The owning editor or provider is unavailable."
        }
        crate::hotkey::directory::Reason::UnsupportedByRoute => {
            "This shortcut is not supported by the current route."
        }
        crate::hotkey::directory::Reason::OmittedByPrecedence => {
            "A higher-precedence route owns this shortcut."
        }
        crate::hotkey::directory::Reason::ConflictsWithConfiguredRoute => {
            "Another configured shortcut can fire with this one."
        }
        crate::hotkey::directory::Reason::LocalRouteHasNoGlobalReceipt => {
            "This local route has no global runtime receipt."
        }
    })
}

pub fn conflict_text(entry: &Entry, snapshot: &Snapshot) -> String {
    if entry.conflicts.is_empty() {
        return "—".into();
    }
    entry
        .conflicts
        .iter()
        .filter_map(|conflict| {
            snapshot
                .entries()
                .iter()
                .find(|other| other.source == conflict.source && other.id == conflict.id)
                .map(|other| other.action_label.as_str())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn matches_filter(entry: &Entry, snapshot: &Snapshot, filter: &str) -> bool {
    let query = filter.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let status = status_label(entry);
    let conflict = conflict_text(entry, snapshot);
    [
        entry.chord.as_deref().unwrap_or(""),
        entry.action_label.as_str(),
        entry.owner_label.as_str(),
        status.as_str(),
        conflict.as_str(),
        reason_text(entry).unwrap_or(""),
    ]
    .iter()
    .any(|field| field.to_lowercase().contains(&query))
}

pub fn compare_entries(left: &Entry, right: &Entry, sort: DirectorySort) -> std::cmp::Ordering {
    let stable = || {
        left.owner_label
            .to_lowercase()
            .cmp(&right.owner_label.to_lowercase())
            .then_with(|| left.source.cmp(&right.source))
            .then_with(|| left.id.cmp(&right.id))
    };
    match sort {
        DirectorySort::Owner => stable(),
        DirectorySort::Status => status_rank(left.status)
            .cmp(&status_rank(right.status))
            .then_with(stable),
        DirectorySort::Conflicts => right
            .conflicts
            .len()
            .cmp(&left.conflicts.len())
            .then_with(stable),
    }
}

pub fn status_rank(status: Status) -> u8 {
    match status {
        Status::Conflict => 0,
        Status::Invalid => 1,
        Status::Pending { .. } => 2,
        Status::Active { .. } => 3,
        Status::Unknown => 4,
        Status::Unsupported => 5,
        Status::OmittedByPrecedence => 6,
        Status::Unavailable => 7,
        Status::Disabled => 8,
    }
}

pub fn validate_edit_request(
    request: &HotkeyDirectoryEditRequest,
    snapshot: Option<&Snapshot>,
) -> Result<EditDestination, &'static str> {
    let snapshot = snapshot.ok_or("The shortcut inventory is no longer available.")?;
    if snapshot.publication() < request.publication {
        return Err("The shortcut inventory is older than the selected row.");
    }
    let current_revision = snapshot
        .source_revision(request.source)
        .ok_or("The shortcut owner is no longer present.")?;
    if current_revision != request.source_publication_revision {
        return Err(
            "This shortcut changed after the directory was opened. Select the current row and try again.",
        );
    }
    if snapshot.identity_count(request.source, &request.entry_id) != 1 {
        return Err("This shortcut identity is ambiguous or no longer present.");
    }
    let mut matches = snapshot.entries().iter().filter(|entry| {
        entry.source == request.source
            && entry.id == request.entry_id
            && entry.source_revision == request.source_revision
            && entry.owner == request.owner
            && entry.edit.as_ref() == Some(&request.destination)
    });
    let entry = matches
        .next()
        .ok_or("This shortcut is no longer available for editing.")?;
    if matches.next().is_some() {
        return Err("This shortcut identity is ambiguous and cannot be edited safely.");
    }
    if !entry_is_editable(entry) {
        return Err(
            "The current owner does not provide an editable destination for this shortcut.",
        );
    }
    Ok(request.destination.clone())
}



#[cfg(test)]
mod tests {
    use super::*;
    use super::super::directory::{
        Candidate, CandidateState, MainSetting, Owner, RouteKind, Scope, SourceSnapshot,
    };

    fn row(id: &str, owner: Owner, destination: EditDestination) -> Candidate {
        Candidate {
            id: EntryId::new(id), owner, owner_label: format!("{owner:?}"),
            action_label: id.into(), chord: Some("Ctrl+K".into()), route: RouteKind::LegacyPolling,
            scope: Scope::ProcessWide, source_revision: 3, expected_runtime_generation: None,
            state: CandidateState::Configured, reason: None, edit: Some(destination),
        }
    }

    #[test]
    fn cross_source_conflict_is_searchable_and_sorts_first() {
        let first = row("launcher", Owner::Launcher, EditDestination::MainSettings(MainSetting::Launcher));
        let second = row("sequence", Owner::PasteSequences, EditDestination::PasteSequence {
            sequence_id: Some(1), setting: super::super::directory::PasteSetting::Start,
        });
        let mut unrelated = row("other", Owner::Launcher, EditDestination::MainSettings(MainSetting::Quit));
        unrelated.chord = Some("F9".into());
        let snapshot = Snapshot::from_sources(4, vec![
            SourceSnapshot::new(Source::MainSettings, 3, vec![first, unrelated], vec![]),
            SourceSnapshot::new(Source::PasteSequences, 3, vec![second], vec![]),
        ]);
        let launcher = snapshot.entries().iter().find(|e| e.id.as_str() == "launcher").unwrap();
        assert!(matches_filter(launcher, &snapshot, "sequence"));
        assert_eq!(launcher.conflicts.len(), 1);
        let other = snapshot.entries().iter().find(|e| e.id.as_str() == "other").unwrap();
        assert!(compare_entries(launcher, other, DirectorySort::Conflicts).is_lt());
    }

    #[test]
    fn stale_and_duplicate_owner_rows_cannot_navigate() {
        let destination = EditDestination::MainSettings(MainSetting::Launcher);
        let candidate = row("launcher", Owner::Launcher, destination.clone());
        let request = HotkeyDirectoryEditRequest {
            publication: 4, source: Source::MainSettings, entry_id: EntryId::new("launcher"),
            source_publication_revision: 3, source_revision: 3, owner: Owner::Launcher, destination,
        };
        let single = Snapshot::from_sources(4, vec![SourceSnapshot::new(
            Source::MainSettings, 3, vec![candidate.clone()], vec![])]);
        assert!(validate_edit_request(&request, Some(&single)).is_ok());
        let stale = Snapshot::from_sources(5, vec![SourceSnapshot::new(
            Source::MainSettings, 4, vec![candidate.clone()], vec![])]);
        assert!(validate_edit_request(&request, Some(&stale)).is_err());
        let duplicate = Snapshot::from_sources(4, vec![SourceSnapshot::new(
            Source::MainSettings, 3, vec![candidate.clone(), candidate], vec![])]);
        assert!(validate_edit_request(&request, Some(&duplicate)).is_err());
    }
}
