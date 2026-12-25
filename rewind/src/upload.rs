use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::{io, thread};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Private,
    Unlisted,
    Public,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    pub clip: PathBuf,
    pub title: String,
    pub visibility: Visibility,
    pub playlist: Option<Playlist>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uploaded {
    pub url: String,
    pub playlist_error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    SigningIn,
    Sending(f32),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("stopped")]
    Stopped,
    #[error(transparent)]
    Failed(Box<dyn std::error::Error + Send + Sync>),
}

pub type GoOn<'a> = &'a dyn Fn(Stage) -> bool;

pub trait Destination: Send + Sync {
    fn name(&self) -> &'static str;
    fn visibilities(&self) -> &'static [Visibility];
    fn title_problem(&self, title: &str) -> Option<String>;
    fn is_signed_in(&self) -> bool;
    fn sign_out(&self) -> io::Result<()>;
    fn has_playlists(&self) -> bool;
    fn playlists(&self, go_on: GoOn) -> Result<Vec<Playlist>, Error>;
    fn upload(&self, upload: &Upload, go_on: GoOn) -> Result<Uploaded, Error>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Working(Stage),
    Done(Uploaded),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Playlists {
    SignedOut,
    SigningIn,
    Loading,
    Found(Vec<Playlist>),
    Failed(String),
}

pub struct Uploads {
    destination: Arc<dyn Destination>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    job: Option<Arc<Job>>,
    listing: Option<Arc<Listing>>,
}

struct Listing {
    playlists: Mutex<Playlists>,
    may_ask: bool,
    is_cancelled: AtomicBool,
}

struct Job {
    upload: Upload,
    state: Mutex<State>,
    is_cancelled: AtomicBool,
}

impl Uploads {
    pub fn to(
        destination: impl Destination + 'static,
        repaint: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            destination: Arc::new(destination),
            repaint: Arc::new(repaint),
            job: None,
            listing: None,
        }
    }

    pub fn destination(&self) -> &dyn Destination {
        &*self.destination
    }

    pub fn current(&self) -> Option<(&Upload, State)> {
        self.job.as_ref().map(|job| (&job.upload, job.state().clone()))
    }

    pub fn is_working(&self) -> bool {
        matches!(self.current(), Some((_, State::Working(_))))
    }

    pub fn playlists(&self) -> Playlists {
        self.listing.as_ref().map_or(Playlists::SignedOut, |listing| listing.playlists().clone())
    }

    pub fn load_playlists(&mut self) {
        self.stop_listing();
        if self.destination.is_signed_in() {
            self.list(false);
        }
    }

    pub fn sign_in_for_playlists(&mut self) {
        self.stop_listing();
        self.list(true);
    }

    pub fn stop_listing(&mut self) {
        if let Some(listing) = self.listing.take() {
            listing.is_cancelled.store(true, Ordering::Relaxed);
        }
    }

    fn list(&mut self, may_ask: bool) {
        let listing = Arc::new(Listing {
            playlists: Mutex::new(Playlists::Loading),
            may_ask,
            is_cancelled: AtomicBool::new(false),
        });
        self.listing = Some(Arc::clone(&listing));
        let (destination, repaint) = (Arc::clone(&self.destination), Arc::clone(&self.repaint));
        let working = Arc::clone(&listing);
        let work = move || working.run(&*destination, &*repaint);
        if let Err(error) = thread::Builder::new().name("playlists".to_owned()).spawn(work) {
            *listing.playlists() = Playlists::Failed(error.to_string());
        }
    }

    pub fn start(&mut self, upload: Upload) {
        self.clear();
        self.stop_listing();
        let state = Mutex::new(State::Working(Stage::Sending(0.0)));
        let job = Arc::new(Job { upload, state, is_cancelled: AtomicBool::new(false) });
        self.job = Some(Arc::clone(&job));
        let (destination, repaint) = (Arc::clone(&self.destination), Arc::clone(&self.repaint));
        let working = Arc::clone(&job);
        let work = move || working.run(&*destination, &*repaint);
        if let Err(error) = thread::Builder::new().name("upload".to_owned()).spawn(work) {
            *job.state() = State::Failed(error.to_string());
        }
    }

