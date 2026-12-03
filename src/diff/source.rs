//! Read-only source custody for a prepared Diff comparison.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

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
