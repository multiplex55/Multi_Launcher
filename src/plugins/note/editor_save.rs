//! Full-editor first saves distinguish an indexed duplicate (automatic suffix)
//! from an occupied destination that was absent from the canonical inventory.
use super::*;
use std::path::Path;

pub enum EditorFirstSave {
    Written(QuickNoteWrite),
    Conflict(Arc<NoteSaveConflict>),
    BackupWarning {
        saved: QuickNoteWrite,
        warning: anyhow::Error,
    },
}

/// The existing approval can no longer be used, even if the user retries.
#[derive(Debug)]
pub struct RefreshNoteConflict;

impl std::fmt::Display for RefreshNoteConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "The reviewed note could not be verified. Save again to review the current destination",
        )
    }
}

impl std::error::Error for RefreshNoteConflict {}

/// A live editor owns this candidate even if its file has disappeared.
#[derive(Debug)]
pub struct EditorDestinationOccupied(pub String);

impl std::fmt::Display for EditorDestinationOccupied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Another Note Editor already owns or reserves the canonical slug '{}'", self.0)
    }
}

impl std::error::Error for EditorDestinationOccupied {}

#[derive(Clone)]
pub enum EditorSaveChoice {
    Ask,
    AlwaysOverwrite,
    Overwrite(Arc<NoteSaveConflict>),
    SaveAsNew(Arc<NoteSaveConflict>),
}

/// Only the canonical writer can mint a receipt. No caller supplies a path.
pub struct NoteSaveConflict {
    title: String,
    content: String,
    slug: String,
    directory: PathBuf,
    occupied: OccupiedNote,
}

#[derive(PartialEq, Eq)]
struct OccupiedNote {
    path: PathBuf,
    bytes: Vec<u8>,
    #[cfg(windows)]
    directory_ids: Vec<crate::file_operations::NativeFileIdentity>,
    #[cfg(windows)]
    identity: NoteRemovalFileIdentity,
    #[cfg(unix)]
    identity: (u64, u64),
}

