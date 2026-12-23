mod ring;
mod target;

use std::sync::Arc;

use rewind_core::placement::Size;
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;
use windows_capture::window::Window;

pub use crate::ffi::wgc::{
    Capture, Error, handle_messages, is_cloaked, is_open, is_showing, now, visible_size,
};
pub use ring::{CaptureCounters, CapturedFrame, FrameReceiver, Received};
pub use target::{
    Choice, Target, TargetError, Wanted, choices, find_window, list_windows, primary_refresh_rate,
};

use crate::ffi::d3d::{Gpu, Texture};

pub fn start(
    gpu: &Gpu,
    window: Window,
    size: Size,
    settings: &Settings,
    counters: Arc<CaptureCounters>,
) -> Result<(Capture, FrameReceiver), Error> {
    let (mut writer, receiver) = ring::create(gpu, size, settings.frame_rate_cap, counters)?;
    let on_frame =
        Box::new(move |texture: &Texture, captured_at: Ticks| writer.store(texture, captured_at));
    let capture = Capture::start(gpu, window, size, settings.capture_cursor, on_frame)?;
    Ok((capture, receiver))
}
