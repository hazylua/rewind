//! Records one window to one MP4 file.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use crossbeam_channel::{RecvTimeoutError, bounded};
use rewind_core::settings::Settings;
use rewind_core::timing::FrameTimer;

use crate::capture::{self, CaptureCounters, FrameReceiver};
use crate::encode::{EncodeError, HandOff, Mp4Writer, VideoEncoder, VideoFormat};
use crate::ffi::d3d::Gpu;

/// How often to check that the window is still open.
const WINDOW_CHECK: Duration = Duration::from_millis(250);

pub struct Request {
    /// The window's title, or part of it.
    pub window: String,
    pub duration: Duration,
    pub output: PathBuf,
    /// Fail rather than pass frames through CPU memory.
    pub require_zero_copy: bool,
}

#[derive(Debug)]
pub struct Report {
    pub encoder: &'static str,
    pub hand_off: HandOff,
    /// Frames Windows delivered.
    pub delivered: u64,
    /// Frames the frame-rate cap left out.
    pub capped: u64,
    /// Frames dropped because the encoder was behind.
    pub lost: u64,
    /// Frames in the file.
    pub written: u64,
}

/// Records until the duration is over or the window closes.
pub fn record(settings: &Settings, request: &Request) -> anyhow::Result<Report> {
    if request.output.exists() {
        bail!("{} already exists", request.output.display());
    }
    let (title, window) = capture::find_window(&request.window)?;
    let monitor = window.monitor().context("the window isn't on any monitor")?;
    let gpu = Gpu::open(&monitor, settings.capture_adapter.as_deref())?;
    let format =
        VideoFormat { size: capture::visible_size(window)?, refresh_rate: monitor.refresh_rate()? };
    tracing::info!(title, ?format, "recording a window");

    // The encoder opens before the capture starts. Opening can take longer than
    // the texture ring covers, and the first frames would be lost.
    let encoder = VideoEncoder::open(&gpu, format, settings, request.require_zero_copy)?;
    let hand_off = encoder.hand_off;
    let encoder_name = encoder.kind.ffmpeg_name(settings.codec);
    let writer = Mp4Writer::create(&request.output, encoder.context())
        .with_context(|| format!("can't create {}", request.output.display()))?;

    let counters = Arc::new(CaptureCounters::default());
    let (capture, frames) =
        capture::start(&gpu, window, format.size, settings, Arc::clone(&counters))?;
    let timer = FrameTimer::new(settings.keyframe_interval());
    let (finished, wait_for_finish) = bounded::<()>(1);
    let encoding = thread::Builder::new().name("encode".to_owned()).spawn(move || {
        // Dropped when the thread ends, which wakes the wait below.
        let _finished = finished;
        encode_all(&frames, encoder, writer, timer)
    })?;

    let end = Instant::now() + request.duration;
    while Instant::now() < end && capture::is_open(window) {
        let wait = WINDOW_CHECK.min(end.saturating_duration_since(Instant::now()));
        // Anything but a timeout means the encode thread ended early.
        if wait_for_finish.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
            break;
        }
    }
    let captured = capture.stop();
    let written = encoding.join().map_err(|_| anyhow!("the encode thread crashed"))??;
    captured?;

    let report = Report {
        encoder: encoder_name,
        hand_off,
        delivered: counters.delivered.load(Ordering::Relaxed),
        capped: counters.capped.load(Ordering::Relaxed),
        lost: counters.lost.load(Ordering::Relaxed),
        written,
    };
    tracing::info!(?report, "finished recording");
    Ok(report)
}

/// Encodes frames until the capture ends and returns how many were written.
fn encode_all(
    frames: &FrameReceiver,
    mut encoder: VideoEncoder,
    mut writer: Mp4Writer,
    mut timer: FrameTimer,
) -> Result<u64, EncodeError> {
    let mut written = 0;
    while let Some(frame) = frames.next() {
        let timing = timer.next(frame.captured_at);
        if timing.adjusted {
            tracing::warn!(captured_at = frame.captured_at.0, "two frames share a capture time");
        }
        encoder.send(&frame.texture, timing)?;
        frames.recycle(frame);
        written += write_ready_packets(&mut encoder, &mut writer)?;
    }
    encoder.finish()?;
    written += write_ready_packets(&mut encoder, &mut writer)?;
    writer.finish()?;
    Ok(written)
}

fn write_ready_packets(
    encoder: &mut VideoEncoder,
    writer: &mut Mp4Writer,
) -> Result<u64, EncodeError> {
    let mut written = 0;
    while let Some(packet) = encoder.receive()? {
        writer.write(packet)?;
        written += 1;
    }
    Ok(written)
}
