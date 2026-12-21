//! The buffer thread: owns the finished segments, deletes the ones that aren't
//! needed any more and saves clips.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{fs, io, thread};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use rewind_core::index::SegmentIndex;
use rewind_core::ring::{Evicted, Lease, Ring, Segment, SegmentId};
use rewind_core::snap::snap_outward;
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
    /// Keep what is being looked at, instead of the range before.
    Hold(Option<(Ticks, Ticks)>),
    ClipFinished(Lease, Result<PathBuf, ClipError>),
    Stop,
}

/// How often to try again to delete files that were open.
const RETRY: Duration = Duration::from_secs(1);
/// How long a save waits for the newest frames before it does without them.
const LONGEST_WAIT: Duration = Duration::from_secs(3);

const DISK_LIMIT: &str = "The buffer reached its disk limit, so the oldest part of what \
    you were looking at was deleted.";

pub struct Keeper {
    pub ring: Ring,
    pub folder: Arc<BufferFolder>,
    pub formats: StreamFormats,
    pub clips_folder: PathBuf,
    pub clip_length: Ticks,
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
                Ok(Message::Hold(range)) => self.hold(range, &mut work),
                Ok(Message::ClipFinished(lease, result)) => {
                    self.finish_clip(lease, result, &mut work);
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
        let file = self.folder.segment(id);
        fs::rename(self.folder.unfinished(id), &file)?;
        let bytes = fs::metadata(&file)?.len();
        let (frames, seconds) = (index.frames.len(), index.duration().as_millis_f64() / 1000.0);
        let repeats = index.frames.iter().filter(|frame| frame.repeat).count();
        tracing::debug!(id, bytes, seconds, frames, repeats, audio = ?index.audio, "new segment");
        let segment = Segment { id, index, bytes };
        self.view.add_segment(Arc::new(segment.clone()));
        let evicted = self.ring.push(segment);
        self.delete(evicted, work);
        Ok(())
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
        match fs::remove_file(self.folder.segment(id)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::debug!(id, %error, "can't delete a segment yet");
                false
            }
            _ => true,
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

    /// Saves the last `clip_length` on a thread of its own, since copying a long
    /// clip takes longer than the encoder may wait.
    fn save_requested_clip(&mut self, work: &mut Work) -> io::Result<()> {
        if work.save_by.take().is_none() {
            return Ok(());
        }
        let to = self.ring.segments().next_back().map_or(Ticks(0), |newest| newest.index.end);
        let Some(range) = snap_outward(self.ring.segments(), to - self.clip_length, to) else {
            tracing::warn!("there is nothing to save yet");
            self.view.set_clip(Err("there is nothing to save yet".to_owned()));
            return Ok(());
        };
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
        let (folder, title) = (self.clips_folder.clone(), self.title.clone());
        let sender = self.sender.clone();
        thread::Builder::new().name("save clip".to_owned()).spawn(move || {
            let result = clip::save(&clip, &folder, &title);
            // This thread waits for every clip, so it only fails after an error.
            let _delivered = sender.send(Message::ClipFinished(lease, result));
        })?;
        work.saving += 1;
        Ok(())
    }

    fn finish_clip(&mut self, lease: Lease, result: Result<PathBuf, ClipError>, work: &mut Work) {
        work.saving -= 1;
        match result {
            Ok(path) => {
                tracing::info!(path = %path.display(), "saved a clip");
                self.view.set_clip(Ok(path.clone()));
                work.clips.push(path);
            }
            Err(error) => {
                tracing::error!(%error, "couldn't save the clip");
                self.view.set_clip(Err(error.to_string()));
            }
        }
        let evicted = self.ring.release(lease);
        self.delete(evicted, work);
    }
}
