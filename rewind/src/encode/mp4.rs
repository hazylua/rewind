use std::path::Path;

use ffmpeg_next::{Packet, Rational, codec, format};

use super::video::TIME_BASE;

/// Writes one video stream to an MP4 file.
pub struct Mp4Writer {
    output: format::context::Output,
    time_base: Rational,
}

impl Mp4Writer {
    pub fn create(path: &Path, video: &codec::Context) -> Result<Self, ffmpeg_next::Error> {
        let mut output = format::output_as(path, "mp4")?;
        // Keeps capture times exact instead of rounding them to 1/90000 s.
        output.add_stream_with(video)?.set_time_base(TIME_BASE);
        output.write_header()?;
        let time_base = output.stream(0).ok_or(ffmpeg_next::Error::StreamNotFound)?.time_base();
        Ok(Self { output, time_base })
    }

    pub fn write(&mut self, mut packet: Packet) -> Result<(), ffmpeg_next::Error> {
        packet.set_stream(0);
        packet.rescale_ts(TIME_BASE, self.time_base);
        packet.write_interleaved(&mut self.output)
    }

    /// Writes the index. Without it the file can't be played.
    pub fn finish(mut self) -> Result<(), ffmpeg_next::Error> {
        self.output.write_trailer()
    }
}
