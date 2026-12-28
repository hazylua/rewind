use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use crossbeam_channel::Sender;
use ffmpeg_next::{Rational, Rescale};
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::time::Ticks;

use super::clip::StreamFormats;
use super::folder::BufferFolder;
use super::keeper::{Cut, Message};
use super::runs::Run;
use crate::audio::Heard;
use crate::encode::{EncoderKind, TIME_BASE, VideoFormat};
use crate::messages::message;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recording {
    #[default]
    Starting,
    Running,
    Paused,
    TargetLost,
    Stopped,
    Ended,
    Failed,
}

impl Recording {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Paused | Self::TargetLost)
    }

    pub fn can_save(self) -> bool {
        matches!(self, Self::Running | Self::Paused | Self::TargetLost | Self::Stopped)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureInUse {
    Game,
    Window,
    WindowInstead,
}

#[derive(Clone)]
pub enum Files {
    Buffer(Arc<BufferFolder>),
    Clip(ClipFile),
}

#[derive(Clone)]
pub struct ClipFile {
    pub path: Arc<Path>,
    pub first: i64,
    pub time_base: Rational,
}

impl ClipFile {
    pub fn at(&self, time: i64) -> Ticks {
        Ticks((time - self.first).rescale(self.time_base, TIME_BASE))
    }

    pub fn time(&self, at: Ticks) -> i64 {
        at.0.rescale(TIME_BASE, self.time_base) + self.first
    }
}

#[derive(Clone)]
pub struct Source {
    pub files: Files,
    pub formats: StreamFormats,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncoderInUse {
    pub kind: EncoderKind,
    pub name: &'static str,
}

#[derive(Clone, Default)]
pub struct Status {
    pub title: String,
    pub recording: Recording,
    pub capture: Option<CaptureInUse>,
    pub clip: Option<Result<PathBuf, String>>,
    pub progress: Option<f32>,
    pub saved_buffer: Option<Result<PathBuf, String>>,
    pub captured: Option<VideoFormat>,
    pub encoder: Option<EncoderInUse>,
    pub runs: Arc<[Run]>,
    pub heard: Option<Heard>,
    pub problems: Vec<String>,
}

pub type Segments = Arc<Vec<Arc<Segment>>>;

pub struct BufferView {
    state: Mutex<State>,
    changed: Box<dyn Fn() + Send + Sync>,
    notify: OnceLock<Notify>,
}

type Notify = Box<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct State {
    segments: Segments,
    status: Status,
    source: Option<Source>,
    requests: Option<Sender<Message>>,
    why_not_game: Option<String>,
}

impl BufferView {
    pub fn new(changed: impl Fn() + Send + Sync + 'static) -> Self {
        Self { state: Mutex::default(), changed: Box::new(changed), notify: OnceLock::new() }
    }

    pub fn of_clip(
        changed: impl Fn() + Send + Sync + 'static,
        title: String,
        source: Source,
        segments: Vec<Segment>,
    ) -> Self {
        let status = Status { title, recording: Recording::Ended, ..Status::default() };
        let segments = Arc::new(segments.into_iter().map(Arc::new).collect());
        let state = State { segments, status, source: Some(source), ..State::default() };
        Self { state: Mutex::new(state), changed: Box::new(changed), notify: OnceLock::new() }
    }

    pub fn notify_with(&self, notify: impl Fn(&str) + Send + Sync + 'static) {
        let _first = self.notify.set(Box::new(notify));
    }

    pub fn is_growing(&self) -> bool {
        self.state().status.recording.is_active()
    }

    pub fn takes_requests(&self) -> bool {
        self.state().requests.is_some()
    }

    pub fn segments(&self) -> Segments {
        Arc::clone(&self.state().segments)
    }

    pub fn status(&self) -> Status {
        self.state().status.clone()
    }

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

    pub fn save_clip(&self) -> bool {
        self.request(Message::SaveClip)
    }

    pub fn save_buffer(&self) -> bool {
        self.state().status.saved_buffer = None;
        self.request(Message::SaveBuffer)
    }

    pub fn export(&self, range: (Ticks, Ticks), cut: Cut, path: PathBuf) -> bool {
        self.request(Message::Export(range, cut, path))
    }

    pub fn hold(&self, range: Option<(Ticks, Ticks)>) -> bool {
        !self.takes_requests() || self.request(Message::Hold(range))
    }

    fn request(&self, message: Message) -> bool {
        let requests = self.state().requests.clone();
        requests.is_some_and(|requests| requests.try_send(message).is_ok())
    }

    pub(super) fn set_capture(&self, capture: CaptureInUse) {
        self.change(|state| {
            state.status.capture = Some(capture);
            if capture == CaptureInUse::Game
                && let Some(solved) = state.why_not_game.take()
            {
                state.status.problems.retain(|problem| *problem != solved);
            }
        });
    }

    pub(super) fn explain_window_capture(&self, why_not_game: String) {
        let is_shown = self.state().status.problems.contains(&why_not_game);
        self.add_problem(why_not_game.clone());
        if !is_shown && let Some(notify) = self.notify.get() {
            notify(&why_not_game);
        }
        self.state().why_not_game = Some(why_not_game);
    }

    pub(super) fn set_heard(&self, heard: Result<Heard, String>) {
        let problem =
            heard.as_ref().err().map(|error| message!("sound.notRecorded", error = error));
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

    pub(super) fn set_captured(&self, format: VideoFormat) {
        self.change(|state| state.status.captured = Some(format));
    }

    pub(super) fn set_encoder(&self, encoder: EncoderInUse) {
        self.change(|state| state.status.encoder = Some(encoder));
        if encoder.kind == EncoderKind::MediaFoundation {
            self.add_problem(message!("encoder.usesProcessor").to_owned());
        }
    }

    pub(crate) fn start(&self, title: String, source: Source, requests: Sender<Message>) {
        self.change(|state| {
            state.status.title = title;
            state.source = Some(source);
            state.requests = Some(requests);
        });
    }

    pub fn finish(&self, error: Option<String>) {
        self.change(|state| {
            state.requests = None;
            state.status.recording =
                if error.is_some() { Recording::Failed } else { Recording::Ended };
            state.status.problems.extend(error);
        });
    }

    pub(super) fn set_recording(&self, recording: Recording) {
        let before = self.state().status.recording;
        if before != recording {
            self.change(|state| state.status.recording = recording);
        }
    }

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

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fallback_notifies_once_and_goes_away_with_game_capture() {
        let view = BufferView::new(|| {});
        let (sender, notified) = crossbeam_channel::unbounded();
        view.notify_with(move |text| sender.send(text.to_owned()).unwrap());
        view.add_problem("no sound".to_owned());

        view.set_capture(CaptureInUse::WindowInstead);
        view.explain_window_capture("no frames".to_owned());
        view.explain_window_capture("no frames".to_owned());
        assert_eq!(notified.try_iter().collect::<Vec<_>>(), ["no frames"]);
        assert_eq!(view.status().problems, ["no sound", "no frames"]);

        view.set_capture(CaptureInUse::Game);
        assert_eq!(view.status().problems, ["no sound"]);
        assert_eq!(view.status().capture, Some(CaptureInUse::Game));
    }
}
