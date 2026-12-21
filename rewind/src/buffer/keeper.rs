//! The buffer thread: owns the finished segments, deletes the ones that aren't
//! needed any more and saves clips.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{io, thread};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use rewind_core::index::SegmentIndex;
use rewind_core::ring::{Evicted, Lease, Ring, Segment, SegmentId};
use rewind_core::snap::{ClipRange, snap_outward};
use rewind_core::time::Ticks;

use super::clip::{self, Clip, ClipError, Part, StreamFormats};
use super::folder::BufferFolder;
use super::view::BufferView;

pub enum Message {
    /// A segment is completely written, but still has its unfinished name.
    Closed(SegmentId, SegmentIndex),
    /// Everything recorded before the last request to cut is in closed segments.
    UpToDate,
    SaveClip,
    /// Save everything that is in the buffer. `Status::saved_buffer` answers it.
    SaveBuffer,
    Limit(Limits),
    /// Save what was recorded in a range to a file.
    Export((Ticks, Ticks), PathBuf),
    /// Keep what is being looked at, instead of the range before.
    Hold(Option<(Ticks, Ticks)>),
    ClipFinished {
        lease: Lease,
        whole: bool,
        result: Result<PathBuf, ClipError>,
    },
    Stop,
}

/// The settings that apply while recording goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub length: Ticks,
    pub max_bytes: u64,
    pub clips_folder: PathBuf,
    /// How much the hotkey saves.
    pub clip_length: Ticks,
}

/// How often to try again to delete files that were open.
const RETRY: Duration = Duration::from_secs(1);
/// How long a save waits for the newest frames before it does without them.
const LONGEST_WAIT: Duration = Duration::from_secs(3);

const DISK_LIMIT: &str = "The buffer reached its disk limit, so the oldest part of what \
    you were looking at was deleted.";

pub struct Keeper {
    pub ring: Ring,
    /// What an earlier run left, oldest first.
    pub recovered: Vec<Segment>,
    pub folder: Arc<BufferFolder>,
    pub formats: StreamFormats,
    pub limits: Limits,
    /// Names the clips.
    pub title: String,
    pub cut_requested: Arc<AtomicBool>,
    pub view: Arc<BufferView>,
    pub sender: Sender<Message>,
    pub receiver: Receiver<Message>,
}

/// What is there at the end.
#[derive(Debug)]
pub struct Kept {
    pub segments: usize,
    pub recorded: Ticks,
    pub bytes: u64,
    pub clips: Vec<PathBuf>,
}

/// What changes while the thread runs.
#[derive(Default)]
struct Work {
    /// When to save even without the newest frames.
    save_by: Option<Instant>,
    /// Whether that is the whole buffer.
    save_all: bool,
    saving: usize,
    /// On what the window shows.
    held: Option<Lease>,
    clips: Vec<PathBuf>,
    /// Segments whose files couldn't be deleted yet.
    undeleted: BTreeSet<SegmentId>,
}

