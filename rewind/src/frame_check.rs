//! Reads the frame numbers `framecounter` drew back out of a recording.

use std::path::Path;

use ffmpeg_next::{Packet, Rational, codec, decoder, format, frame, media};
use rewind_core::frame_pattern;
use rewind_core::time::Ticks;

pub struct RecordedFrame {
    pub number: Option<u32>,
    pub shown_at: Ticks,
}

/// Decodes every frame of a video, in order.
pub fn read_frames(path: &Path) -> Result<Vec<RecordedFrame>, ffmpeg_next::Error> {
    let mut input = format::input(path)?;
    let stream =
        input.streams().best(media::Type::Video).ok_or(ffmpeg_next::Error::StreamNotFound)?;
    let (index, time_base) = (stream.index(), stream.time_base());
    let mut context = codec::Context::from_parameters(stream.parameters())?;
    context.set_threading(codec::threading::Config::kind(codec::threading::Type::Frame));
    let mut decoder = context.decoder().video()?;

    let mut frames = Vec::new();
    let mut packet = Packet::empty();
    // Not `input.packets()`, which skips over read errors: a damaged file has to
    // fail here, not look like a shorter recording.
    loop {
        match packet.read(&mut input) {
            Ok(()) if packet.stream() == index => {
                decoder.send_packet(&packet)?;
                read_ready_frames(&mut decoder, time_base, &mut frames)?;
            }
            Ok(()) => {}
            Err(ffmpeg_next::Error::Eof) => break,
            Err(error) => return Err(error),
        }
    }
    decoder.send_eof()?;
    read_ready_frames(&mut decoder, time_base, &mut frames)?;
    Ok(frames)
}

fn read_ready_frames(
    decoder: &mut decoder::Video,
    time_base: Rational,
    frames: &mut Vec<RecordedFrame>,
) -> Result<(), ffmpeg_next::Error> {
    let mut frame = frame::Video::empty();
    loop {
        match decoder.receive_frame(&mut frame) {
            Ok(()) => frames.push(RecordedFrame {
                number: pattern_row(&frame).and_then(frame_pattern::read),
                shown_at: to_ticks(
                    frame.timestamp().ok_or(ffmpeg_next::Error::InvalidData)?,
                    time_base,
                ),
            }),
            Err(
                ffmpeg_next::Error::Eof
                | ffmpeg_next::Error::Other { errno: ffmpeg_next::error::EAGAIN },
            ) => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}

fn pattern_row(frame: &frame::Video) -> Option<&[u8]> {
    let row = frame.height().checked_sub(frame_pattern::SAMPLE_HEIGHT)? as usize;
    let start = row * frame.stride(0);
    frame.data(0).get(start..start + frame.width() as usize)
}

fn to_ticks(timestamp: i64, time_base: Rational) -> Ticks {
    let ticks =
        i128::from(timestamp) * i128::from(time_base.numerator()) * i128::from(Ticks::PER_SECOND);
    Ticks((ticks / i128::from(time_base.denominator())) as i64)
}
