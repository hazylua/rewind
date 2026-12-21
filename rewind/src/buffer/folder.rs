//! The files of the buffer on disk.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use rewind_core::index::SegmentIndex;
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::saved_index::{from_text, to_text};

use super::runs::{self, LocalTime, Run};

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
    /// Opens the folder, which may have segments from an earlier run.
    pub fn open(path: &Path) -> Result<Self, FolderError> {
        let unusable = |source| FolderError::Unusable { path: path.to_owned(), source };
        fs::create_dir_all(path).map_err(unusable)?;
        let lock = File::create(path.join("rewind.lock")).map_err(unusable)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(FolderError::InUse(path.to_owned())),
            Err(TryLockError::Error(error)) => return Err(unusable(error)),
        }
        Ok(Self { path: path.to_owned(), _lock: lock })
    }

    /// Returns the complete segments an earlier run left, oldest first, and deletes
    /// its other files. All of them go if `wanted` is false, or if that run recorded
    /// something with another `identity`, since the two can't be joined.
    pub fn recover(&self, identity: &str, wanted: bool) -> Result<Vec<Segment>, FolderError> {
        let unusable = |source| FolderError::Unusable { path: self.path.clone(), source };
        let about = self.path.join("buffer.txt");
        let fits = wanted && fs::read_to_string(&about).is_ok_and(|earlier| earlier == identity);
        let mut segments = Vec::new();
        let mut leftover = Vec::new();
        for entry in fs::read_dir(&self.path).map_err(unusable)? {
            let entry = entry.map_err(unusable)?;
            let name = entry.file_name();
            let Some((id, kind)) = name.to_str().and_then(parse) else { continue };
            match self.read(id).filter(|_| fits) {
                Some(segment) if kind == "ts" => segments.push(segment),
                Some(_) if kind == "index" => {}
                _ => leftover.push(entry.path()),
            }
        }
        for path in leftover {
            fs::remove_file(path).map_err(unusable)?;
        }
        fs::write(about, identity).map_err(unusable)?;
        segments.sort_by_key(|segment| segment.id);
        Ok(segments)
    }

    /// Notes that a run starts, whose first segment comes after `recovered`. Returns all
    /// runs in the buffer, oldest first.
    pub fn start_run(&self, recovered: &[Segment], started: LocalTime) -> io::Result<Vec<Run>> {
        let path = self.path.join("runs.txt");
        // Buffers from before there were labels don't have the file.
        let earlier = fs::read_to_string(&path).unwrap_or_default();
        let mut runs = runs::still_there(runs::from_text(&earlier), recovered);
        let first = recovered.last().map_or(0, |last| last.id + 1);
        runs.push(Run { first, started });
        fs::write(path, runs::to_text(&runs))?;
        Ok(runs)
    }

    /// A segment that is completely there.
    fn read(&self, id: SegmentId) -> Option<Segment> {
        let (index, bytes) = from_text(&fs::read_to_string(self.index(id)).ok()?)?;
        let found = fs::metadata(self.segment(id)).ok()?.len();
        (found == bytes).then_some(Segment { id, index, bytes })
    }

    /// Gives a segment that is completely written its name. Returns its size.
    pub fn finish(&self, id: SegmentId, index: &SegmentIndex) -> io::Result<u64> {
        let unfinished = self.unfinished(id);
        let bytes = fs::metadata(&unfinished)?.len();
        // First, so that a segment with its final name always has one.
        fs::write(self.index(id), to_text(index, bytes))?;
        fs::rename(unfinished, self.segment(id))?;
        Ok(bytes)
    }

    /// Fails while something has the video file open.
    pub fn delete(&self, id: SegmentId) -> io::Result<()> {
        for path in [self.segment(id), self.index(id)] {
            match fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn segment(&self, id: SegmentId) -> PathBuf {
        self.path.join(format!("segment-{id:08}.ts"))
    }

    fn index(&self, id: SegmentId) -> PathBuf {
        self.path.join(format!("segment-{id:08}.index"))
    }

    /// Where a segment is while it's being written.
    pub fn unfinished(&self, id: SegmentId) -> PathBuf {
        self.path.join(format!("segment-{id:08}.ts.part"))
    }
}

/// The segment and the ending of a file name that one of the functions above makes.
fn parse(name: &str) -> Option<(SegmentId, &str)> {
    let (id, kind) = name.strip_prefix("segment-")?.split_once('.')?;
    let is_ours = id.len() >= 8 && id.bytes().all(|byte| byte.is_ascii_digit());
    let is_kind = ["ts", "ts.part", "index"].contains(&kind);
    (is_ours && is_kind).then(|| Some((id.parse().ok()?, kind)))?
}

#[cfg(test)]
mod tests {
    use rewind_core::index::FrameEntry;
    use rewind_core::time::Ticks;

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("rewind-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn index(id: SegmentId) -> SegmentIndex {
        let start = Ticks::from_seconds(id as i64 * 2);
        let frame = FrameEntry { at: start, number: id, keyframe: true, repeat: false };
        let end = start + Ticks::from_seconds(2);
        SegmentIndex { start, end, frames: vec![frame], audio: None }
    }

    fn write(folder: &BufferFolder, id: SegmentId) {
        fs::write(folder.unfinished(id), "video").unwrap();
        assert_eq!(folder.finish(id, &index(id)).unwrap(), 5);
    }

    #[test]
    fn clears_leftovers_and_nothing_else() {
        let path = folder("leftovers");
        let kept = ["holiday.ts", "segment-1.ts", "segment-0000000x.ts", "segment-00000001.mp4"];
        let removed = ["segment-00000001.ts", "segment-00000002.ts.part", "segment-123456789.ts"];
        for name in kept.iter().chain(&removed) {
            fs::write(path.join(name), "").unwrap();
        }

        let folder = BufferFolder::open(&path).unwrap();
        assert_eq!(folder.recover("game", true).unwrap(), []);
        assert!(kept.iter().all(|name| path.join(name).exists()));
        assert!(!removed.iter().any(|name| path.join(name).exists()));
        assert!(matches!(BufferFolder::open(&path), Err(FolderError::InUse(_))));
        drop(folder);
        assert!(BufferFolder::open(&path).is_ok());
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn recovers_only_what_is_complete() {
        let path = folder("recover");
        let earlier = BufferFolder::open(&path).unwrap();
        earlier.recover("game", true).unwrap();
        for id in [3, 4, 5, 6, 10] {
            write(&earlier, id);
        }
        // Cut off, without an index, and still being written.
        fs::write(earlier.segment(4), "vid").unwrap();
        fs::remove_file(earlier.index(5)).unwrap();
        fs::write(earlier.unfinished(11), "vid").unwrap();
        drop(earlier);

        let later = BufferFolder::open(&path).unwrap();
        let ids = |segments: Vec<Segment>| segments.iter().map(|s| s.id).collect::<Vec<_>>();
        let segments = later.recover("game", true).unwrap();
        assert_eq!(segments[0], Segment { id: 3, index: index(3), bytes: 5 });
        assert_eq!(ids(segments), [3, 6, 10]);
        assert!(!later.unfinished(11).exists() && !later.index(4).exists());

        let started =
            |time: &str| LocalTime { date: "2026-01-31".to_owned(), time: time.to_owned() };
        let start = |recovered: &[Segment], time| {
            let runs = later.start_run(recovered, started(time)).unwrap();
            runs.into_iter().map(|run| (run.first, run.started.time)).collect::<Vec<_>>()
        };
        let segments = later.recover("game", true).unwrap();
        assert_eq!(start(&segments, "10:00:00"), [(11, "10:00:00".to_owned())]);
        // That run left no segment, so the next one has the same number.
        assert_eq!(start(&segments, "11:00:00"), [(11, "11:00:00".to_owned())]);
        write(&later, 11);
        let segments = later.recover("game", true).unwrap();
        let both = [(11, "11:00:00".to_owned()), (12, "12:00:00".to_owned())];
        assert_eq!(start(&segments, "12:00:00"), both);

        assert_eq!(ids(later.recover("another game", true).unwrap()), []);
        assert_eq!(start(&[], "13:00:00"), [(0, "13:00:00".to_owned())]);
        assert!(!later.segment(3).exists() && !later.index(3).exists());
        fs::remove_dir_all(&path).unwrap();
    }
}
