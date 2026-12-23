mod deletion;
mod file;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};
use std::{fs, io, thread};

use crossbeam_channel::{Receiver, Sender, bounded};
use ffmpeg_next::{Rescale, media};
use rewind_core::clip_name;
use rewind_core::time::Ticks;

use crate::buffer::TITLE_TAG;
use crate::encode::TIME_BASE;

pub use deletion::{Deleted, Owner, delete};
pub use file::{OpenError, open};

const LOOK_AGAIN: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    pub modified: SystemTime,
    pub length: Option<Ticks>,
    pub title: Option<String>,
}

pub struct ClipList {
    clips: Arc<Mutex<Arc<Vec<Clip>>>>,
    wake: Sender<()>,
}

impl ClipList {
    pub fn start(folder: PathBuf, changed: impl Fn() + Send + 'static) -> io::Result<Self> {
        let clips = Arc::<Mutex<Arc<Vec<Clip>>>>::default();
        let (wake, woken) = bounded(1);
        let shared = Arc::clone(&clips);
        let look = move || keep_looking(&folder, &shared, &woken, changed);
        thread::Builder::new().name("clips".to_owned()).spawn(look)?;
        Ok(Self { clips, wake })
    }

    pub fn update(&self) {
        let _already_awake = self.wake.try_send(());
    }

    pub fn clips(&self) -> Arc<Vec<Clip>> {
        listed(&self.clips)
    }

    pub fn remove(&self, path: &Path) {
        let mut clips = self.clips.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::make_mut(&mut clips).retain(|clip| clip.path != path);
    }
}

fn listed(clips: &Mutex<Arc<Vec<Clip>>>) -> Arc<Vec<Clip>> {
    Arc::clone(&clips.lock().unwrap_or_else(PoisonError::into_inner))
}

fn keep_looking(
    folder: &Path,
    shared: &Mutex<Arc<Vec<Clip>>>,
    woken: &Receiver<()>,
    changed: impl Fn(),
) {
    while woken.recv().is_ok() {
        let known = listed(shared);
        match scan(folder, &known) {
            Ok(found) if found != *known => {
                *shared.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(found);
                changed();
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(folder = %folder.display(), %error, "can't list clips"),
        }
        thread::sleep(LOOK_AGAIN);
    }
}

fn scan(folder: &Path, known: &[Clip]) -> io::Result<Vec<Clip>> {
    let known: HashMap<&Path, &Clip> = known.iter().map(|clip| (&*clip.path, clip)).collect();
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut clips = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let is_video = path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("mp4"));
        let Some(metadata) = entry.metadata().ok().filter(|data| is_video && data.is_file()) else {
            continue;
        };
        let (bytes, modified) = (metadata.len(), metadata.modified()?);
        let unchanged =
            known.get(&*path).filter(|clip| (clip.bytes, clip.modified) == (bytes, modified));
        clips.push(match unchanged {
            Some(clip) => (*clip).clone(),
            None => {
                let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let (length, title) = read(&path).unzip();
                let title =
                    title.flatten().or_else(|| clip_name::title_in(&name).map(str::to_owned));
                Clip { path, name, bytes, modified, length, title }
            }
        });
    }
    clips.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.name.cmp(&a.name)));
    Ok(clips)
}

fn read(path: &Path) -> Option<(Ticks, Option<String>)> {
    let input = crate::ffi::ffmpeg::open_known(path)
        .inspect_err(|error| tracing::debug!(path = %path.display(), %error, "can't read a clip"))
        .ok()?;
    let video = input.streams().best(media::Type::Video)?;
    let length = Ticks(video.duration().max(0).rescale(video.time_base(), TIME_BASE));
    let title = input.metadata().get(TITLE_TAG).map(str::to_owned);
    Some((length, title.filter(|title| !title.is_empty())))
}

#[cfg(test)]
mod tests;
