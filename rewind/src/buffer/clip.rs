mod transcode;

use std::fs::{self, File};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use ffmpeg_next::codec::Parameters;
use ffmpeg_next::{Dictionary, Packet, Rational, format, media};
use rewind_core::audio_map::{PACKET_SAMPLES, SAMPLE_RATE, sample_at, sample_time};
use rewind_core::clip_name;
use rewind_core::index::SegmentIndex;
use rewind_core::repeats;
use rewind_core::ring::SegmentId;
use rewind_core::time::Ticks;
pub use transcode::{Encoding, Lead};

use super::runs::LocalTime;
use crate::encode::TIME_BASE;
use crate::ffi::ffmpeg::describe;
use crate::messages::message;

pub const REPEATS_TAG: &str = "rewind_repeats";
pub const TITLE_TAG: &str = "rewind_title";
const VIDEO: usize = 0;
const AUDIO: usize = 1;

#[derive(Debug, thiserror::Error)]
pub enum ClipError {
    #[error("{}", message!("clips.cantWrite", path = .path.display(), error = .source))]
    File { path: PathBuf, source: std::io::Error },
    #[error("{}", message!("clips.cantCopy", error = .0))]
    Ffmpeg(#[from] ffmpeg_next::Error),
    #[error("{}", message!(
        "clips.damaged",
        path = .path.display(),
        found = .found,
        expected = .expected
    ))]
    Damaged { path: PathBuf, found: usize, expected: usize },
    #[error("{}", message!("clips.encoderLostFrame"))]
    Order,
}

#[derive(Clone)]
pub struct StreamFormats {
    pub video: Parameters,
    pub audio: Parameters,
}

impl StreamFormats {
    pub fn identity(&self, title: &str) -> String {
        format!("{title}\n{}\n{}\n", describe(&self.video), describe(&self.audio))
    }
}

pub struct Clip {
    pub title: String,
    pub start: Ticks,
    pub end: Ticks,
    pub parts: Vec<Part>,
    pub formats: StreamFormats,
    pub lead: Option<Lead>,
}

pub struct Part {
    pub id: SegmentId,
    pub file: PathBuf,
    pub index: SegmentIndex,
    pub frames: Range<usize>,
}

pub fn save(clip: &Clip, folder: &Path) -> Result<PathBuf, ClipError> {
    fs::create_dir_all(folder)
        .map_err(|source| ClipError::File { path: folder.to_owned(), source })?;
    let path = reserve_path(folder, &name(&clip.title));
    save_as(clip, &path, |_| {}).map(|()| path)
}

pub fn name(title: &str) -> String {
    let title = file_name(title);
    match LocalTime::now() {
        Ok(now) => format!("{title} {} {}", now.date, now.time.replace(':', ".")),
        Err(error) => {
            tracing::warn!(%error, "can't read the date");
            title
        }
    }
}

pub fn save_as(clip: &Clip, path: &Path, progress: impl Fn(f32)) -> Result<(), ClipError> {
    let unfinished = unfinished(path);
    let written = write(clip, &unfinished, &progress).and_then(|()| {
        fs::rename(&unfinished, path)
            .map_err(|source| ClipError::File { path: path.to_owned(), source })
    });
    if written.is_err()
        && let Err(error) = fs::remove_file(&unfinished)
    {
        tracing::warn!(path = %unfinished.display(), %error, "can't delete the unfinished clip");
    }
    written
}

fn write(clip: &Clip, path: &Path, progress: &dyn Fn(f32)) -> Result<(), ClipError> {
    let mut writer = match &clip.lead {
        None => {
            let mut writer = ClipWriter::create(path, clip, &clip.formats.video)?;
            for part in &clip.parts {
                writer.copy(part, true)?;
            }
            writer
        }
        Some(lead) => transcode::write(clip, lead, path, progress)?,
    };
    Ok(writer.output.write_trailer()?)
}

struct ClipWriter {
    output: format::context::Output,
    video_time_base: Rational,
    audio_time_base: Rational,
    start: Ticks,
    end: Ticks,
}

