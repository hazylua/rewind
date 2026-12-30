use std::fmt::{Debug, Display};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime};

use crossbeam_channel::{Receiver, TryRecvError, bounded};
use eframe::egui::{
    Align, Context, Frame, Label, Layout, Margin, Rect, RichText, ScrollArea, Stroke, Ui,
    UiBuilder, vec2,
};
use rewind_core::clip_name::{self, Group};
use rewind_core::ring::Segment;
use rewind_core::time::Ticks;
use rewind_core::timeline::recorded;
use self_egui::theme;
use self_egui::widgets::{
    Icon, Row, RowResponse, Tone, context_menu, has_sidebar, inset, notice, rows, sheet, work_area,
};

use super::shortcuts;
use super::timeline::Timeline;
use super::viewer::{Showing, Viewer};
use crate::buffer::{BufferView, Source};
use crate::clips::{self, Clip, ClipList, Deleted, OpenError};
use crate::ffi::window::Owner;
use crate::ffi::{clipboard, open_file, shell};
use crate::messages::message;
use crate::review::{Command, Review};

const LIST_WIDTH: f32 = 340.0;
const SMALL_LIST_WIDTH: f32 = 240.0;
const HEADING_INSET: Margin = Margin { left: 16, right: 16, top: 12, bottom: 0 };
const SCROLLBAR_INSET: f32 = 4.0;
const TALLEST_GROUP: f32 = 4.5 * Row::HEIGHT;

pub struct Clips {
    list: ClipList,
    opening: Option<Opening>,
    open: Option<OpenClip>,
    deleting: Vec<Deleting>,
    handing_over: Vec<Receiver<String>>,
    problem: Option<String>,
    visible: bool,
}

struct Opening {
    clip: Clip,
    result: Receiver<Result<(Source, Vec<Segment>), OpenError>>,
}

enum Asked {
    Open(Clip),
    Delete(Clip),
    OpenPage(String),
    HandOver(Clip, HandOver),
}

#[derive(Clone, Copy)]
enum HandOver {
    OpenInDefaultApp,
    OpenWith,
    CopyVideo,
    CopyPath,
}

pub struct UploadPage {
    pub url: String,
    pub icon: Icon,
    pub label: String,
}

struct Deleting {
    clip: Clip,
    result: Receiver<Deleted>,
}

struct OpenClip {
    clip: Clip,
    view: Arc<BufferView>,
    review: Review,
    viewer: Viewer,
    timeline: Timeline,
}

impl Clips {
    pub fn new(ctx: &Context, folder: PathBuf) -> std::io::Result<Self> {
        let ctx = ctx.clone();
        let list = ClipList::start(folder, move || ctx.request_repaint())?;
        Ok(Self {
            list,
            opening: None,
            open: None,
            deleting: Vec::new(),
            handing_over: Vec::new(),
            problem: None,
            visible: false,
        })
    }

    pub fn update(&self) {
        self.list.update();
    }

    pub fn count(&self) -> usize {
        self.list.clips().len()
    }

    pub fn review(&self) -> Option<&Review> {
        self.open.as_ref().map(|open| &open.review)
    }

    pub fn open_clip(&self) -> Option<&Clip> {
        self.open.as_ref().map(|open| &open.clip)
    }

    pub fn set_visible(&mut self, visible: bool) {
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        if let Some(review) = self.review() {
            if !visible {
                review.send(Command::Pause);
            }
            review.send(Command::SetVisible(visible));
        }
    }

