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
use rewind_core::placement::encoded_size;
use rewind_core::ring::Ring;
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;

use crate::capture::{self, CaptureCounters, Wanted};
use crate::encode::VideoFormat;
use crate::ffi::d3d::Gpu;
use crate::hotkeys::{self, Hotkey};
use crate::messages::message;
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

const CHECK: Duration = Duration::from_millis(250);
const MESSAGES: usize = 16;
const FRAME_PATIENCE: Duration = Duration::from_secs(3);

#[derive(Debug)]
pub struct Report {
    pub delivered: u64,
    pub capped: u64,
    pub lost: u64,
    pub pictures: u64,
    pub repeats: u64,
    pub kept: Kept,
}

pub struct Controls {
    pub stop: Receiver<()>,
    pub changes: Receiver<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Earlier {
    Continue,
    Delete,
}

pub enum Change {
    Settings(Box<Settings>),
    Stop,
}

pub fn run(
    settings: &Settings,
    wanted: &Wanted,
    earlier: Earlier,
    duration: Option<Duration>,
    controls: &Controls,
    view: &Arc<BufferView>,
) -> anyhow::Result<Report> {
    let (title, window) = wanted.find()?;
    if !capture::is_showing(window) {
        bail!(message!("buffer.windowMinimised", title = title));
    }
    let monitor = window.monitor().context(message!("capture.offMonitor"))?;
    let gpu = Gpu::open(&monitor, settings.capture_adapter.as_deref())?;
    let method = capture::choose_method(&gpu, window, settings, FRAME_PATIENCE);
    let format = VideoFormat {
        size: capture::captured_size(window, &method)?,
        refresh_rate: monitor.refresh_rate()?,
    };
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
    match LocalTime::now()
        .map_err(io::Error::from)
        .and_then(|now| folder.start_run(&recovered, now))
    {
        Ok(runs) => view.set_runs(runs),
        Err(error) => tracing::warn!(%error, "can't note when the recording started"),
    }
    view.set_captured(format);
    view.set_encoder(in_use);
    let limits = limits_of(settings, format)?;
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

    let captured = Arc::new(CaptureCounters::default());
    let (mut follower, sources) = WindowFollower::start(
        gpu,
        settings,
        title,
        (window, method),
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
            let _delivered = messages.send(Message::Limit(limits_of(&changed, format)?));
            if changed.save_hotkey != keys {
                drop(hotkey.take());
                hotkey = register_hotkey(&changed, messages.clone(), view);
                keys = changed.save_hotkey;
            }
        }
        follower.check();
        view.set_recording(follower.recording());
    }

    follower.stop();
    let encoding = encoding.join().map_err(|_| anyhow!(message!("encoder.threadCrashed")))?;
    let _delivered = messages.send(Message::Stop);
    let kept = keeping
        .join()
        .map_err(|_| anyhow!(message!("buffer.threadCrashed")))?
        .context(message!("buffer.cantManageSegments"))?;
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

fn register_hotkey(
    settings: &Settings,
    messages: Sender<Message>,
    view: &BufferView,
) -> Option<Hotkey> {
    let save = move || {
        if messages.try_send(Message::SaveClip).is_err() {
            tracing::error!("can't save a clip: the buffer thread is busy");
        }
    };
    hotkeys::register(&settings.save_hotkey, save)
        .inspect(|_| tracing::info!(keys = settings.save_hotkey, "the save hotkey is ready"))
        .inspect_err(|error| {
            tracing::error!("{error}. Clips can't be saved with it");
            view.add_problem(error.to_string());
        })
        .ok()
}

fn limits_of(settings: &Settings, captured: VideoFormat) -> anyhow::Result<Limits> {
    let encoded = encoded_size(captured.size, settings.output_scale);
    Ok(Limits {
        length: seconds(settings.buffer_seconds),
        max_bytes: settings.max_disk_bytes(encoded, captured.refresh_rate),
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
    let local = env::var_os("LOCALAPPDATA")
        .with_context(|| message!("app.missingVariable", name = "LOCALAPPDATA"))?;
    Ok(PathBuf::from(local).join("rewind").join("buffer"))
}

pub fn clips_folder(settings: &Settings) -> anyhow::Result<PathBuf> {
    if let Some(folder) = &settings.clips_folder {
        return Ok(folder.clone());
    }
    let home = env::var_os("USERPROFILE")
        .with_context(|| message!("app.missingVariable", name = "USERPROFILE"))?;
    Ok(PathBuf::from(home).join("Videos").join("rewind"))
}