impl ClipWriter {
    fn create(path: &Path, clip: &Clip, video: &Parameters) -> Result<Self, ffmpeg_next::Error> {
        let mut output = format::output_as(path, "mp4")?;
        let audio_time_base = Rational(1, SAMPLE_RATE as i32);
        for (parameters, time_base) in [(video, TIME_BASE), (&clip.formats.audio, audio_time_base)]
        {
            let mut stream = output.add_stream(parameters.id())?;
            stream.set_parameters(parameters.clone());
            stream.set_time_base(time_base);
        }
        let lead =
            clip.lead.iter().flat_map(|lead| &lead.segment.index.frames[lead.frames.clone()]);
        let copied = clip.parts.iter().flat_map(|part| &part.index.frames[part.frames.clone()]);
        let frames = lead.chain(copied);
        let repeats: Vec<bool> = frames.map(|frame| frame.repeat).collect();
        let mut metadata = Dictionary::new();
        metadata.set(REPEATS_TAG, &repeats::to_text(&repeats));
        metadata.set(TITLE_TAG, &clip.title.replace(char::is_control, " "));
        output.set_metadata(metadata);
        let mut options = Dictionary::new();
        options.set("movflags", "use_metadata_tags");
        output.write_header_with(options)?;
        let time_base = |index| {
            let stream = output.stream(index).ok_or(ffmpeg_next::Error::StreamNotFound)?;
            Ok::<_, ffmpeg_next::Error>(stream.time_base())
        };
        let (video_time_base, audio_time_base) = (time_base(VIDEO)?, time_base(AUDIO)?);
        let (start, end) = (clip.start, clip.end);
        Ok(Self { output, video_time_base, audio_time_base, start, end })
    }

    fn copy(&mut self, part: &Part, pictures: bool) -> Result<(), ClipError> {
        let mut input = format::input(&part.file)?;
        let (mut video, mut audio) = (0, 0);
        let mut packet = Packet::empty();
        loop {
            match packet.read(&mut input) {
                Ok(()) => {}
                Err(ffmpeg_next::Error::Eof) => break,
                Err(error) => return Err(error.into()),
            }
            let medium = input.stream(packet.stream()).map(|stream| stream.parameters().medium());
            match medium {
                Some(media::Type::Video) => {
                    if pictures {
                        self.write_video(part, video, &mut packet)?;
                    }
                    video += 1;
                }
                Some(media::Type::Audio) => {
                    self.write_audio(part, audio, &mut packet)?;
                    audio += 1;
                }
                _ => {}
            }
        }
        let expected = part.index.frames.len();
        if video != expected {
            return Err(ClipError::Damaged { path: part.file.clone(), found: video, expected });
        }
        Ok(())
    }

    fn write_video(
        &mut self,
        part: &Part,
        position: usize,
        packet: &mut Packet,
    ) -> Result<(), ffmpeg_next::Error> {
        let frames = &part.index.frames;
        let Some(frame) = frames.get(position).filter(|_| part.frames.contains(&position)) else {
            return Ok(());
        };
        let next = frames.get(position + 1).map_or(part.index.end, |next| next.at);
        let time = (frame.at - self.start).0;
        self.write(packet, VIDEO, time, (next - frame.at).0, TIME_BASE)
    }

    fn write_audio(
        &mut self,
        part: &Part,
        position: i64,
        packet: &mut Packet,
    ) -> Result<(), ffmpeg_next::Error> {
        let Some(audio) = part.index.audio else { return Ok(()) };
        let sample = audio.first_sample + position * PACKET_SAMPLES;
        if !(self.start..self.end).contains(&sample_time(sample)) {
            return Ok(());
        }
        let time = (sample - sample_at(self.start)).max(0);
        self.write(packet, AUDIO, time, PACKET_SAMPLES, Rational(1, SAMPLE_RATE as i32))
    }

    fn write(
        &mut self,
        packet: &mut Packet,
        stream: usize,
        time: i64,
        duration: i64,
        time_base: Rational,
    ) -> Result<(), ffmpeg_next::Error> {
        let to = if stream == VIDEO { self.video_time_base } else { self.audio_time_base };
        packet.set_stream(stream);
        packet.set_pts(Some(time));
        packet.set_dts(Some(time));
        packet.set_duration(duration);
        packet.set_position(-1);
        packet.rescale_ts(time_base, to);
        packet.write_interleaved(&mut self.output)
    }
}

fn file_name(title: &str) -> String {
    let name = clip_name::from_title(title);
    if name.is_empty() { message!("clips.defaultName").to_owned() } else { name }
}

fn unfinished(path: &Path) -> PathBuf {
    path.with_extension("mp4.part")
}

