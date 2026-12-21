//! One buffer from its start to its end: the recorder that fills it and what shows it.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::{self, Align, Context, Layout, Ui};
use rewind_core::settings::Settings;
use rewind_core::timeline::recorded;

use super::selection::Marks;
use super::timeline::Timeline;
use super::viewer::{Showing, Viewer};
use crate::buffer::{self, BufferFolder, BufferView, Change, Controls, Earlier, Files, Report};
use crate::capture::Wanted;
use crate::review::{Command, Review};

/// What the last recorder returned in the end. `None` until the first has.
pub type Outcome = Arc<Mutex<Option<anyhow::Result<Report>>>>;

/// Every buffer has a session of its own, because segments are numbered from zero
/// again. Pictures of the old one could be taken for the new one's otherwise.
pub struct Session {
    pub view: Arc<BufferView>,
    pub review: Review,
    recorder: Recorder,
    /// Whether the buffer is on screen.
    visible: bool,
    viewer: Viewer,
    timeline: Timeline,
    pub marks: Marks,
}

/// What a recorder is started with.
pub struct Start {
    pub settings: Settings,
    pub wanted: Wanted,
    pub earlier: Earlier,
    pub duration: Option<Duration>,
    /// Ends the recorder from outside of the window.
    pub stop: Receiver<()>,
    pub outcome: Outcome,
}

impl Session {
    pub fn start(ctx: &Context, start: Start) -> std::io::Result<Self> {
        let repaint = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let view = Arc::new(BufferView::new(repaint.clone()));
        let review = Review::start(&view, repaint)?;
        review.send(Command::Live);
        let recorder = Recorder::start(start, &view)?;
        Ok(Self {
            view,
            review,
            recorder,
            visible: false,
            viewer: Viewer::default(),
            timeline: Timeline::default(),
            marks: Marks::default(),
        })
    }

    pub fn change(&self, change: Change) {
        if self.recorder.changes.send(change).is_err() {
            tracing::debug!("the recorder has ended already");
        }
    }

    /// For whoever changes something without the window.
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
        // The timeline takes what it needs at the bottom, the picture the rest.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui: &mut egui::Ui| {
            self.marks.show(ui, frame, &segments, &screen, clips_folder, &self.view);
            self.marks.keep(&segments, &self.review);
            let selection = Some(&mut self.marks.selection);
            self.timeline.show(ui, &segments, &status.runs, &screen, &self.review, selection);
            let showing = Showing::Buffer(status.recording);
            self.viewer.show(ui, &screen, &self.review, span, showing);
        });
    }

    /// Waits for the recorder to end. What is returned is empty once nothing uses
    /// the buffer's files any more.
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

/// The recorder needs a thread with a message loop of its own. The hotkey then
/// works whatever the window is doing.
struct Recorder {
    thread: JoinHandle<()>,
    changes: Sender<Change>,
}

impl Recorder {
    fn start(start: Start, view: &Arc<BufferView>) -> std::io::Result<Self> {
        let (changes, changed) = unbounded();
        let view = Arc::clone(view);
        let Start { settings, wanted, earlier, duration, stop, outcome } = start;
        let controls = Controls { stop, changes: changed };
        let record = move || {
            let mut result = buffer::run(&settings, &wanted, earlier, duration, &controls, &view);
            let error = result.as_ref().err().map(|error| format!("Recording stopped: {error:#}"));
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
