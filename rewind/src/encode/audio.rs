//! The buffer's sound track. It's in every segment, also when no sound is recorded,
//! so that all of them have the same format.

use std::collections::VecDeque;

use ffmpeg_next::codec::{self, Id, encoder};
use ffmpeg_next::format::sample::{Sample, Type};
use ffmpeg_next::{ChannelLayout, Error, Packet, Rational, error, frame};
use rewind_core::audio_map::{PACKET_SAMPLES, SAMPLE_RATE, packets_before, sample_at};
use rewind_core::sound::{fit, place};
use rewind_core::time::Ticks;

const BIT_RATE: usize = 160_000;

/// Two, always. Windows converts everything to that.
pub const CHANNELS: usize = 2;

/// One AAC encoder for the whole buffer, so that packets fit together across
/// segments.
pub struct AudioEncoder {
    encoder: encoder::audio::Encoder,
    /// Used again for every packet.
    frame: frame::Audio,
    /// Not enough for a packet yet. The channels alternate.
    waiting: VecDeque<f32>,
    /// The position of the first sample in `waiting`.
    next: i64,
    /// Packets that start earlier are dropped.
    from: i64,
    /// Where the encoder's output ends.
    encoded_to: i64,
    /// Whether there was sound since the start or the last pause.
    is_placed: bool,
    ready: VecDeque<(i64, Packet)>,
}

impl AudioEncoder {
    pub fn new() -> Result<Self, Error> {
        let codec = encoder::find(Id::AAC).ok_or(Error::EncoderNotFound)?;
        let format = Sample::F32(Type::Planar);
        let mut audio = codec::Context::new_with_codec(codec).encoder().audio()?;
        audio.set_rate(SAMPLE_RATE as i32);
        audio.set_format(format);
        audio.set_channel_layout(ChannelLayout::STEREO);
        audio.set_bit_rate(BIT_RATE);
        audio.set_time_base(Rational(1, SAMPLE_RATE as i32));
        audio.set_flags(codec::Flags::GLOBAL_HEADER);
        let encoder = audio.open_as(codec)?;

        let mut frame = frame::Audio::new(format, PACKET_SAMPLES as usize, ChannelLayout::STEREO);
        frame.set_rate(SAMPLE_RATE as u32);
        // The encoder's first packet only fills its window and starts before
        // zero, so `from` leaves it out.
        Ok(Self {
            encoder,
            frame,
            waiting: VecDeque::new(),
            next: 0,
            from: 0,
            encoded_to: 0,
            is_placed: false,
            ready: VecDeque::new(),
        })
    }

    /// The open codec context, for the muxer to copy its parameters from.
    pub fn context(&self) -> &codec::Context {
        self.encoder.as_ref()
    }

    pub fn parameters(&self) -> codec::Parameters {
        codec::Parameters::from(&self.encoder)
    }

    /// Leaves out everything before `time`. Used after a pause, where nothing was
    /// recorded.
    pub fn skip_to(&mut self, time: Ticks) {
        self.from = sample_at(time);
        self.ready.retain(|(first_sample, _)| *first_sample >= self.from);
        if self.end() < self.from {
            self.waiting.clear();
            self.is_placed = false;
            self.next = self.from;
        }
    }

    /// Adds sound that was heard at `time`. Between it and the sound before there may
    /// be silence. What overlaps the sound before is left out.
    pub fn push(&mut self, time: Ticks, samples: &[f32]) -> Result<(), Error> {
        let (end, start) = (self.end(), sample_at(time));
        let count = (samples.len() / CHANNELS) as i64;
        let fit = if self.is_placed { fit(end, start, count) } else { place(end, start, count) };
        // A block that is left out entirely places nothing.
        self.is_placed |= fit.skip < count;
        if self.is_placed && fit.skip > 1 {
            tracing::debug!(at = time.0, samples = fit.skip, "sound overlaps");
        }
        self.add_silence(fit.silence);
        if fit.repeat {
            self.waiting.extend(samples.iter().take(CHANNELS));
        }
        self.waiting.extend(&samples[fit.skip as usize * CHANNELS..]);
        self.encode_waiting()
    }

    /// Adds silence up to `time`, unless there is sound already.
    pub fn fill_to(&mut self, time: Ticks) -> Result<(), Error> {
        self.add_silence(sample_at(time) - self.end());
        self.encode_waiting()
    }

    /// Whether every packet that starts before `time` is there.
    pub fn is_complete_to(&self, time: Ticks) -> bool {
        self.encoded_to >= sample_at(time)
    }

