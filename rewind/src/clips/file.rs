//! Opens a clip so that the review window can show it like the buffer.

use std::path::Path;
use std::sync::Arc;

use ffmpeg_next::codec::Parameters;
use ffmpeg_next::{format, media};
use rewind_core::index::{FrameEntry, SegmentIndex};
use rewind_core::repeats;
use rewind_core::ring::Segment;
use rewind_core::time::Ticks;

use crate::buffer::{ClipFile, Files, REPEATS_TAG, Source, StreamFormats};
use crate::ffi::ffmpeg::{IndexEntry, index_entries, open_known};

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("{0}")]
    Ffmpeg(#[from] ffmpeg_next::Error),
    #[error("there is no video in it")]
    NoVideo,
    #[error("its frames aren't stored in the order they are shown, unlike in clips from rewind")]
    Reordered,
}

/// The timeline shows a thumbnail for each part of this length.
const PART: Ticks = Ticks::from_seconds(2);

/// Reads which frames are in the file, but no pictures.
pub fn open(path: &Path) -> Result<(Source, Vec<Segment>), OpenError> {
    let input = open_known(path)?;
    let video = input.streams().best(media::Type::Video).ok_or(OpenError::NoVideo)?;
    let entries = index_entries(&video);
    let (Some(first), Some(last)) = (entries.first(), entries.last()) else {
        return Err(OpenError::NoVideo);
    };
    if !first.keyframe || crate::ffi::ffmpeg::is_reordered(&video) {
        return Err(OpenError::Reordered);
    }
    let file = ClipFile { path: Arc::from(path), first: first.time, time_base: video.time_base() };
    let recorded_until = file.at(video.duration().saturating_add(first.time));
    // A file without a length still shows its last frame for a moment.
    let end = recorded_until.max(file.at(last.time) + Ticks::from_millis(1));
    let segments = split(&file, &entries, &repeats_in(&input, entries.len()), end);

    // Copies, because a stream's own parameters keep the file open.
    let audio = input.streams().best(media::Type::Audio);
    let audio = audio.map_or_else(Parameters::new, |audio| audio.parameters().clone());
    let formats = StreamFormats { video: video.parameters().clone(), audio };
    Ok((Source { files: Files::Clip(file), formats }, segments))
}

/// Without a note from rewind, every frame counts as new.
fn repeats_in(input: &format::context::Input, frames: usize) -> Vec<bool> {
    let metadata = input.metadata();
    let noted = metadata.get(REPEATS_TAG).and_then(|text| repeats::from_text(text, frames));
    noted.unwrap_or_else(|| vec![false; frames])
}

fn split(file: &ClipFile, entries: &[IndexEntry], repeats: &[bool], end: Ticks) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    let mut pictures = 0_u64;
    for (entry, repeat) in entries.iter().zip(repeats) {
        let at = file.at(entry.time);
        pictures += u64::from(!repeat);
        let is_full =
            segments.last().is_none_or(|part| entry.keyframe && at - part.index.start >= PART);
        if is_full {
            if let Some(before) = segments.last_mut() {
                before.index.end = at;
            }
            let index = SegmentIndex { start: at, end, frames: Vec::new(), audio: None };
            segments.push(Segment { id: segments.len() as u64, index, bytes: 0 });
        }
        if let Some(part) = segments.last_mut() {
            let number = pictures.saturating_sub(1);
            let frame = FrameEntry { at, number, keyframe: entry.keyframe, repeat: *repeat };
            part.index.frames.push(frame);
        }
    }
    segments
}
