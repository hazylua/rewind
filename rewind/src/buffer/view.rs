//! What the buffer shows the window: its segments and how the recording goes.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crossbeam_channel::Sender;
use ffmpeg_next::{Rational, Rescale};
use rewind_core::placement::Size;
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::time::Ticks;

use super::clip::StreamFormats;
use super::folder::BufferFolder;
use super::keeper::{Cut, Message};
use super::runs::Run;
use crate::audio::Heard;
use crate::encode::{EncoderKind, HandOff, TIME_BASE};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recording {
    #[default]
    Starting,
    Running,
    /// The window is minimised, so there is no picture.
    Paused,
    /// The window closed. Recording goes on when the program has one again.
    TargetLost,
    Stopped,
    /// Stopped by an error, which is among the problems.
    Failed,
}

/// Where the frames of the segments are.
#[derive(Clone)]
pub enum Files {
    /// Every segment is a file.
    Buffer(Arc<BufferFolder>),
    /// The segments are parts of one file.
    Clip(ClipFile),
}

#[derive(Clone)]
pub struct ClipFile {
    pub path: Arc<Path>,
    /// The time of the first frame, in `time_base`.
    pub first: i64,
    pub time_base: Rational,
}

impl ClipFile {
    /// How long after the first frame a `time` in the file is.
    pub fn at(&self, time: i64) -> Ticks {
        Ticks((time - self.first).rescale(self.time_base, TIME_BASE))
    }

    /// The opposite of `at`.
    pub fn time(&self, at: Ticks) -> i64 {
        at.0.rescale(TIME_BASE, self.time_base) + self.first
    }
}

/// What a decoder needs to read the segments.
#[derive(Clone)]
pub struct Source {
    pub files: Files,
    pub formats: StreamFormats,
}

/// What encodes the video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncoderInUse {
    pub kind: EncoderKind,
    pub hand_off: HandOff,
    pub name: &'static str,
}

#[derive(Clone, Default)]
pub struct Status {
    pub title: String,
    pub recording: Recording,
    /// The clip saved last, or why saving it failed.
    pub clip: Option<Result<PathBuf, String>>,
    /// How much of a clip is encoded, from 0 to 1, while that goes on.
    pub progress: Option<f32>,
    /// How saving the whole buffer ended, if that was asked for.
    pub saved_buffer: Option<Result<PathBuf, String>>,
    /// The size of the window's picture, once that is known.
    pub captured: Option<Size>,
    pub encoder: Option<EncoderInUse>,
    /// When the recordings in the buffer started, oldest first.
    pub runs: Arc<[Run]>,
    /// Whose sound is recorded. `None` if it's nobody's.
    pub heard: Option<Heard>,
    /// Problems to show until the user closes them, oldest first.
    pub problems: Vec<String>,
}

/// Finished segments, oldest first.
pub type Segments = Arc<Vec<Arc<Segment>>>;

/// Shared by the recorder and the window. Each side only holds the lock for a
/// moment, so neither can hold up the other.
pub struct BufferView {
    state: Mutex<State>,
    changed: Box<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct State {
    segments: Segments,
    status: Status,
    source: Option<Source>,
    requests: Option<Sender<Message>>,
}

impl BufferView {
    /// `changed` is called after every change, from the thread that made it.
    pub fn new(changed: impl Fn() + Send + Sync + 'static) -> Self {
        Self { state: Mutex::default(), changed: Box::new(changed) }
    }

    /// A clip has the same segments as long as it's open.
    pub fn of_clip(
        changed: impl Fn() + Send + Sync + 'static,
        title: String,
        source: Source,
        segments: Vec<Segment>,
    ) -> Self {
        let status = Status { title, recording: Recording::Stopped, ..Status::default() };
        let segments = Arc::new(segments.into_iter().map(Arc::new).collect());
        let state = State { segments, status, source: Some(source), requests: None };
        Self { state: Mutex::new(state), changed: Box::new(changed) }
    }

    /// Whether more segments may come.
    pub fn is_growing(&self) -> bool {
        !matches!(self.state().status.recording, Recording::Stopped | Recording::Failed)
    }

    /// Finished segments, oldest first.
    pub fn segments(&self) -> Segments {
        Arc::clone(&self.state().segments)
    }

    pub fn status(&self) -> Status {
        self.state().status.clone()
    }

