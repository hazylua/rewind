//! The window: shows the buffer and the clips, and plays them back.

mod clips;
mod selection;
mod timeline;
mod viewer;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui::{self, Key, ViewportCommand};
use eframe::egui_wgpu::{WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu;
use rewind_core::settings::Settings;
use rewind_core::timeline::recorded;
use self_egui::theme;
use self_egui::widgets::{
    Button, NavItem, Tone, Variant, dot, footer, has_sidebar, header, main_area, notice, sidebar,
};

use crate::buffer::{self, BufferView, Recording, Report, Segments, Status};
use crate::capture;
use crate::review::{Command, Playback, Review};
use clips::Clips;
use selection::Marks;
use timeline::Timeline;
use viewer::{Showing, Viewer};

/// How often a window with nothing going on looks whether it is still visible.
const LOOK: Duration = Duration::from_millis(500);

/// What the recorder returns in the end. `None` until then.
type Outcome = Arc<Mutex<Option<anyhow::Result<Report>>>>;

/// Records `window` until something arrives on `stop`, and shows the buffer in a
/// window of its own meanwhile.
pub fn run(
    settings: &Settings,
    window: &str,
    duration: Option<Duration>,
    stop: (Sender<()>, Receiver<()>),
) -> anyhow::Result<Report> {
    // Said right away in the terminal, instead of in a window without content.
    capture::find_window(window)?;

    let mut gpu = WgpuSetupCreateNew::without_display_handle();
    gpu.instance_descriptor.backends = wgpu::Backends::DX12;
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("rewind")
            .with_inner_size([1100.0, 780.0])
            .with_min_inner_size([560.0, 420.0]),
        ..Default::default()
    };
    options.wgpu_options.wgpu_setup = WgpuSetup::CreateNew(gpu);

    let outcome = Outcome::default();
    let (settings, window) = (settings.clone(), window.to_owned());
    let result = Arc::clone(&outcome);
    let (stop, stopped) = stop;
    eframe::run_native(
        "rewind",
        options,
        Box::new(move |creation| {
            let ctx = &creation.egui_ctx;
            theme::install(ctx);
            let repaint = {
                let ctx = ctx.clone();
                move || ctx.request_repaint()
            };
            let view = Arc::new(BufferView::new(repaint.clone()));
            let review = Review::start(&view, repaint)?;
            review.send(Command::Live);
            let clips_folder = buffer::clips_folder(&settings)?;
            let save_label = format!("Save last {} s", settings.hotkey_save_seconds);
            let recorder = Recorder::start(settings, window, duration, stopped, &view, result)?;
            Ok(Box::new(App {
                view,
                review,
                recorder: Some(recorder),
                stop,
                save_label,
                page: Page::Buffer,
                menu_open: false,
                clips: Clips::new(ctx, clips_folder.clone())?,
                visible: false,
                viewer: Viewer::default(),
                timeline: Timeline::default(),
                marks: Marks::default(),
                clips_folder,
            }))
        }),
    )
    // The error isn't `Send`, which `anyhow` needs.
    .map_err(|error| anyhow!("can't show the window: {error}"))?;

    let outcome = outcome.lock().unwrap_or_else(PoisonError::into_inner).take();
    match outcome {
        Some(outcome) => outcome,
        None => bail!("the recorder crashed"),
    }
}

/// The recorder needs a thread with a message loop of its own. The hotkey then
/// works whatever the window is doing.
struct Recorder(JoinHandle<()>);