    pub fn clear(&mut self) {
        if let Some(job) = self.job.take() {
            job.is_cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl Listing {
    fn playlists(&self) -> MutexGuard<'_, Playlists> {
        self.playlists.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self, destination: &dyn Destination, repaint: &dyn Fn()) {
        let result = destination.playlists(&|stage| {
            let is_asking = stage == Stage::SigningIn;
            if is_asking && !self.may_ask {
                return false;
            }
            *self.playlists() = if is_asking { Playlists::SigningIn } else { Playlists::Loading };
            repaint();
            !self.is_cancelled.load(Ordering::Relaxed)
        });
        *self.playlists() = match result {
            Ok(playlists) => Playlists::Found(playlists),
            Err(Error::Stopped) => Playlists::SignedOut,
            Err(Error::Failed(error)) => {
                tracing::error!(%error, "can't list the playlists");
                Playlists::Failed(error.to_string())
            }
        };
        repaint();
    }
}

impl Job {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self, destination: &dyn Destination, repaint: &dyn Fn()) {
        let path: &Path = &self.upload.clip;
        let result = destination.upload(&self.upload, &|stage| {
            *self.state() = State::Working(stage);
            repaint();
            !self.is_cancelled.load(Ordering::Relaxed)
        });
        *self.state() = match result {
            Ok(uploaded) => {
                tracing::info!(path = %path.display(), ?uploaded, "uploaded a clip");
                State::Done(uploaded)
            }
            Err(Error::Stopped) => {
                tracing::info!(path = %path.display(), "stopped an upload");
                return;
            }
            Err(Error::Failed(error)) => {
                tracing::error!(path = %path.display(), %error, "can't upload a clip");
                State::Failed(error.to_string())
            }
        };
        repaint();
    }
}

#[cfg(test)]
mod tests {
    use crossbeam_channel::{Receiver, Sender, unbounded};

    use super::*;

    struct Shelf {
        steps: Receiver<Result<f32, &'static str>>,
        stopped: Sender<()>,
    }

    impl Destination for Shelf {
        fn name(&self) -> &'static str {
            "the shelf"
        }

        fn visibilities(&self) -> &'static [Visibility] {
            &[]
        }

        fn title_problem(&self, _title: &str) -> Option<String> {
            None
        }

        fn is_signed_in(&self) -> bool {
            true
        }

        fn sign_out(&self) -> io::Result<()> {
            Ok(())
        }

        fn has_playlists(&self) -> bool {
            true
        }

        fn playlists(&self, go_on: GoOn) -> Result<Vec<Playlist>, Error> {
            if go_on(Stage::SigningIn) { Ok(vec![combos()]) } else { Err(Error::Stopped) }
        }

        fn upload(&self, upload: &Upload, go_on: GoOn) -> Result<Uploaded, Error> {
            for step in &self.steps {
                let done = step.map_err(|error| Error::Failed(error.into()))?;
                if !go_on(Stage::Sending(done)) {
                    self.stopped.send(()).unwrap();
                    return Err(Error::Stopped);
                }
            }
            Ok(Uploaded { url: format!("shelf:{}", upload.title), playlist_error: None })
        }
    }

    fn combos() -> Playlist {
        Playlist { id: "1".to_owned(), title: "Combos".to_owned() }
    }

    type Steps = Sender<Result<f32, &'static str>>;

    fn started() -> (Uploads, Steps, Receiver<()>, Receiver<()>) {
        let (steps, received) = unbounded();
        let (stopped, was_stopped) = unbounded();
        let (repaint, repainted) = unbounded();
        let shelf = Shelf { steps: received, stopped };
        let mut uploads = Uploads::to(shelf, move || {
            let _heard = repaint.send(());
        });
        let (title, clip) = ("a".to_owned(), PathBuf::from("a.mp4"));
        uploads.start(Upload { clip, title, visibility: Visibility::Private, playlist: None });
        (uploads, steps, was_stopped, repainted)
    }

    #[test]
    fn follows_an_upload_to_its_address() {
        let (uploads, steps, _, repainted) = started();
        assert!(uploads.is_working());
        steps.send(Ok(0.5)).unwrap();
        repainted.recv().unwrap();
        assert_eq!(uploads.current().unwrap().1, State::Working(Stage::Sending(0.5)));
        drop(steps);
        repainted.recv().unwrap();
        let done = Uploaded { url: "shelf:a".to_owned(), playlist_error: None };
        assert_eq!(uploads.current().unwrap().1, State::Done(done));
        assert!(!uploads.is_working());
    }

    #[test]
    fn only_asks_for_a_sign_in_when_told_to() {
        let (_steps, received) = unbounded();
        let (repaint, repainted) = unbounded();
        let shelf = Shelf { steps: received, stopped: unbounded().0 };
        let mut uploads = Uploads::to(shelf, move || {
            let _heard = repaint.send(());
        });
        uploads.load_playlists();
        repainted.recv().unwrap();
        assert_eq!(uploads.playlists(), Playlists::SignedOut);
        uploads.sign_in_for_playlists();
        repainted.recv().unwrap();
        repainted.recv().unwrap();
        assert_eq!(uploads.playlists(), Playlists::Found(vec![combos()]));
        uploads.stop_listing();
        assert_eq!(uploads.playlists(), Playlists::SignedOut);
    }

    #[test]
    fn says_why_an_upload_failed() {
        let (uploads, steps, _, repainted) = started();
        steps.send(Err("full")).unwrap();
        repainted.recv().unwrap();
        assert_eq!(uploads.current().unwrap().1, State::Failed("full".to_owned()));
    }

    #[test]
    fn a_cancelled_upload_stops_and_leaves_no_trace() {
        let (mut uploads, steps, was_stopped, _) = started();
        uploads.clear();
        assert_eq!(uploads.current(), None);
        steps.send(Ok(0.5)).unwrap();
        was_stopped.recv().unwrap();
        assert_eq!(uploads.current(), None);
    }
}