    pub fn show(&mut self, ui: &mut Ui, find_page: &dyn Fn(&Clip) -> Option<UploadPage>) {
        self.finish_deleting();
        self.finish_handing_over();
        let clips = self.list.clips();
        if self
            .open
            .as_ref()
            .is_some_and(|open| !clips.iter().any(|clip| clip.path == open.clip.path))
        {
            self.open = None;
        }
        self.finish_opening(ui.ctx());
        if let Some(problem) = &self.problem
            && notice(ui, Tone::Danger, problem)
        {
            self.problem = None;
        }
        sheet(ui, |ui| {
            if clips.is_empty() {
                inset(ui, |ui| work_area(ui, ui.max_rect(), message!("clips.none")));
                return;
            }
            let area = ui.max_rect();
            let width = if has_sidebar(ui) { LIST_WIDTH } else { SMALL_LIST_WIDTH };
            let (list, player) = area.split_left_right_at_x(area.left() + width);
            let line = Stroke::new(1.0, theme::colors(ui).border);
            ui.painter().vline(list.right(), area.y_range(), line);
            ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
                self.show_list(ui, &clips, find_page);
            });
            ui.scope_builder(UiBuilder::new().max_rect(player), |ui| {
                inset(ui, |ui| match &mut self.open {
                    Some(open) => {
                        let layout = Layout::bottom_up(Align::Min);
                        ui.with_layout(layout, |ui| open.show(ui));
                    }
                    None => work_area(ui, ui.max_rect(), message!("clips.noneSelected")),
                });
            });
        });
    }

    fn show_list(
        &mut self,
        ui: &mut Ui,
        clips: &[Clip],
        find_page: &dyn Fn(&Clip) -> Option<UploadPage>,
    ) {
        let muted = theme::colors(ui).text_muted;
        let groups = clip_name::by_title(clips, |clip| clip.title.as_deref());
        let is_limited = groups.len() > 1;
        let mut asked = None;
        ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            for group in groups.iter() {
                let heading = group.title.unwrap_or_else(|| message!("clips.otherSources"));
                Frame::new().inner_margin(HEADING_INSET).show(ui, |ui| {
                    ui.add(Label::new(RichText::new(heading).color(muted)).truncate());
                });
                let show = |ui: &mut Ui| self.show_group(ui, group, find_page);
                let show = |ui: &mut Ui| {
                    if is_limited { limited(ui, group.title, show) } else { show(ui) }
                };
                asked = rows(ui, show).or(asked.take());
            }
        });
        match asked {
            Some(Asked::Open(clip)) => self.start_opening(ui.ctx(), clip),
            Some(Asked::Delete(clip)) => self.start_deleting(ui.ctx(), clip),
            Some(Asked::OpenPage(url)) => shell::open_page(&url),
            Some(Asked::HandOver(clip, how)) => self.hand_over(ui.ctx(), clip, how),
            None => {}
        }
    }

    fn show_group(
        &self,
        ui: &mut Ui,
        group: &Group<Clip>,
        find_page: &dyn Fn(&Clip) -> Option<UploadPage>,
    ) -> Option<Asked> {
        let now = SystemTime::now();
        let delete = message!("clips.moveToRecycleBin");
        let mut asked = None;
        for (index, &clip) in group.clips.iter().enumerate() {
            let is_open = self.is_current(&clip.path);
            let name = match group.title {
                Some(title) => clip_name::without_title(&clip.name, title),
                None => &clip.name,
            };
            let meta = describe(clip, now);
            let page = find_page(clip);
            let open = page.as_ref().map(|page| (page.icon, &*page.label));
            let row = Row::new(name, &meta).first(index == 0).selected(is_open);
            let enabled = !self.is_being_deleted(&clip.path);
            let show = |ui: &mut Ui| row.show_with_buttons(ui, (Icon::Delete, delete), open);
            let show = |ui: &mut Ui| ui.add_enabled_ui(enabled, show).inner;
            let RowResponse { row, button, lasting } = ui.push_id(&clip.path, show).inner;
            if row.clicked() && !is_open {
                asked = Some(Asked::Open(clip.clone()));
            }
            let names = HandOver::ALL.map(HandOver::name);
            if let Some(picked) = context_menu(ui, &row, &names) {
                asked = Some(Asked::HandOver(clip.clone(), HandOver::ALL[picked]));
            }
            let button = button.on_hover_text(delete);
            let is_repeated = button.double_clicked() || button.triple_clicked();
            if button.clicked() && !is_repeated {
                asked = Some(Asked::Delete(clip.clone()));
            }
            if let Some((page, open)) = page.zip(lasting)
                && open.on_hover_text(&page.label).clicked()
            {
                asked = Some(Asked::OpenPage(page.url));
            }
        }
        asked
    }

    fn is_being_deleted(&self, path: &Path) -> bool {
        self.deleting.iter().any(|deleting| deleting.clip.path == path)
    }

    fn start_deleting(&mut self, ctx: &Context, clip: Clip) {
        self.problem = None;
        self.opening.take_if(|opening| opening.clip.path == clip.path);
        self.open.take_if(|open| open.clip.path == clip.path);
        let (sender, result) = bounded(1);
        let (path, ctx, owner) = (clip.path.clone(), ctx.clone(), Owner::foreground());
        let delete = move || {
            let _delivered = sender.send(clips::delete(&path, owner));
            ctx.request_repaint();
        };
        match thread::Builder::new().name("delete clip".to_owned()).spawn(delete) {
            Ok(_) => self.deleting.push(Deleting { clip, result }),
            Err(error) => {
                self.problem = Some(message!("clips.notDeleted", name = clip.name, error = error));
            }
        }
    }

    fn finish_deleting(&mut self) {
        self.deleting.retain(|Deleting { clip, result }| {
            let result = match result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            };
            match result {
                Ok(true) => {
                    tracing::info!(path = %clip.path.display(), "deleted a clip");
                    self.list.remove(&clip.path);
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::error!(path = %clip.path.display(), %error, "can't delete a clip");
                    self.problem =
                        Some(message!("clips.notDeleted", name = clip.name, error = error));
                }
            }
            false
        });
    }

    fn hand_over(&mut self, ctx: &Context, clip: Clip, how: HandOver) {
        self.problem = None;
        let act = match how {
            HandOver::OpenInDefaultApp => open_file::open_in_default_app,
            HandOver::OpenWith => open_file::choose_app,
            HandOver::CopyVideo => clipboard::copy_file,
            HandOver::CopyPath => clipboard::copy_path,
        };
        let (sender, problem) = bounded(1);
        let (Clip { path, name, .. }, ctx, owner) =
            (clip.clone(), ctx.clone(), Owner::foreground());
        let run = move || {
            if let Err(error) = act(&path, owner) {
                tracing::error!(path = %path.display(), %error, "can't hand over a clip");
                let _delivered = sender.send(how.problem(&name, &error));
                ctx.request_repaint();
            }
        };
        match thread::Builder::new().name("hand over clip".to_owned()).spawn(run) {
            Ok(_) => self.handing_over.push(problem),
            Err(error) => self.problem = Some(how.problem(&clip.name, &error)),
        }
    }

    fn finish_handing_over(&mut self) {
        self.handing_over.retain(|problem| match problem.try_recv() {
            Ok(problem) => {
                self.problem = Some(problem);
                false
            }
            Err(error) => error == TryRecvError::Empty,
        });
    }

    fn is_current(&self, path: &Path) -> bool {
        match (&self.opening, &self.open) {
            (Some(opening), _) => opening.clip.path == path,
            (None, open) => open.as_ref().is_some_and(|open| open.clip.path == path),
        }
    }

    fn start_opening(&mut self, ctx: &Context, clip: Clip) {
        self.problem = None;
        let (sender, result) = bounded(1);
        let (path, ctx) = (clip.path.clone(), ctx.clone());
        let read = move || {
            let _delivered = sender.send(clips::open(&path));
            ctx.request_repaint();
        };
        match thread::Builder::new().name("open clip".to_owned()).spawn(read) {
            Ok(_) => self.opening = Some(Opening { clip, result }),
            Err(error) => {
                self.problem = Some(message!("clips.cantOpen", name = clip.name, error = error))
            }
        }
    }

    fn finish_opening(&mut self, ctx: &Context) {
        let Some(opening) = &self.opening else { return };
        let Ok(result) = opening.result.try_recv() else { return };
        let clip = opening.clip.clone();
        self.opening = None;
        let opened = result
            .map_err(anyhow::Error::from)
            .and_then(|(source, segments)| OpenClip::new(ctx, clip.clone(), source, segments));
        match opened {
            Ok(open) => {
                open.review.send(Command::SetVisible(self.visible));
                self.open = Some(open);
            }
            Err(error) => {
                self.open = None;
                self.problem = Some(message!("clips.cantOpen", name = clip.name, error = error));
            }
        }
    }
}

