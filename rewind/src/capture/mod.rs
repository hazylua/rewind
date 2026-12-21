//! Captures a window into textures the encoder can work on.

mod ring;
mod target;

use std::sync::Arc;

use rewind_core::placement::Size;
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;
use windows_capture::settings::CursorCaptureSettings;
use windows_capture::window::Window;

pub use crate::ffi::wgc::{Capture, Error, window_size};
pub use ring::{CaptureCounters, CapturedFrame, FrameReceiver};
pub use target::{TargetError, find_window, list_windows};

use crate::ffi::d3d::{Gpu, Texture};

/// Starts capturing `window`. Frames arrive on the returned receiver, which
/// closes when the capture ends.
pub fn start(
    gpu: &Gpu,
    window: Window,
    size: Size,
    settings: &Settings,
) -> Result<(Capture, FrameReceiver, Arc<CaptureCounters>), Error> {
    let (mut writer, receiver, counters) = ring::create(gpu, size, settings.frame_rate_cap)?;
    let cursor = if settings.capture_cursor {
        CursorCaptureSettings::WithCursor
    } else {
        CursorCaptureSettings::WithoutCursor
    };
    let on_frame =
        Box::new(move |texture: &Texture, captured_at: Ticks| writer.store(texture, captured_at));
    let capture = Capture::start(gpu, window, cursor, on_frame)?;
    Ok((capture, receiver, counters))
}
