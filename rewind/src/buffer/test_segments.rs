//! Short segments with known pictures, for tests.

use std::path::Path;

use ffmpeg_next::codec::{self, encoder};
use ffmpeg_next::{Packet, Rational, format, frame, picture};
use rewind_core::cutter::{Cutter, EncodedFrame};
use rewind_core::index::SegmentIndex;
use rewind_core::ring::Segment;
use rewind_core::time::Ticks;

use crate::encode::{AudioEncoder, SegmentWriter, TIME_BASE};

/// Five seconds of video at uneven times with a keyframe every half second,
/// as the encoder returns it. Uses Windows' software encoder, so that the test
/// runs without a GPU.
pub fn encode_video() -> (encoder::video::Encoder, Vec<Packet>) {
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
pub fn write_segments(
    folder: &Path,
    video: &encoder::video::Encoder,
    audio: &mut AudioEncoder,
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
        if let Some(index) = cutter.push(EncodedFrame { at, keyframe, repeat: false, cut: false }) {
            let mut writer = writer.take().unwrap();
            for (sample, packet) in sound_before(audio, index.end) {
                writer.write_audio(sample, packet).unwrap();
            }
            count = close(writer, index);
        }
        let path = folder.join(format!("segment-{count:08}.ts"));
        let writer = writer.get_or_insert_with(|| {
            SegmentWriter::create(&path, video.as_ref(), audio.context()).unwrap()
        });
        for (sample, packet) in sound_before(audio, at) {
            writer.write_audio(sample, packet).unwrap();
        }
        writer.write_video(packet).unwrap();
    }
    close(writer.unwrap(), cutter.finish().unwrap());
    segments
}

/// Silent where no sound was added.
fn sound_before(audio: &mut AudioEncoder, time: Ticks) -> Vec<(i64, Packet)> {
    audio.fill_to(time + Ticks::from_millis(60)).unwrap();
    audio.take_before(time)
}
