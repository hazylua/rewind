//! Keeps the last few minutes of a window in a folder of short segments.

mod clip;
mod encoding;
mod folder;
mod follower;
mod keeper;
mod runs;
#[cfg(test)]
pub mod test_segments;
mod view;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{env, io, thread};

use anyhow::{Context, anyhow, bail};
use crossbeam_channel::{Receiver, Sender, bounded};
use rewind_core::placement::{Size, encoded_size};
use rewind_core::ring::Ring;
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;

use crate::capture::{self, CaptureCounters};
use crate::encode::VideoFormat;
use crate::ffi::d3d::Gpu;
use crate::hotkeys::{self, Hotkey};
use clip::Encoding;
#[cfg(test)]
pub use clip::{Clip, Part, save as save_clip};
pub use clip::{REPEATS_TAG, StreamFormats, name as clip_name};
use encoding::{EncodeCounters, Links, SegmentEncoder};
pub use folder::BufferFolder;
use follower::WindowFollower;
pub use keeper::Cut;
pub(crate) use keeper::Message;
use keeper::{Keeper, Kept, Limits};
pub use runs::{LocalTime, Run};
pub use view::{BufferView, ClipFile, EncoderInUse, Files, Recording, Segments, Source, Status};

/// How often to check that the window is still open and whether to stop.
const CHECK: Duration = Duration::from_millis(250);
/// Enough for the buffer thread to be busy for half a minute.
const MESSAGES: usize = 16;

#[derive(Debug)]
pub struct Report {
    /// Frames Windows delivered.
    pub delivered: u64,
    /// Frames the frame-rate cap left out.
    pub capped: u64,
    /// Frames dropped because the encoder was behind.
    pub lost: u64,
    /// Frames with a new picture.
    pub pictures: u64,
    /// Frames that repeat the picture before them.
    pub repeats: u64,
    /// What is in the buffer at the end.
    pub kept: Kept,
}

/// How others reach a running recorder.
pub struct Controls {
    /// Anything that arrives here ends it.
    pub stop: Receiver<()>,
    pub changes: Receiver<Change>,
}

/// What happens to the buffer an earlier run left in the folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Earlier {
    /// Goes on with it if it's of the same program and format. A crash may have ended
    /// that run.
    Continue,
    Delete,
}

pub enum Change {
    /// Only for settings that don't need a new buffer.
    Settings(Box<Settings>),
    Stop,
}

