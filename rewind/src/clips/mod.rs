//! The clips on disk. The folder itself is the list, so clips that are moved,
//! renamed or deleted elsewhere are right at once.

mod file;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};
use std::{fs, io, thread};

use crossbeam_channel::{Receiver, Sender, bounded};
use ffmpeg_next::{Rescale, media};
use rewind_core::time::Ticks;

use crate::encode::TIME_BASE;

pub use file::{OpenError, open};

/// How often to look into the folder while the list is on screen.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub path: PathBuf,
    /// The file's name without its ending.
    pub name: String,
    pub bytes: u64,
    pub modified: SystemTime,
    /// `None` if the file can't be read.
    pub length: Option<Ticks>,
}

/// The clips of a folder, newest first. The thread ends when this is dropped.
pub struct ClipList {
    clips: Arc<Mutex<Arc<Vec<Clip>>>>,
    wake: Sender<()>,
}

impl ClipList {
    /// `changed` is called when the list is different.
    pub fn start(folder: PathBuf, changed: impl Fn() + Send + 'static) -> io::Result<Self> {
        let clips = Arc::<Mutex<Arc<Vec<Clip>>>>::default();
        let (wake, woken) = bounded(1);
        let shared = Arc::clone(&clips);
        let look = move || keep_looking(&folder, &shared, &woken, changed);
        thread::Builder::new().name("clips".to_owned()).spawn(look)?;
        Ok(Self { clips, wake })
    }

    /// Looks for changes in the folder. The window calls this while it shows the
    /// list, so that a hidden one costs nothing.
    pub fn update(&self) {
        // Full means that the thread is going to look anyway.
        let _already_awake = self.wake.try_send(());
    }

    pub fn clips(&self) -> Arc<Vec<Clip>> {
        Arc::clone(&self.clips.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn keep_looking(
    folder: &Path,
    shared: &Mutex<Arc<Vec<Clip>>>,
    woken: &Receiver<()>,
    changed: impl Fn(),
) {
    let mut known = Vec::new();
    while woken.recv().is_ok() {
        match scan(folder, &known) {
            Ok(found) if found != known => {
                known.clone_from(&found);
                *shared.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(found);
                changed();
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(folder = %folder.display(), %error, "can't list clips"),
        }
        thread::sleep(LOOK_AGAIN);
    }
}

/// Only opens files that aren't among the `known` ones, or have changed.
fn scan(folder: &Path, known: &[Clip]) -> io::Result<Vec<Clip>> {
    let known: HashMap<&Path, &Clip> = known.iter().map(|clip| (&*clip.path, clip)).collect();
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        // It's made with the first clip.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut clips = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let is_video = path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("mp4"));
        // A file can disappear between listing and looking at it.
        let Some(metadata) = entry.metadata().ok().filter(|data| is_video && data.is_file()) else {
            continue;
        };
        let (bytes, modified) = (metadata.len(), metadata.modified()?);
        let unchanged =
            known.get(&*path).filter(|clip| (clip.bytes, clip.modified) == (bytes, modified));
        clips.push(match unchanged {
            Some(clip) => (*clip).clone(),
            None => Clip {
                name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
                length: length(&path),
                path,
                bytes,
                modified,
            },
        });
    }
    clips.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.name.cmp(&a.name)));
    Ok(clips)
}

/// The header has it, so this is quick for a long clip too.
fn length(path: &Path) -> Option<Ticks> {
    let input = crate::ffi::ffmpeg::open_known(path)
        .inspect_err(|error| tracing::debug!(path = %path.display(), %error, "can't read a clip"))
        .ok()?;
    let video = input.streams().best(media::Type::Video)?;
    Some(Ticks(video.duration().max(0).rescale(video.time_base(), TIME_BASE)))
}

#[cfg(test)]
mod tests;