    /// The packets that start before `time` and haven't been taken yet, each with
    /// its first sample.
    pub fn take_before(&mut self, time: Ticks) -> Vec<(i64, Packet)> {
        let starts: Vec<i64> = self.ready.iter().map(|(first_sample, _)| *first_sample).collect();
        self.ready.drain(..packets_before(&starts, time)).collect()
    }

    fn end(&self) -> i64 {
        self.next + (self.waiting.len() / CHANNELS) as i64
    }

    fn add_silence(&mut self, samples: i64) {
        let added = samples.max(0) as usize * CHANNELS;
        self.waiting.resize(self.waiting.len() + added, 0.0);
    }

    fn encode_waiting(&mut self) -> Result<(), Error> {
        let size = PACKET_SAMPLES as usize * CHANNELS;
        while self.waiting.len() >= size {
            let samples: Vec<f32> = self.waiting.drain(..size).collect();
            // The encoder may still hold on to the samples of the frame before.
            let mut frame = self.frame.clone();
            for channel in 0..CHANNELS {
                let of_channel = samples.iter().skip(channel).step_by(CHANNELS);
                for (to, from) in frame.plane_mut::<f32>(channel).iter_mut().zip(of_channel) {
                    *to = *from;
                }
            }
            frame.set_pts(Some(self.next));
            self.next += PACKET_SAMPLES;
            self.encoder.send_frame(&frame)?;
            self.receive_packets()?;
        }
        Ok(())
    }

    fn receive_packets(&mut self) -> Result<(), Error> {
        loop {
            let mut packet = Packet::empty();
            match self.encoder.receive_packet(&mut packet) {
                Ok(()) => {}
                Err(Error::Other { errno: error::EAGAIN }) => return Ok(()),
                Err(error) => return Err(error),
            }
            let first_sample = packet.pts().ok_or(Error::InvalidData)?;
            self.encoded_to = first_sample + PACKET_SAMPLES;
            if first_sample >= self.from {
                self.ready.push_back((first_sample, packet));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATER: Ticks = Ticks::from_millis(60);

    /// The packets before `millis`, with silence for what is missing.
    fn starts(audio: &mut AudioEncoder, millis: i64) -> Vec<i64> {
        let time = Ticks::from_millis(millis);
        audio.fill_to(time + LATER).unwrap();
        assert!(audio.is_complete_to(time));
        audio.take_before(time).into_iter().map(|(first_sample, _)| first_sample).collect()
    }

    #[test]
    fn packets_follow_each_other_from_zero() {
        let mut audio = AudioEncoder::new().unwrap();
        let mut packets = starts(&mut audio, 1000);
        packets.extend(starts(&mut audio, 1001));
        packets.extend(starts(&mut audio, 3000));
        let expected: Vec<i64> = (0..141).map(|n| n * PACKET_SAMPLES).collect();
        assert_eq!(packets, expected);
    }

    #[test]
    fn nothing_is_encoded_for_a_pause() {
        let mut audio = AudioEncoder::new().unwrap();
        starts(&mut audio, 1000);
        audio.skip_to(Ticks::from_seconds(3600));
        let start = 3600 * SAMPLE_RATE;
        assert_eq!(starts(&mut audio, 3_600_040), [start, start + PACKET_SAMPLES]);
    }

    #[test]
    fn skipping_to_where_the_sound_already_is_loses_nothing() {
        let mut audio = AudioEncoder::new().unwrap();
        let mut packets = starts(&mut audio, 1000);
        audio.skip_to(Ticks::from_millis(1000));
        packets.extend(starts(&mut audio, 1100));
        let expected: Vec<i64> = (0..52).map(|n| n * PACKET_SAMPLES).collect();
        assert_eq!(packets, expected);
    }

    #[test]
    fn packets_wait_for_the_sound() {
        let mut audio = AudioEncoder::new().unwrap();
        audio.push(Ticks(0), &[0.1; 480 * CHANNELS]).unwrap();
        assert!(!audio.is_complete_to(Ticks::from_millis(10)));
        assert!(audio.take_before(Ticks::from_millis(10)).is_empty());
        // A gap, and then more.
        audio.push(Ticks::from_millis(500), &[0.1; 480 * CHANNELS]).unwrap();
        assert!(audio.is_complete_to(Ticks::from_millis(400)));
        assert_eq!(audio.take_before(Ticks::from_millis(400)).len(), 19);
    }
}