    /// `None` until the encoder is ready.
    pub fn source(&self) -> Option<Source> {
        self.state().source.clone()
    }

    pub fn add_problem(&self, problem: String) {
        self.change(|state| {
            if !state.status.problems.contains(&problem) {
                state.status.problems.push(problem);
            }
        });
    }

    pub fn close_problem(&self, index: usize) {
        let problems = &mut self.state().status.problems;
        if index < problems.len() {
            problems.remove(index);
        }
    }

    /// Saves a clip like the hotkey does. Returns whether the buffer thread could
    /// take the request.
    pub fn save_clip(&self) -> bool {
        self.request(Message::SaveClip)
    }

    /// Saves everything in the buffer as a clip, and `Status::saved_buffer` says how
    /// it went. Returns whether the buffer thread could take the request.
    pub fn save_buffer(&self) -> bool {
        self.state().status.saved_buffer = None;
        self.request(Message::SaveBuffer)
    }

    /// Saves what was recorded in `range` to `path`.
    /// Returns whether the buffer thread could take the request.
    pub fn export(&self, range: (Ticks, Ticks), cut: Cut, path: PathBuf) -> bool {
        self.request(Message::Export(range, cut, path))
    }

    /// Keeps the segments in `range` while they are being looked at, instead of the
    /// range before. Returns whether the buffer thread could take the request.
    pub fn hold(&self, range: Option<(Ticks, Ticks)>) -> bool {
        // Nothing is deleted once nothing is recorded.
        !self.is_growing() || self.request(Message::Hold(range))
    }

    fn request(&self, message: Message) -> bool {
        let requests = self.state().requests.clone();
        requests.is_some_and(|requests| requests.try_send(message).is_ok())
    }

    pub(super) fn set_heard(&self, heard: Result<Heard, String>) {
        let problem = heard.as_ref().err().map(|error| format!("Sound isn't recorded: {error}"));
        self.change(|state| state.status.heard = heard.ok());
        if let Some(problem) = problem {
            self.add_problem(problem);
        }
    }

    pub(super) fn set_progress(&self, progress: Option<f32>) {
        self.change(|state| state.status.progress = progress);
    }

    pub(super) fn set_runs(&self, runs: Vec<Run>) {
        self.change(|state| state.status.runs = runs.into());
    }

    pub(super) fn set_captured(&self, size: Size) {
        self.change(|state| state.status.captured = Some(size));
    }

    pub(super) fn set_encoder(&self, encoder: EncoderInUse) {
        self.change(|state| state.status.encoder = Some(encoder));
        if encoder.kind == EncoderKind::MediaFoundation {
            let problem = "No graphics card here can encode the video, so the processor does. \
                           That can slow the game down. A lower quality or resolution helps.";
            self.add_problem(problem.to_owned());
        }
    }

    pub(crate) fn start(&self, title: String, source: Source, requests: Sender<Message>) {
        self.change(|state| {
            state.status.title = title;
            state.source = Some(source);
            state.requests = Some(requests);
        });
    }

    /// The recorder has ended, because of `error` if there is one.
    pub fn finish(&self, error: Option<String>) {
        self.change(|state| {
            state.requests = None;
            state.status.recording =
                if error.is_some() { Recording::Failed } else { Recording::Stopped };
            state.status.problems.extend(error);
        });
    }

    pub(super) fn set_recording(&self, recording: Recording) {
        let before = self.state().status.recording;
        if before != recording {
            self.change(|state| state.status.recording = recording);
        }
    }

    /// `whole` if it's the whole buffer.
    pub(super) fn set_clip(&self, whole: bool, clip: Result<PathBuf, String>) {
        self.change(|state| {
            if whole {
                state.status.saved_buffer = Some(clip.clone());
            }
            state.status.clip = Some(clip);
        });
    }

    pub(crate) fn add_segment(&self, segment: Arc<Segment>) {
        self.change(|state| Arc::make_mut(&mut state.segments).push(segment));
    }

    pub(crate) fn remove_segments(&self, ids: &[SegmentId]) {
        if !ids.is_empty() {
            self.change(|state| {
                Arc::make_mut(&mut state.segments).retain(|segment| !ids.contains(&segment.id));
            });
        }
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state());
        (self.changed)();
    }

    /// Every change is complete in itself, so the state is fine even if a thread
    /// crashed while it had the lock.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