#[cfg(windows)]
fn inspect_occupied(
    dir: &Path,
    slug: &str,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<OccupiedNote> {
    let leaf = note_removal_leaf(slug)?;
    let (directory, proof) = open_note_removal_directory(&std::path::absolute(dir)?, dir)?;
    let file = directory
        .open_read(&leaf)
        .map_err(|error| anyhow::anyhow!("Open occupied Note destination: {error:?}"))?;
    inspect_handle(&file, proof, slug, current)
}

#[cfg(windows)]
fn inspect_handle(
    file: &crate::archive::transfer_native::TransferFile,
    proof: NoteRemovalDirectoryProof,
    slug: &str,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<OccupiedNote> {
    use crate::archive::transfer_native::TransferIo;
    use crate::file_operations::{ScanCancellation, final_path_for_handle_verbatim};
    use std::os::windows::fs::MetadataExt;

    let path = final_path_for_handle_verbatim(file.file())?;
    anyhow::ensure!(
        path.parent() == Some(&proof.resolved_path)
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(&format!("{slug}.md"))),
        "Note destination resolved outside the selected file"
    );
    let metadata = file.file().metadata()?;
    let io = TransferIo::new(ScanCancellation::new());
    let mut bytes = Vec::new();
    while (bytes.len() as u64) < metadata.len() {
        anyhow::ensure!(current(), "Note save superseded");
        let length = (metadata.len() - bytes.len() as u64).min(64 * 1024) as usize;
        let (chunk, count) = io.read_at(file, bytes.len() as u64, length)?;
        anyhow::ensure!(
            count > 0 && count <= length,
            "Occupied note changed during review"
        );
        bytes.extend_from_slice(&chunk[..count]);
    }
    Ok(OccupiedNote {
        path,
        bytes,
        directory_ids: proof.identities,
        identity: NoteRemovalFileIdentity {
            file_id: file.identity(),
            creation_time: metadata.creation_time(),
        },
    })
}

#[cfg(unix)]
fn inspect_occupied(
    dir: &Path,
    slug: &str,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<OccupiedNote> {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    let path = dir.join(format!("{slug}.md"));
    let metadata = std::fs::symlink_metadata(&path)?;
    anyhow::ensure!(metadata.is_file() && current(), "Invalid Note destination");
    let mut file = std::fs::File::open(&path)?;
    let opened = file.metadata()?;
    let identity = (opened.dev(), opened.ino());
    anyhow::ensure!(
        identity == (metadata.dev(), metadata.ino()),
        "Note destination changed"
    );
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(OccupiedNote {
        path: path.canonicalize()?,
        bytes,
        identity,
    })
}

#[cfg(windows)]
pub(super) fn replace_reviewed(
    conflict: &NoteSaveConflict,
    current: &dyn Fn() -> bool,
    after_displacement: impl FnOnce(),
) -> anyhow::Result<Option<anyhow::Error>> {
    use crate::archive::transfer_native::TransferIo;
    use crate::file_operations::ScanCancellation;
    use std::os::windows::ffi::OsStrExt;

    let dir = &conflict.directory;
    let leaf = note_removal_leaf(&conflict.slug)?;
    let (directory, proof) = open_note_removal_directory(&std::path::absolute(dir)?, dir)
        .context(RefreshNoteConflict)?;
    let original = conflict
        .occupied
        .path
        .file_name()
        .context("Missing original note name")?;
    let held = directory
        .open_staged_move_source(original, conflict.occupied.identity.file_id)
        .context(RefreshNoteConflict)?;
    let file = held
        .data_file()
        .context("Cannot verify occupied note contents")?;
    anyhow::ensure!(
        inspect_handle(file, proof, &conflict.slug, current).context(RefreshNoteConflict)?
            == conflict.occupied,
        RefreshNoteConflict
    );
    // A crash between the two guarded renames leaves the original discoverable
    // by removing this suffix. Never replace a previous recovery copy.
    let mut backup = original.to_owned();
    backup.push(".note-backup");
    anyhow::ensure!(
        backup.encode_wide().count() <= 255,
        "The note name is too long for a recovery backup. Use Save as New or shorten the title"
    );
    let stage = directory
        .create_stage(&leaf)
        .map_err(|error| anyhow::anyhow!("Stage note replacement: {error:?}"))?;
    let backup_path = dir.join(&backup);
    let admitted = || current() && notes_dir() == *dir;
    let prepare = || -> anyhow::Result<()> {
        let io = TransferIo::new(ScanCancellation::new());
        let bytes = conflict.content.as_bytes();
        let mut offset = 0;
        while offset < bytes.len() {
            anyhow::ensure!(admitted(), "Note save superseded");
            let chunk = &bytes[offset..(offset + 64 * 1024).min(bytes.len())];
            let count = stage.write(&io, offset as u64, chunk)?;
            anyhow::ensure!(count > 0 && count <= chunk.len(), "Incomplete note write");
            offset += count;
        }
        stage.flush()?;
        anyhow::ensure!(admitted(), "Note save superseded");
        held.rename_no_replace(&directory, &backup)
            .with_context(|| {
                format!(
                    "Could not move the reviewed note aside. Check the original and {}",
                    backup_path.display()
                )
            })?;
        Ok(())
    };
    if let Err(error) = prepare() {
        stage.abort().context("Clean up failed note stage")?;
        return Err(error);
    }
    // The exact reviewed object stays pinned. Both publication and rollback
    // refuse to replace any new occupant, including a concurrent outside save.
    after_displacement();
    if let Err(error) = stage.publish(&leaf, admitted) {
        if let Err(restore) = held.rename_no_replace(&directory, original) {
            return Err(anyhow::anyhow!(
                "Could not publish the note ({error}) or restore the original ({restore}). Check the destination and recover the original from {}",
                backup_path.display()
            )).context(RefreshNoteConflict);
        }
        return Err(error).context("Could not save note. Original restored");
    }
    Ok(held.mark_delete_pending().err().map(|error| {
        anyhow::anyhow!(
            "Check the previous note backup at {}: {error}",
            backup_path.display()
        )
    }))
}

#[cfg(not(windows))]
fn replace_reviewed(
    _: &NoteSaveConflict,
    _: &dyn Fn() -> bool,
    _: impl FnOnce(),
) -> anyhow::Result<Option<anyhow::Error>> {
    anyhow::bail!("Checked note overwrite requires Windows. Save as New to keep both notes.")
}

fn overwrite(
    conflict: &NoteSaveConflict,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<EditorFirstSave> {
    let path = conflict.directory.join(format!("{}.md", conflict.slug));
    let warning = replace_reviewed(conflict, current, || {})?;
    let saved = publish_created_note(
        path,
        conflict.slug.clone(),
        conflict.content.clone(),
        publish_note_cache,
    )?;
    Ok(match warning {
        None => EditorFirstSave::Written(saved),
        Some(warning) => EditorFirstSave::BackupWarning { saved, warning },
    })
}

pub fn write_editor_first_note_if(
    draft: &Note,
    content: &str,
    choice: EditorSaveChoice,
    current: impl Fn() -> bool,
    mut reserve: impl FnMut(&str, &Path) -> anyhow::Result<()>,
) -> anyhow::Result<EditorFirstSave> {
    anyhow::ensure!(
        draft.path.as_os_str().is_empty() && draft.slug.is_empty(),
        "Note draft already has an identity"
    );
    let _mutation = NOTE_MUTATION_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("note mutation lock poisoned"))?;
    anyhow::ensure!(current(), "Note write superseded");
    let notes = load_notes()?;
    let (title, content) = first_save_content(draft, content)?;
    let directory = notes_dir();
    reset_slug_lookup();
    for existing in &notes {
        register_slug(&existing.slug);
    }
    if let EditorSaveChoice::Overwrite(conflict) | EditorSaveChoice::SaveAsNew(conflict) = &choice {
        anyhow::ensure!(
            conflict.directory == directory
                && conflict.title == title
                && conflict.content == content,
            RefreshNoteConflict
        );
        if matches!(choice, EditorSaveChoice::Overwrite(_)) {
            anyhow::ensure!(current(), "Note write superseded");
            reserve(
                &conflict.slug,
                &directory.join(format!("{}.md", conflict.slug)),
            )?;
            return overwrite(conflict, &current);
        }
        // Save as New uses the current inventory. Publication still retries
        // without clobbering an unindexed or newly arrived occupant.
        let (path, slug) = create_note_from_registered_slugs(
            &title, &content, &current, true, &mut |slug, path| match reserve(slug, path) {
                Ok(()) => Ok(CandidateReservation::Reserved),
                Err(error) if error.downcast_ref::<EditorDestinationOccupied>()
                    .is_some_and(|occupied| occupied.0 == slug) => Ok(CandidateReservation::Occupied),
                Err(error) => Err(error),
            },
        )?;
        return publish_created_note(path, slug, content, publish_note_cache)
            .map(EditorFirstSave::Written);
    }

    let slug = unique_slug(&title);
    let path = directory.join(format!("{slug}.md"));
    let staged = stage_new_note(&directory, &content)?;
    anyhow::ensure!(current(), "Note write superseded");
    reserve(&slug, &path)?;
    anyhow::ensure!(current(), "Note write superseded");
    match staged.persist_noclobber(&path) {
        Ok(_) => publish_created_note(path, slug, content, publish_note_cache)
            .map(EditorFirstSave::Written),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            drop(error);
            let occupied = inspect_occupied(&directory, &slug, &current)?;
            anyhow::ensure!(current(), "Note write superseded");
            let conflict = NoteSaveConflict {
                title,
                content,
                slug,
                directory,
                occupied,
            };
            if matches!(choice, EditorSaveChoice::AlwaysOverwrite) {
                overwrite(&conflict, &current)
            } else {
                Ok(EditorFirstSave::Conflict(Arc::new(conflict)))
            }
        }
        Err(error) => Err(error.error.into()),
    }
}
