use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use crossbeam_channel::{RecvTimeoutError, bounded};
use rewind_core::settings::Settings;
use rewind_core::timing::FrameTimer;

use crate::capture::{self, CaptureCounters, FrameReceiver, Method, Refusal};
use crate::encode::{EncodeError, HandOff, Mp4Writer, VideoEncoder, VideoFormat};
use crate::ffi::d3d::Gpu;
use crate::messages::message;

const WINDOW_CHECK: Duration = Duration::from_millis(250);
const FRAME_PATIENCE: Duration = Duration::from_secs(5);

pub struct Request {
    pub window: String,
    pub duration: Duration,
    pub output: PathBuf,
    pub require_zero_copy: bool,
}

#[derive(Debug)]
pub struct Report {
    pub encoder: &'static str,
    pub hand_off: HandOff,
    pub delivered: u64,
    pub capped: u64,
    pub lost: u64,
    pub written: u64,
    pub not_game: Option<String>,
}

pub fn record(settings: &Settings, request: &Request) -> anyhow::Result<Report> {
    if request.output.exists() {
        bail!(message!("terminal.fileExists", path = request.output.display()));
    }
    let (title, window) = capture::find_window(&request.window)?;
    let monitor = window.monitor().context(message!("capture.offMonitor"))?;
    let gpu = Gpu::open(&monitor, settings.capture_adapter.as_deref())?;
    let method = capture::choose_method(&gpu, window, settings, FRAME_PATIENCE);
    let format = VideoFormat {
        size: capture::captured_size(window, &method)?,
        refresh_rate: monitor.refresh_rate()?,
    };
    let (link, why_not) = match method {
        Method::Window => (None, None),
        Method::Game(link) => (Some(link), None),
        Method::WindowUntilFrames(_) => (None, Some(Refusal::NoFrames)),
        Method::WindowInstead(refusal) => (None, Some(refusal)),
    };
    let not_game = why_not.map(|refusal| capture::why_not_game(&refusal));
    tracing::info!(title, ?format, "recording a window");

    let encoder = VideoEncoder::open(&gpu, format, settings, request.require_zero_copy)?;
    let hand_off = encoder.hand_off;
    let encoder_name = encoder.kind.ffmpeg_name(settings.codec);
    let writer = Mp4Writer::create(&request.output, encoder.context())
        .with_context(|| message!("terminal.cantCreate", path = request.output.display()))?;

    let counters = Arc::new(CaptureCounters::default());
    let (capture, frames) = capture::start(&gpu, window, link, settings, Arc::clone(&counters))?;
    let timer = FrameTimer::new(settings.keyframe_interval());
    let (finished, wait_for_finish) = bounded::<()>(1);
    let encoding = thread::Builder::new().name("encode".to_owned()).spawn(move || {
        let _finished = finished;
        encode_all(&frames, encoder, writer, timer)
    })?;

    let end = Instant::now() + request.duration;
    while Instant::now() < end && capture::is_open(window) {
        let wait = WINDOW_CHECK.min(end.saturating_duration_since(Instant::now()));
        if wait_for_finish.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
            break;
        }
    }
    let captured = capture.stop();
    let written = encoding.join().map_err(|_| anyhow!(message!("encoder.threadCrashed")))??;
    captured?;

    let report = Report {
        encoder: encoder_name,
        hand_off,
        delivered: counters.delivered.load(Ordering::Relaxed),
        capped: counters.capped.load(Ordering::Relaxed),
        lost: counters.lost.load(Ordering::Relaxed),
        written,
        not_game,
    };
    tracing::info!(?report, "finished recording");
    Ok(report)
}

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