/// Fills the buffer from the window whose title contains `window` until it's told to
/// stop, or for `duration`. The save hotkey works meanwhile, through this thread's
/// window messages. `view` shows how it goes.
pub fn run(
    settings: &Settings,
    window: &str,
    earlier: Earlier,
    duration: Option<Duration>,
    controls: &Controls,
    view: &Arc<BufferView>,
) -> anyhow::Result<Report> {
    let (title, window) = capture::find_window(window)?;
    if !capture::is_showing(window) {
        bail!("{title} is minimised. Restore it first, so that its size is known");
    }
    let monitor = window.monitor().context("the window isn't on any monitor")?;
    let gpu = Gpu::open(&monitor, settings.capture_adapter.as_deref())?;
    let format =
        VideoFormat { size: capture::visible_size(window)?, refresh_rate: monitor.refresh_rate()? };
    let folder = Arc::new(BufferFolder::open(&buffer_folder(settings)?)?);
    tracing::info!(title, ?format, "filling the buffer from a window");

    let (messages, inbox) = bounded(MESSAGES);
    let cut_requested = Arc::new(AtomicBool::new(false));
    let encoded = Arc::new(EncodeCounters::default());
    let links = Links {
        folder: Arc::clone(&folder),
        messages: messages.clone(),
        cut_requested: Arc::clone(&cut_requested),
        counters: Arc::clone(&encoded),
    };
    let mut encoder = SegmentEncoder::new(&gpu, format, settings, links)?;
    let formats = encoder.stream_formats();
    let in_use = encoder.encoder();
    let identity = formats.identity(&title);
    let recovered = folder.recover(&identity, earlier == Earlier::Continue)?;
    if let Some(last) = recovered.last() {
        tracing::info!(segments = recovered.len(), "going on with the buffer of the last run");
        encoder.continue_after(last);
    }
    let source = Source { files: Files::Buffer(Arc::clone(&folder)), formats: formats.clone() };
    view.start(title.clone(), source, messages.clone());
    // Only the labels on the timeline need it.
    match LocalTime::now()
        .map_err(io::Error::from)
        .and_then(|now| folder.start_run(&recovered, now))
    {
        Ok(runs) => view.set_runs(runs),
        Err(error) => tracing::warn!(%error, "can't note when the recording started"),
    }
    view.set_captured(format.size);
    view.set_encoder(in_use);
    let limits = limits_of(settings, format.size)?;
    let keeper = Keeper {
        ring: Ring::new(limits.length, limits.max_bytes),
        recovered,
        folder,
        formats,
        encoding: Encoding {
            kind: in_use.kind,
            format: VideoFormat {
                size: encoded_size(format.size, settings.output_scale),
                ..format
            },
            settings: settings.clone(),
        },
        limits,
        title: title.clone(),
        cut_requested,
        view: Arc::clone(view),
        sender: messages.clone(),
        receiver: inbox,
    };
    let mut hotkey = register_hotkey(settings, messages.clone(), view);
    let mut keys = settings.save_hotkey.clone();

    // The encoder is open before the capture starts. Opening can take longer than
    // the texture ring covers, and the first frames would be lost.
    let captured = Arc::new(CaptureCounters::default());
    let (mut follower, sources) = WindowFollower::start(
        gpu,
        settings,
        title,
        window,
        Arc::clone(&captured),
        Arc::clone(view),
    )?;
    let keeping = thread::Builder::new().name("buffer".to_owned()).spawn(|| keeper.run())?;
    let encoding =
        thread::Builder::new().name("encode".to_owned()).spawn(move || encoder.run(&sources))?;

    let mut stopping = false;
    let end = duration.map(|duration| Instant::now() + duration);
    while end.is_none_or(|end| Instant::now() < end)
        && !stopping
        && controls.stop.try_recv().is_err()
        && !keeping.is_finished()
        && !encoding.is_finished()
    {
        let left = end.map_or(CHECK, |end| end.saturating_duration_since(Instant::now()));
        capture::handle_messages(CHECK.min(left));
        for change in controls.changes.try_iter() {
            let Change::Settings(changed) = change else {
                stopping = true;
                break;
            };
            // Fails if the buffer thread has ended, which the loop notices next.
            let _delivered = messages.send(Message::Limit(limits_of(&changed, format.size)?));
            if changed.save_hotkey != keys {
                // Two can't be registered at a time.
                drop(hotkey.take());
                hotkey = register_hotkey(&changed, messages.clone(), view);
                keys = changed.save_hotkey;
            }
        }
        follower.check();
        view.set_recording(follower.recording());
    }

    // In the order the frames travel, so that nothing is left behind.
    follower.stop();
    let encoding = encoding.join().map_err(|_| anyhow!("the encode thread crashed"))?;
    // Only fails if the buffer thread has ended, and then it returns an error.
    let _delivered = messages.send(Message::Stop);
    let kept = keeping
        .join()
        .map_err(|_| anyhow!("the buffer thread crashed"))?
        .context("can't manage the segments in the buffer folder")?;
    encoding?;

    let report = Report {
        delivered: captured.delivered.load(Ordering::Relaxed),
        capped: captured.capped.load(Ordering::Relaxed),
        lost: captured.lost.load(Ordering::Relaxed),
        pictures: encoded.pictures.load(Ordering::Relaxed),
        repeats: encoded.repeats.load(Ordering::Relaxed),
        kept,
    };
    tracing::info!(?report, "stopped");
    Ok(report)
}

/// The buffer works without the hotkey, so a failure is only reported.
fn register_hotkey(
    settings: &Settings,
    messages: Sender<Message>,
    view: &BufferView,
) -> Option<Hotkey> {
    let save = move || {
        // Never waits: this runs on the thread that handles window messages.
        if messages.try_send(Message::SaveClip).is_err() {
            tracing::error!("can't save a clip: the buffer thread is busy");
        }
    };
    hotkeys::register(&settings.save_hotkey, save)
        .inspect(|_| tracing::info!(keys = settings.save_hotkey, "the save hotkey is ready"))
        .inspect_err(|error| {
            tracing::error!("{error}. Clips can't be saved with it");
            view.add_problem(format!("{error}. Clips can't be saved with it."));
        })
        .ok()
}

fn limits_of(settings: &Settings, captured: Size) -> anyhow::Result<Limits> {
    let encoded = encoded_size(captured, settings.output_scale);
    Ok(Limits {
        length: seconds(settings.buffer_seconds),
        max_bytes: settings.max_disk_bytes(encoded),
        clips_folder: clips_folder(settings)?,
        clip_length: seconds(settings.hotkey_save_seconds),
    })
}

fn seconds(seconds: u32) -> Ticks {
    Ticks::from_seconds(i64::from(seconds))
}

pub fn buffer_folder(settings: &Settings) -> anyhow::Result<PathBuf> {
    if let Some(folder) = &settings.buffer_folder {
        return Ok(folder.clone());
    }
    let local = env::var_os("LOCALAPPDATA").context("LOCALAPPDATA isn't set")?;
    Ok(PathBuf::from(local).join("rewind").join("buffer"))
}

pub fn clips_folder(settings: &Settings) -> anyhow::Result<PathBuf> {
    if let Some(folder) = &settings.clips_folder {
        return Ok(folder.clone());
    }
    let home = env::var_os("USERPROFILE").context("USERPROFILE isn't set")?;
    Ok(PathBuf::from(home).join("Videos").join("rewind"))
}
