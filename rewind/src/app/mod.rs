//! The window: shows the buffer and the clips, and plays them back.

mod chooser;
mod clips;
mod instance;
mod selection;
mod session;
mod settings;
mod timeline;
mod tray;
mod viewer;

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, Weak};
use std::time::{Duration, Instant};
use std::{env, thread};

use anyhow::{Context, anyhow};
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
use crate::capture::{self, Wanted};
use crate::config;
use crate::review::{Command, Playback, Review};
use chooser::{Chooser, Settling};
use clips::Clips;
use instance::Instance;
use session::{Outcome, Session, Start};
use settings::{SettingsScreen, Situation};
use tray::Requests;
use tray_icon::TrayIcon;

/// How often a window with nothing going on looks whether it is still visible.
const LOOK: Duration = Duration::from_millis(500);

/// How often to look for the program while waiting for it.
const SEARCH: Duration = Duration::from_secs(2);

/// What the app is started with.
pub struct Launch {
    pub settings: Settings,
    /// Changed settings are saved here.
    pub config: Option<PathBuf>,
    /// Ends the app from outside of the window.
    pub stop: Receiver<()>,
    pub first: First,
}

/// What the app does first.
pub enum First {
    /// Records the window with this in its title, for as long as given.
    Record(String, Option<Duration>),
    Choose,
    /// Only shows the icon until the program chosen last time has a window.
    Wait,
}

/// Records until something arrives on `stop` or the user quits, and shows the buffer
/// in a window of its own meanwhile. Returns `None` if nothing was recorded.
pub fn run(launch: Launch) -> anyhow::Result<Option<Report>> {
    let Launch { settings, config, stop, first } = launch;
    let folder = state_folder()?;
    let requests = Arc::new(Requests::default());
    let (mut wanted, mut duration, mut hidden, mut instance) = (None, None, false, None);
    if let First::Record(title, length) = &first {
        // Said right away in the terminal, instead of in a window without content.
        capture::find_window(title)?;
        wanted = Some(Wanted::Title(title.clone()));
        duration = *length;
    } else {
        instance = Instance::first(&folder)?;
        if instance.is_none() {
            if matches!(first, First::Choose) {
                instance::call_first(&folder)?;
            }
            return Ok(None);
        }
    }
    let tray = tray::show(&requests)
        .inspect_err(|error| tracing::error!(%error, "there is no icon beside the clock"))
        .ok();
    let chooser = Chooser::new(&folder);
    // Without the icon nobody would know that it waits.
    if let (First::Wait, Some(tray), Some(instance)) = (&first, &tray, &instance) {
        match wait(&chooser, tray, &requests, instance, &stop) {
            Waited::Found => {
                wanted = chooser.last().cloned().map(Wanted::Program);
                hidden = true;
            }
            Waited::Open => {}
            Waited::Quit => return Ok(None),
        }
    }

    let mut gpu = WgpuSetupCreateNew::without_display_handle();
    gpu.instance_descriptor.backends = wgpu::Backends::DX12;
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("rewind")
            .with_icon(tray::window_icon())
            .with_inner_size([1100.0, 780.0])
            .with_min_inner_size([560.0, 420.0]),
        ..Default::default()
    };
    options.wgpu_options.wgpu_setup = WgpuSetup::CreateNew(gpu);
    if hidden {
        // eframe shows every window for one frame. This keeps that out of sight, and
        // the focus in the game.
        options.viewport = options.viewport.with_active(false).with_position(OUT_OF_SIGHT);
    }

    let outcome = Outcome::default();
    let result = Arc::clone(&outcome);
    eframe::run_native(
        "rewind",
        options,
        Box::new(move |creation| {
            let ctx = &creation.egui_ctx;
            theme::install(ctx);
            let clips_folder = buffer::clips_folder(&settings)?;
            requests.set_window(ctx);
            let mut app = App {
                tray,
                requests,
                instance,
                hidden,
                out_of_sight: hidden,
                hide_in: if hidden { 2 } else { 0 },
                quitting: false,
                chooser,
                page: Page::Buffer,
                menu_open: false,
                clips: Clips::new(ctx, clips_folder.clone())?,
                screen: SettingsScreen::new(&settings),
                session: None,
                renewal: None,
                settings,
                config,
                clips_folder,
                wanted,
                end: duration.map(|duration| Instant::now() + duration),
                stop,
                outcome: result,
            };
            if app.wanted.is_some() {
                app.start_session(ctx, Earlier::Continue)?;
            }
            Ok(Box::new(app))
        }),
    )
    // The error isn't `Send`, which `anyhow` needs.
    .map_err(|error| anyhow!("can't show the window: {error}"))?;

    let outcome = outcome.lock().unwrap_or_else(PoisonError::into_inner).take();
    outcome.transpose()
}

