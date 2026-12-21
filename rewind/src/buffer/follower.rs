//! Keeps capturing the same program and its sound when its window closes and opens
//! again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use rewind_core::settings::Settings;
use windows_capture::window::Window;

use super::encoding::Source;
use super::view::{BufferView, Recording};
use crate::audio::{Block, Loopback};
use crate::capture::{self, Capture, CaptureCounters, Target};
use crate::ffi::d3d::Gpu;

/// How often to look for a closed window's successor.
const SEARCH: Duration = Duration::from_secs(1);

pub struct WindowFollower {
    gpu: Gpu,
    settings: Settings,
    target: Target,
    counters: Arc<CaptureCounters>,
    sources: Sender<Source>,
    /// `None` while there is no window to capture.
    current: Option<Current>,
    last_search: Instant,
    view: Arc<BufferView>,
}

struct Current {
    window: Window,
    capture: Capture,
    /// Stops recording when it's dropped.
    _sound: Option<Loopback>,
}

impl WindowFollower {
    /// Starts capturing `window`. Its frames, and those of the windows that
    /// replace it, come from the returned receiver.
    pub fn start(
        gpu: Gpu,
        settings: &Settings,
        title: String,
        window: Window,
        counters: Arc<CaptureCounters>,
        view: Arc<BufferView>,
    ) -> Result<(Self, Receiver<Source>), capture::Error> {
        // A second window can only open while the encoder finishes the first.
        let (sender, sources) = bounded(1);
        let mut follower = Self {
            gpu,
            settings: settings.clone(),
            target: Target::new(title, window),
            counters,
            sources: sender,
            current: None,
            last_search: Instant::now(),
            view,
        };
        follower.capture(window)?;
        Ok((follower, sources))
    }

    /// Notices a window that closed or a capture that failed, and looks for the
    /// program's next window.
    pub fn check(&mut self) {
        if let Some(Current { window, capture, .. }) = &self.current {
            if capture::is_open(*window) && !capture.has_failed() {
                return;
            }
            tracing::warn!("target lost: recording goes on when the program has a window again");
            self.stop_capture();
        }
        if self.last_search.elapsed() < SEARCH {
            return;
        }
        self.last_search = Instant::now();
        if let Some((_, window)) = self.target.find() {
            match self.capture(window) {
                Ok(()) => tracing::info!("found the program's window again"),
                Err(error) => tracing::warn!(%error, "can't capture the program's new window"),
            }
        }
    }

    /// How the recording goes, for the window.
    pub fn recording(&self) -> Recording {
        match &self.current {
            Some(current) if capture::is_showing(current.window) => Recording::Running,
            Some(_) => Recording::Paused,
            None => Recording::TargetLost,
        }
    }

    /// Ends the capture. The encoder ends once it has every frame.
    pub fn stop(mut self) {
        self.stop_capture();
    }

    fn capture(&mut self, window: Window) -> Result<(), capture::Error> {
        let size = capture::visible_size(window)?;
        let counters = Arc::clone(&self.counters);
        let (capture, frames) = capture::start(&self.gpu, window, size, &self.settings, counters)?;
        // Without an encoder the frames have nowhere to go. It reports its own
        // error, and `run` stops.
        let (sound, blocks) = self.record_sound(window).unzip();
        let _delivered = self.sources.send(Source { window, frames, sound: blocks });
        self.current = Some(Current { window, capture, _sound: sound });
        Ok(())
    }

    /// Pictures are worth recording without sound, so a failure is only reported.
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
        if let Some(current) = self.current.take()
            && let Err(error) = current.capture.stop()
        {
            tracing::error!(%error, "the capture failed");
        }
    }
}