impl HandOver {
    const ALL: [Self; 4] =
        [Self::OpenInDefaultApp, Self::OpenWith, Self::CopyVideo, Self::CopyPath];

    fn name(self) -> &'static str {
        match self {
            Self::OpenInDefaultApp => message!("clips.openInDefaultApp"),
            Self::OpenWith => message!("clips.openWith"),
            Self::CopyVideo => message!("clips.copyVideo"),
            Self::CopyPath => message!("clips.copyPath"),
        }
    }

    fn problem(self, name: &str, error: &dyn Display) -> String {
        match self {
            Self::OpenInDefaultApp | Self::OpenWith => {
                message!("clips.cantOpen", name = name, error = error)
            }
            Self::CopyVideo => message!("clips.notCopied", name = name, error = error),
            Self::CopyPath => message!("clips.pathNotCopied", name = name, error = error),
        }
    }
}

impl OpenClip {
    fn new(
        ctx: &Context,
        clip: Clip,
        source: Source,
        segments: Vec<Segment>,
    ) -> anyhow::Result<Self> {
        let repaint = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let view =
            Arc::new(BufferView::of_clip(repaint.clone(), clip.name.clone(), source, segments));
        let review = Review::start(&view, repaint)?;
        review.send(Command::Show { time: Ticks(0), exact: true });
        let (viewer, timeline) = (Viewer::default(), Timeline::of_clip());
        Ok(Self { clip, view, review, viewer, timeline })
    }

