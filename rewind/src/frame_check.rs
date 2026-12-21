//! Reads the frame numbers `framecounter` drew, and its clicks, back out of a
//! recording.

use std::path::Path;

use ffmpeg_next::{Packet, Rational, Rescale, codec, decoder, format, frame, media};
use rewind_core::audio_map::{SAMPLE_RATE, sample_time};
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

/// Half of the loudest sample is well inside the first wave of a click.
const CLICK_LEVEL: f32 = 0.5;
/// Longer than a click, and shorter than the time between two.
const CLICK_REST: i64 = SAMPLE_RATE / 4;

/// When each click starts.
pub fn read_clicks(path: &Path) -> Result<Vec<Ticks>, ffmpeg_next::Error> {
    let samples = read_sound(path)?;
    let loudest = samples.iter().map(|(_, level)| level.abs()).fold(0.0, f32::max);
    let mut clicks: Vec<i64> = Vec::new();
    for (at, level) in samples {
        let is_new = clicks.last().is_none_or(|last| at - last > CLICK_REST);
        if loudest > 0.0 && level.abs() > loudest * CLICK_LEVEL && is_new {
            clicks.push(at);
        }
    }
    Ok(clicks.into_iter().map(sample_time).collect())
}

/// The samples of the first channel, each with its position.
fn read_sound(path: &Path) -> Result<Vec<(i64, f32)>, ffmpeg_next::Error> {
    let mut input = format::input(path)?;
    let stream =
        input.streams().best(media::Type::Audio).ok_or(ffmpeg_next::Error::StreamNotFound)?;
    let (index, time_base) = (stream.index(), stream.time_base());
    let mut decoder = codec::Context::from_parameters(stream.parameters())?.decoder().audio()?;
    let mut samples = Vec::new();
    let mut packet = Packet::empty();
    loop {
        match packet.read(&mut input) {
            Ok(()) if packet.stream() == index => decoder.send_packet(&packet)?,
            Ok(()) => continue,
            Err(ffmpeg_next::Error::Eof) => return Ok(samples),
            Err(error) => return Err(error),
        }
        let mut frame = frame::Audio::empty();
        while decoder.receive_frame(&mut frame).is_ok() {
            let time = frame.timestamp().ok_or(ffmpeg_next::Error::InvalidData)?;
            let start = time.rescale(time_base, Rational(1, SAMPLE_RATE as i32));
            samples.extend((start..).zip(frame.plane::<f32>(0).iter().copied()));
        }
    }
}