fn reserve_path(folder: &Path, name: &str) -> PathBuf {
    let mut path = folder.join(format!("{name}.mp4"));
    let mut number = 2;
    while !reserve(&path) {
        path = folder.join(format!("{name} ({number}).mp4"));
        number += 1;
    }
    path
}

fn reserve(path: &Path) -> bool {
    let unfinished = unfinished(path);
    match File::create_new(&unfinished) {
        Ok(_) if path.exists() => {
            let _removed = fs::remove_file(&unfinished);
            false
        }
        Ok(_) => true,
        Err(error) => error.kind() != io::ErrorKind::AlreadyExists && !path.exists(),
    }
}

#[cfg(test)]
mod tests {
    use rewind_core::snap::snap_outward;

    use super::*;
    use crate::buffer::test_segments::{encode_video, write_segments};
    use crate::encode::AudioEncoder;

    fn times(path: &Path) -> (Vec<f64>, Vec<f64>) {
        let mut input = format::input(path).unwrap();
        let (mut video, mut audio) = (Vec::new(), Vec::new());
        let mut packet = Packet::empty();
        while packet.read(&mut input).is_ok() {
            let stream = input.stream(packet.stream()).unwrap();
            let time = packet.pts().unwrap() as f64 * f64::from(stream.time_base());
            let is_video = stream.parameters().medium() == media::Type::Video;
            if is_video { video.push(time) } else { audio.push(time) }
        }
        (video, audio)
    }

    #[test]
    fn two_clips_of_the_same_second_get_their_own_names() {
        let folder = std::env::temp_dir().join(format!("rewind-names-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let first = reserve_path(&folder, "game 12.00.00");
        let second = reserve_path(&folder, "game 12.00.00");
        fs::rename(unfinished(&first), &first).unwrap();
        let third = reserve_path(&folder, "game 12.00.00");
        let names = ["game 12.00.00.mp4", "game 12.00.00 (2).mp4", "game 12.00.00 (3).mp4"];
        assert_eq!([first, second, third], names.map(|name| folder.join(name)));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_clip_has_the_recorded_frames_at_their_exact_times() {
        let folder = std::env::temp_dir().join(format!("rewind-clip-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (video, packets) = encode_video();
        let mut audio = AudioEncoder::new().unwrap();
        let formats = StreamFormats { video: Parameters::from(&video), audio: audio.parameters() };
        let segments = write_segments(&folder, &video, &mut audio, packets);
        assert_eq!(segments.len(), 3);

        let (second, _) = times(&folder.join("segment-00000001.ts"));
        assert!((second[0] - segments[1].index.start.as_millis_f64() / 1000.0).abs() < 0.0001);

        let range =
            snap_outward(&segments, Ticks::from_millis(1200), Ticks::from_millis(4200)).unwrap();
        let part = |part: &rewind_core::snap::ClipPart| Part {
            id: part.segment,
            file: folder.join(format!("segment-{:08}.ts", part.segment)),
            index: segments[part.segment as usize].index.clone(),
            frames: part.frames.clone(),
        };
        let expected: Vec<f64> = segments
            .iter()
            .flat_map(|segment| &segment.index.frames)
            .filter(|frame| (range.start..range.end).contains(&frame.at))
            .map(|frame| (frame.at - range.start).as_millis_f64() / 1000.0)
            .collect();
        let clip = Clip {
            title: "test".to_owned(),
            start: range.start,
            end: range.end,
            parts: range.parts.iter().map(part).collect(),
            formats,
            lead: None,
        };
        let path = save(&clip, &folder).unwrap();

        let (video, audio) = times(&path);
        assert_eq!(video.len(), expected.len());
        for (found, expected) in video.iter().zip(&expected) {
            assert!((found - expected).abs() < 1e-6, "{found} instead of {expected}");
        }
        let length = (range.end - range.start).as_millis_f64() / 1000.0;
        assert!(length > 3.0);
        assert!((audio.len() as f64 * 1024.0 / 48_000.0 - length).abs() < 0.05);
        assert!(audio.windows(2).all(|pair| (pair[1] - pair[0] - 1024.0 / 48_000.0).abs() < 1e-4));

        let decoded = crate::frame_check::read_frames(&path).unwrap();
        assert_eq!(decoded.len(), expected.len());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_title_without_a_letter_for_a_file_name_becomes_the_default() {
        assert_eq!(file_name("Game: Part 2"), "Game Part 2");
        assert_eq!(file_name(" ??? "), "clip");
    }
}
