//! The list of clips, and the one that is open.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime};

use crossbeam_channel::{Receiver, bounded};
use eframe::egui::{Align, Context, Layout, ScrollArea, Ui, vec2};
use rewind_core::ring::Segment;
use rewind_core::time::Ticks;
use rewind_core::timeline::recorded;
use self_egui::widgets::{NavItem, Tone, notice, work_area};

use super::timeline::Timeline;
use super::viewer::{Showing, Viewer};
use crate::buffer::{BufferView, Source};
use crate::clips::{self, Clip, ClipList, OpenError};
use crate::review::{Command, Review};

const LIST_WIDTH: f32 = 240.0;

pub struct Clips {
    list: ClipList,
    opening: Option<Opening>,
    open: Option<OpenClip>,
    problem: Option<String>,
    visible: bool,
}

struct Opening {
    clip: Clip,
    result: Receiver<Result<(Source, Vec<Segment>), OpenError>>,
}

struct OpenClip {
    path: PathBuf,
    view: Arc<BufferView>,
    review: Review,
    viewer: Viewer,
    timeline: Timeline,
}

impl Clips {
    pub fn new(ctx: &Context, folder: PathBuf) -> std::io::Result<Self> {
        let ctx = ctx.clone();
        let list = ClipList::start(folder, move || ctx.request_repaint())?;
        Ok(Self { list, opening: None, open: None, problem: None, visible: false })
    }

    /// Looks for new and deleted clips.
    pub fn update(&self) {
        self.list.update();
    }

    pub fn count(&self) -> usize {
        self.list.clips().len()
    }

    pub fn review(&self) -> Option<&Review> {
        self.open.as_ref().map(|open| &open.review)
    }

    pub fn set_visible(&mut self, visible: bool) {
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        if let Some(review) = self.review() {
            if !visible {
                // Nobody wants to come back to a clip that has gone on without them.
                review.send(Command::Pause);
            }
            review.send(Command::SetVisible(visible));
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let clips = self.list.clips();
        // Deleted or renamed elsewhere.
        if self.open.as_ref().is_some_and(|open| !clips.iter().any(|clip| clip.path == open.path)) {
            self.open = None;
        }
        self.finish_opening(ui.ctx());
        if let Some(problem) = &self.problem
            && notice(ui, Tone::Danger, problem)
        {
            self.problem = None;
        }
        if clips.is_empty() {
            work_area(ui, ui.available_rect_before_wrap(), "Clips you save are listed here.");
            return;
        }
        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
            let size = vec2(LIST_WIDTH, ui.available_height());
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                ui.set_width(LIST_WIDTH);
                self.show_list(ui, &clips);
            });
            let size = ui.available_size();
            ui.allocate_ui_with_layout(size, Layout::bottom_up(Align::Min), |ui| {
                match &mut self.open {
                    Some(open) => open.show(ui),
                    None => {
                        let area = ui.available_rect_before_wrap();
                        work_area(ui, area, "Choose a clip from the list.");
                    }
                }
            });
        });
    }

    fn show_list(&mut self, ui: &mut Ui, clips: &[Clip]) {
        let now = SystemTime::now();
        let mut chosen = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for clip in clips {
                let is_open = self.is_current(&clip.path);
                let meta = describe(clip, now);
                let item = NavItem::new(&clip.name).meta(&meta).selected(is_open);
                let path = clip.path.display().to_string();
                if ui.add(item).on_hover_text(path).clicked() && !is_open {
                    chosen = Some(clip.clone());
                }
            }
        });
        if let Some(clip) = chosen {
            self.start_opening(ui.ctx(), clip);
        }
    }

    /// The clip that is open, or that is going to be in a moment.
    fn is_current(&self, path: &Path) -> bool {
        match (&self.opening, &self.open) {
            (Some(opening), _) => opening.clip.path == path,
            (None, open) => open.as_ref().is_some_and(|open| open.path == path),
        }
    }

    /// Reads the file on a thread of its own, since the disk may have to wake up.
    fn start_opening(&mut self, ctx: &Context, clip: Clip) {
        self.problem = None;
        let (sender, result) = bounded(1);
        let (path, ctx) = (clip.path.clone(), ctx.clone());
        let read = move || {
            // Fails if another clip was chosen in the meantime.
            let _delivered = sender.send(clips::open(&path));
            ctx.request_repaint();
        };
        match thread::Builder::new().name("open clip".to_owned()).spawn(read) {
            Ok(_) => self.opening = Some(Opening { clip, result }),
            Err(error) => self.problem = Some(format!("{} can't be opened: {error}", clip.name)),
        }
    }

    fn finish_opening(&mut self, ctx: &Context) {
        let Some(opening) = &self.opening else { return };
        let Ok(result) = opening.result.try_recv() else { return };
        let clip = opening.clip.clone();
        self.opening = None;
        let opened = result.map_err(anyhow::Error::from).and_then(|(source, segments)| {
            OpenClip::new(ctx, clip.path, clip.name.clone(), source, segments)
        });
        match opened {
            Ok(open) => {
                open.review.send(Command::SetVisible(self.visible));
                self.open = Some(open);
            }
            Err(error) => {
                self.open = None;
                self.problem = Some(format!("{} can't be opened: {error}", clip.name));
            }
        }
    }
}

