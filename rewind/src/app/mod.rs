mod auto_record;
mod chooser;
mod clips;
mod instance;
mod selection;
mod session;
mod settings;
mod shortcuts;
mod timeline;
mod tray;
mod updates;
mod uploads;
mod viewer;
mod wheel;

use std::path::PathBuf;
use std::sync::{Arc, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::anyhow;
use crossbeam_channel::{Receiver, bounded};
use eframe::egui::{self, Key, ViewportCommand};
use eframe::egui_wgpu::{WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu;
use rewind_core::settings::Settings;
use self_egui::theme::{self, Labels};
use self_egui::widgets::{
    Button, Head, Icon, NavItem, Tone, Variant, checkbox, dialog, dialog_section, dot, inset,
    main_area, meter, notice, page_head, sheet, sidebar, top_bar, work_area,
};

use crate::audio::Heard;
use crate::autostart;
use crate::buffer::{
    self, BufferFolder, CaptureInUse, Change, Earlier, Recording, Report, Segments, Status,
};
use crate::capture::{self, Choice, Target, Wanted};
use crate::config;
use crate::folders;
use crate::messages::message;
use crate::review::{Command, Playback, Review};
use crate::update::{self, Updates};
use crate::upload::Uploads;
use crate::youtube::Youtube;
use auto_record::AutoRecord;
use chooser::Chooser;
use clips::Clips;
use instance::Instance;
use session::{Notify, Outcome, Session, Start};
use settings::{Others, SettingsScreen, Situation};
use tray::{Requests, Tray};
use updates::{UpdateScreen, Work};
use uploads::UploadScreen;

const NAME: &str = "rewind";
const ICON: &str = include_str!("../../assets/icon/rewind.svg");

const LOOK: Duration = Duration::from_millis(500);

const CLIP_SAVE_PATIENCE: Duration = Duration::from_secs(20);
const BUTTONS_SETTLE: Duration = Duration::from_millis(600);

pub struct Launch {
    pub settings: Settings,
    pub config: Option<PathBuf>,
    pub stop: Receiver<()>,
    pub first: First,
    pub updated_from: Option<String>,
}

pub enum First {
    Record(String, Option<Duration>),
    Choose,
    Continue,
    Wait,
}

pub fn run(launch: Launch) -> anyhow::Result<Option<Report>> {
    let Launch { settings, config, stop, first, updated_from } = launch;
    let folder = folders::data()?;
    let requests = Arc::new(Requests::default());
    let (mut wanted, mut duration, mut hidden, mut instance) = (None, None, false, None);
    if let First::Record(title, length) = &first {
        capture::find_window(title)?;
        wanted = Some(Wanted::Title(title.clone()));
        duration = *length;
    } else {
        instance = Instance::first(&folder)?;
        if instance.is_none() {
            if !matches!(first, First::Wait) {
                instance::call_first(&folder)?;
            }
            return Ok(None);
        }
    }
    let mut tray = tray::show(&requests)
        .inspect_err(|error| tracing::error!(%error, "there is no icon beside the clock"))
        .ok();
    let mut chooser = Chooser::new(&folder);
    let mut auto_record = instance.is_some().then(|| {
        AutoRecord::open(&folder, || chooser.last().filter(|_| autostart::is_on()).cloned())
    });
    if matches!(first, First::Continue) {
        let last = chooser.last().filter(|last| last.find().is_some());
        wanted = last.cloned().map(Wanted::Program);
    }
    if let (First::Wait, Some(tray), Some(instance), Some(auto_record)) =
        (&first, &mut tray, &instance, &mut auto_record)
    {
        match wait(auto_record, tray, &requests, instance, &stop) {
            Waited::Found(target) => {
                chooser.remember(&target);
                wanted = Some(Wanted::Program(target));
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
            .with_min_inner_size([640.0, 420.0]),
        ..Default::default()
    };
    options.wgpu_options.wgpu_setup = WgpuSetup::CreateNew(gpu);
    if hidden {
        options.viewport = options.viewport.with_active(false).with_position(OUT_OF_SIGHT);
    }

    let outcome = Outcome::default();
    let result = Arc::clone(&outcome);
    eframe::run_native(
        "rewind",
        options,
        Box::new(move |creation| {
            let ctx = &creation.egui_ctx;
            theme::install(
                ctx,
                Labels { close: message!("app.close"), menu: message!("app.menu") },
            );
            let clips_folder = buffer::clips_folder(&settings)?;
            requests.set_window(ctx);
            let updates = instance.as_ref().and_then(|_| {
                let ctx = ctx.clone();
                let repaint = move || ctx.request_repaint();
                Updates::start(&folder, settings.check_for_updates, repaint)
                    .inspect_err(|error| tracing::error!("can't look for updates: {error:#}"))
                    .ok()
            });
            let uploads = Youtube::of_this_build(&folder).map(|youtube| {
                let ctx = ctx.clone();
                UploadScreen::new(Uploads::to(youtube, move || ctx.request_repaint()), &folder)
            });
            let mut app = App {
                tray,
                requests,
                instance,
                hidden,
                out_of_sight: hidden,
                hide_in: if hidden { 2 } else { 0 },
                quitting: false,
                chooser,
                auto_record,
                is_choosing: false,
                page: Page::Buffer,
                menu_open: false,
                clips: Clips::new(ctx, clips_folder.clone())?,
                screen: SettingsScreen::new(&settings),
                updates: updates.map(|updates| UpdateScreen::new(updates, updated_from.as_deref())),
                uploads,
                session: None,
                renewal: None,
                unaccepted: None,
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
    .map_err(|error| anyhow!(message!("app.cantShowWindow", error = error)))?;

    let outcome = outcome.lock().unwrap_or_else(PoisonError::into_inner).take();
    outcome.transpose()
}

pub fn quit() -> anyhow::Result<()> {
    instance::end_first(&folders::data()?, CLIP_SAVE_PATIENCE)
}

const OUT_OF_SIGHT: [f32; 2] = [-20_000.0, -20_000.0];
const IN_SIGHT: egui::Pos2 = egui::pos2(80.0, 80.0);

enum Waited {
    Found(Target),
    Open,
    Quit,
}

fn wait(
    auto_record: &mut AutoRecord,
    tray: &mut Tray,
    requests: &Requests,
    instance: &Instance,
    stop: &Receiver<()>,
) -> Waited {
    let text = match auto_record.programs() {
        [] => message!("tray.chooseWhatToRecord").to_owned(),
        [only] => message!("tray.waitsFor", title = only.title),
        _ => message!("tray.notRecording").to_owned(),
    };
    if let Err(error) = tray.set_tooltip(&text) {
        tracing::warn!(%error, "the icon can't say what rewind waits for");
    }
    tracing::info!("{text}");
    let waited = loop {
        capture::handle_messages(Duration::from_millis(250));
        tray.follow_taskbar();
        if requests.quit() || stop.try_recv().is_ok() || instance.take_end() {
            break Waited::Quit;
        }
        if requests.take_open() || instance.take_call() {
            break Waited::Open;
        }
        if let Some(target) = auto_record.look(None) {
            break Waited::Found(target);
        }
    };
    if let Err(error) = tray.set_tooltip("rewind") {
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
    tray: Option<Tray>,
    requests: Arc<Requests>,
    instance: Option<Instance>,
    hidden: bool,
    out_of_sight: bool,
    hide_in: u8,
    quitting: bool,
    chooser: Chooser,
    auto_record: Option<AutoRecord>,
    is_choosing: bool,
    page: Page,
    menu_open: bool,
    clips: Clips,
    screen: SettingsScreen,
    updates: Option<UpdateScreen>,
    uploads: Option<UploadScreen>,
    session: Option<Session>,
    renewal: Option<Renewal>,
    unaccepted: Option<Settings>,

    settings: Settings,
    config: Option<PathBuf>,
    clips_folder: PathBuf,
    wanted: Option<Wanted>,
    end: Option<Instant>,
    stop: Receiver<()>,
    outcome: Outcome,
}

struct Renewal {
    next: Next,
    step: Step,
    offered: Option<Offer>,
    changed: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Offer {
    can_save: bool,
    can_start: bool,
}

impl Renewal {
    fn new(next: Next, step: Step) -> Self {
        Self { next, step, offered: None, changed: None }
    }

    fn are_buttons_settled(&mut self, offer: Offer, now: Instant) -> bool {
        if self.offered != Some(offer) {
            if self.offered.is_some() {
                self.changed = Some(now);
            }
            self.offered = Some(offer);
        }
        self.changed.is_none_or(|changed| now.duration_since(changed) >= BUTTONS_SETTLE)
    }
}

enum Next {
    Settings(Settings),
    Record(Target),
}

enum Step {
    Asking,
    Saving,
    Stopping,
    Emptying(Weak<BufferFolder>),
}

enum Decision {
    Keep,
    Discard,
    Save,
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let notch = ctx.options(|options| options.input_options.line_scroll_speed);
        wheel::follow_windows(input, notch);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(tray) = &mut self.tray {
            tray.follow_taskbar();
        }
        self.renew(ctx);
        self.record_automatically(ctx);
        let recording = self.session.as_ref().map(|session| session.view.status().recording);
        if let Some(tray) = &mut self.tray {
            tray.follow_recording(recording);
        }
        let is_active = recording.is_some_and(Recording::is_active);
        if recording == Some(Recording::Ended) && self.renewal.is_none() {
            self.quitting = true;
        }
        let (minimized, closing) =
            ctx.input(|input| (input.viewport().minimized, input.viewport().close_requested()));
        if self.session.is_none() && self.stop.try_recv().is_ok() {
            self.quitting = true;
        }
        if self.instance.as_ref().is_some_and(Instance::take_end) {
            self.requests.ask_to_quit();
        }
        let called = self.instance.as_ref().is_some_and(Instance::take_call);
        let waits = self.tray.is_some()
            && self.auto_record.as_ref().is_some_and(|auto| !auto.programs().is_empty());
        if (self.requests.quit() || self.quitting) && !is_active {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if self.requests.take_open() || called {
            self.hidden = false;
            if std::mem::take(&mut self.out_of_sight) {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(IN_SIGHT));
            }
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        } else if closing && (is_active || waits) && !self.hidden {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.hidden = self.tray.is_some();
            ctx.send_viewport_cmd(if self.hidden {
                ViewportCommand::Visible(false)
            } else {
                ViewportCommand::Minimized(true)
            });
        }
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
        if let Some(uploads) = &mut self.uploads {
            let is_looked_at = ctx.input(|input| input.focused);
            uploads.update(is_looked_at && on_screen && self.page == Page::Clips);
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
            Page::Clips => message!("clips.title"),
            Page::Settings => message!("settings.title"),
            Page::Buffer if status.title.is_empty() || self.shows_chooser() => {
                message!("buffer.title")
            }
            Page::Buffer => &status.title,
        };
        let is_empty = self.is_empty();
        top_bar(ui, NAME, &mut self.menu_open, |ui| {
            if !show_result(ui, &status) {
                show_recording(ui, &status, is_empty);
            }
        });
        self.show_sidebar(ui, &status, &segments);
        main_area(ui, |ui| {
            page_head(ui, title, |ui| self.actions(ui, &status));
            if let Some(updates) = &mut self.updates {
                updates.show_failure(ui);
            }
            for (index, problem) in status.problems.iter().enumerate() {
                if notice(ui, Tone::Danger, problem)
                    && let Some(session) = &self.session
                {
                    session.view.close_problem(index);
                }
            }
            let shows_chooser = self.shows_chooser();
            match (self.page, &mut self.session) {
                (Page::Buffer, _) if shows_chooser => {
                    if let Some(choice) = self.chooser.show(ui) {
                        self.choose(ui.ctx(), choice, &segments);
                    }
                }
                (Page::Buffer, Some(session)) => {
                    handle_keys(ui, &session.review);
                    sheet(ui, |ui| {
                        inset(ui, |ui| session.show(ui, frame, &self.clips_folder));
                    });
                }
                (Page::Buffer, None) => {
                    let message = message!("buffer.startingNew");
                    sheet(ui, |ui| inset(ui, |ui| work_area(ui, ui.max_rect(), message)));
                }
                (Page::Clips, _) => {
                    if let Some(review) = self.clips.review() {
                        handle_keys(ui, review);
                    }
                    let uploads = self.uploads.as_ref();
                    self.clips.show(ui, &|clip| uploads.and_then(|uploads| uploads.page_of(clip)));
                }
                (Page::Settings, _) => {
                    let situation = Situation {
                        current: &self.settings,
                        captured: status.captured,
                        encoder: status.encoder,
                        heard: status.heard,
                        is_recording: self.session.is_some() && status.recording.is_active(),
                        failed: status.recording == Recording::Failed,
                    };
                    let enabled = self.renewal.is_none() && self.unaccepted.is_none();
                    let others = Others {
                        updates: self.updates.as_mut(),
                        uploads: self.uploads.as_mut(),
                        auto_record: self
                            .auto_record
                            .as_mut()
                            .map(|auto_record| (auto_record, self.chooser.choices(ui))),
                    };
                    let show = |ui: &mut egui::Ui| self.screen.show(ui, frame, &situation, others);
                    if let Some(settings) = ui.add_enabled_ui(enabled, show).inner {
                        self.apply(ui.ctx(), settings, &status, &segments);
                    }
                }
            }
        });
        if matches!(&self.renewal, Some(Renewal { step: Step::Asking, .. })) {
            self.ask_about_buffer(ui, &status, &segments);
        }
        self.ask_about_game_capture(ui, &status, &segments);
        let is_recording = self.session.is_some() && status.recording.is_active();
        if let Some(updates) = &mut self.updates {
            let is_uploading = self.uploads.as_ref().is_some_and(UploadScreen::is_working);
            let is_exporting = status.progress.is_some();
            updates.show_dialog(ui, Work { is_recording, is_exporting, is_uploading });
        }
        if let Some(uploads) = &mut self.uploads {
            uploads.show_dialog(ui);
        }
    }

    fn on_exit(&mut self) {
        if let Some(session) = self.session.take() {
            session.end();
        }
    }
}

impl App {
    fn is_empty(&self) -> bool {
        self.session.is_none() && self.renewal.is_none()
    }

    fn shows_chooser(&self) -> bool {
        self.renewal.is_none() && (self.session.is_none() || self.is_choosing)
    }

    fn choose(&mut self, ctx: &egui::Context, choice: Choice, segments: &Segments) {
        let step = match &self.session {
            None => return self.record(ctx, choice.target),
            Some(session) if session.can_continue_with(&choice, &self.settings) => Step::Stopping,
            Some(_) if segments.is_empty() => Step::Stopping,
            Some(_) => Step::Asking,
        };
        self.renewal = Some(Renewal::new(Next::Record(choice.target), step));
    }

    fn record(&mut self, ctx: &egui::Context, target: Target) {
        self.is_choosing = false;
        self.chooser.remember(&target);
        self.wanted = Some(Wanted::Program(target));
        if let Err(error) = self.start_session(ctx, Earlier::Continue) {
            self.chooser.say(message!("recording.cantStart", error = error));
        }
    }

    fn record_automatically(&mut self, ctx: &egui::Context) {
        let Some(auto_record) = &mut self.auto_record else { return };
        let recording = self.session.as_ref().map(|session| session.view.status().recording);
        let is_lost = recording == Some(Recording::TargetLost);
        let is_busy = recording.is_some_and(Recording::is_active) && !is_lost;
        if is_busy || self.renewal.is_some() || self.quitting || self.requests.quit() {
            auto_record.rest();
            return;
        }
        let awaited = match &self.wanted {
            Some(Wanted::Program(target)) if is_lost => Some(target),
            _ => None,
        };
        let Some(target) = auto_record.look(awaited) else { return };
        tracing::info!(title = target.title, "recording automatically");
        if self.session.is_some() {
            self.renewal = Some(Renewal::new(Next::Record(target), Step::Stopping));
            ctx.request_repaint();
        } else {
            self.record(ctx, target);
        }
    }

    fn start_session(&mut self, ctx: &egui::Context, earlier: Earlier) -> std::io::Result<()> {
        let Some(wanted) = self.wanted.clone() else { return Ok(()) };
        let start = Start {
            settings: self.settings.clone(),
            wanted,
            earlier,
            duration: self.end.map(|end| end.saturating_duration_since(Instant::now())),
            stop: self.stop.clone(),
            outcome: Arc::clone(&self.outcome),
            notify: self.tray.as_ref().map(|tray| Box::new(tray.notifier()) as Notify),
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
        if settings.needs_game_capture_accepted() {
            self.unaccepted = Some(settings);
            return;
        }
        if self.session.is_none() {
            self.use_settings(ctx, settings);
            return;
        }
        if status.recording == Recording::Stopped {
            self.use_settings(ctx, settings.clone());
            if let Some(session) = &self.session {
                session.use_settings(&settings);
            }
            return;
        }
        let failed = status.recording == Recording::Failed;
        if failed || self.settings.needs_new_buffer(&settings) {
            self.start_renewal(Next::Settings(settings), segments);
        } else {
            self.use_settings(ctx, settings.clone());
            if let Some(session) = &self.session {
                session.use_settings(&settings);
            }
        }
    }

    fn start_renewal(&mut self, next: Next, segments: &Segments) {
        let step = if segments.is_empty() { Step::Stopping } else { Step::Asking };
        self.renewal = Some(Renewal::new(next, step));
    }

    fn use_settings(&mut self, ctx: &egui::Context, settings: Settings) {
        let saved = match &self.config {
            Some(path) => config::save(path, &settings).map_err(|error| error.to_string()),
            None => Err(message!("settings.noFolder").to_owned()),
        };
        self.screen = SettingsScreen::new(&settings);
        if let Err(error) = saved {
            tracing::error!(error, "can't save the settings");
            self.screen.problem = Some(message!("settings.appliedNotSaved", error = error));
        }
        if let Err(error) = self.follow_clips_folder(ctx, &settings) {
            tracing::error!(%error, "can't list the clips");
            self.screen.problem = Some(message!("settings.cantReadClipsFolder", error = error));
        }
        if let Some(updates) = &self.updates {
            updates.set_automatic(settings.check_for_updates);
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
            self.clips = Clips::new(ctx, folder.clone())?;
            self.clips_folder = folder;
        }
        Ok(())
    }

    fn renew(&mut self, ctx: &egui::Context) {
        let Some(renewal) = &mut self.renewal else { return };
        match (&renewal.step, &self.session) {
            (Step::Saving, Some(session)) => match session.view.status().saved_buffer {
                Some(Ok(_)) => renewal.step = Step::Stopping,
                Some(Err(error)) => {
                    match &renewal.next {
                        Next::Settings(_) => {
                            let problem = message!("buffer.notSavedForSettings", error = error);
                            self.screen.problem = Some(problem);
                        }
                        Next::Record(_) => {
                            self.chooser.say(message!("buffer.notSaved", error = error));
                        }
                    }
                    self.renewal = None;
                }
                None => {}
            },
            (Step::Stopping, Some(session)) => {
                let title = session.view.status().title;
                match &mut self.wanted {
                    Some(Wanted::Title(wanted)) if !title.is_empty() => *wanted = title,
                    _ => {}
                }
                let settings = match &renewal.next {
                    Next::Settings(settings) => Some(settings.clone()),
                    Next::Record(_) => None,
                };
                self.requests.clear_recorder();
                if let Some(session) = self.session.take() {
                    renewal.step = Step::Emptying(session.end());
                }
                if let Some(settings) = settings {
                    self.use_settings(ctx, settings);
                }
                ctx.request_repaint();
            }
            (Step::Emptying(folder), _) if folder.strong_count() == 0 => {
                let next = self.renewal.take().map(|renewal| renewal.next);
                if let Some(Next::Record(target)) = next {
                    self.record(ctx, target);
                } else if let Err(error) = self.start_session(ctx, Earlier::Delete) {
                    self.screen.problem = Some(message!("recording.cantStart", error = error));
                }
            }
            (Step::Emptying(_), _) => ctx.request_repaint_after(Duration::from_millis(10)),
            _ => {}
        }
    }

    fn ask_about_game_capture(&mut self, ui: &egui::Ui, status: &Status, segments: &Segments) {
        let Some(settings) = self.unaccepted.take() else { return };
        let head = Head {
            icon: Icon::Warning,
            tone: Tone::Warning,
            title: message!("gameCapture.use"),
            detail: "",
        };
        let decision = dialog(
            ui,
            &head,
            |ui| {
                dialog_section(ui, |ui| ui.label(message!("gameCapture.warning")));
            },
            |ui| {
                let accept = Button::new(Variant::Primary, message!("gameCapture.use"));
                let accepted = ui.add(accept).clicked();
                let cancel = Button::new(Variant::Secondary, message!("gameCapture.cancel"));
                let cancelled = ui.add(cancel).clicked();
                (accepted, cancelled)
            },
        );
        match decision {
            Some((true, _)) => {
                let accepted = Settings { game_capture_accepted: true, ..settings };
                self.apply(ui.ctx(), accepted, status, segments);
            }
            Some((false, false)) => self.unaccepted = Some(settings),
            Some((false, true)) | None => ui.ctx().request_repaint(),
        }
    }

    fn ask_about_buffer(&mut self, ui: &egui::Ui, status: &Status, segments: &Segments) {
        let chosen = match &self.renewal {
            Some(Renewal { next: Next::Record(target), .. }) => Some(target.title.clone()),
            _ => None,
        };
        let can_save = matches!(status.recording, Recording::Running | Recording::Stopped);
        let can_start = can_save || status.recording == Recording::Failed || chosen.is_some();
        let offer = Offer { can_save, can_start };
        let settled = self
            .renewal
            .as_mut()
            .is_none_or(|renewal| renewal.are_buttons_settled(offer, Instant::now()));
        if !settled {
            ui.ctx().request_repaint_after(BUTTONS_SETTLE);
        }
        let (icon, tone) =
            if can_start { (Icon::Delete, Tone::Danger) } else { (Icon::Warning, Tone::Warning) };
        let is_named_below = chosen.is_some() || !can_start;
        let head = Head {
            icon,
            tone,
            title: message!("buffer.startNew"),
            detail: if is_named_below { "" } else { &status.title },
        };
        let decision = dialog(
            ui,
            &head,
            |ui| {
                let length = duration_text(recorded_seconds(segments));
                let text = if let Some(chosen) = &chosen {
                    message!(
                        "buffer.recordingDeletes",
                        chosen = chosen,
                        length = length,
                        title = status.title
                    )
                } else if can_start {
                    message!("buffer.startingDeletes", length = length)
                } else if status.title.is_empty() {
                    message!("settings.windowNotOpen").to_owned()
                } else {
                    message!("settings.titledWindowNotOpen", title = status.title)
                };
                dialog_section(ui, |ui| ui.label(text));
            },
            |ui| {
                let mut decision = None;
                let mut offer = |variant, label, choice| {
                    if ui.add_enabled(settled, Button::new(variant, label)).clicked() {
                        decision = Some(choice);
                    }
                };
                if can_save {
                    offer(Variant::Primary, message!("buffer.save"), Decision::Save);
                }
                if can_start {
                    offer(Variant::Danger, message!("buffer.delete"), Decision::Discard);
                }
                offer(Variant::Secondary, message!("buffer.cancel"), Decision::Keep);
                decision
            },
        );
        let Some(renewal) = &mut self.renewal else { return };
        match decision {
            None | Some(Some(Decision::Keep)) => self.renewal = None,
            Some(Some(Decision::Discard)) => renewal.step = Step::Stopping,
            Some(Some(Decision::Save)) => {
                if self.session.as_ref().is_some_and(|session| session.view.save_buffer()) {
                    renewal.step = Step::Saving;
                } else {
                    self.renewal = None;
                    let busy = message!("buffer.notSavedBusy").to_owned();
                    if chosen.is_some() {
                        self.chooser.say(busy);
                    } else {
                        self.screen.problem = Some(busy);
                    }
                }
            }
            Some(None) => {}
        }
        ui.ctx().request_repaint();
    }

    fn show_sidebar(&mut self, ui: &mut egui::Ui, status: &Status, segments: &Segments) {
        let clips = self.clips.count().to_string();
        let is_empty = self.is_empty();
        let mut chosen = None;
        let updated = self.updates.as_ref().and_then(UpdateScreen::result);
        let updates = &mut self.updates;
        let uploads = &mut self.uploads;
        let mut opens_dialog = false;
        let places = |ui: &mut egui::Ui| {
            for (page, name, count) in [
                (Page::Buffer, message!("buffer.title"), None),
                (Page::Clips, message!("clips.title"), Some(&*clips)),
                (Page::Settings, message!("settings.title"), None),
            ] {
                let mut item = NavItem::new(name).selected(self.page == page);
                if let Some(count) = count {
                    item = item.count(count);
                }
                if ui.add(item).clicked() {
                    chosen = Some(page);
                }
            }
            if let Some(updates) = updates {
                opens_dialog = updates.show_in_sidebar(ui);
            }
            if let Some(uploads) = uploads {
                opens_dialog |= uploads.show_in_sidebar(ui);
            }
        };
        sidebar(ui, (NAME, ICON), update::current_version(), &mut self.menu_open, places, |ui| {
            if let Some(updated) = updated {
                dot(ui, Tone::Success, &updated);
            }
            show_result(ui, status);
            if status.heard == Some(Heard::Everything) {
                ui.label(message!("sound.allPrograms"));
            }
            show_recording(ui, status, is_empty);
            show_capture(ui, status);
            if !is_empty {
                show_buffer(ui, &status.title, segments);
            }
        });
        if opens_dialog {
            self.menu_open = false;
            ui.ctx().request_repaint();
        }
        if let Some(page) = chosen {
            self.page = page;
            self.is_choosing = false;
            self.menu_open = false;
            ui.ctx().request_repaint();
        }
    }

    fn actions(&mut self, ui: &mut egui::Ui, status: &Status) {
        if let Some(session) = self.session.as_ref().filter(|_| self.renewal.is_none()) {
            if status.recording.is_active() {
                let stop = Button::new(Variant::Secondary, message!("recording.stop"));
                if ui.add(stop).clicked() {
                    session.change(Change::StopRecording);
                }
            } else if self.is_choosing && self.page == Page::Buffer {
                let back = Button::new(Variant::Secondary, message!("buffer.back"));
                if ui.add(back).clicked() {
                    self.is_choosing = false;
                }
            } else {
                let start = Button::new(Variant::Secondary, message!("recording.start"));
                if ui.add(start).clicked() {
                    self.is_choosing = true;
                    self.page = Page::Buffer;
                }
            }
        }
        let can_save = status.recording.can_save();
        let label = message!("clips.saveLast", seconds = self.settings.hotkey_save_seconds);
        let save = Button::new(Variant::Primary, &label);
        if ui.add_enabled(can_save, save).clicked()
            && let Some(session) = &self.session
            && !session.view.save_clip()
        {
            let busy = message!("clips.notSavedBusy");
            session.view.add_problem(busy.to_owned());
        }
        if self.page == Page::Clips
            && let Some(uploads) = &mut self.uploads
        {
            uploads.show_button(ui, self.clips.open_clip());
        }
        if self.page == Page::Buffer && !self.shows_chooser() {
            self.offer_auto_record(ui, status);
        }
    }

    fn offer_auto_record(&mut self, ui: &mut egui::Ui, status: &Status) {
        let Some(auto_record) = &mut self.auto_record else { return };
        let Some(Wanted::Program(Target { program: Some(program), title })) = &self.wanted else {
            return;
        };
        let title = if status.title.is_empty() { title } else { &status.title };
        let target = Target { title: title.clone(), program: Some(program.clone()) };
        let mut on = auto_record.includes(&target);
        if checkbox(ui, &mut on, message!("autoRecord.title")).changed()
            && let Err(error) = auto_record.set(&target, on)
            && let Some(session) = &self.session
        {
            session.view.add_problem(message!("autoRecord.notSaved", error = error));
        }
    }
}

fn ask_for_path(
    ctx: &egui::Context,
    ask: impl FnOnce() -> Option<PathBuf> + Send + 'static,
) -> std::io::Result<Receiver<Option<PathBuf>>> {
    let (sender, answer) = bounded(1);
    let ctx = ctx.clone();
    let ask = move || {
        let _delivered = sender.send(ask());
        ctx.request_repaint();
    };
    thread::Builder::new().name("file dialog".to_owned()).spawn(ask)?;
    Ok(answer)
}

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

fn shuttle(speed: f64, direction: f64) -> f64 {
    if speed * direction > 0.0 { (speed * 2.0).clamp(-8.0, 8.0) } else { direction }
}

fn show_recording(ui: &mut egui::Ui, status: &Status, is_empty: bool) {
    if is_empty {
        dot(ui, Tone::Neutral, message!("recording.notRecording"));
        return;
    }
    let (tone, word) = match status.recording {
        Recording::Starting => (Tone::Neutral, message!("recording.starting")),
        Recording::Running => (Tone::Success, message!("recording.running")),
        Recording::Paused => (Tone::Neutral, message!("recording.minimised")),
        Recording::TargetLost => (Tone::Warning, message!("recording.gameClosed")),
        Recording::Stopped | Recording::Ended => (Tone::Neutral, message!("recording.stopped")),
        Recording::Failed => (Tone::Danger, message!("recording.failed")),
    };
    dot(ui, tone, word);
}

fn show_capture(ui: &mut egui::Ui, status: &Status) {
    if !matches!(status.recording, Recording::Running | Recording::Paused) {
        return;
    }
    match status.capture {
        Some(CaptureInUse::Game) => ui.label(message!("capture.game")),
        Some(CaptureInUse::Window) => ui.label(message!("capture.window")),
        Some(CaptureInUse::WindowInstead) => dot(ui, Tone::Warning, message!("capture.window")),
        None => return,
    };
}

fn show_buffer(ui: &mut egui::Ui, title: &str, segments: &Segments) {
    ui.add(egui::Label::new(if title.is_empty() { " " } else { title }).truncate());
    let bytes: u64 = segments.iter().map(|segment| segment.bytes).sum();
    let length = duration_text(recorded_seconds(segments));
    ui.label(message!(
        "buffer.size",
        length = length,
        megabytes = format!("{:.0}", bytes as f64 / 1e6)
    ));
}

fn show_result(ui: &mut egui::Ui, status: &Status) -> bool {
    if let Some(progress) = status.progress {
        ui.horizontal(|ui| {
            ui.label(message!("clips.exporting"));
            meter(ui, progress);
        });
        return true;
    }
    match &status.clip {
        Some(Ok(path)) => {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            dot(ui, Tone::Success, &message!("clips.saved", name = name))
                .on_hover_text(path.display().to_string());
        }
        Some(Err(error)) => {
            dot(ui, Tone::Danger, &message!("clips.notSaved", error = error));
        }
        None => return false,
    }
    true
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

    #[test]
    fn buttons_wait_after_the_choice_changes_under_the_pointer() {
        let mut renewal = Renewal::new(Next::Settings(Settings::default()), Step::Asking);
        let start = Instant::now();
        let cancel_only = Offer { can_save: false, can_start: false };
        let all = Offer { can_save: true, can_start: true };
        assert!(renewal.are_buttons_settled(cancel_only, start));
        assert!(renewal.are_buttons_settled(cancel_only, start + Duration::from_secs(5)));
        let changed = start + Duration::from_secs(6);
        assert!(!renewal.are_buttons_settled(all, changed));
        assert!(!renewal.are_buttons_settled(all, changed + BUTTONS_SETTLE / 2));
        assert!(renewal.are_buttons_settled(all, changed + BUTTONS_SETTLE));
    }
}
