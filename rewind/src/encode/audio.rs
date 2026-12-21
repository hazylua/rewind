//! The buffer's sound track. It's silent until sound is captured, but it's in
//! every segment from the start, so that adding sound won't change the format.

use std::collections::VecDeque;

use ffmpeg_next::codec::{self, Id, encoder};
use ffmpeg_next::format::sample::{Sample, Type};
use ffmpeg_next::{ChannelLayout, Error, Packet, Rational, error, frame};
use rewind_core::audio_map::{PACKET_SAMPLES, SAMPLE_RATE, packets_before, sample_at};
use rewind_core::time::Ticks;

const BIT_RATE: usize = 160_000;

/// One AAC encoder for the whole buffer, so that packets fit together across
/// segments.
pub struct SilentAudio {
    encoder: encoder::audio::Encoder,
    silence: frame::Audio,
    /// The first sample of the next frame to encode.
    next: i64,
    /// Packets that start earlier are dropped.
    from: i64,
    /// Where the encoder's output ends.
    encoded_to: i64,
    ready: VecDeque<(i64, Packet)>,
}

impl SilentAudio {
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

        let mut silence = frame::Audio::new(format, PACKET_SAMPLES as usize, ChannelLayout::STEREO);
        silence.set_rate(SAMPLE_RATE as u32);
        for plane in 0..silence.planes() {
            silence.plane_mut::<f32>(plane).fill(0.0);
        }
        // The encoder's first packet only fills its window and starts before
        // zero, so `from` leaves it out.
        Ok(Self { encoder, silence, next: 0, from: 0, encoded_to: 0, ready: VecDeque::new() })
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
        self.next = self.next.max(self.from);
        self.ready.retain(|(first_sample, _)| *first_sample >= self.from);
    }

    /// The packets that start before `time` and haven't been taken yet, each with
    /// its first sample.
    pub fn take_before(&mut self, time: Ticks) -> Result<Vec<(i64, Packet)>, Error> {
        while self.encoded_to < sample_at(time) {
            self.encode_silence()?;
        }
        let starts: Vec<i64> = self.ready.iter().map(|(first_sample, _)| *first_sample).collect();
        Ok(self.ready.drain(..packets_before(&starts, time)).collect())
    }

    fn encode_silence(&mut self) -> Result<(), Error> {
        self.silence.set_pts(Some(self.next));
        self.next += PACKET_SAMPLES;
        self.encoder.send_frame(&self.silence)?;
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

    fn starts(audio: &mut SilentAudio, millis: i64) -> Vec<i64> {
        let packets = audio.take_before(Ticks::from_millis(millis)).unwrap();
        packets.into_iter().map(|(first_sample, _)| first_sample).collect()
    }

    #[test]
    fn packets_follow_each_other_from_zero() {
        let mut audio = SilentAudio::new().unwrap();
        let mut packets = starts(&mut audio, 1000);
        packets.extend(starts(&mut audio, 1001));
        packets.extend(starts(&mut audio, 3000));
        let expected: Vec<i64> = (0..141).map(|n| n * PACKET_SAMPLES).collect();
        assert_eq!(packets, expected);
    }

    #[test]
    fn nothing_is_encoded_for_a_pause() {
        let mut audio = SilentAudio::new().unwrap();
        starts(&mut audio, 1000);
        audio.skip_to(Ticks::from_seconds(3600));
        let start = 3600 * SAMPLE_RATE;
        assert_eq!(starts(&mut audio, 3_600_040), [start, start + PACKET_SAMPLES]);
    }

    #[test]
    fn skipping_to_where_the_sound_already_is_loses_nothing() {
        let mut audio = SilentAudio::new().unwrap();
        let mut packets = starts(&mut audio, 1000);
        audio.skip_to(Ticks::from_millis(1000));
        packets.extend(starts(&mut audio, 1100));
        let expected: Vec<i64> = (0..52).map(|n| n * PACKET_SAMPLES).collect();
        assert_eq!(packets, expected);
    }
}