impl Recorder {
    fn start(
        settings: Settings,
        window: String,
        duration: Option<Duration>,
        stop: Receiver<()>,
        view: &Arc<BufferView>,
        outcome: Outcome,
    ) -> std::io::Result<Self> {
        let view = Arc::clone(view);
        let record = move || {
            let result = buffer::run(&settings, &window, duration, &stop, &view);
            let error = result.as_ref().err().map(|error| format!("Recording stopped: {error:#}"));
            *outcome.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
            view.finish(error);
        };
        thread::Builder::new().name("recorder".to_owned()).spawn(record).map(Self)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Buffer,
    Clips,
}

struct App {
    page: Page,
    /// The sidebar of a narrow window lies over the content.
    menu_open: bool,
    clips: Clips,
    view: Arc<BufferView>,
    review: Review,
    /// `None` once the window is closing.
    recorder: Option<Recorder>,
    stop: Sender<()>,
    save_label: String,
    /// Whether the buffer is on screen.
    visible: bool,
    viewer: Viewer,
    timeline: Timeline,
    marks: Marks,
    clips_folder: PathBuf,
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let status = self.view.status();
        // After an error the window stays, to say what went wrong.
        if status.recording == Recording::Stopped {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let (minimized, closing) =
            ctx.input(|input| (input.viewport().minimized, input.viewport().close_requested()));
        let ended = matches!(status.recording, Recording::Stopped | Recording::Failed);
        if closing && !ended {
            // There is no tray icon to bring a hidden window back with yet.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        let on_screen = minimized != Some(true);
        if on_screen {
            self.clips.update();
        }
        self.clips.set_visible(on_screen && self.page == Page::Clips);
        let visible = on_screen && self.page == Page::Buffer;
        if visible != self.visible {
            self.visible = visible;
            self.review.send(Command::SetVisible(visible));
        }
        ctx.request_repaint_after(LOOK);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let (status, segments) = (self.view.status(), self.view.segments());
        self.marks.finish_asking(&self.view);
        let title = match self.page {
            Page::Clips => "Clips",
            Page::Buffer if status.title.is_empty() => "Buffer",
            Page::Buffer => &status.title,
        };
        header(ui, "rewind", title, |ui| self.actions(ui, &status));
        footer(ui, |ui| show_status(ui, &status, &segments));
        self.show_sidebar(ui, &status);
        main_area(ui, |ui| {
            for (index, problem) in status.problems.iter().enumerate() {
                if notice(ui, Tone::Danger, problem) {
                    self.view.close_problem(index);
                }
            }
            match self.page {
                Page::Buffer => self.show_buffer(ui, frame, &status, &segments),
                Page::Clips => {
                    if let Some(review) = self.clips.review() {
                        handle_keys(ui, review);
                    }
                    self.clips.show(ui);
                }
            }
        });
    }

    fn on_exit(&mut self) {
        // Fails if the recorder has ended by itself.
        let _delivered = self.stop.try_send(());
        if let Some(Recorder(thread)) = self.recorder.take()
            && thread.join().is_err()
        {
            tracing::error!("the recorder crashed");
        }
    }
}

impl App {
    fn show_buffer(
        &mut self,
        ui: &mut egui::Ui,
        frame: &eframe::Frame,
        status: &Status,
        segments: &Segments,
    ) {
        handle_keys(ui, &self.review);
        let screen = self.review.screen();
        self.review.thumbnails.update();
        let span = recorded(segments);
        // The timeline takes what it needs at the bottom, the picture the rest.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            self.marks.show(ui, frame, segments, &screen, &self.clips_folder, &self.view);
            self.marks.keep(segments, &self.review);
            let selection = Some(&mut self.marks.selection);
            self.timeline.show(ui, segments, &screen, &self.review, selection);
            let showing = Showing::Buffer(status.recording);
            self.viewer.show(ui, &screen, &self.review, span, showing);
        });
    }

    fn show_sidebar(&mut self, ui: &mut egui::Ui, status: &Status) {
        let game = if status.title.is_empty() { "Starting" } else { &status.title };
        let clips = match self.clips.count() {
            1 => "1 clip".to_owned(),
            count => format!("{count} clips"),
        };
        let mut chosen = None;
        sidebar(ui, &mut self.menu_open, |ui| {
            for (page, name, meta) in
                [(Page::Buffer, "Buffer", game), (Page::Clips, "Clips", &clips)]
            {
                let item = NavItem::new(name).meta(meta).selected(self.page == page);
                if ui.add(item).clicked() {
                    chosen = Some(page);
                }
            }
        });
        if let Some(page) = chosen {
            self.page = page;
            self.menu_open = false;
            // `logic` tells the review threads who is on screen now.
            ui.ctx().request_repaint();
        }
    }

