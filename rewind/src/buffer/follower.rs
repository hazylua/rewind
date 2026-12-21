//! Keeps capturing the same program when its window closes and opens again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use rewind_core::settings::Settings;
use windows_capture::window::Window;

use super::encoding::Source;
use super::view::Recording;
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
    current: Option<(Window, Capture)>,
    last_search: Instant,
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
        };
        follower.capture(window)?;
        Ok((follower, sources))
    }

    /// Notices a window that closed or a capture that failed, and looks for the
    /// program's next window.
    pub fn check(&mut self) {
        if let Some((window, capture)) = &self.current {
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
        if let Some(window) = self.target.find() {
            match self.capture(window) {
                Ok(()) => tracing::info!("found the program's window again"),
                Err(error) => tracing::warn!(%error, "can't capture the program's new window"),
            }
        }
    }

    /// How the recording goes, for the window.
    pub fn recording(&self) -> Recording {
        match &self.current {
            Some((window, _)) if capture::is_showing(*window) => Recording::Running,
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
        let _delivered = self.sources.send(Source { window, frames });
        self.current = Some((window, capture));
        Ok(())
    }

    fn stop_capture(&mut self) {
        if let Some((_, capture)) = self.current.take()
            && let Err(error) = capture.stop()
        {
            tracing::error!(%error, "the capture failed");
        }
    }
}