/// Ends the rewind whose window or icon is open, and waits until it's gone.
pub fn quit() -> anyhow::Result<()> {
    // Long enough to finish a clip that is being saved.
    instance::end_first(&state_folder()?, Duration::from_secs(20))
}

/// Where rewind keeps what it remembers between two starts.
fn state_folder() -> anyhow::Result<PathBuf> {
    let local = env::var_os("LOCALAPPDATA").context("LOCALAPPDATA isn't set")?;
    Ok(Path::new(&local).join("rewind"))
}

/// Outside of every monitor.
const OUT_OF_SIGHT: [f32; 2] = [-20_000.0, -20_000.0];
const IN_SIGHT: egui::Pos2 = egui::pos2(80.0, 80.0);

enum Waited {
    Found,
    /// The user wants the window.
    Open,
    Quit,
}

/// Waits without a window, which would take memory and, for a moment, the focus.
fn wait(
    chooser: &Chooser,
    tray: &TrayIcon,
    requests: &Requests,
    instance: &Instance,
    stop: &Receiver<()>,
) -> Waited {
    let text = match chooser.last() {
        Some(last) => format!("rewind waits for {}", last.title),
        None => "rewind: click to choose what to record".to_owned(),
    };
    if let Err(error) = tray.set_tooltip(Some(&text)) {
        tracing::warn!(%error, "the icon can't say what rewind waits for");
    }
    tracing::info!("{text}");
    let (mut settling, mut searched) = (Settling::new(), None::<Instant>);
    let waited = loop {
        // The icon needs this thread's messages.
        capture::handle_messages(Duration::from_millis(250));
        if requests.quit() || stop.try_recv().is_ok() || instance.take_end() {
            break Waited::Quit;
        }
        if requests.take_open() || instance.take_call() {
            break Waited::Open;
        }
        if searched.is_some_and(|searched| searched.elapsed() < SEARCH) {
            continue;
        }
        searched = Some(Instant::now());
        let found = chooser.last().and_then(|last| last.find()).and_then(|(_, window)| {
            Some((window.as_raw_hwnd() as usize, capture::visible_size(window).ok()?))
        });
        if settling.has_settled(found, Instant::now()) {
            break Waited::Found;
        }
    };
    if let Err(error) = tray.set_tooltip(Some("rewind")) {
        tracing::warn!(%error, "the icon still says that rewind waits");
    }
    waited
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
    /// `None` if a title was given in the terminal, and then there can be several.
    instance: Option<Instance>,
    /// Closed, but still recording.
    hidden: bool,
    /// Never shown so far, and outside of the monitors.
    out_of_sight: bool,
    /// How many more frames until a window that starts hidden can be hidden.
    hide_in: u8,
    /// The user wants to quit.
    quitting: bool,
    chooser: Chooser,
    page: Page,
    /// The sidebar of a narrow window lies over the content.
    menu_open: bool,
    clips: Clips,
    screen: SettingsScreen,
    /// `None` while the user chooses what to record, between two buffers, and once the
    /// window is closing.
    session: Option<Session>,
    renewal: Option<Renewal>,

    /// The settings in use.
    settings: Settings,
    config: Option<PathBuf>,
    clips_folder: PathBuf,
    /// `None` until the user has chosen.
    wanted: Option<Wanted>,
    end: Option<Instant>,
    stop: Receiver<()>,
    outcome: Outcome,
}

/// On the way to a new buffer.
struct Renewal {
    next: Next,
    step: Step,
}

