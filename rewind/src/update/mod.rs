mod installer;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use anyhow::Context;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use rewind_core::release::{Release, Version};

use crate::ffi::{hash, http, shell};
use crate::messages::message;
use installer::Installer;

const LATEST: &str = "https://api.github.com/repos/hazylua/rewind/releases/latest";
const RELEASES: &str = "https://github.com/hazylua/rewind/releases";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const LONGEST_ANSWER: usize = 4 << 20;
const LONGEST_INSTALLER: usize = 512 << 20;
const NOT_FOUND: u32 = 404;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Unknown,
    Checking,
    Newest,
    NotChecked(String),
    Available(Release),
    Downloading(Release, f32),
    Installing(Release),
    NotUpdated(Release, String),
}

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error(transparent)]
    Http(#[from] http::Error),
    #[error("{}", message!("update.unknownAnswer"))]
    UnknownAnswer,
    #[error("{}", message!("update.damaged"))]
    Damaged,
    #[error(transparent)]
    Windows(#[from] windows::core::Error),
    #[error("{}", message!("update.cantSave", error = .0))]
    Unwritable(std::io::Error),
    #[error("{}", message!("update.cantStartInstaller", error = .0))]
    NotStarted(std::io::Error),
    #[error("{}", message!("update.installerEnded", log = .0.display()))]
    Ended(PathBuf),
}

enum Command {
    Check,
    CheckQuietly,
    Update { release: Release, is_recording: bool },
}

pub struct Updates {
    log: PathBuf,
    commands: Sender<Command>,
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<State>,
    is_automatic: AtomicBool,
    is_cancelled: AtomicBool,
    repaint: Box<dyn Fn() + Send + Sync>,
}

struct Updater {
    shared: Arc<Shared>,
    installer: Installer,
    latest: String,
    downloads: String,
    current: Version,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn is_newer_than(earlier: &str) -> bool {
    Version::parse(current_version()) > Version::parse(earlier)
}

pub fn open_release_page(release: &Release) {
    shell::open_page(&format!("{RELEASES}/tag/{}", release.tag()));
}

impl Updates {
    pub fn start(
        data_folder: &Path,
        is_automatic: bool,
        repaint: impl Fn() + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        let shared = Arc::new(Shared::new(is_automatic, repaint));
        let installer = Installer::for_this_program(data_folder)?;
        let log = installer.log().to_owned();
        let updater = Updater {
            shared: Arc::clone(&shared),
            installer,
            latest: LATEST.to_owned(),
            downloads: format!("{RELEASES}/download"),
            current: Version::parse(current_version()).context(current_version())?,
        };
        let (commands, received) = unbounded();
        thread::Builder::new().name("updates".to_owned()).spawn(move || updater.run(&received))?;
        Ok(Self { log, commands, shared })
    }

    pub fn log(&self) -> &Path {
        &self.log
    }

    pub fn state(&self) -> State {
        self.shared.state().clone()
    }

    pub fn set_automatic(&self, checks: bool) {
        let checked = self.shared.is_automatic.swap(checks, Ordering::Relaxed);
        if checks && !checked {
            self.send(Command::CheckQuietly);
        }
    }

    pub fn check(&self) {
        self.shared.set(State::Checking);
        self.send(Command::Check);
    }

    pub fn update(&self, release: Release, is_recording: bool) {
        self.shared.is_cancelled.store(false, Ordering::Relaxed);
        self.shared.set(State::Downloading(release.clone(), 0.0));
        self.send(Command::Update { release, is_recording });
    }

    pub fn cancel(&self) {
        self.shared.is_cancelled.store(true, Ordering::Relaxed);
    }

    fn send(&self, command: Command) {
        if self.commands.send(command).is_err() {
            tracing::error!("the updates thread has ended");
        }
    }
}

impl Shared {
    fn new(is_automatic: bool, repaint: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::default(),
            is_automatic: AtomicBool::new(is_automatic),
            is_cancelled: AtomicBool::new(false),
            repaint: Box::new(repaint),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, state: State) {
        *self.state() = state;
        (self.repaint)();
    }
}

impl Updater {
    fn run(&self, commands: &Receiver<Command>) {
        self.installer.delete_downloads();
        self.check_if_wanted();
        loop {
            match commands.recv_timeout(DAY) {
                Ok(Command::Check) => {
                    let state = self.check().unwrap_or_else(|error| {
                        tracing::warn!(%error, "can't check for updates");
                        State::NotChecked(error.to_string())
                    });
                    self.shared.set(state);
                }
                Ok(Command::CheckQuietly) | Err(RecvTimeoutError::Timeout) => {
                    self.check_if_wanted();
                }
                Ok(Command::Update { release, is_recording }) => {
                    let Err(error) = self.update(&release, is_recording) else { continue };
                    self.shared.set(match error {
                        Error::Http(http::Error::Stopped) => State::Available(release),
                        error => {
                            tracing::error!(%error, "can't update");
                            State::NotUpdated(release, error.to_string())
                        }
                    });
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn check_if_wanted(&self) {
        if !self.shared.is_automatic.load(Ordering::Relaxed) {
            return;
        }
        match self.check() {
            Ok(state) => self.shared.set(state),
            Err(error) => tracing::warn!(%error, "can't check for updates"),
        }
    }

    fn check(&self) -> Result<State, Error> {
        let answer = match http::get(&self.latest, LONGEST_ANSWER, |_| true) {
            Err(http::Error::Status(NOT_FOUND)) => return Ok(State::Newest),
            answer => answer?,
        };
        let release = Release::from_github(&answer).ok_or(Error::UnknownAnswer)?;
        tracing::info!(latest = %release.version, "checked for updates");
        Ok(if release.version > self.current { State::Available(release) } else { State::Newest })
    }

    fn update(&self, release: &Release, is_recording: bool) -> Result<(), Error> {
        let file = self.download(release)?;
        self.shared.set(State::Installing(release.clone()));
        self.installer.run(&file, is_recording)
    }

    fn download(&self, release: &Release) -> Result<PathBuf, Error> {
        let name = release.installer_name();
        let url = format!("{}/{}/{name}", self.downloads, release.tag());
        let installer = http::get(&url, LONGEST_INSTALLER, |progress| {
            let done = progress
                .length
                .map_or(0.0, |length| progress.received as f32 / length.max(1) as f32);
            self.shared.set(State::Downloading(release.clone(), done));
            !self.shared.is_cancelled.load(Ordering::Relaxed)
        })?;
        if hash::sha256(&installer)? != release.installer_sha256 {
            return Err(Error::Damaged);
        }
        self.installer.save(&name, &installer).map_err(Error::Unwritable)
    }
}

#[cfg(test)]
mod tests;
