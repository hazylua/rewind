//! Copies part of the buffer into an MP4 file without encoding it again.

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use ffmpeg_next::codec::Parameters;
use ffmpeg_next::{Packet, Rational, format, media};
use rewind_core::audio_map::{PACKET_SAMPLES, SAMPLE_RATE, sample_at, sample_time};
use rewind_core::index::SegmentIndex;
use rewind_core::time::Ticks;
use windows::Globalization::Calendar;
use windows::core::h;

use crate::encode::TIME_BASE;

const VIDEO: usize = 0;
const AUDIO: usize = 1;

#[derive(Debug, thiserror::Error)]
pub enum ClipError {
    #[error("can't write to {path}: {source}")]
    File { path: PathBuf, source: std::io::Error },
    #[error("can't copy the clip: {0}")]
    Ffmpeg(#[from] ffmpeg_next::Error),
    #[error("{path} has {found} frames, but {expected} were recorded")]
    Damaged { path: PathBuf, found: usize, expected: usize },
    #[error("can't read the date: {0}")]
    Date(#[from] windows::core::Error),
}

/// The formats of the two streams, the same in every segment.
#[derive(Clone)]
pub struct StreamFormats {
    pub video: Parameters,
    pub audio: Parameters,
}

pub struct Clip {
    pub start: Ticks,
    pub end: Ticks,
    pub parts: Vec<Part>,
    pub formats: StreamFormats,
}

pub struct Part {
    pub file: PathBuf,
    pub index: SegmentIndex,
    /// The frames to copy, as positions in `index.frames`.
    pub frames: Range<usize>,
}

/// Writes the clip into `folder`, named after `title` and the current time. The
/// file gets its name once it's complete.
pub fn save(clip: &Clip, folder: &Path, title: &str) -> Result<PathBuf, ClipError> {
    fs::create_dir_all(folder)
        .map_err(|source| ClipError::File { path: folder.to_owned(), source })?;
    let path = unused_path(folder, &format!("{} {}", file_name(title), date_and_time()?));
    let unfinished = path.with_extension("mp4.part");
    let written = write(clip, &unfinished).and_then(|()| {
        fs::rename(&unfinished, &path)
            .map_err(|source| ClipError::File { path: path.clone(), source })
    });
    if written.is_err()
        && let Err(error) = fs::remove_file(&unfinished)
    {
        tracing::warn!(path = %unfinished.display(), %error, "can't delete the unfinished clip");
    }
    written.map(|()| path)
}

fn write(clip: &Clip, path: &Path) -> Result<(), ClipError> {
    let mut writer = ClipWriter::create(path, clip)?;
    for part in &clip.parts {
        writer.copy(part)?;
    }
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
    fn create(path: &Path, clip: &Clip) -> Result<Self, ffmpeg_next::Error> {
        let mut output = format::output_as(path, "mp4")?;
        let audio_time_base = Rational(1, SAMPLE_RATE as i32);
        for (parameters, time_base) in
            [(&clip.formats.video, TIME_BASE), (&clip.formats.audio, audio_time_base)]
        {
            let mut stream = output.add_stream(parameters.id())?;
            stream.set_parameters(parameters.clone());
            stream.set_time_base(time_base);
        }
        output.write_header()?;
        let time_base = |index| {
            let stream = output.stream(index).ok_or(ffmpeg_next::Error::StreamNotFound)?;
            Ok::<_, ffmpeg_next::Error>(stream.time_base())
        };
        let (video_time_base, audio_time_base) = (time_base(VIDEO)?, time_base(AUDIO)?);
        let (start, end) = (clip.start, clip.end);
        Ok(Self { output, video_time_base, audio_time_base, start, end })
    }

    /// Copies a segment's packets. Their times come from the index, which is more
    /// exact than the file.
    fn copy(&mut self, part: &Part) -> Result<(), ClipError> {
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
                    self.write_video(part, video, &mut packet)?;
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

/// `title` without what Windows doesn't allow in a file name.
fn file_name(title: &str) -> String {
    const LONGEST: usize = 80;
    let allowed = |c: char| !c.is_control() && !r#"<>:"/\|?*"#.contains(c);
    let name: String = title.chars().filter(|c| allowed(*c)).take(LONGEST).collect();
    let name = name.trim();
    if name.is_empty() { "clip".to_owned() } else { name.to_owned() }
}

fn unused_path(folder: &Path, name: &str) -> PathBuf {
    let mut path = folder.join(format!("{name}.mp4"));
    let mut number = 2;
    while path.exists() {
        path = folder.join(format!("{name} ({number}).mp4"));
        number += 1;
    }
    path
}

/// The local time, like `2026-01-31 18.05.09`.
fn date_and_time() -> Result<String, windows::core::Error> {
    let now = Calendar::new()?;
    now.ChangeCalendarSystem(h!("GregorianCalendar"))?;
    now.ChangeClock(h!("24HourClock"))?;
    now.SetToNow()?;
    let date = format!("{:04}-{:02}-{:02}", now.Year()?, now.Month()?, now.Day()?);
    Ok(format!("{date} {:02}.{:02}.{:02}", now.Hour()?, now.Minute()?, now.Second()?))
}

#[cfg(test)]
mod tests {
    use ffmpeg_next::codec::{self, encoder};
    use ffmpeg_next::{frame, picture};
    use rewind_core::cutter::{Cutter, EncodedFrame};
    use rewind_core::ring::Segment;
    use rewind_core::snap::snap_outward;

    use super::*;
    use crate::encode::{SegmentWriter, SilentAudio};

    /// Five seconds of video at uneven times with a keyframe every half second,
    /// as the encoder returns it. Uses Windows' software encoder, so that the test
    /// runs without a GPU.
    fn encode_video() -> (encoder::video::Encoder, Vec<Packet>) {
        let codec = encoder::find_by_name("h264_mf").unwrap();
        let mut video = codec::Context::new_with_codec(codec).encoder().video().unwrap();
        video.set_width(320);
        video.set_height(240);
        video.set_format(format::Pixel::NV12);
        video.set_time_base(TIME_BASE);
        video.set_frame_rate(Some(Rational(60, 1)));
        video.set_gop(600);
        video.set_max_b_frames(0);
        video.set_bit_rate(1_000_000);
        video.set_flags(codec::Flags::GLOBAL_HEADER);
        let mut encoder = video.open_as(codec).unwrap();

        let mut packets = Vec::new();
        for n in 0..300 {
            let mut frame = frame::Video::new(format::Pixel::NV12, 320, 240);
            frame.data_mut(0).fill(n as u8);
            frame.data_mut(1).fill(128);
            frame.set_pts(Some(n * 166_667 + (n % 3) * 12_345));
            frame.set_kind(if n % 30 == 0 { picture::Type::I } else { picture::Type::None });
            encoder.send_frame(&frame).unwrap();
            receive(&mut encoder, &mut packets);
        }
        encoder.send_eof().unwrap();
        receive(&mut encoder, &mut packets);
        (encoder, packets)
    }

    fn receive(encoder: &mut encoder::video::Encoder, packets: &mut Vec<Packet>) {
        let mut packet = Packet::empty();
        while encoder.receive_packet(&mut packet).is_ok() {
            packets.push(std::mem::replace(&mut packet, Packet::empty()));
        }
    }

    /// Writes the packets as segments, the way the encode thread does.
    fn write_segments(
        folder: &Path,
        video: &encoder::video::Encoder,
        audio: &mut SilentAudio,
        packets: Vec<Packet>,
    ) -> Vec<Segment> {
        let mut cutter = Cutter::default();
        let mut segments = Vec::new();
        let mut writer: Option<SegmentWriter> = None;
        let mut close = |writer: SegmentWriter, mut index: SegmentIndex| {
            index.audio = writer.finish().unwrap();
            segments.push(Segment { id: segments.len() as u64, index, bytes: 0 });
            segments.len()
        };
        let mut count = 0;
        for packet in packets {
            let at = Ticks(packet.pts().unwrap());
            let keyframe = packet.is_key();
            if let Some(index) =
                cutter.push(EncodedFrame { at, keyframe, repeat: false, cut: false })
            {
                let mut writer = writer.take().unwrap();
                for (sample, packet) in audio.take_before(index.end).unwrap() {
                    writer.write_audio(sample, packet).unwrap();
                }
                count = close(writer, index);
            }
            let path = folder.join(format!("{count}.ts"));
            let writer = writer.get_or_insert_with(|| {
                SegmentWriter::create(&path, video.as_ref(), audio.context()).unwrap()
            });
            for (sample, packet) in audio.take_before(at).unwrap() {
                writer.write_audio(sample, packet).unwrap();
            }
            writer.write_video(packet).unwrap();
        }
        close(writer.unwrap(), cutter.finish().unwrap());
        segments
    }

    /// The times of the video and the audio packets in a file, in seconds.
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
    fn a_clip_has_the_recorded_frames_at_their_exact_times() {
        let folder = std::env::temp_dir().join(format!("rewind-clip-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (video, packets) = encode_video();
        let mut audio = SilentAudio::new().unwrap();
        let formats = StreamFormats { video: Parameters::from(&video), audio: audio.parameters() };
        let segments = write_segments(&folder, &video, &mut audio, packets);
        assert_eq!(segments.len(), 3);

        // Times in the segments go on from one to the next.
        let (second, _) = times(&folder.join("1.ts"));
        assert!((second[0] - segments[1].index.start.as_millis_f64() / 1000.0).abs() < 0.0001);

        // From the middle of a group in the first segment into the last segment.
        let range =
            snap_outward(&segments, Ticks::from_millis(1200), Ticks::from_millis(4200)).unwrap();
        let part = |part: &rewind_core::snap::ClipPart| Part {
            file: folder.join(format!("{}.ts", part.segment)),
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
            start: range.start,
            end: range.end,
            parts: range.parts.iter().map(part).collect(),
            formats,
        };
        let path = save(&clip, &folder, "test").unwrap();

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
    fn makes_file_names_windows_accepts() {
        assert_eq!(file_name("Game: The \"Best\" / Part 2?"), "Game The Best  Part 2");
        assert_eq!(file_name(" ??? "), "clip");
        assert_eq!(file_name(&"é".repeat(200)).chars().count(), 80);
    }

    #[test]
    fn the_date_sorts_by_time() {
        let text = date_and_time().unwrap();
        assert_eq!(text.len(), "2026-01-31 18.05.09".len(), "{text}");
        assert!(text.starts_with("20"), "{text}");
    }
}
