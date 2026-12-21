//! The window: shows the buffer and the clips, and plays them back.

mod clips;
mod selection;
mod session;
mod settings;
mod timeline;
mod tray;
mod viewer;

use std::path::PathBuf;
use std::sync::{Arc, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail};
use crossbeam_channel::{Receiver, bounded};
use eframe::egui::{self, Key, ViewportCommand};
use eframe::egui_wgpu::{WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu;
use rewind_core::settings::Settings;
use self_egui::theme;
use self_egui::widgets::{
    Button, NavItem, Tone, Variant, dialog, dot, footer, has_sidebar, header, main_area, meter,
    notice, sidebar, work_area,
};

use crate::audio::Heard;
use crate::buffer::{self, BufferFolder, Change, Earlier, Recording, Report, Segments, Status};
use crate::review::{Command, Playback, Review};
use crate::{capture, config};
use clips::Clips;
use session::{Outcome, Session, Start};
use settings::{SettingsScreen, Situation};
use tray::Requests;
use tray_icon::TrayIcon;

/// How often a window with nothing going on looks whether it is still visible.
const LOOK: Duration = Duration::from_millis(500);

/// Records `window` until something arrives on `stop`, and shows the buffer in a
/// window of its own meanwhile. Changed settings are saved to `config`.
pub fn run(
    settings: Settings,
    config: Option<PathBuf>,
    window: &str,
    duration: Option<Duration>,
    stop: Receiver<()>,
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
    let (window, result) = (window.to_owned(), Arc::clone(&outcome));
    eframe::run_native(
        "rewind",
        options,
        Box::new(move |creation| {
            let ctx = &creation.egui_ctx;
            theme::install(ctx);
            let clips_folder = buffer::clips_folder(&settings)?;
            let requests = Arc::new(Requests::default());
            let tray = tray::show(ctx, &requests)
                .inspect_err(|error| tracing::error!(%error, "there is no icon beside the clock"))
                .ok();
            let mut app = App {
                tray,
                requests,
                hidden: false,
                page: Page::Buffer,
                menu_open: false,
                clips: Clips::new(ctx, clips_folder.clone())?,
                screen: SettingsScreen::new(&settings),
                session: None,
                renewal: None,
                settings,
                config,
                clips_folder,
                window,
                end: duration.map(|duration| Instant::now() + duration),
                stop,
                outcome: result,
            };
            app.start_session(ctx, Earlier::Continue)?;
            Ok(Box::new(app))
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Buffer,
    Clips,
    Settings,
}

struct App {
    /// `None` if Windows couldn't show it. Closing the window minimises it then.
    tray: Option<TrayIcon>,
    requests: Arc<Requests>,
    /// Closed, but still recording.
    hidden: bool,
    page: Page,
    /// The sidebar of a narrow window lies over the content.
    menu_open: bool,
    clips: Clips,
    screen: SettingsScreen,
    /// `None` between two buffers, and once the window is closing.
    session: Option<Session>,
    renewal: Option<Renewal>,

    /// The settings in use.
    settings: Settings,
    config: Option<PathBuf>,
    clips_folder: PathBuf,
    /// The title of the window to record, or a part of it.
    window: String,
    end: Option<Instant>,
    stop: Receiver<()>,
    outcome: Outcome,
}

/// On the way to a new buffer with other settings.
struct Renewal {
    settings: Settings,
    step: Step,
}

enum Step {
    /// The user decides what happens to the current buffer.
    Asking,
    Saving,
    Stopping,
    /// Until nothing has the old buffer's files open.
    Emptying(Weak<BufferFolder>),
}

/// What happens to the current buffer.
enum Decision {
    Keep,
    Discard,
    Save,
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.renew(ctx);
        let recording = self.session.as_ref().map(|session| session.view.status().recording);
        let ended = matches!(recording, None | Some(Recording::Stopped | Recording::Failed));
        // After an error the window stays, to say what went wrong.
        if recording == Some(Recording::Stopped) && self.renewal.is_none() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let (minimized, closing) =
            ctx.input(|input| (input.viewport().minimized, input.viewport().close_requested()));
        if self.requests.quit() && ended {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if self.requests.take_open() {
            self.hidden = false;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        } else if closing && !ended && !self.hidden {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            // Without the icon a hidden window could never come back.
            self.hidden = self.tray.is_some();
            ctx.send_viewport_cmd(if self.hidden {
                ViewportCommand::Visible(false)
            } else {
                ViewportCommand::Minimized(true)
            });
        }
        let on_screen = minimized != Some(true) && !self.hidden;
        if on_screen {
            self.clips.update();
        }
        self.clips.set_visible(on_screen && self.page == Page::Clips);
        if let Some(session) = &mut self.session {
            session.set_visible(on_screen && self.page == Page::Buffer);
        }
        ctx.request_repaint_after(LOOK);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let (status, segments) = match &mut self.session {
            Some(session) => {
                session.marks.finish_asking(&session.view);
                (session.view.status(), session.view.segments())
            }
            None => Default::default(),
        };
        let title = match self.page {
            Page::Clips => "Clips",
            Page::Settings => "Settings",
            Page::Buffer if status.title.is_empty() => "Buffer",
            Page::Buffer => &status.title,
        };
        header(ui, "rewind", title, |ui| self.actions(ui, &status));
        footer(ui, |ui| show_status(ui, &status, &segments));
        self.show_sidebar(ui, &status);
        main_area(ui, |ui| {
            for (index, problem) in status.problems.iter().enumerate() {
                if notice(ui, Tone::Danger, problem)
                    && let Some(session) = &self.session
                {
                    session.view.close_problem(index);
                }
            }
            match (self.page, &mut self.session) {
                (Page::Buffer, Some(session)) => {
                    handle_keys(ui, &session.review);
                    session.show(ui, frame, &self.clips_folder);
                }
                (Page::Buffer, None) => {
                    work_area(ui, ui.available_rect_before_wrap(), "A new buffer is starting.");
                }
                (Page::Clips, _) => {
                    if let Some(review) = self.clips.review() {
                        handle_keys(ui, review);
                    }
                    self.clips.show(ui);
                }
                (Page::Settings, _) => {
                    let situation = Situation {
                        current: &self.settings,
                        captured: status.captured,
                        encoder: status.encoder,
                        heard: status.heard,
                        failed: status.recording == Recording::Failed,
                    };
                    // While a new buffer starts, there is nothing to apply them to.
                    let enabled = self.renewal.is_none();
                    let show = |ui: &mut egui::Ui| self.screen.show(ui, frame, &situation);
                    if let Some(settings) = ui.add_enabled_ui(enabled, show).inner {
                        self.apply(ui.ctx(), settings, &status, &segments);
                    }
                }
            }
        });
        if matches!(&self.renewal, Some(Renewal { step: Step::Asking, .. })) {
            self.ask_about_buffer(ui, &status, &segments);
        }
    }

    fn on_exit(&mut self) {
        if let Some(session) = self.session.take() {
            session.end();
        }
    }
}

impl App {
    fn start_session(&mut self, ctx: &egui::Context, earlier: Earlier) -> std::io::Result<()> {
        let start = Start {
            settings: self.settings.clone(),
            window: self.window.clone(),
            earlier,
            duration: self.end.map(|end| end.saturating_duration_since(Instant::now())),
            stop: self.stop.clone(),
            outcome: Arc::clone(&self.outcome),
        };
        let session = Session::start(ctx, start)?;
        self.requests.set_recorder(&session.view, session.changes());
        self.session = Some(session);
        Ok(())
    }

    fn apply(
        &mut self,
        ctx: &egui::Context,
        settings: Settings,
        status: &Status,
        segments: &Segments,
    ) {
        let failed = status.recording == Recording::Failed;
        if failed || self.settings.needs_new_buffer(&settings) {
            let step = if segments.is_empty() { Step::Stopping } else { Step::Asking };
            self.renewal = Some(Renewal { settings, step });
        } else {
            self.use_settings(ctx, settings.clone());
            if let Some(session) = &self.session {
                session.change(Change::Settings(Box::new(settings)));
            }
        }
    }

    /// Makes `settings` the current ones and saves them.
    fn use_settings(&mut self, ctx: &egui::Context, settings: Settings) {
        let saved = match &self.config {
            Some(path) => config::save(path, &settings).map_err(|error| error.to_string()),
            None => Err("there is no folder for the settings file".to_owned()),
        };
        self.screen = SettingsScreen::new(&settings);
        if let Err(error) = saved {
            tracing::error!(error, "can't save the settings");
            self.screen.problem = Some(format!(
                "The settings are in use, but the next start won't have them: {error}"
            ));
        }
        if let Err(error) = self.follow_clips_folder(ctx, &settings) {
            tracing::error!(%error, "can't list the clips");
            self.screen.problem = Some(format!("The new clips folder can't be listed: {error}"));
        }
        self.settings = settings;
    }

    fn follow_clips_folder(
        &mut self,
        ctx: &egui::Context,
        settings: &Settings,
    ) -> anyhow::Result<()> {
        let folder = buffer::clips_folder(settings)?;
        if folder != self.clips_folder {
            // An open clip was from the old folder.
            self.clips = Clips::new(ctx, folder.clone())?;
            self.clips_folder = folder;
        }
        Ok(())
    }

    /// Takes the next step towards a new buffer once the one before is done.
    fn renew(&mut self, ctx: &egui::Context) {
        let Some(renewal) = &mut self.renewal else { return };
        match (&renewal.step, &self.session) {
            (Step::Saving, Some(session)) => match session.view.status().saved_buffer {
                Some(Ok(_)) => renewal.step = Step::Stopping,
                Some(Err(error)) => {
                    self.screen.problem = Some(format!(
                        "The buffer couldn't be saved, so nothing was changed: {error}"
                    ));
                    self.renewal = None;
                }
                None => {}
            },
            (Step::Stopping, Some(session)) => {
                let title = session.view.status().title;
                if !title.is_empty() {
                    // More exact than what the user typed.
                    self.window = title;
                }
                let settings = renewal.settings.clone();
                if let Some(session) = self.session.take() {
                    renewal.step = Step::Emptying(session.end());
                }
                self.use_settings(ctx, settings);
                ctx.request_repaint();
            }
            (Step::Emptying(folder), _) if folder.strong_count() == 0 => {
                self.renewal = None;
                if let Err(error) = self.start_session(ctx, Earlier::Delete) {
                    self.screen.problem = Some(format!("Recording can't start: {error}"));
                }
            }
            (Step::Emptying(_), _) => ctx.request_repaint_after(Duration::from_millis(10)),
            _ => {}
        }
    }

    fn ask_about_buffer(&mut self, ui: &egui::Ui, status: &Status, segments: &Segments) {
        let can_save = status.recording == Recording::Running;
        // Without a picture of the game a new buffer can't start.
        let can_start = can_save || status.recording == Recording::Failed;
        let decision = dialog(
            ui,
            "Start a new buffer?",
            |ui| {
                let length = duration_text(recorded_seconds(segments));
                ui.label(if can_save {
                    format!(
                        "The new settings need a new buffer. The current one has {length}, \
                         which is deleted unless you save it as a clip first."
                    )
                } else if can_start {
                    format!(
                        "Recording starts again with a new buffer. The current one has \
                         {length}, which is deleted."
                    )
                } else {
                    "The new settings need a new buffer, and that needs the game's window on \
                     screen. Open the game, then apply the settings again."
                        .to_owned()
                });
            },
            |ui| {
                let mut decision = None;
                let mut offer = |variant, label, choice| {
                    if ui.add(Button::new(variant, label)).clicked() {
                        decision = Some(choice);
                    }
                };
                if can_save {
                    offer(Variant::Primary, "Save current buffer", Decision::Save);
                }
                if can_start {
                    offer(Variant::Danger, "Discard", Decision::Discard);
                }
                offer(Variant::Secondary, "Cancel", Decision::Keep);
                decision
            },
        );
        let Some(renewal) = &mut self.renewal else { return };
        match decision {
            // Left with Escape.
            None | Some(Some(Decision::Keep)) => self.renewal = None,
            Some(Some(Decision::Discard)) => renewal.step = Step::Stopping,
            Some(Some(Decision::Save)) => {
                if self.session.as_ref().is_some_and(|session| session.view.save_buffer()) {
                    renewal.step = Step::Saving;
                } else {
                    self.renewal = None;
                    let busy = "Nothing was changed: the buffer is busy. Try again.";
                    self.screen.problem = Some(busy.to_owned());
                }
            }
            Some(None) => {}
        }
        ui.ctx().request_repaint();
    }

    fn show_sidebar(&mut self, ui: &mut egui::Ui, status: &Status) {
        let game = match status.recording {
            Recording::Failed => "Not recording",
            _ if status.title.is_empty() => "Starting",
            _ => &status.title,
        };
        let clips = match self.clips.count() {
            1 => "1 clip".to_owned(),
            count => format!("{count} clips"),
        };
        let mut chosen = None;
        sidebar(ui, &mut self.menu_open, |ui| {
            for (page, name, meta) in [
                (Page::Buffer, "Buffer", Some(game)),
                (Page::Clips, "Clips", Some(&*clips)),
                (Page::Settings, "Settings", None),
            ] {
                let mut item = NavItem::new(name).selected(self.page == page);
                if let Some(meta) = meta {
                    item = item.meta(meta);
                }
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
            self.renewal = None;
            match &self.session {
                Some(session) if status.recording != Recording::Failed => {
                    session.change(Change::Stop);
                }
                _ => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
            }
        }
        let can_save = matches!(
            status.recording,
            Recording::Running | Recording::Paused | Recording::TargetLost
        );
        let label = format!("Save last {} s", self.settings.hotkey_save_seconds);
        let save = Button::new(Variant::Primary, &label);
        if ui.add_enabled(can_save, save).clicked()
            && let Some(session) = &self.session
            && !session.view.save_clip()
        {
            let busy = "The clip wasn't saved: the buffer is busy. Try again.";
            session.view.add_problem(busy.to_owned());
        }
    }
}

/// Opens a file dialog on a thread of its own, so that the window goes on. The
/// answer is nothing if the dialog is cancelled.
fn ask_for_path(
    ctx: &egui::Context,
    ask: impl FnOnce() -> Option<PathBuf> + Send + 'static,
) -> std::io::Result<Receiver<Option<PathBuf>>> {
    let (sender, answer) = bounded(1);
    let ctx = ctx.clone();
    let ask = move || {
        // Fails if the window has closed in the meantime.
        let _delivered = sender.send(ask());
        ctx.request_repaint();
    };
    thread::Builder::new().name("file dialog".to_owned()).spawn(ask)?;
    Ok(answer)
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
    let bytes: u64 = segments.iter().map(|segment| segment.bytes).sum();
    let length = duration_text(recorded_seconds(segments));
    ui.label(format!("{length} in the buffer, {:.0} MB", bytes as f64 / 1e6));
    if status.heard == Some(Heard::Everything) {
        ui.label("Sound of all programs");
    }
    if let Some(progress) = status.progress {
        ui.label("Exporting");
        meter(ui, progress);
        return;
    }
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

fn recorded_seconds(segments: &Segments) -> u64 {
    let milliseconds: f64 =
        segments.iter().map(|segment| segment.index.duration().as_millis_f64()).sum();
    (milliseconds / 1000.0) as u64
}

fn duration_text(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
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
