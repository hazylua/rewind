use std::path::Path;

use ffmpeg_next::{Dictionary, Error, Packet, Rational, codec, format};
use rewind_core::audio_map::SAMPLE_RATE;
use rewind_core::index::AudioRange;

use super::video::TIME_BASE;

const VIDEO: usize = 0;
const AUDIO: usize = 1;

/// Writes one segment of the buffer as MPEG-TS, which stays readable up to where
/// it was cut off and needs no separate header. Times continue across segments.
pub struct SegmentWriter {
    output: format::context::Output,
    video_time_base: Rational,
    audio_time_base: Rational,
    last_video_time: Option<i64>,
    audio: Option<AudioRange>,
}

impl SegmentWriter {
    pub fn create(
        path: &Path,
        video: &codec::Context,
        audio: &codec::Context,
    ) -> Result<Self, Error> {
        let mut output = format::output_as(path, "mpegts")?;
        output.add_stream_with(video)?.set_time_base(TIME_BASE);
        output.add_stream_with(audio)?.set_time_base(Rational(1, SAMPLE_RATE as i32));
        // Otherwise the muxer moves each segment's times on its own.
        let mut options = Dictionary::new();
        options.set("mpegts_copyts", "1");
        options.set("avoid_negative_ts", "disabled");
        output.write_header_with(options)?;
        let time_base =
            |index| Ok::<_, Error>(output.stream(index).ok_or(Error::StreamNotFound)?.time_base());
        let (video_time_base, audio_time_base) = (time_base(VIDEO)?, time_base(AUDIO)?);
        Ok(Self { output, video_time_base, audio_time_base, last_video_time: None, audio: None })
    }

    /// `packet` has its times in `TIME_BASE`.
    pub fn write_video(&mut self, mut packet: Packet) -> Result<(), Error> {
        packet.set_stream(VIDEO);
        packet.rescale_ts(TIME_BASE, self.video_time_base);
        // Frames closer than 1/90000 s would share a time here, which the muxer
        // refuses. The index has the exact one.
        let time = packet.pts().ok_or(Error::InvalidData)?;
        let time = self.last_video_time.map_or(time, |last| time.max(last + 1));
        self.last_video_time = Some(time);
        packet.set_pts(Some(time));
        packet.set_dts(Some(time));
        packet.write_interleaved(&mut self.output)
    }

    pub fn write_audio(&mut self, first_sample: i64, mut packet: Packet) -> Result<(), Error> {
        packet.set_stream(AUDIO);
        packet.rescale_ts(Rational(1, SAMPLE_RATE as i32), self.audio_time_base);
        self.audio.get_or_insert(AudioRange { first_sample, packets: 0 }).packets += 1;
        packet.write_interleaved(&mut self.output)
    }

    /// Completes the file and returns which audio it has.
    pub fn finish(mut self) -> Result<Option<AudioRange>, Error> {
        self.output.write_trailer()?;
        Ok(self.audio)
    }
}
