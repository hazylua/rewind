//! What the buffer shows the window: its segments and how the recording goes.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crossbeam_channel::Sender;
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::time::Ticks;

use super::clip::StreamFormats;
use super::folder::BufferFolder;
use super::keeper::Message;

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

/// What a decoder needs to read the segments.
#[derive(Clone)]
pub struct Source {
    pub folder: Arc<BufferFolder>,
    pub formats: StreamFormats,
}

#[derive(Clone, Default)]
pub struct Status {
    pub title: String,
    pub recording: Recording,
    /// The clip saved last, or why saving it failed.
    pub clip: Option<Result<PathBuf, String>>,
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

    /// Saves what was recorded in `range` to `path`, from keyframe to keyframe.
    /// Returns whether the buffer thread could take the request.
    pub fn export(&self, range: (Ticks, Ticks), path: PathBuf) -> bool {
        self.request(Message::Export(range, path))
    }

    /// Keeps the segments in `range` while they are being looked at, instead of the
    /// range before. Returns whether the buffer thread could take the request.
    pub fn hold(&self, range: Option<(Ticks, Ticks)>) -> bool {
        self.request(Message::Hold(range))
    }

    fn request(&self, message: Message) -> bool {
        let requests = self.state().requests.clone();
        requests.is_some_and(|requests| requests.try_send(message).is_ok())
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

    pub(super) fn set_clip(&self, clip: Result<PathBuf, String>) {
        self.change(|state| state.status.clip = Some(clip));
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
