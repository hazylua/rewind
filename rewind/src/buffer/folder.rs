//! The files of the buffer on disk.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use rewind_core::ring::SegmentId;

#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    #[error("can't use {path} for the buffer: {source}")]
    Unusable { path: PathBuf, source: io::Error },
    #[error("another rewind is already using {0}")]
    InUse(PathBuf),
}

/// A folder only one rewind uses at a time.
pub struct BufferFolder {
    path: PathBuf,
    /// Windows releases the lock when this closes, also after a crash.
    _lock: File,
}

impl BufferFolder {
    /// Opens the folder and deletes the segments an earlier run left in it.
    /// Other files stay.
    pub fn open(path: &Path) -> Result<Self, FolderError> {
        let unusable = |source| FolderError::Unusable { path: path.to_owned(), source };
        fs::create_dir_all(path).map_err(unusable)?;
        let lock = File::create(path.join("rewind.lock")).map_err(unusable)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(FolderError::InUse(path.to_owned())),
            Err(TryLockError::Error(error)) => return Err(unusable(error)),
        }
        for entry in fs::read_dir(path).map_err(unusable)? {
            let entry = entry.map_err(unusable)?;
            if entry.file_name().to_str().is_some_and(is_segment) {
                fs::remove_file(entry.path()).map_err(unusable)?;
            }
        }
        Ok(Self { path: path.to_owned(), _lock: lock })
    }

    pub fn segment(&self, id: SegmentId) -> PathBuf {
        self.path.join(format!("segment-{id:08}.ts"))
    }

    /// Where a segment is while it's being written.
    pub fn unfinished(&self, id: SegmentId) -> PathBuf {
        self.path.join(format!("segment-{id:08}.ts.part"))
    }
}

/// Whether a file name is one that `segment` or `unfinished` makes.
fn is_segment(name: &str) -> bool {
    let name = name.strip_suffix(".part").unwrap_or(name);
    name.strip_prefix("segment-")
        .and_then(|rest| rest.strip_suffix(".ts"))
        .is_some_and(|id| id.len() >= 8 && id.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clears_old_segments_and_nothing_else() {
        let path = std::env::temp_dir().join(format!("rewind-folder-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        let kept = ["holiday.ts", "segment-1.ts", "segment-0000000x.ts", "segment-00000001.mp4"];
        let removed = ["segment-00000001.ts", "segment-00000002.ts.part", "segment-123456789.ts"];
        for name in kept.iter().chain(&removed) {
            fs::write(path.join(name), "").unwrap();
        }

        let folder = BufferFolder::open(&path).unwrap();
        assert!(kept.iter().all(|name| path.join(name).exists()));
        assert!(!removed.iter().any(|name| path.join(name).exists()));
        assert!(matches!(BufferFolder::open(&path), Err(FolderError::InUse(_))));
        drop(folder);
        assert!(BufferFolder::open(&path).is_ok());
        fs::remove_dir_all(&path).unwrap();
    }
}