    fn actions(&mut self, ui: &mut egui::Ui, status: &Status) {
        if !has_sidebar(ui) && ui.add(Button::new(Variant::Ghost, "Menu")).clicked() {
            self.menu_open = true;
        }
        if ui.add(Button::new(Variant::Ghost, "Stop and quit")).clicked() {
            // Full means that it was pressed before.
            let _delivered = self.stop.try_send(());
            if status.recording == Recording::Failed {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
        }
        let can_save = matches!(
            status.recording,
            Recording::Running | Recording::Paused | Recording::TargetLost
        );
        let save = Button::new(Variant::Primary, &self.save_label);
        if ui.add_enabled(can_save, save).clicked() && !self.view.save_clip() {
            self.view.add_problem("The clip wasn't saved: the buffer is busy. Try again.".into());
        }
    }
}

/// The keys for playing, for the buffer or a clip.
fn handle_keys(ui: &egui::Ui, review: &Review) {
    let pressed = |key| ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key));
    let speed = match review.screen().playback {
        Playback::Paused => 0.0,
        Playback::Playing(speed) => speed,
        Playback::Live => 1.0,
    };
    if pressed(Key::Space) {
        let play = Command::Play { speed: 1.0 };
        review.send(if speed == 0.0 { play } else { Command::Pause });
    }
    if pressed(Key::K) {
        review.send(Command::Pause);
    }
    for (key, forward) in [(Key::Period, true), (Key::Comma, false)] {
        // A key that is held can repeat more than once per frame of the window.
        let steps = ui.input_mut(|input| input.count_and_consume_key(egui::Modifiers::NONE, key));
        for _ in 0..steps {
            review.send(Command::Step { forward, pressed: Instant::now() });
        }
    }
    if pressed(Key::L) {
        review.send(Command::Play { speed: shuttle(speed, 1.0) });
    }
    if pressed(Key::J) {
        review.send(Command::Play { speed: shuttle(speed, -1.0) });
    }
}

/// Every press in the same direction doubles the speed, up to eight times.
fn shuttle(speed: f64, direction: f64) -> f64 {
    if speed * direction > 0.0 { (speed * 2.0).clamp(-8.0, 8.0) } else { direction }
}

fn show_status(ui: &mut egui::Ui, status: &Status, segments: &Segments) {
    let (tone, word) = match status.recording {
        Recording::Starting => (Tone::Neutral, "Starting"),
        Recording::Running => (Tone::Success, "Recording"),
        Recording::Paused => (Tone::Neutral, "Paused while the game is minimised"),
        Recording::TargetLost => {
            (Tone::Warning, "Target lost. Recording goes on when the game has a window again")
        }
        Recording::Stopped => (Tone::Neutral, "Stopped"),
        Recording::Failed => (Tone::Danger, "Recording failed"),
    };
    dot(ui, tone, word);
    let seconds: f64 =
        segments.iter().map(|segment| segment.index.duration().as_millis_f64() / 1000.0).sum();
    let bytes: u64 = segments.iter().map(|segment| segment.bytes).sum();
    let whole = seconds as u64;
    ui.label(format!(
        "{}:{:02} in the buffer, {:.0} MB",
        whole / 60,
        whole % 60,
        bytes as f64 / 1e6
    ));
    match &status.clip {
        Some(Ok(path)) => {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            dot(ui, Tone::Success, &format!("Saved {name}"))
                .on_hover_text(path.display().to_string());
        }
        Some(Err(error)) => {
            dot(ui, Tone::Danger, &format!("The clip wasn't saved: {error}"));
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shuttle_keys_double_the_speed_and_turn_around() {
        assert_eq!(shuttle(0.0, 1.0), 1.0);
        assert_eq!(shuttle(1.0, 1.0), 2.0);
        assert_eq!(shuttle(8.0, 1.0), 8.0);
        assert_eq!(shuttle(4.0, -1.0), -1.0);
        assert_eq!(shuttle(-1.0, -1.0), -2.0);
        assert_eq!(shuttle(-8.0, -1.0), -8.0);
    }
}
