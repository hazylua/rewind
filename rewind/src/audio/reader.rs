//! Decodes the sound of any moment of the buffer or a clip.

use std::collections::VecDeque;
use std::sync::Arc;

use ffmpeg_next::format::sample::{Sample, Type};
use ffmpeg_next::{Packet, Rescale, codec, decoder, error, format, frame, media};
use rewind_core::audio_map::{PACKET_SAMPLES, SAMPLE_RATE, sample_at, sample_time};
use rewind_core::ring::{Segment, SegmentId};

use crate::buffer::{BufferView, Files, Segments, Source};
use crate::encode::CHANNELS;
use crate::ffi::ffmpeg::{open_known, seek_to_keyframe};

/// Reading on is quicker than looking for a place this close.
const NEAR: i64 = SAMPLE_RATE / 2;

pub struct SoundReader {
    source: Source,
    decoder: decoder::Audio,
    open: Option<Open>,
    /// Decoded, but not read yet, in order.
    decoded: VecDeque<Chunk>,
}

struct Open {
    /// The segment the file belongs to. A clip's file has all of them.
    segment: SegmentId,
    input: format::context::Input,
    /// Audio packets read so far.
    read: i64,
    /// Packets before this one aren't decoded.
    wanted: i64,
}

struct Chunk {
    /// The position of its first sample in the buffer.
    start: i64,
    /// The channels alternate.
    samples: Vec<f32>,
}

impl Chunk {
    fn end(&self) -> i64 {
        self.start + (self.samples.len() / CHANNELS) as i64
    }
}

impl SoundReader {
    /// `None` if there is no sound, or not the kind rewind records.
    pub fn new(view: &BufferView) -> Option<Self> {
        let source = view.source()?;
        let decoder = codec::Context::from_parameters(source.formats.audio.clone())
            .and_then(|context| context.decoder().audio())
            .inspect_err(|error| tracing::debug!(%error, "there is no sound to decode"))
            .ok()?;
        if decoder.rate() != SAMPLE_RATE as u32 || usize::from(decoder.channels()) != CHANNELS {
            tracing::warn!("this clip plays without sound, which has to be 48 kHz stereo");
            return None;
        }
        Some(Self { source, decoder, open: None, decoded: VecDeque::new() })
    }

    /// The sound from the sample `at` on, for all channels. Where there is none, it's
    /// silent.
    pub fn read(&mut self, segments: &Segments, at: i64, samples: usize) -> Vec<f32> {
        let mut sound = vec![0.0; samples * CHANNELS];
        if let Err(error) = self.decode(segments, at, at + samples as i64) {
            // A segment that was deleted in the meantime, for example.
            tracing::debug!(%error, at, "can't decode the sound");
            self.close();
        }
        for chunk in &self.decoded {
            let from = (chunk.start - at).max(0) as usize * CHANNELS;
            let skip = (at - chunk.start).max(0) as usize * CHANNELS;
            for (to, from) in sound.iter_mut().skip(from).zip(chunk.samples.iter().skip(skip)) {
                *to = *from;
            }
        }
        sound
    }

    fn close(&mut self) {
        self.open = None;
        self.decoded.clear();
        self.decoder.flush();
    }

    fn decode(
        &mut self,
        segments: &Segments,
        from: i64,
        to: i64,
    ) -> Result<(), ffmpeg_next::Error> {
        let start = self.decoded.front().map(|chunk| chunk.start);
        let end = self.decoded.back().map(Chunk::end);
        let is_near =
            start.is_some_and(|start| start <= from) && end.is_some_and(|end| from - end < NEAR);
        if !is_near {
            self.close();
            self.go_to(segments, from)?;
        }
        // The last one stays, to know where decoding goes on.
        while self.decoded.len() > 1 && self.decoded[0].end() <= from {
            self.decoded.pop_front();
        }
        while self.decoded.back().is_none_or(|chunk| chunk.end() < to) {
            if !self.decode_packet(segments)? {
                break;
            }
        }
        Ok(())
    }

    fn go_to(&mut self, segments: &Segments, sample: i64) -> Result<(), ffmpeg_next::Error> {
        let position = segments.partition_point(|segment| sample_at(segment.index.end) <= sample);
        let Some(segment) = segments.get(position) else { return Ok(()) };
        let mut open = self.open(segment)?;
        match (&self.source.files, segment.index.audio) {
            (Files::Buffer(_), Some(audio)) => {
                // A packet only decodes right after the one before it.
                open.wanted = (sample - audio.first_sample) / PACKET_SAMPLES - 1;
            }
            (Files::Clip(file), _) => {
                let sound = open.input.streams().best(media::Type::Audio);
                let sound = sound.ok_or(ffmpeg_next::Error::StreamNotFound)?;
                let (stream, time_base) = (sound.index(), sound.time_base());
                let before = file.time(sample_time((sample - 2 * PACKET_SAMPLES).max(0)));
                let time = before.rescale(file.time_base, time_base);
                seek_to_keyframe(&mut open.input, stream, time)?;
            }
            _ => {}
        }
        self.open = Some(open);
        Ok(())
    }

    fn open(&self, segment: &Arc<Segment>) -> Result<Open, ffmpeg_next::Error> {
        let input = match &self.source.files {
            Files::Buffer(folder) => open_known(&folder.segment(segment.id))?,
            Files::Clip(file) => open_known(&file.path)?,
        };
        Ok(Open { segment: segment.id, input, read: 0, wanted: 0 })
    }

