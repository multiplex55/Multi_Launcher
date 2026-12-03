//! Read-only source custody for a prepared Diff comparison.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Keeps the admitted directory open while the path-based scanner runs.
pub(super) struct CheckedDirectory {
    path: PathBuf,
    _handle: fs::File,
    #[cfg(windows)]
    identity: crate::file_operations::NativeFileIdentity,
    #[cfg(unix)]
    identity: (u64, u64),
}

impl CheckedDirectory {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let mut options = fs::File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows::Win32::Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE,
            };
            options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0);
            options.share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0);
        }
        let handle = options.open(path)?;
        let metadata = handle.metadata()?;
        if !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected a directory",
            ));
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            path: path.to_owned(),
            #[cfg(windows)]
            identity: crate::file_operations::native_file_identity(&handle)?,
            #[cfg(unix)]
            identity: (metadata.dev(), metadata.ino()),
            _handle: handle,
        })
    }

    pub(super) fn recheck(&self) -> io::Result<()> {
        let _current = Self::open(&self.path)?;
        #[cfg(any(windows, unix))]
        if self.identity != _current.identity {
            return Err(io::Error::other(
                "Directory changed during comparison. Compare the folders again.",
            ));
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct CheckedSource {
    path: PathBuf,
    file: fs::File,
    metadata: fs::Metadata,
    #[cfg(windows)]
    native: crate::file_operations::NativeFileIdentity,
}

impl CheckedSource {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let file = fs::File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected a regular file",
            ));
        }
        Ok(Self {
            path: path.to_owned(),
            #[cfg(windows)]
            native: crate::file_operations::native_file_identity(&file)?,
            file,
            metadata,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
    pub(super) fn file_mut(&mut self) -> &mut fs::File {
        &mut self.file
    }
    pub(super) fn metadata(&self) -> &fs::Metadata {
        &self.metadata
    }

    pub(super) fn recheck(&self) -> io::Result<()> {
        let current = Self::open(&self.path)?;
        let matches =
            self.same_metadata(&self.file.metadata()?) && self.same_metadata(&current.metadata);
        #[cfg(windows)]
        let matches = matches && self.native == current.native;
        if !matches {
            return Err(io::Error::other(
                "Source changed during comparison. Compare the files again.",
            ));
        }
        Ok(())
    }

    fn same_metadata(&self, metadata: &fs::Metadata) -> bool {
        let original = &self.metadata;
        let matches = original.len() == metadata.len()
            && original.modified().ok() == metadata.modified().ok();
        #[cfg(unix)]
        let matches = {
            use std::os::unix::fs::MetadataExt;
            matches && original.dev() == metadata.dev() && original.ino() == metadata.ino()
        };
        matches
    }
}
