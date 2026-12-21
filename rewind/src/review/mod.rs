//! Shows any moment of the buffer. It decodes on threads of its own and never makes
//! the recorder wait.

mod frames;
mod player;
pub(crate) mod reader;
mod thumbnails;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use std::{io, thread};

use crossbeam_channel::{Sender, unbounded};
use rewind_core::placement::Size;
use rewind_core::time::Ticks;
use rewind_core::timeline::Span;

use crate::buffer::BufferView;
use player::Player;
pub use thumbnails::Thumbnails;

/// A decoded frame, scaled for the window.
pub struct Picture {
    pub size: Size,
    /// Row by row, without padding.
    pub rgba: Vec<u8>,
    /// When it was on screen.
    pub at: Ticks,
    /// Its number among the new pictures since the start of the buffer.
    pub number: u64,
    /// When the key was pressed that asked for it, to measure how long steps take.
    pub asked: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Stops there. Dragging shows the nearest keyframe, which is quicker than the
    /// exact frame.
    Show {
        time: Ticks,
        exact: bool,
    },
    /// Plays from here, backwards if the speed is negative.
    Play {
        speed: f64,
    },
    Pause,
    /// Stops at the next new picture, or the one before. Every step is shown, even if
    /// more are waiting.
    Step {
        forward: bool,
        pressed: Instant,
    },
    /// Plays the newest frames as they are recorded.
    Live,
    /// The most pixels the window has room for.
    Resize(Size),
    /// Keeps this part of the buffer instead of what is around the playhead.
    Keep(Option<Span>),
    /// Hidden, the window needs no pictures and holds on to no segments.
    SetVisible(bool),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Playback {
    #[default]
    Paused,
    Playing(f64),
    Live,
}

/// What the window shows right now.
#[derive(Clone, Default)]
pub struct Screen {
    pub picture: Option<Arc<Picture>>,
    pub position: Ticks,
    pub playback: Playback,
    /// How long after the picture before it this one appeared.
    pub since_previous: Option<Ticks>,
    /// Why there is no picture for the position.
    pub error: Option<String>,
}

type SharedScreen = Arc<Mutex<Screen>>;

/// The threads end when this is dropped.
pub struct Review {
    commands: Sender<Command>,
    screen: SharedScreen,
    pub thumbnails: Thumbnails,
}

impl Review {
    /// `changed` is called when there is something new to show.
    pub fn start(
        view: &Arc<BufferView>,
        changed: impl Fn() + Clone + Send + 'static,
    ) -> io::Result<Self> {
        let (commands, received) = unbounded();
        let screen = SharedScreen::default();
        let player =
            Player::new(Arc::clone(view), received, Arc::clone(&screen), Box::new(changed.clone()));
        thread::Builder::new().name("review".to_owned()).spawn(move || player.run())?;
        let thumbnails = Thumbnails::start(Arc::clone(view), changed)?;
        Ok(Self { commands, screen, thumbnails })
    }

    pub fn send(&self, command: Command) {
        if self.commands.send(command).is_err() {
            tracing::error!(?command, "the review thread has ended");
        }
    }

    pub fn screen(&self) -> Screen {
        self.screen.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// The largest size with the proportions of `video` that fits into `room`, and
/// never larger than the video.
fn fitted(video: Size, room: Size) -> Size {
    let scale = |room: u32, video: u32| f64::from(room.max(1)) / f64::from(video.max(1));
    let scale = scale(room.width, video.width).min(scale(room.height, video.height)).min(1.0);
    let scaled = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
    Size { width: scaled(video.width), height: scaled(video.height) }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn fits_pictures_without_distorting_or_enlarging_them() {
        let fit = |width, height| {
            let size = fitted(Size { width: 1920, height: 1080 }, Size { width, height });
            (size.width, size.height)
        };
        assert_eq!(fit(960, 960), (960, 540));
        assert_eq!(fit(4000, 540), (960, 540));
        assert_eq!(fit(4000, 4000), (1920, 1080));
        assert_eq!(fit(0, 100), (1, 1));
    }
}
