//! Tries every encoder, to find out what works on a PC.

use std::time::{Duration, Instant};

use rewind_core::placement::Size;
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;
use rewind_core::timing::FrameTiming;
use windows_capture::monitor::Monitor;

use super::choice::{EncoderKind, HandOff, candidates};
use super::video::{EncodeError, VideoEncoder, VideoFormat};
use crate::ffi::d3d::{Gpu, Texture, create_bgra_texture};

const FRAMES: i64 = 300;
const RATE: u32 = 60;

pub struct Trial {
    pub name: &'static str,
    pub hand_off: HandOff,
    /// How long one frame took on average.
    pub result: Result<Duration, EncodeError>,
}

/// Encodes blank frames with each encoder the settings' codec has, in the order the
/// recorder tries them. Also returns the name of the adapter.
pub fn try_all(settings: &Settings, size: Size) -> anyhow::Result<(String, Vec<Trial>)> {
    let gpu = Gpu::open(&Monitor::primary()?, settings.capture_adapter.as_deref())?;
    let blank = create_bgra_texture(&gpu, size)?;
    let format = VideoFormat { size, refresh_rate: RATE };
    let trials = candidates(gpu.vendor).into_iter().map(|(kind, hand_off)| Trial {
        name: kind.ffmpeg_name(settings.codec),
        hand_off,
        result: time(&gpu, format, settings, (kind, hand_off), &blank),
    });
    let trials = trials.collect();
    Ok((gpu.adapter_name, trials))
}

fn time(
    gpu: &Gpu,
    format: VideoFormat,
    settings: &Settings,
    (kind, hand_off): (EncoderKind, HandOff),
    blank: &Texture,
) -> Result<Duration, EncodeError> {
    let mut encoder = VideoEncoder::open_one(gpu, format, settings, kind, hand_off)?;
    let start = Instant::now();
    let mut packets = 0;
    for n in 0..FRAMES {
        let pts = Ticks(n * Ticks::PER_SECOND / i64::from(RATE));
        let keyframe = n % i64::from(RATE) == 0;
        encoder.send(blank, FrameTiming { pts, keyframe, adjusted: false })?;
        while encoder.receive()?.is_some() {
            packets += 1;
        }
    }
    encoder.finish()?;
    while encoder.receive()?.is_some() {
        packets += 1;
    }
    if packets != FRAMES {
        return Err(EncodeError::NothingEncoded);
    }
    Ok(start.elapsed() / FRAMES as u32)
}
