use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use rewind_core::settings::Settings;
use windows_capture::window::Window;

use super::encoding::Source;
use super::view::{BufferView, CaptureInUse, Recording};
use crate::audio::{Block, Loopback};
use crate::capture::{self, Capture, CaptureCounters, Link, Method, Refusal, Target};
use crate::ffi::d3d::Gpu;

const SEARCH: Duration = Duration::from_secs(1);
const QUIET_START: Duration = Duration::from_secs(15);

pub struct WindowFollower {
    gpu: Gpu,
    settings: Settings,
    target: Target,
    counters: Arc<CaptureCounters>,
    sources: Sender<Source>,
    current: Option<Current>,
    last_search: Instant,
    awaited: Option<Awaited>,
    refused: Option<Window>,
    view: Arc<BufferView>,
}

struct Current {
    window: Window,
    capture: Capture,
    _sound: Option<Loopback>,
}

struct Awaited {
    link: Link,
    since: Instant,
    is_explained: bool,
}

impl WindowFollower {
    pub fn start(
        gpu: Gpu,
        settings: &Settings,
        title: String,
        (window, method): (Window, Method),
        counters: Arc<CaptureCounters>,
        view: Arc<BufferView>,
    ) -> Result<(Self, Receiver<Source>), capture::Error> {
        let (sender, sources) = bounded(1);
        let mut follower = Self {
            gpu,
            settings: settings.clone(),
            target: Target::new(title, window),
            counters,
            sources: sender,
            current: None,
            last_search: Instant::now(),
            awaited: None,
            refused: None,
            view,
        };
        follower.capture(window, method)?;
        Ok((follower, sources))
    }

    pub fn check(&mut self) {
        if let Some(Current { window, capture, .. }) = &self.current {
            let window = *window;
            if capture::is_open(window) && !capture.has_failed() {
                self.look_for_first_frame(window);
                return;
            }
            if matches!(capture, Capture::Game(_)) && capture.has_failed() {
                self.refused = Some(window);
            }
            tracing::warn!("target lost: recording goes on when the program has a window again");
            self.stop_capture();
        }
        if self.last_search.elapsed() < SEARCH {
            return;
        }
        self.last_search = Instant::now();
        if let Some((_, window)) = self.target.find() {
            let method = if self.refused == Some(window) {
                Method::Window
            } else {
                capture::choose_method(&self.gpu, window, &self.settings, Duration::ZERO)
            };
            match self.capture(window, method) {
                Ok(()) => tracing::info!("found the program's window again"),
                Err(error) => tracing::warn!(%error, "can't capture the program's new window"),
            }
        }
    }

    fn look_for_first_frame(&mut self, window: Window) {
        let Some(mut awaited) = self.awaited.take() else { return };
        match awaited.link.wait_for_frames(Duration::ZERO) {
            Ok(Some(_)) => {
                tracing::info!("the game presents frames now: changing to game capture");
                self.stop_capture();
                if let Err(error) = self.capture(window, Method::Game(awaited.link)) {
                    tracing::warn!(%error, "can't change to game capture");
                    self.refused = Some(window);
                }
            }
            Ok(None) => {
                if !capture::is_showing(window) {
                    awaited.since = Instant::now();
                }
                if !awaited.is_explained && awaited.since.elapsed() > QUIET_START {
                    awaited.link.log_what_it_met();
                    self.explain(&Refusal::NoFrames);
                    awaited.is_explained = true;
                }
                self.awaited = Some(awaited);
            }
            Err(refusal) => self.explain(&refusal),
        }
    }

    fn explain(&self, refusal: &Refusal) {
        self.view.explain_window_capture(capture::why_not_game(refusal));
    }

    pub fn recording(&self) -> Recording {
        match &self.current {
            Some(current) if capture::is_showing(current.window) => Recording::Running,
            Some(_) => Recording::Paused,
            None => Recording::TargetLost,
        }
    }

    pub fn stop(mut self) {
        self.stop_capture();
    }

    fn capture(&mut self, window: Window, method: Method) -> Result<(), capture::Error> {
        self.awaited = None;
        let in_use = match &method {
            Method::Game(_) => CaptureInUse::Game,
            Method::Window if self.refused != Some(window) => CaptureInUse::Window,
            _ => CaptureInUse::WindowInstead,
        };
        let link = match method {
            Method::Window => None,
            Method::Game(link) => Some(link),
            Method::WindowUntilFrames(link) => {
                self.awaited = Some(Awaited { link, since: Instant::now(), is_explained: false });
                None
            }
            Method::WindowInstead(refusal) => {
                self.explain(&refusal);
                None
            }
        };
        let counters = Arc::clone(&self.counters);
        let (capture, frames) = capture::start(&self.gpu, window, link, &self.settings, counters)?;
        let (sound, blocks) = self.record_sound(window).unzip();
        self.view.set_capture(in_use);
        let _delivered = self.sources.send(Source { window, frames, sound: blocks });
        self.current = Some(Current { window, capture, _sound: sound });
        Ok(())
    }

    fn record_sound(&self, window: Window) -> Option<(Loopback, Receiver<Block>)> {
        if !self.settings.audio {
            return None;
        }
        let view = Arc::clone(&self.view);
        let started = window.process_id().map_err(|error| error.to_string()).and_then(|process| {
            let report = move |heard| view.set_heard(heard);
            Loopback::start(process, report).map_err(|error| error.to_string())
        });
        started.map_err(|error| self.view.set_heard(Err(error))).ok()
    }

    fn stop_capture(&mut self) {
        let Some(current) = self.current.take() else { return };
        match current.capture.stop() {
            Ok(()) => {}
            Err(capture::Error::Game(refusal)) => self.explain(&refusal),
            Err(error) => tracing::error!(%error, "the capture failed"),
        }
    }
}
