use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{io, thread};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use rewind_core::index::SegmentIndex;
use rewind_core::ring::{Evicted, Lease, Ring, Segment, SegmentId};
use rewind_core::snap::{ExactCut, cut_exactly, snap_outward};
use rewind_core::time::Ticks;

use super::clip::{self, Clip, ClipError, Encoding, Lead, Part, StreamFormats};
use super::folder::BufferFolder;
use super::view::{BufferView, Files, Source};

use crate::messages::message;

pub enum Message {
    Closed(SegmentId, SegmentIndex),
    UpToDate,
    EncoderEnded,
    SaveClip,
    SaveBuffer,
    Limit(Limits),
    Export((Ticks, Ticks), Cut, PathBuf),
    Hold(Option<(Ticks, Ticks)>),
    ClipFinished { lease: Lease, whole: bool, result: Result<PathBuf, ClipError> },
    Stop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cut {
    #[default]
    Fast,
    Exact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub length: Ticks,
    pub max_bytes: u64,
    pub clips_folder: PathBuf,
    pub clip_length: Ticks,
}

const RETRY: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(3);

pub struct Keeper {
    pub ring: Ring,
    pub recovered: Vec<Segment>,
    pub folder: Arc<BufferFolder>,
    pub formats: StreamFormats,
    pub encoding: Encoding,
    pub limits: Limits,
    pub title: String,
    pub cut_requested: Arc<AtomicBool>,
    pub view: Arc<BufferView>,
    pub sender: Sender<Message>,
    pub receiver: Receiver<Message>,
}

#[derive(Debug)]
pub struct Kept {
    pub segments: usize,
    pub recorded: Ticks,
    pub bytes: u64,
    pub clips: Vec<PathBuf>,
}

#[derive(Default)]
struct Work {
    save_by: Option<Instant>,
    save_all: bool,
    encoder_ended: bool,
    saving: usize,
    held: Option<Lease>,
    clips: Vec<PathBuf>,
    undeleted: BTreeSet<SegmentId>,
}

impl Keeper {
    pub fn run(mut self) -> io::Result<Kept> {
        let mut work = Work::default();
        for segment in std::mem::take(&mut self.recovered) {
            self.keep(segment, &mut work);
        }
        let mut stopping = false;
        while !stopping || work.saving > 0 {
            let wait = match work.save_by {
                Some(by) => RETRY.min(by.saturating_duration_since(Instant::now())),
                None => RETRY,
            };
            match self.receiver.recv_timeout(wait) {
                Ok(Message::Closed(id, index)) => self.add(id, index, &mut work)?,
                Ok(Message::UpToDate) => self.save_requested_clip(&mut work)?,
                Ok(Message::EncoderEnded) => {
                    work.encoder_ended = true;
                    self.save_requested_clip(&mut work)?;
                }
                Ok(Message::SaveClip) => self.request_clip(&mut work)?,
                Ok(Message::SaveBuffer) => {
                    work.save_all = true;
                    self.request_clip(&mut work)?;
                }
                Ok(Message::Limit(limits)) => self.limit(limits, &mut work),
                Ok(Message::Export(range, cut, path)) => {
                    self.export(range, cut, path, &mut work)?;
                }
                Ok(Message::Hold(range)) => self.hold(range, &mut work),
                Ok(Message::ClipFinished { lease, whole, result }) => {
                    self.finish_clip(lease, whole, result, &mut work);
                }
                Ok(Message::Stop) => {
                    stopping = true;
                    self.save_requested_clip(&mut work)?;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if work.save_by.is_some_and(|by| by <= Instant::now()) {
                        tracing::warn!("saving without the newest frames: the encoder is stuck");
                        self.save_requested_clip(&mut work)?;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.retry_deleting(&mut work);
        }
        Ok(Kept {
            segments: self.ring.segments().count(),
            recorded: self.ring.recorded(),
            bytes: self.ring.bytes_on_disk(),
            clips: work.clips,
        })
    }

    fn add(&mut self, id: SegmentId, index: SegmentIndex, work: &mut Work) -> io::Result<()> {
        let bytes = self.folder.finish(id, &index)?;
        let (frames, seconds) = (index.frames.len(), index.duration().as_millis_f64() / 1000.0);
        let repeats = index.frames.iter().filter(|frame| frame.repeat).count();
        tracing::debug!(id, bytes, seconds, frames, repeats, audio = ?index.audio, "new segment");
        self.keep(Segment { id, index, bytes }, work);
        Ok(())
    }

    fn keep(&mut self, segment: Segment, work: &mut Work) {
        self.view.add_segment(Arc::new(segment.clone()));
        let evicted = self.ring.push(segment);
        self.delete(evicted, work);
    }

    fn limit(&mut self, limits: Limits, work: &mut Work) {
        tracing::info!(?limits, "the settings changed");
        let evicted = self.ring.set_length(limits.length);
        self.delete(evicted, work);
        let evicted = self.ring.set_max_bytes(limits.max_bytes);
        self.delete(evicted, work);
        self.limits = limits;
    }

    fn delete(&mut self, evicted: Evicted, work: &mut Work) {
        let mut waiting = vec![evicted];
        while let Some(evicted) = waiting.pop() {
            if evicted.took_pinned {
                tracing::warn!("the disk limit was reached, so the oldest pinned part was deleted");
                self.view.add_problem(message!("buffer.diskLimitReached").to_owned());
            }
            self.view.remove_segments(&evicted.segments);
            for id in evicted.segments {
                if self.try_delete(id) {
                    self.ring.deleted(id);
                } else {
                    work.undeleted.insert(id);
                    waiting.push(self.ring.delete_failed(id));
                }
            }
        }
    }

    fn retry_deleting(&mut self, work: &mut Work) {
        let undeleted = std::mem::take(&mut work.undeleted);
        for id in undeleted {
            if self.try_delete(id) {
                self.ring.deleted(id);
            } else {
                work.undeleted.insert(id);
            }
        }
    }

    fn try_delete(&self, id: SegmentId) -> bool {
        match self.folder.delete(id) {
            Err(error) => {
                tracing::debug!(id, %error, "can't delete a segment yet");
                false
            }
            Ok(()) => true,
        }
    }

    fn hold(&mut self, range: Option<(Ticks, Ticks)>, work: &mut Work) {
        let lease = range.map(|(from, to)| self.ring.lease(from, to));
        if let Some(before) = std::mem::replace(&mut work.held, lease) {
            let evicted = self.ring.release(before);
            self.delete(evicted, work);
        }
    }

    fn request_clip(&mut self, work: &mut Work) -> io::Result<()> {
        if work.save_by.is_none() {
            tracing::info!("saving a clip");
            work.save_by = Some(Instant::now() + LONGEST_WAIT);
            self.cut_requested.store(true, Ordering::Relaxed);
        }
        if work.encoder_ended {
            self.save_requested_clip(work)?;
        }
        Ok(())
    }

    fn save_requested_clip(&mut self, work: &mut Work) -> io::Result<()> {
        if work.save_by.take().is_none() {
            return Ok(());
        }
        let whole = std::mem::take(&mut work.save_all);
        let to = self.ring.segments().next_back().map_or(Ticks(0), |newest| newest.index.end);
        let oldest = self.ring.segments().next().map_or(Ticks(0), |oldest| oldest.index.start);
        let from = if whole { oldest } else { to - self.limits.clip_length };
        let Some(range) = snap_outward(self.ring.segments(), from, to) else {
            tracing::warn!("there is nothing to save yet");
            self.view.set_clip(whole, Err(message!("clips.nothingToSave").to_owned()));
            return Ok(());
        };
        let folder = self.limits.clips_folder.clone();
        let cut = ExactCut { lead: None, copied: range };
        self.save(cut, whole, work, move |clip| clip::save(clip, &folder))
    }

    fn export(
        &mut self,
        (from, to): (Ticks, Ticks),
        cut: Cut,
        path: PathBuf,
        work: &mut Work,
    ) -> io::Result<()> {
        let segments: Vec<&Segment> = self.ring.segments().collect();
        let range = match cut {
            Cut::Exact => cut_exactly(segments, from, to),
            Cut::Fast => snap_outward(segments, from, to)
                .filter(|range| range.start <= from && range.end >= to)
                .map(|copied| ExactCut { lead: None, copied }),
        };
        let Some(range) = range else {
            let error = message!("clips.selectionGone");
            tracing::warn!("{error}");
            self.view.set_clip(false, Err(error.to_owned()));
            return Ok(());
        };
        let view = Arc::clone(&self.view);
        self.save(range, false, work, move |clip| {
            clip::save_as(clip, &path, |done| view.set_progress(Some(done))).map(|()| path)
        })
    }

    fn save(
        &mut self,
        ExactCut { lead, copied: range }: ExactCut,
        whole: bool,
        work: &mut Work,
        write: impl FnOnce(&Clip) -> Result<PathBuf, ClipError> + Send + 'static,
    ) -> io::Result<()> {
        let find = |id| self.ring.segments().find(|segment| segment.id == id);
        let lead = lead.and_then(|lead| {
            Some(Lead {
                segment: Arc::new(find(lead.segment)?.clone()),
                keyframe: lead.keyframe,
                frames: lead.frames,
                source: Source {
                    files: Files::Buffer(Arc::clone(&self.folder)),
                    formats: self.formats.clone(),
                },
                encoding: self.encoding.clone(),
            })
        });
        let parts = range.parts.into_iter().filter_map(|part| {
            let segment = find(part.segment)?;
            let file = self.folder.segment(segment.id);
            Some(Part { id: segment.id, file, index: segment.index.clone(), frames: part.frames })
        });
        let clip = Clip {
            title: self.title.clone(),
            start: range.start,
            end: range.end,
            parts: parts.collect(),
            formats: self.formats.clone(),
            lead,
        };
        let lease = self.ring.lease(range.start, range.end);
        let sender = self.sender.clone();
        thread::Builder::new().name("save clip".to_owned()).spawn(move || {
            let result = write(&clip);
            let _delivered = sender.send(Message::ClipFinished { lease, whole, result });
        })?;
        work.saving += 1;
        Ok(())
    }

    fn finish_clip(
        &mut self,
        lease: Lease,
        whole: bool,
        result: Result<PathBuf, ClipError>,
        work: &mut Work,
    ) {
        work.saving -= 1;
        self.view.set_progress(None);
        match result {
            Ok(path) => {
                tracing::info!(path = %path.display(), "saved a clip");
                self.view.set_clip(whole, Ok(path.clone()));
                work.clips.push(path);
            }
            Err(error) => {
                tracing::error!(%error, "couldn't save the clip");
                self.view.set_clip(whole, Err(error.to_string()));
            }
        }
        let evicted = self.ring.release(lease);
        self.delete(evicted, work);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use crossbeam_channel::unbounded;
    use rewind_core::placement::Size;
    use rewind_core::settings::Settings;

    use super::*;
    use crate::buffer::test_segments::{encode_video, write_segments};
    use crate::encode::{AudioEncoder, EncoderKind, VideoFormat};

    fn limits(path: &Path, seconds: i64) -> Limits {
        Limits {
            length: Ticks::from_seconds(seconds),
            max_bytes: u64::MAX,
            clips_folder: path.join("clips"),
            clip_length: Ticks::from_seconds(1),
        }
    }

    fn carry_out(
        path: &Path,
        requests: Vec<Message>,
    ) -> (Vec<Segment>, Kept, Option<Result<PathBuf, String>>) {
        carry_out_at(path, requests, 60)
    }

    fn carry_out_at(
        path: &Path,
        requests: Vec<Message>,
        rate: u32,
    ) -> (Vec<Segment>, Kept, Option<Result<PathBuf, String>>) {
        let folder = Arc::new(BufferFolder::open(path).unwrap());
        let (video, packets) = encode_video();
        let mut audio = AudioEncoder::new().unwrap();
        let formats = StreamFormats {
            video: ffmpeg_next::codec::Parameters::from(&video),
            audio: audio.parameters(),
        };
        let segments = write_segments(path, &video, &mut audio, packets);
        let mut ring = Ring::new(Ticks::from_seconds(60), u64::MAX);
        for segment in &segments {
            assert_eq!(ring.push(segment.clone()), Evicted::default());
        }
        let (sender, receiver) = unbounded();
        for request in requests.into_iter().chain([Message::Stop]) {
            sender.send(request).unwrap();
        }
        let view = Arc::new(BufferView::new(|| {}));
        let keeper = Keeper {
            ring,
            recovered: Vec::new(),
            folder,
            formats,
            encoding: Encoding {
                kind: EncoderKind::MediaFoundation,
                format: VideoFormat { size: Size { width: 320, height: 240 }, refresh_rate: rate },
                settings: Settings::default(),
            },
            limits: limits(path, 60),
            title: "test".to_owned(),
            cut_requested: Arc::default(),
            view: Arc::clone(&view),
            sender,
            receiver,
        };
        let kept = keeper.run().unwrap();
        (segments, kept, view.status().clip)
    }

    #[test]
    fn exports_a_selection_with_everything_in_it() {
        let path = std::env::temp_dir().join(format!("rewind-export-{}", std::process::id()));
        let file = path.join("chosen name.mp4");
        fs::create_dir_all(&path).unwrap();
        fs::write(&file, "an older file, which the dialog asked about").unwrap();
        let range = (Ticks::from_millis(1234), Ticks::from_millis(3210));
        let (segments, kept, clip) =
            carry_out(&path, vec![Message::Export(range, Cut::Fast, file.clone())]);
        assert_eq!(clip, Some(Ok(file.clone())));
        assert_eq!(kept.clips, std::slice::from_ref(&file));

        let copied = snap_outward(&segments, range.0, range.1).unwrap();
        let expected = segments
            .iter()
            .flat_map(|segment| &segment.index.frames)
            .filter(|frame| (copied.start..copied.end).contains(&frame.at));
        let frames = crate::frame_check::read_frames(&file).unwrap();
        assert_eq!(frames.len(), expected.count());
        let end = copied.start + frames.last().unwrap().shown_at;
        assert!(copied.start <= range.0 && end >= range.1, "{copied:?}");
        fs::remove_dir_all(&path).unwrap();
    }

    fn brightness(file: &Path) -> Vec<f64> {
        let mut input = ffmpeg_next::format::input(file).unwrap();
        let stream = input.streams().best(ffmpeg_next::media::Type::Video).unwrap().index();
        let parameters = input.stream(stream).unwrap().parameters().to_owned();
        let context = ffmpeg_next::codec::Context::from_parameters(parameters).unwrap();
        let mut decoder = context.decoder().video().unwrap();
        let mut found = Vec::new();
        let mut frame = ffmpeg_next::frame::Video::empty();
        let mut packet = ffmpeg_next::Packet::empty();
        let mut more = true;
        while more {
            more = packet.read(&mut input).is_ok();
            if more && packet.stream() == stream {
                decoder.send_packet(&packet).unwrap();
            } else if !more {
                decoder.send_eof().unwrap();
            }
            while decoder.receive_frame(&mut frame).is_ok() {
                let row = &frame.data(0)[..320];
                found.push(row.iter().map(|pixel| f64::from(*pixel)).sum::<f64>() / 320.0);
            }
        }
        found
    }

    fn recorded_at(n: usize) -> Ticks {
        Ticks(n as i64 * 166_667 + (n as i64 % 3) * 12_345)
    }

    fn assert_has_frames(file: &Path, first: usize, last: usize) {
        let found = brightness(file);
        assert_eq!(found.len(), last - first + 1, "{first} to {last}");
        for (found, number) in found.iter().zip(first..) {
            let recorded = number as f64;
            assert!((found - recorded).abs() < 2.5, "{found} instead of {recorded}");
        }
        let times = crate::frame_check::read_frames(file).unwrap();
        for (frame, number) in times.iter().zip(first..) {
            let difference = frame.shown_at - (recorded_at(number) - recorded_at(first));
            assert!(difference.0.abs() <= 2000, "{number}: {difference:?}");
        }
    }

    fn header(file: &Path) -> String {
        let input = ffmpeg_next::format::input(file).unwrap();
        let video = input.streams().best(ffmpeg_next::media::Type::Video).unwrap();
        crate::ffi::ffmpeg::describe(&video.parameters().to_owned())
    }

    #[test]
    fn an_exact_export_has_exactly_the_selected_frames() {
        let path = std::env::temp_dir().join(format!("rewind-exact-export-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        for (number, (first, last)) in
            [(37, 41), (37, 215), (60, 100), (119, 119)].into_iter().enumerate()
        {
            let file = path.join(format!("{number}.mp4"));
            let range = (recorded_at(first), recorded_at(last + 1));
            let request = Message::Export(range, Cut::Exact, file.clone());
            let (_, _, clip) = carry_out(&path, vec![request]);
            assert_eq!(clip, Some(Ok(file.clone())));
            assert_has_frames(&file, first, last);
        }
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn an_exact_export_encodes_everything_if_the_start_cannot_be_joined() {
        let path = std::env::temp_dir().join(format!("rewind-exact-all-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        let range = (recorded_at(37), recorded_at(216));
        let headers = [60, 25].map(|rate| {
            let file = path.join(format!("{rate}.mp4"));
            let request = Message::Export(range, Cut::Exact, file.clone());
            let (_, _, clip) = carry_out_at(&path, vec![request], rate);
            assert_eq!(clip, Some(Ok(file.clone())));
            assert_has_frames(&file, 37, 215);
            header(&file)
        });
        assert_ne!(headers[0], headers[1]);
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn an_export_of_something_deleted_fails_and_says_so() {
        let path = std::env::temp_dir().join(format!("rewind-export-old-{}", std::process::id()));
        let file = path.join("clip.mp4");
        let range = (Ticks::from_seconds(-3), Ticks::from_seconds(2));
        let (_, kept, clip) =
            carry_out(&path, vec![Message::Export(range, Cut::Fast, file.clone())]);
        assert!(clip.unwrap().unwrap_err().contains("selection"));
        assert!(kept.clips.is_empty() && !file.exists());
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn a_shorter_length_applies_at_once_and_deletes_the_files() {
        let path = std::env::temp_dir().join(format!("rewind-limit-{}", std::process::id()));
        let (segments, kept, _) = carry_out(&path, vec![Message::Limit(limits(&path, 2))]);
        assert!(kept.segments < segments.len(), "{} of {}", kept.segments, segments.len());
        let is_segment = |name: &str| name.ends_with(".ts");
        let files = fs::read_dir(&path).unwrap();
        let left =
            files.filter(|file| is_segment(file.as_ref().unwrap().file_name().to_str().unwrap()));
        assert_eq!(left.count(), kept.segments);
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn saves_at_once_after_the_recording_stopped() {
        let path = std::env::temp_dir().join(format!("rewind-stopped-{}", std::process::id()));
        let started = Instant::now();
        let requests = vec![Message::EncoderEnded, Message::SaveBuffer, Message::SaveClip];
        let (_, kept, clip) = carry_out(&path, requests);
        assert!(clip.unwrap().is_ok() && kept.clips.len() == 2, "{:?}", kept.clips);
        assert!(started.elapsed() < LONGEST_WAIT, "{:?}", started.elapsed());
        fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn saves_the_whole_buffer() {
        let path = std::env::temp_dir().join(format!("rewind-whole-{}", std::process::id()));
        let (segments, kept, clip) = carry_out(&path, vec![Message::SaveBuffer]);
        let file = clip.unwrap().unwrap();
        assert_eq!(kept.clips, std::slice::from_ref(&file));
        let frames = crate::frame_check::read_frames(&file).unwrap();
        let recorded: usize = segments.iter().map(|segment| segment.index.frames.len()).sum();
        assert_eq!(frames.len(), recorded);
        fs::remove_dir_all(&path).unwrap();
    }
}
