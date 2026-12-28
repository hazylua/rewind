use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::{self, Align, Context, Layout, Ui};
use rewind_core::settings::Settings;
use rewind_core::timeline::recorded;

use super::selection::Marks;
use super::shortcuts;
use super::timeline::Timeline;
use super::viewer::{Showing, Viewer};
use crate::buffer::{self, BufferFolder, BufferView, Change, Controls, Earlier, Files, Report};
use crate::capture::{Choice, Wanted};
use crate::messages::message;
use crate::review::{Command, Review};

pub type Outcome = Arc<Mutex<Option<anyhow::Result<Report>>>>;

pub type Notify = Box<dyn Fn(&str) + Send + Sync>;

pub struct Session {
    pub view: Arc<BufferView>,
    pub review: Review,
    recorder: Recorder,
    visible: bool,
    viewer: Viewer,
    timeline: Timeline,
    pub marks: Marks,
    settings: Settings,
}

pub struct Start {
    pub settings: Settings,
    pub wanted: Wanted,
    pub earlier: Earlier,
    pub duration: Option<Duration>,
    pub stop: Receiver<()>,
    pub outcome: Outcome,
    pub notify: Option<Notify>,
}

impl Session {
    pub fn start(ctx: &Context, mut start: Start) -> std::io::Result<Self> {
        let repaint = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let view = Arc::new(BufferView::new(repaint.clone()));
        if let Some(notify) = start.notify.take() {
            view.notify_with(notify);
        }
        let review = Review::start(&view, repaint)?;
        review.send(Command::Live);
        let settings = start.settings.clone();
        let recorder = Recorder::start(start, &view)?;
        Ok(Self {
            view,
            review,
            recorder,
            visible: false,
            viewer: Viewer::default(),
            timeline: Timeline::of_buffer(),
            marks: Marks::default(),
            settings,
        })
    }

    pub fn change(&self, change: Change) {
        if self.recorder.changes.send(change).is_err() {
            tracing::debug!("the recorder has ended already");
        }
    }

    pub fn use_settings(&self, new: &Settings) {
        let settings = self.settings.with_changes_to_running(new);
        self.change(Change::Settings(Box::new(settings)));
    }

    pub fn can_continue_with(&self, choice: &Choice, settings: &Settings) -> bool {
        let status = self.view.status();
        status.title == choice.target.title
            && status.captured.is_some_and(|captured| captured.size == choice.size)
            && !self.settings.needs_new_buffer(settings)
    }

    pub fn changes(&self) -> &Sender<Change> {
        &self.recorder.changes
    }

    pub fn set_visible(&mut self, visible: bool) {
        if visible != self.visible {
            self.visible = visible;
            self.review.send(Command::SetVisible(visible));
        }
    }

    pub fn show(&mut self, ui: &mut Ui, frame: &eframe::Frame, clips_folder: &std::path::Path) {
        let (status, segments) = (self.view.status(), self.view.segments());
        let screen = self.review.screen();
        self.review.thumbnails.update();
        let span = recorded(&segments);
        ui.with_layout(Layout::bottom_up(Align::Min), |ui: &mut egui::Ui| {
            self.marks.show(ui, frame, &segments, &screen, clips_folder, &self.view);
            self.marks.keep(&segments, &self.review);
            shortcuts::show_for_buffer(ui);
            let selection = Some(&mut self.marks.selection);
            self.timeline.show(ui, &segments, &status.runs, &screen, &self.review, selection);
            let follows_newest = self.timeline.follows_newest();
            let from_start = self.marks.frames_from_start(&segments, &screen);
            let showing =
                Showing::Buffer { recording: status.recording, follows_newest, from_start };
            if self.viewer.show(ui, &screen, &self.review, span, showing) {
                self.timeline.follow_newest();
            }
        });
    }

    pub fn end(self) -> Weak<BufferFolder> {
        let folder = match self.view.source().map(|source| source.files) {
            Some(Files::Buffer(folder)) => Arc::downgrade(&folder),
            _ => Weak::new(),
        };
        self.change(Change::Stop);
        if self.recorder.thread.join().is_err() {
            tracing::error!("the recorder crashed");
        }
        folder
    }
}

struct Recorder {
    thread: JoinHandle<()>,
    changes: Sender<Change>,
}

impl Recorder {
    fn start(start: Start, view: &Arc<BufferView>) -> std::io::Result<Self> {
        let (changes, changed) = unbounded();
        let view = Arc::clone(view);
        let Start { settings, wanted, earlier, duration, stop, outcome, .. } = start;
        let controls = Controls { stop, changes: changed };
        let record = move || {
            let mut result = buffer::run(&settings, &wanted, earlier, duration, &controls, &view);
            let error = result
                .as_ref()
                .err()
                .map(|error| message!("recording.stoppedBecause", error = format!("{error:#}")));
            let mut outcome = outcome.lock().unwrap_or_else(PoisonError::into_inner);
            if let (Ok(report), Some(Ok(before))) = (&mut result, &*outcome) {
                let earlier: Vec<PathBuf> = before.kept.clips.clone();
                report.kept.clips.splice(0..0, earlier);
            }
            *outcome = Some(result);
            drop(outcome);
            view.finish(error);
        };
        let thread = thread::Builder::new().name("recorder".to_owned()).spawn(record)?;
        Ok(Self { thread, changes })
    }
}