    fn show(&mut self, ui: &mut Ui) {
        let (segments, screen) = (self.view.segments(), self.review.screen());
        self.review.thumbnails.update();
        shortcuts::show_for_clip(ui);
        self.timeline.show(ui, &segments, &[], &screen, &self.review, None);
        self.viewer.show(ui, &screen, &self.review, recorded(&segments), Showing::Clip);
    }
}

fn limited<R>(ui: &mut Ui, id: impl Hash + Debug, content: impl FnOnce(&mut Ui) -> R) -> R {
    let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), TALLEST_GROUP));
    ScrollArea::vertical()
        .id_salt(id)
        .max_height(TALLEST_GROUP)
        .min_scrolled_height(TALLEST_GROUP)
        .auto_shrink([false, true])
        .scroll_bar_rect(area.shrink2(vec2(0.0, SCROLLBAR_INSET)))
        .show(ui, content)
        .inner
}

fn describe(clip: &Clip, now: SystemTime) -> String {
    let megabytes = format!("{:.1}", clip.bytes as f64 / 1e6);
    let age = ago(now.duration_since(clip.modified).unwrap_or_default());
    let Some(length) = clip.length else {
        return message!("clips.descriptionUnreadable", megabytes = megabytes, age = age);
    };
    let seconds = (length.as_millis_f64() / 1000.0).round() as u64;
    let length = format!("{}:{:02}", seconds / 60, seconds % 60);
    message!("clips.description", length = length, megabytes = megabytes, age = age)
}

fn ago(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    match (minutes, minutes / 60, minutes / (24 * 60)) {
        (0, ..) => message!("clips.justNow").to_owned(),
        (minutes, 0, _) => message!("clips.minutesAgo", minutes = minutes),
        (_, hours, 0) => message!("clips.hoursAgo", hours = hours),
        (_, _, days) => message!("clips.daysAgo", count = days),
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
            title: None,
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
