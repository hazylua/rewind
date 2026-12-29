use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use std::{io, thread};

use self_egui::widgets::Icon;

const STILL_NEW: Duration = Duration::from_secs(5 * 60);
const LOOK_AGAIN: Duration = Duration::from_secs(60);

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
    pub bytes: u64,
    pub title: String,
    pub visibility: Visibility,
    pub playlist: Option<Playlist>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uploaded {
    pub url: String,
    pub playlist_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Posted {
    pub url: String,
    pub title: String,
    pub bytes: Option<u64>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Document {
    pub name: &'static str,
    pub label: &'static str,
    pub url: &'static str,
}

pub type GoOn<'a> = &'a dyn Fn(Stage) -> bool;

pub trait Destination: Send + Sync {
    fn name(&self) -> &'static str;
    fn icon(&self) -> Icon;
    fn visibilities(&self) -> &'static [Visibility];
    fn title_problem(&self, title: &str) -> Option<String>;
    fn agreement(&self) -> String;
    fn documents(&self) -> Vec<Document>;
    fn is_signed_in(&self) -> bool;
    fn sign_out(&self) -> io::Result<()>;
    fn has_playlists(&self) -> bool;
    fn playlists(&self, go_on: GoOn) -> Result<Vec<Playlist>, Error>;
    fn posted(&self, go_on: GoOn) -> Result<Vec<Posted>, Error>;
    fn upload(&self, upload: &Upload, go_on: GoOn) -> Result<Uploaded, Error>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Working(Stage),
    Done(Uploaded),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listed<T> {
    SignedOut,
    SigningIn,
    Loading,
    Found(Vec<T>),
    Failed(String),
}

pub type Playlists = Listed<Playlist>;

pub struct Uploads {
    destination: Arc<dyn Destination>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    job: Option<Arc<Job>>,
    playlists: Option<Arc<Listing<Playlist>>>,
    look: Option<Arc<Listing<Posted>>>,
    looked: Option<Instant>,
    posted: Vec<Posted>,
    new: Vec<(Instant, Posted)>,
    is_noted: bool,
    look_problem: Option<String>,
}

struct Listing<T> {
    listed: Mutex<Listed<T>>,
    may_ask: bool,
    is_cancelled: AtomicBool,
}

type List<T> = fn(&dyn Destination, GoOn) -> Result<Vec<T>, Error>;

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
            playlists: None,
            look: None,
            looked: None,
            posted: Vec::new(),
            new: Vec::new(),
            is_noted: false,
            look_problem: None,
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
        self.playlists.as_ref().map_or(Listed::SignedOut, |listing| listing.listed().clone())
    }

    pub fn load_playlists(&mut self) {
        self.stop_listing();
        if self.destination.is_signed_in() {
            self.list(false);
        }
    }

    pub fn sign_in_for_playlists(&mut self) {
        self.stop_listing();
        self.looked = None;
        self.list(true);
    }

    pub fn stop_listing(&mut self) {
        if let Some(listing) = self.playlists.take() {
            listing.is_cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub fn sign_out(&mut self) -> io::Result<()> {
        self.destination.sign_out()?;
        self.forget_posted();
        Ok(())
    }

    pub fn find(&self, bytes: u64) -> Option<&Posted> {
        let is_same = |posted: &&Posted| posted.bytes == Some(bytes);
        self.new.iter().map(|(_, posted)| posted).chain(&self.posted).find(is_same)
    }

    pub fn is_looking(&self) -> bool {
        self.look.is_some()
    }

    pub fn has_looked(&self) -> bool {
        self.looked.is_some()
    }

    pub fn look_problem(&self) -> Option<&str> {
        self.look_problem.as_deref()
    }

    pub fn look(&mut self) {
        if self.look.is_none() && self.destination.is_signed_in() {
            self.looked = Some(Instant::now());
            let list: List<Posted> = |destination, go_on| destination.posted(go_on);
            self.look = Some(self.spawn("uploaded clips", false, list));
        }
    }

    pub fn look_if_old(&mut self) {
        if self.looked.is_none_or(|looked| looked.elapsed() >= LOOK_AGAIN) {
            self.look();
        }
    }

    pub fn update(&mut self) {
        self.note_new();
        let Some(look) = &self.look else { return };
        let listed = look.listed().clone();
        match listed {
            Listed::SigningIn | Listed::Loading => return,
            Listed::SignedOut => {
                self.forget_posted();
                self.looked = Some(Instant::now());
            }
            Listed::Failed(error) => self.look_problem = Some(error),
            Listed::Found(posted) => {
                self.new.retain(|(at, new)| {
                    at.elapsed() < STILL_NEW || posted.iter().any(|posted| posted.url == new.url)
                });
                self.posted = posted;
                self.look_problem = None;
            }
        }
        self.look = None;
    }

    fn note_new(&mut self) {
        let Some((upload, State::Done(uploaded))) = self.current() else { return };
        if !self.is_noted {
            let (title, bytes) = (upload.title.clone(), Some(upload.bytes));
            self.new.push((Instant::now(), Posted { url: uploaded.url, title, bytes }));
            self.is_noted = true;
        }
    }

    fn forget_posted(&mut self) {
        if let Some(look) = self.look.take() {
            look.is_cancelled.store(true, Ordering::Relaxed);
        }
        self.looked = None;
        self.look_problem = None;
        self.posted.clear();
        self.new.clear();
    }

    fn list(&mut self, may_ask: bool) {
        let list: List<Playlist> = |destination, go_on| destination.playlists(go_on);
        self.playlists = Some(self.spawn("playlists", may_ask, list));
    }

    fn spawn<T: Clone + Send + 'static>(
        &self,
        what: &'static str,
        may_ask: bool,
        list: List<T>,
    ) -> Arc<Listing<T>> {
        let listing = Arc::new(Listing {
            listed: Mutex::new(Listed::Loading),
            may_ask,
            is_cancelled: AtomicBool::new(false),
        });
        let (destination, repaint) = (Arc::clone(&self.destination), Arc::clone(&self.repaint));
        let working = Arc::clone(&listing);
        let work = move || working.run(what, |go_on| list(&*destination, go_on), &*repaint);
        if let Err(error) = thread::Builder::new().name(what.to_owned()).spawn(work) {
            *listing.listed() = Listed::Failed(error.to_string());
        }
        listing
    }

    pub fn start(&mut self, upload: Upload) {
        self.clear();
        self.stop_listing();
        self.is_noted = false;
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
        self.note_new();
        if let Some(job) = self.job.take() {
            job.is_cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl<T> Listing<T> {
    fn listed(&self) -> MutexGuard<'_, Listed<T>> {
        self.listed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self, what: &str, list: impl Fn(GoOn) -> Result<Vec<T>, Error>, repaint: &dyn Fn()) {
        let result = list(&|stage| {
            let is_asking = stage == Stage::SigningIn;
            if is_asking && !self.may_ask {
                return false;
            }
            *self.listed() = if is_asking { Listed::SigningIn } else { Listed::Loading };
            repaint();
            !self.is_cancelled.load(Ordering::Relaxed)
        });
        *self.listed() = match result {
            Ok(found) => Listed::Found(found),
            Err(Error::Stopped) => Listed::SignedOut,
            Err(Error::Failed(error)) => {
                tracing::error!(%error, what, "can't list");
                Listed::Failed(error.to_string())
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
        posted: Arc<Mutex<Vec<Posted>>>,
    }

    impl Destination for Shelf {
        fn name(&self) -> &'static str {
            "the shelf"
        }

        fn icon(&self) -> Icon {
            Icon::Info
        }

        fn visibilities(&self) -> &'static [Visibility] {
            &[]
        }

        fn title_problem(&self, _title: &str) -> Option<String> {
            None
        }

        fn agreement(&self) -> String {
            String::new()
        }

        fn documents(&self) -> Vec<Document> {
            Vec::new()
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

        fn posted(&self, _go_on: GoOn) -> Result<Vec<Posted>, Error> {
            Ok(self.posted.lock().unwrap().clone())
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
        let shelf = Shelf { steps: received, stopped, posted: Arc::default() };
        let mut uploads = Uploads::to(shelf, move || {
            let _heard = repaint.send(());
        });
        let (title, clip) = ("a".to_owned(), PathBuf::from("a.mp4"));
        let visibility = Visibility::Private;
        uploads.start(Upload { clip, bytes: 7, title, visibility, playlist: None });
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
        let shelf = Shelf { steps: received, stopped: unbounded().0, posted: Arc::default() };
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

    fn posted(url: &str, bytes: Option<u64>) -> Posted {
        Posted { url: url.to_owned(), title: "a".to_owned(), bytes }
    }

    fn look(uploads: &mut Uploads, repainted: &Receiver<()>) {
        uploads.look();
        assert!(uploads.is_looking());
        repainted.recv().unwrap();
        uploads.update();
        assert!(!uploads.is_looking());
    }

    #[test]
    fn finds_what_was_uploaded_before_by_its_size() {
        let (repaint, repainted) = unbounded();
        let there = Arc::new(Mutex::new(vec![posted("shelf:1", Some(5)), posted("shelf:2", None)]));
        let (steps, stopped) = (unbounded().1, unbounded().0);
        let shelf = Shelf { steps, stopped, posted: Arc::clone(&there) };
        let mut uploads = Uploads::to(shelf, move || {
            let _heard = repaint.send(());
        });
        look(&mut uploads, &repainted);
        assert_eq!(uploads.find(5), Some(&posted("shelf:1", Some(5))));
        assert_eq!(uploads.find(6), None);
        there.lock().unwrap().clear();
        look(&mut uploads, &repainted);
        assert_eq!(uploads.find(5), None);
        there.lock().unwrap().push(posted("shelf:3", Some(5)));
        look(&mut uploads, &repainted);
        uploads.sign_out().unwrap();
        assert_eq!(uploads.find(5), None);
    }

    #[test]
    fn knows_a_new_upload_before_it_is_listed() {
        let (mut uploads, steps, _, repainted) = started();
        assert_eq!(uploads.find(7), None);
        drop(steps);
        repainted.recv().unwrap();
        uploads.clear();
        assert_eq!(uploads.find(7), Some(&posted("shelf:a", Some(7))));
        look(&mut uploads, &repainted);
        assert_eq!(uploads.find(7), Some(&posted("shelf:a", Some(7))));
        let Some((at, _)) = uploads.new.first_mut() else { panic!("it's forgotten") };
        *at = at.checked_sub(STILL_NEW).unwrap();
        look(&mut uploads, &repainted);
        assert_eq!(uploads.find(7), None);
    }
}
