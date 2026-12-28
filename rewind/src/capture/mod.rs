mod ring;
mod target;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rewind_core::placement::Size;
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;
use windows_capture::window::Window;

pub use crate::ffi::game::{Link, Refusal};
pub use crate::ffi::wgc::{
    Error, handle_messages, is_cloaked, is_open, is_showing, now, visible_size,
};
pub use ring::{CaptureCounters, CapturedFrame, FrameReceiver, Received};
pub use target::{
    Choice, OpenProgram, Shown, Target, TargetError, Wanted, choices, find_window, list_windows,
    open_programs, primary_refresh_rate,
};

use crate::ffi::d3d::{Gpu, Texture};
use crate::ffi::{game, wgc};
use crate::messages::message;

pub enum Capture {
    Window(wgc::Capture),
    Game(game::Capture),
}

impl Capture {
    pub fn has_failed(&self) -> bool {
        match self {
            Self::Window(capture) => capture.has_failed(),
            Self::Game(capture) => capture.has_failed(),
        }
    }

    pub fn stop(self) -> Result<(), Error> {
        match self {
            Self::Window(capture) => capture.stop(),
            Self::Game(capture) => capture.stop().map_err(Error::Game),
        }
    }
}

pub enum Method {
    Window,
    Game(Link),
    WindowUntilFrames(Link),
    WindowInstead(Refusal),
}

pub fn choose_method(gpu: &Gpu, window: Window, settings: &Settings, patience: Duration) -> Method {
    if !settings.loads_into_games() {
        return Method::Window;
    }
    let link = Link::load(gpu, window);
    match link.and_then(|link| Ok((link.wait_for_frames(patience)?, link))) {
        Ok((Some(_), link)) => Method::Game(link),
        Ok((None, link)) => Method::WindowUntilFrames(link),
        Err(refusal) => Method::WindowInstead(refusal),
    }
}

pub fn why_not_game(refusal: &Refusal) -> String {
    tracing::warn!(%refusal, "recording the window instead");
    message!("gameCapture.windowInstead", reason = refusal)
}

pub fn captured_size(window: Window, method: &Method) -> Result<Size, Error> {
    match method {
        Method::Game(link) => {
            let size = link.wait_for_frames(Duration::ZERO).map_err(Error::Game)?;
            size.map_or_else(|| visible_size(window), Ok)
        }
        _ => visible_size(window),
    }
}

pub fn start(
    gpu: &Gpu,
    window: Window,
    link: Option<Link>,
    settings: &Settings,
    counters: Arc<CaptureCounters>,
) -> Result<(Capture, FrameReceiver), Error> {
    let size = visible_size(window)?;
    let lost = Arc::clone(&counters);
    let (mut writer, receiver) = ring::create(gpu, size, settings.frame_rate_cap, counters)?;
    let on_frame =
        Box::new(move |texture: &Texture, captured_at: Ticks| writer.store(texture, captured_at));
    let capture = match link {
        Some(link) => {
            let on_lost = Box::new(move |frames| {
                lost.lost.fetch_add(frames, Ordering::Relaxed);
            });
            let capture = game::Capture::start(gpu, link, on_frame, on_lost);
            Capture::Game(capture.map_err(Error::Game)?)
        }
        None => Capture::Window(wgc::Capture::start(
            gpu,
            window,
            size,
            settings.capture_cursor,
            on_frame,
        )?),
    };
    Ok((capture, receiver))
}