impl Keeper {
    /// Runs until `Message::Stop`, and then until every clip is saved.
    pub fn run(mut self) -> io::Result<Kept> {
        let mut work = Work::default();
        for segment in std::mem::take(&mut self.recovered) {
            self.keep(segment, &mut work);
        }
        let mut stopping = false;
        while !stopping || work.saving > 0 {
            let wait = match work.save_by {
                Some(by) => RETRY.min(by.saturating_duration_since(Instant::now())),
                None => RETRY,
            };
            match self.receiver.recv_timeout(wait) {
                Ok(Message::Closed(id, index)) => self.add(id, index, &mut work)?,
                Ok(Message::UpToDate) => self.save_requested_clip(&mut work)?,
                Ok(Message::SaveClip) => self.request_clip(&mut work),
                Ok(Message::SaveBuffer) => {
                    work.save_all = true;
                    self.request_clip(&mut work);
                }
                Ok(Message::Limit(limits)) => self.limit(limits, &mut work),
                Ok(Message::Export(range, path)) => self.export(range, path, &mut work)?,
                Ok(Message::Hold(range)) => self.hold(range, &mut work),
                Ok(Message::ClipFinished { lease, whole, result }) => {
                    self.finish_clip(lease, whole, result, &mut work);
                }
                Ok(Message::Stop) => {
                    stopping = true;
                    self.save_requested_clip(&mut work)?;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if work.save_by.is_some_and(|by| by <= Instant::now()) {
                        tracing::warn!("saving without the newest frames: the encoder is stuck");
                        self.save_requested_clip(&mut work)?;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.retry_deleting(&mut work);
        }
        Ok(Kept {
            segments: self.ring.segments().count(),
            recorded: self.ring.recorded(),
            bytes: self.ring.bytes_on_disk(),
            clips: work.clips,
        })
    }

    fn add(&mut self, id: SegmentId, index: SegmentIndex, work: &mut Work) -> io::Result<()> {
        let bytes = self.folder.finish(id, &index)?;
        let (frames, seconds) = (index.frames.len(), index.duration().as_millis_f64() / 1000.0);
        let repeats = index.frames.iter().filter(|frame| frame.repeat).count();
        tracing::debug!(id, bytes, seconds, frames, repeats, audio = ?index.audio, "new segment");
        self.keep(Segment { id, index, bytes }, work);
        Ok(())
    }

    fn keep(&mut self, segment: Segment, work: &mut Work) {
        self.view.add_segment(Arc::new(segment.clone()));
        let evicted = self.ring.push(segment);
        self.delete(evicted, work);
    }

    fn limit(&mut self, limits: Limits, work: &mut Work) {
        tracing::info!(?limits, "the settings changed");
        let evicted = self.ring.set_length(limits.length);
        self.delete(evicted, work);
        let evicted = self.ring.set_max_bytes(limits.max_bytes);
        self.delete(evicted, work);
        self.limits = limits;
    }

    fn delete(&mut self, evicted: Evicted, work: &mut Work) {
        let mut waiting = vec![evicted];
        while let Some(evicted) = waiting.pop() {
            if evicted.took_pinned {
                tracing::warn!("the disk limit was reached, so the oldest pinned part was deleted");
                self.view.add_problem(DISK_LIMIT.to_owned());
            }
            self.view.remove_segments(&evicted.segments);
            for id in evicted.segments {
                if self.try_delete(id) {
                    self.ring.deleted(id);
                } else {
                    work.undeleted.insert(id);
                    waiting.push(self.ring.delete_failed(id));
                }
            }
        }
    }

    fn retry_deleting(&mut self, work: &mut Work) {
        let undeleted = std::mem::take(&mut work.undeleted);
        for id in undeleted {
            if self.try_delete(id) {
                self.ring.deleted(id);
            } else {
                work.undeleted.insert(id);
            }
        }
    }

    /// Fails while something has the file open.
    fn try_delete(&self, id: SegmentId) -> bool {
        match self.folder.delete(id) {
            Err(error) => {
                tracing::debug!(id, %error, "can't delete a segment yet");
                false
            }
            Ok(()) => true,
        }
    }

    /// The new lease comes first, so that nothing both ranges share is lost.
    fn hold(&mut self, range: Option<(Ticks, Ticks)>, work: &mut Work) {
        let lease = range.map(|(from, to)| self.ring.lease(from, to));
        if let Some(before) = std::mem::replace(&mut work.held, lease) {
            let evicted = self.ring.release(before);
            self.delete(evicted, work);
        }
    }

    /// Asks for the newest frames first. Pressing the key again before they arrive
    /// changes nothing.
    fn request_clip(&self, work: &mut Work) {
        if work.save_by.is_none() {
            tracing::info!("saving a clip");
            work.save_by = Some(Instant::now() + LONGEST_WAIT);
            self.cut_requested.store(true, Ordering::Relaxed);
        }
    }

    /// Saves the last `clip_length`, or everything.
    fn save_requested_clip(&mut self, work: &mut Work) -> io::Result<()> {
        if work.save_by.take().is_none() {
            return Ok(());
        }
        let whole = std::mem::take(&mut work.save_all);
        let to = self.ring.segments().next_back().map_or(Ticks(0), |newest| newest.index.end);
        let oldest = self.ring.segments().next().map_or(Ticks(0), |oldest| oldest.index.start);
        let from = if whole { oldest } else { to - self.limits.clip_length };
        let Some(range) = snap_outward(self.ring.segments(), from, to) else {
            tracing::warn!("there is nothing to save yet");
            self.view.set_clip(whole, Err("there is nothing to save yet".to_owned()));
            return Ok(());
        };
        let (folder, title) = (self.limits.clips_folder.clone(), self.title.clone());
        self.save(range, whole, work, move |clip| clip::save(clip, &folder, &title))
    }

    fn export(
        &mut self,
        (from, to): (Ticks, Ticks),
        path: PathBuf,
        work: &mut Work,
    ) -> io::Result<()> {
        let range = snap_outward(self.ring.segments(), from, to);
        let Some(range) = range.filter(|range| range.start <= from && range.end >= to) else {
            let error = "part of the selection isn't in the buffer any more";
            tracing::warn!("{error}");
            self.view.set_clip(false, Err(error.to_owned()));
            return Ok(());
        };
        self.save(range, false, work, move |clip| clip::save_as(clip, &path).map(|()| path))
    }

    /// Runs `write` on a thread of its own, since copying a long clip takes longer
    /// than the encoder may wait.
    fn save(
        &mut self,
        range: ClipRange,
        whole: bool,
        work: &mut Work,
        write: impl FnOnce(&Clip) -> Result<PathBuf, ClipError> + Send + 'static,
    ) -> io::Result<()> {
        let parts = range.parts.into_iter().filter_map(|part| {
            let segment = self.ring.segments().find(|segment| segment.id == part.segment)?;
            let file = self.folder.segment(segment.id);
            Some(Part { file, index: segment.index.clone(), frames: part.frames })
        });
        let clip = Clip {
            start: range.start,
            end: range.end,
            parts: parts.collect(),
            formats: self.formats.clone(),
        };
        let lease = self.ring.lease(range.start, range.end);
        let sender = self.sender.clone();
        thread::Builder::new().name("save clip".to_owned()).spawn(move || {
            let result = write(&clip);
            // This thread waits for every clip, so it only fails after an error.
            let _delivered = sender.send(Message::ClipFinished { lease, whole, result });
        })?;
        work.saving += 1;
        Ok(())
    }

    fn finish_clip(
        &mut self,
        lease: Lease,
        whole: bool,
        result: Result<PathBuf, ClipError>,
        work: &mut Work,
    ) {
        work.saving -= 1;
        match result {
            Ok(path) => {
                tracing::info!(path = %path.display(), "saved a clip");
                self.view.set_clip(whole, Ok(path.clone()));
                work.clips.push(path);
            }
            Err(error) => {
                tracing::error!(%error, "couldn't save the clip");
                self.view.set_clip(whole, Err(error.to_string()));
            }
        }
        let evicted = self.ring.release(lease);
        self.delete(evicted, work);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use crossbeam_channel::unbounded;

    use super::*;
    use crate::buffer::test_segments::{encode_video, write_segments};
    use crate::encode::AudioEncoder;

    fn limits(path: &Path, seconds: i64) -> Limits {
        Limits {
            length: Ticks::from_seconds(seconds),
            max_bytes: u64::MAX,
            clips_folder: path.join("clips"),
            clip_length: Ticks::from_seconds(1),
        }
    }

    /// Runs a keeper that has five seconds recorded until it has carried out
    /// `requests`, and returns what it kept and what it says about the last clip.
    fn carry_out(
        path: &Path,
        requests: Vec<Message>,
    ) -> (Vec<Segment>, Kept, Option<Result<PathBuf, String>>) {
        let folder = Arc::new(BufferFolder::open(path).unwrap());
        let (video, packets) = encode_video();
        let mut audio = AudioEncoder::new().unwrap();
        let formats = StreamFormats {
            video: ffmpeg_next::codec::Parameters::from(&video),
            audio: audio.parameters(),
        };
        let segments = write_segments(path, &video, &mut audio, packets);
        let mut ring = Ring::new(Ticks::from_seconds(60), u64::MAX);
        for segment in &segments {
            assert_eq!(ring.push(segment.clone()), Evicted::default());
        }
        let (sender, receiver) = unbounded();
        for request in requests.into_iter().chain([Message::Stop]) {
            sender.send(request).unwrap();
        }
        let view = Arc::new(BufferView::new(|| {}));
        let keeper = Keeper {
            ring,
            recovered: Vec::new(),
            folder,
            formats,
            limits: limits(path, 60),
            title: "test".to_owned(),
            cut_requested: Arc::default(),
            view: Arc::clone(&view),
            sender,
            receiver,
        };
        let kept = keeper.run().unwrap();
        (segments, kept, view.status().clip)
    }

    #[test]
    fn exports_a_selection_with_everything_in_it() {
        let path = std::env::temp_dir().join(format!("rewind-export-{}", std::process::id()));
        let file = path.join("chosen name.mp4");
        fs::create_dir_all(&path).unwrap();
        fs::write(&file, "an older file, which the dialog asked about").unwrap();
        let range = (Ticks::from_millis(1234), Ticks::from_millis(3210));
        let (segments, kept, clip) = carry_out(&path, vec![Message::Export(range, file.clone())]);
        assert_eq!(clip, Some(Ok(file.clone())));
        assert_eq!(kept.clips, std::slice::from_ref(&file));

        // Keyframes are half a second apart, and the times a little uneven.
        let copied = snap_outward(&segments, range.0, range.1).unwrap();
        let expected = segments
            .iter()
            .flat_map(|segment| &segment.index.frames)
            .filter(|frame| (copied.start..copied.end).contains(&frame.at));
        let frames = crate::frame_check::read_frames(&file).unwrap();
        assert_eq!(frames.len(), expected.count());
        let end = copied.start + frames.last().unwrap().shown_at;
        assert!(copied.start <= range.0 && end >= range.1, "{copied:?}");
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn an_export_of_something_deleted_fails_and_says_so() {
        let path = std::env::temp_dir().join(format!("rewind-export-old-{}", std::process::id()));
        let file = path.join("clip.mp4");
        let range = (Ticks::from_seconds(-3), Ticks::from_seconds(2));
        let (_, kept, clip) = carry_out(&path, vec![Message::Export(range, file.clone())]);
        assert!(clip.unwrap().unwrap_err().contains("selection"));
        assert!(kept.clips.is_empty() && !file.exists());
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn a_shorter_length_applies_at_once_and_deletes_the_files() {
        let path = std::env::temp_dir().join(format!("rewind-limit-{}", std::process::id()));
        let (segments, kept, _) = carry_out(&path, vec![Message::Limit(limits(&path, 2))]);
        assert!(kept.segments < segments.len(), "{} of {}", kept.segments, segments.len());
        let is_segment = |name: &str| name.ends_with(".ts");
        let files = fs::read_dir(&path).unwrap();
        let left =
            files.filter(|file| is_segment(file.as_ref().unwrap().file_name().to_str().unwrap()));
        assert_eq!(left.count(), kept.segments);
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn saves_the_whole_buffer() {
        let path = std::env::temp_dir().join(format!("rewind-whole-{}", std::process::id()));
        // Nobody encodes here, so stopping is what carries out the request.
        let (segments, kept, clip) = carry_out(&path, vec![Message::SaveBuffer]);
        let file = clip.unwrap().unwrap();
        assert_eq!(kept.clips, std::slice::from_ref(&file));
        let frames = crate::frame_check::read_frames(&file).unwrap();
        let recorded: usize = segments.iter().map(|segment| segment.index.frames.len()).sum();
        assert_eq!(frames.len(), recorded);
        fs::remove_dir_all(&path).unwrap();
    }
}