    /// Returns false when there is nothing more to decode yet.
    fn decode_packet(&mut self, segments: &Segments) -> Result<bool, ffmpeg_next::Error> {
        let Some(open) = &mut self.open else { return Ok(false) };
        let mut packet = Packet::empty();
        let time_base = loop {
            match packet.read(&mut open.input) {
                Ok(()) => {}
                Err(ffmpeg_next::Error::Eof) => return self.open_next(segments),
                Err(error) => return Err(error),
            }
            // A segment's streams only turn up with their first packets.
            let stream = open.input.stream(packet.stream());
            let sound = stream.filter(|it| it.parameters().medium() == media::Type::Audio);
            let Some(sound) = sound else { continue };
            open.read += 1;
            if open.read > open.wanted {
                break sound.time_base();
            }
        };
        let start = match &self.source.files {
            Files::Buffer(_) => {
                let id = open.segment;
                let index = segments.binary_search_by_key(&id, |segment| segment.id);
                let audio = index.ok().and_then(|index| segments[index].index.audio);
                audio.ok_or(ffmpeg_next::Error::InvalidData)?.first_sample
                    + (open.read - 1) * PACKET_SAMPLES
            }
            Files::Clip(file) => {
                let time = packet.pts().ok_or(ffmpeg_next::Error::InvalidData)?;
                sample_at(file.at(time.rescale(time_base, file.time_base)))
            }
        };
        self.decoder.send_packet(&packet)?;
        let mut frame = frame::Audio::empty();
        match self.decoder.receive_frame(&mut frame) {
            Ok(()) => {}
            Err(ffmpeg_next::Error::Other { errno: error::EAGAIN }) => return Ok(true),
            Err(error) => return Err(error),
        }
        self.decoded.push_back(Chunk { start, samples: interleaved(&frame)? });
        Ok(true)
    }

    fn open_next(&mut self, segments: &Segments) -> Result<bool, ffmpeg_next::Error> {
        let Some(open) = &self.open else { return Ok(false) };
        if matches!(self.source.files, Files::Clip(_)) {
            return Ok(false);
        }
        let position = segments.partition_point(|segment| segment.id <= open.segment);
        let Some(next) = segments.get(position) else { return Ok(false) };
        self.open = Some(self.open(next)?);
        Ok(true)
    }
}

fn interleaved(frame: &frame::Audio) -> Result<Vec<f32>, ffmpeg_next::Error> {
    if frame.format() != Sample::F32(Type::Planar) || frame.planes() != CHANNELS {
        return Err(ffmpeg_next::Error::InvalidData);
    }
    let (left, right) = (frame.plane::<f32>(0), frame.plane::<f32>(1));
    Ok(left.iter().zip(right).flat_map(|(left, right)| [*left, *right]).collect())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ffmpeg_next::codec::Parameters;

    use super::*;
    use crate::buffer::test_segments::{encode_video, write_segments};
    use crate::buffer::{BufferFolder, StreamFormats};
    use crate::encode::AudioEncoder;

    /// Every sample has its own place in the wave, and it doesn't repeat for minutes.
    fn wave(sample: i64) -> f32 {
        let time = sample as f64 / SAMPLE_RATE as f64;
        (0.3 * (time * 2700.0).sin() + 0.3 * (time * 1130.0 + time * time * 90.0).sin()) as f32
    }

    fn difference(sound: &[f32], at: i64) -> f32 {
        let wrong = sound.chunks(CHANNELS).zip(at..).map(|(pair, at)| (pair[0] - wave(at)).abs());
        wrong.sum::<f32>() / (sound.len() / CHANNELS) as f32
    }

    #[test]
    fn finds_the_sound_of_any_moment() {
        let path = std::env::temp_dir().join(format!("rewind-sound-{}", std::process::id()));
        let folder = Arc::new(BufferFolder::open(&path).unwrap());
        let (video, packets) = encode_video();
        let mut audio = AudioEncoder::new().unwrap();
        let formats = StreamFormats { video: Parameters::from(&video), audio: audio.parameters() };
        for block in 0..700 {
            let start = block * 480;
            let samples: Vec<f32> = (start..start + 480).flat_map(|n| [wave(n); 2]).collect();
            let time = sample_time(start);
            audio.push(time, &samples).unwrap();
        }
        let segments = write_segments(&path, &video, &mut audio, packets);
        let segments: Vec<_> = segments.into_iter().map(Arc::new).collect();
        let end = sample_at(segments[segments.len() - 1].index.end) - 4800;
        let second_segment = sample_at(segments[1].index.start);

        let view = BufferView::new(|| {});
        let (requests, _kept) = crossbeam_channel::unbounded();
        view.start("test".to_owned(), Source { files: Files::Buffer(folder), formats }, requests);
        let mut reader = SoundReader::new(&view).unwrap();
        let segments: Segments = segments.into();
        // Forwards over a border between segments, back, and far ahead.
        for from in [30_000, second_segment - 5000, 60_000, end - 20_000] {
            let mut at = from;
            while at < from + 14_000 {
                let sound = reader.read(&segments, at, 480);
                assert!(difference(&sound, at) < 0.02, "{} at {at}", difference(&sound, at));
                // It would be noticed if it were off by a few samples.
                assert!(difference(&sound, at + 12) > 0.02);
                at += 480;
            }
        }
        assert!(reader.read(&segments, end + 100 * SAMPLE_RATE, 480).iter().all(|s| *s == 0.0));
        drop((reader, view));
        fs::remove_dir_all(&path).unwrap();
    }
}