impl OpenClip {
    fn new(
        ctx: &Context,
        path: PathBuf,
        name: String,
        source: Source,
        segments: Vec<Segment>,
    ) -> anyhow::Result<Self> {
        let repaint = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let view = Arc::new(BufferView::of_clip(repaint.clone(), name, source, segments));
        let review = Review::start(&view, repaint)?;
        review.send(Command::Show { time: Ticks(0), exact: true });
        let (viewer, timeline) = (Viewer::default(), Timeline::default());
        Ok(Self { path, view, review, viewer, timeline })
    }

    /// From the bottom up, like the buffer.
    fn show(&mut self, ui: &mut Ui) {
        let (segments, screen) = (self.view.segments(), self.review.screen());
        self.review.thumbnails.update();
        self.timeline.show(ui, &segments, &[], &screen, &self.review, None);
        self.viewer.show(ui, &screen, &self.review, recorded(&segments), Showing::Clip);
    }
}

fn describe(clip: &Clip, now: SystemTime) -> String {
    let megabytes = clip.bytes as f64 / 1e6;
    // A clock that was set back makes files from the future.
    let age = ago(now.duration_since(clip.modified).unwrap_or_default());
    let Some(length) = clip.length else {
        return format!("Can't be read, {megabytes:.1} MB, {age}");
    };
    let seconds = (length.as_millis_f64() / 1000.0).round() as u64;
    format!("{}:{:02}, {megabytes:.1} MB, {age}", seconds / 60, seconds % 60)
}

fn ago(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    match (minutes, minutes / 60, minutes / (24 * 60)) {
        (0, ..) => "just now".to_owned(),
        (minutes, 0, _) => format!("{minutes} min ago"),
        (_, hours, 0) => format!("{hours} h ago"),
        (_, _, 1) => "1 day ago".to_owned(),
        (_, _, days) => format!("{days} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_a_clip_in_a_line() {
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut clip = Clip {
            path: PathBuf::from("a.mp4"),
            name: "a".to_owned(),
            bytes: 12_340_000,
            modified,
            length: Some(Ticks::from_millis(69_700)),
        };
        let later = |minutes: u64| modified + Duration::from_secs(minutes * 60);
        assert_eq!(describe(&clip, later(0)), "1:10, 12.3 MB, just now");
        assert_eq!(describe(&clip, later(59)), "1:10, 12.3 MB, 59 min ago");
        assert_eq!(describe(&clip, later(150)), "1:10, 12.3 MB, 2 h ago");
        assert_eq!(describe(&clip, later(24 * 60)), "1:10, 12.3 MB, 1 day ago");
        assert_eq!(describe(&clip, later(72 * 60)), "1:10, 12.3 MB, 3 days ago");
        clip.length = None;
        let earlier = modified - Duration::from_secs(60);
        assert_eq!(describe(&clip, earlier), "Can't be read, 12.3 MB, just now");
    }
}