/// What comes after the current buffer.
enum Next {
    /// The same program with these settings.
    Settings(Settings),
    /// The user chooses what to record.
    Choose,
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
        if self.session.is_none() && self.stop.try_recv().is_ok() {
            self.quitting = true;
        }
        if self.instance.as_ref().is_some_and(Instance::take_end) {
            self.requests.stop_and_quit();
        }
        let called = self.instance.as_ref().is_some_and(Instance::take_call);
        if (self.requests.quit() || self.quitting) && ended {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if self.requests.take_open() || called {
            self.hidden = false;
            if std::mem::take(&mut self.out_of_sight) {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(IN_SIGHT));
            }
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
        // eframe shows the window after its first frame, whatever was asked for.
        if self.hidden && self.hide_in > 0 {
            self.hide_in -= 1;
            if self.hide_in == 0 {
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
            ctx.request_repaint();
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
        footer(ui, |ui| {
            if self.is_choosing() {
                dot(ui, Tone::Neutral, "Not recording");
            } else {
                show_status(ui, &status, &segments);
            }
        });
        self.show_sidebar(ui, &status, &segments);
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
                (Page::Buffer, None) if self.renewal.is_none() => {
                    if let Some(target) = self.chooser.show(ui) {
                        self.wanted = Some(Wanted::Program(target));
                        if let Err(error) = self.start_session(ui.ctx(), Earlier::Continue) {
                            self.chooser.say(format!("Recording can't start: {error}"));
                        }
                    }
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
    fn is_choosing(&self) -> bool {
        self.session.is_none() && self.renewal.is_none()
    }

    /// Starts recording what the user wants.
    fn start_session(&mut self, ctx: &egui::Context, earlier: Earlier) -> std::io::Result<()> {
        let Some(wanted) = self.wanted.clone() else { return Ok(()) };
        let start = Start {
            settings: self.settings.clone(),
            wanted,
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
        if self.session.is_none() {
            self.use_settings(ctx, settings);
            return;
        }
        let failed = status.recording == Recording::Failed;
        if failed || self.settings.needs_new_buffer(&settings) {
            self.start_renewal(Next::Settings(settings), segments);
        } else {
            self.use_settings(ctx, settings.clone());
            if let Some(session) = &self.session {
                session.change(Change::Settings(Box::new(settings)));
            }
        }
    }

    fn start_renewal(&mut self, next: Next, segments: &Segments) {
        let step = if segments.is_empty() { Step::Stopping } else { Step::Asking };
        self.renewal = Some(Renewal { next, step });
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
                match &mut self.wanted {
                    // More exact than what the user typed.
                    Some(Wanted::Title(wanted)) if !title.is_empty() => *wanted = title,
                    _ => {}
                }
                let settings = match &renewal.next {
                    Next::Settings(settings) => Some(settings.clone()),
                    Next::Choose => None,
                };
                self.requests.clear_recorder();
                if let Some(session) = self.session.take() {
                    renewal.step = Step::Emptying(session.end());
                }
                match settings {
                    Some(settings) => self.use_settings(ctx, settings),
                    None => self.wanted = None,
                }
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
        let is_choice = matches!(&self.renewal, Some(Renewal { next: Next::Choose, .. }));
        let can_start = can_save || status.recording == Recording::Failed || is_choice;
        let (title, go_on) = if is_choice {
            ("Record something else?", "Stop recording")
        } else {
            ("Start a new buffer?", "Discard")
        };
        let decision = dialog(
            ui,
            title,
            |ui| {
                let length = duration_text(recorded_seconds(segments));
                ui.label(if is_choice {
                    let what = &status.title;
                    format!(
                        "Recording stops, and you choose what comes next. The buffer has \
                         {length} of {what}. It's deleted if you choose another program."
                    )
                } else if can_save {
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
                    offer(Variant::Danger, go_on, Decision::Discard);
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

    fn show_sidebar(&mut self, ui: &mut egui::Ui, status: &Status, segments: &Segments) {
        let game = match status.recording {
            _ if self.is_choosing() => "Not recording",
            Recording::Failed => "Not recording",
            _ if status.title.is_empty() => "Starting",
            _ => &status.title,
        };
        let clips = match self.clips.count() {
            1 => "1 clip".to_owned(),
            count => format!("{count} clips"),
        };
        let can_change = self.session.is_some() && self.renewal.is_none();
        let (mut chosen, mut change) = (None, false);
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
            if can_change {
                ui.add_space(12.0);
                change = ui.add(NavItem::new("Record something else")).clicked();
            }
        });
        if change {
            self.start_renewal(Next::Choose, segments);
            self.menu_open = false;
            chosen = Some(Page::Buffer);
        }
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
                _ => self.quitting = true,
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
