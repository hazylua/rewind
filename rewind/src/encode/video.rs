use std::collections::VecDeque;
use std::thread;
use std::time::Duration;

use ffmpeg_next::codec::{self, encoder};
use ffmpeg_next::util::{color, picture};
use ffmpeg_next::{Dictionary, Packet, Rational, format, frame};
use rewind_core::placement::{Size, encoded_size, place};
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;
use rewind_core::timing::FrameTiming;

use super::choice::{EncoderKind, HandOff, candidates, options, qsv_quality};
use crate::ffi::d3d::{self, Gpu, Nv12Converter, Nv12Planes, Nv12Readback, Texture};
use crate::ffi::ffmpeg::HardwareFrames;

/// Capture times are in 100 ns units, and so is the encoded stream.
pub const TIME_BASE: Rational = Rational(1, Ticks::PER_SECOND as i32);

#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("no video encoder works on this PC. Tried: {}", .0.join("; "))]
    NoEncoder(Vec<String>),
    #[error("captured textures can't go straight to an encoder on {0}")]
    NoZeroCopyEncoder(String),
    #[error("the video encoder failed: {0}")]
    Ffmpeg(#[from] ffmpeg_next::Error),
    #[error(transparent)]
    Direct3D(#[from] d3d::Error),
}

#[derive(Clone, Copy, Debug)]
pub struct VideoFormat {
    pub size: Size,
    /// The monitor's refresh rate. A hint for rate control: frames keep their
    /// own times.
    pub refresh_rate: u32,
}

/// Converts captured textures and encodes them.
pub struct VideoEncoder {
    stream: PacketStream,
    pub kind: EncoderKind,
    size: Size,
    converter: Nv12Converter,
    frames: FrameSource,
    gpu: Gpu,
}

/// An open FFmpeg encoder and the packets it has finished.
struct PacketStream {
    encoder: encoder::video::Encoder,
    finished: VecDeque<Packet>,
}

impl PacketStream {
    fn send(&mut self, frame: &frame::Video) -> Result<(), ffmpeg_next::Error> {
        self.until_accepted(|encoder| encoder.send_frame(frame))
    }

    fn end(&mut self) -> Result<(), ffmpeg_next::Error> {
        self.until_accepted(|encoder| encoder.send_eof())
    }

    /// A full encoder refuses frames, and the end of the stream too, until
    /// packets are taken out. This takes them out and tries again.
    fn until_accepted(
        &mut self,
        send: impl Fn(&mut encoder::video::Encoder) -> Result<(), ffmpeg_next::Error>,
    ) -> Result<(), ffmpeg_next::Error> {
        loop {
            match send(&mut self.encoder) {
                Err(TRY_AGAIN) => match self.receive_from_encoder()? {
                    Some(packet) => self.finished.push_back(packet),
                    None => thread::sleep(POLL),
                },
                result => return result,
            }
        }
    }

    fn receive(&mut self) -> Result<Option<Packet>, ffmpeg_next::Error> {
        match self.finished.pop_front() {
            Some(packet) => Ok(Some(packet)),
            None => self.receive_from_encoder(),
        }
    }

    fn receive_from_encoder(&mut self) -> Result<Option<Packet>, ffmpeg_next::Error> {
        let mut packet = Packet::empty();
        match self.encoder.receive_packet(&mut packet) {
            Ok(()) => Ok(Some(packet)),
            Err(TRY_AGAIN | ffmpeg_next::Error::Eof) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

enum FrameSource {
    Cpu(ReadbackQueue),
    Gpu(HardwareFrames),
}

/// Frames on their way from the GPU to the CPU. On a GPU that a game keeps busy
/// each takes tens of milliseconds, so several have to be under way at once.
struct ReadbackQueue {
    converted: Texture,
    free: Vec<Nv12Readback>,
    /// Oldest first.
    pending: VecDeque<(Nv12Readback, FrameTiming)>,
}

const READBACKS: usize = 16;
/// How long to wait before asking the GPU or the encoder again.
const POLL: Duration = Duration::from_micros(200);
const TRY_AGAIN: ffmpeg_next::Error =
    ffmpeg_next::Error::Other { errno: ffmpeg_next::error::EAGAIN };

impl ReadbackQueue {
    fn new(gpu: &Gpu, size: Size) -> Result<Self, d3d::Error> {
        let free =
            (0..READBACKS).map(|_| Nv12Readback::new(gpu, size)).collect::<Result<_, _>>()?;
        Ok(Self { converted: gpu.create_nv12_texture(size)?, free, pending: VecDeque::new() })
    }

    /// Queues the readback of the frame in `converted`. The next frame can be
    /// converted into it at once: the GPU keeps the order of its commands.
    fn start(&mut self, mut readback: Nv12Readback, timing: FrameTiming) {
        readback.start(&self.converted);
        self.pending.push_back((readback, timing));
    }

    /// Takes out the oldest frame if it has arrived.
    fn try_take(&mut self, size: Size) -> Result<Option<frame::Video>, d3d::Error> {
        let Some((mut readback, timing)) = self.pending.pop_front() else { return Ok(None) };
        let pixels = readback.try_read(|planes| to_frame(size, &planes))?;
        match pixels {
            Some(mut frame) => {
                set_timing(&mut frame, timing);
                self.free.push(readback);
                Ok(Some(frame))
            }
            None => {
                self.pending.push_front((readback, timing));
                Ok(None)
            }
        }
    }
}

impl VideoEncoder {
    /// Opens the first encoder that works for this adapter and hand-off.
    pub(crate) fn open(
        gpu: &Gpu,
        captured: VideoFormat,
        settings: &Settings,
        hand_off: HandOff,
    ) -> Result<Self, EncodeError> {
        let size = encoded_size(captured.size, settings.output_scale);
        let format = VideoFormat { size, ..captured };
        let kinds = candidates(gpu.vendor, hand_off);
        if kinds.is_empty() {
            return Err(EncodeError::NoZeroCopyEncoder(gpu.adapter_name.clone()));
        }

        let converter = Nv12Converter::new(gpu, captured.size, size)?;
        let frames = match hand_off {
            HandOff::CpuCopy => FrameSource::Cpu(ReadbackQueue::new(gpu, size)?),
            HandOff::ZeroCopy => FrameSource::Gpu(HardwareFrames::new(gpu, size)?),
        };
        let mut failures = Vec::new();
        for kind in kinds {
            let name = kind.ffmpeg_name(settings.codec);
            match open_encoder(kind, format, settings, &frames) {
                Ok(encoder) => {
                    let luid = format!("{:#x}", gpu.luid);
                    let adapter = &gpu.adapter_name;
                    tracing::info!(name, ?hand_off, ?size, adapter, luid, "opened the encoder");
                    let stream = PacketStream { encoder, finished: VecDeque::new() };
                    return Ok(Self { stream, kind, size, converter, frames, gpu: gpu.clone() });
                }
                Err(error) => {
                    tracing::warn!(name, %error, "can't open this encoder");
                    failures.push(format!("{name} ({error})"));
                }
            }
        }
        Err(EncodeError::NoEncoder(failures))
    }

    /// The open codec context, for the muxer to copy its parameters from.
    pub fn context(&self) -> &codec::Context {
        self.stream.encoder.as_ref()
    }

    /// Queues a frame. `texture` can be reused as soon as this returns.
    pub(crate) fn send(
        &mut self,
        texture: &Texture,
        timing: FrameTiming,
    ) -> Result<(), EncodeError> {
        if self.converter.source_size() != texture.size {
            self.converter = Nv12Converter::new(&self.gpu, texture.size, self.size)?;
        }
        let placement = place(texture.size, self.size);
        match &mut self.frames {
            FrameSource::Cpu(queue) => {
                while let Some(frame) = queue.try_take(self.size)? {
                    self.stream.send(&frame)?;
                }
                let readback = loop {
                    if let Some(readback) = queue.free.pop() {
                        break readback;
                    }
                    match queue.try_take(self.size)? {
                        Some(frame) => self.stream.send(&frame)?,
                        None => thread::sleep(POLL),
                    }
                };
                self.converter.convert(texture, placement, &queue.converted)?;
                queue.start(readback, timing);
            }
            FrameSource::Gpu(pool) => {
                let (mut frame, target) = pool.next_frame()?;
                self.converter.convert(texture, placement, &target)?;
                set_timing(&mut frame, timing);
                self.stream.send(&frame)?;
            }
        }
        Ok(())
    }

    /// Encodes the frames still on their way and tells the encoder that no more
    /// follow, so it releases what it holds.
    pub fn finish(&mut self) -> Result<(), EncodeError> {
        if let FrameSource::Cpu(queue) = &mut self.frames {
            while !queue.pending.is_empty() {
                match queue.try_take(self.size)? {
                    Some(frame) => self.stream.send(&frame)?,
                    None => thread::sleep(POLL),
                }
            }
        }
        Ok(self.stream.end()?)
    }

    /// The next finished packet. `None` means it needs more frames, or that it
    /// has returned everything after `finish`.
    pub fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        Ok(self.stream.receive()?)
    }
}

fn open_encoder(
    kind: EncoderKind,
    format: VideoFormat,
    settings: &Settings,
    frames: &FrameSource,
) -> Result<encoder::video::Encoder, ffmpeg_next::Error> {
    let codec = encoder::find_by_name(kind.ffmpeg_name(settings.codec))
        .ok_or(ffmpeg_next::Error::EncoderNotFound)?;
    let mut video = codec::Context::new_with_codec(codec).encoder().video()?;
    video.set_width(format.size.width);
    video.set_height(format.size.height);
    video.set_format(format::Pixel::NV12);
    video.set_time_base(TIME_BASE);
    video.set_frame_rate(Some(Rational(format.refresh_rate as i32, 1)));
    // Keyframes are requested by time. A long group size keeps the encoder from
    // adding its own in between.
    video.set_gop(format.refresh_rate * 10);
    video.set_max_b_frames(0);
    video.set_colorspace(color::Space::BT709);
    video.set_color_primaries(color::Primaries::BT709);
    video.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
    video.set_color_range(color::Range::MPEG);
    // MP4 keeps the parameter sets in its header.
    video.set_flags(codec::Flags::GLOBAL_HEADER);
    if kind == EncoderKind::Qsv {
        // A maximum bitrate would turn QSV's constant-quality mode off.
        video.set_global_quality(qsv_quality(settings.quality));
    } else {
        let limit = settings.max_bitrate(format.size) as usize;
        video.set_bit_rate(limit);
        video.set_max_bit_rate(limit);
    }
    if let FrameSource::Gpu(pool) = frames {
        pool.attach(&mut video)?;
    }

    let mut dictionary = Dictionary::new();
    for (key, value) in options(kind, settings.codec, settings.quality) {
        dictionary.set(key, value);
    }
    video.open_as_with(codec, dictionary)
}

fn set_timing(frame: &mut frame::Video, timing: FrameTiming) {
    frame.set_pts(Some(timing.pts.0));
    frame.set_kind(if timing.keyframe { picture::Type::I } else { picture::Type::None });
}

fn to_frame(size: Size, planes: &Nv12Planes) -> frame::Video {
    let mut frame = frame::Video::new(format::Pixel::NV12, size.width, size.height);
    let row_bytes = size.width as usize;
    for (index, pixels) in [planes.luma, planes.chroma].into_iter().enumerate() {
        let stride = frame.stride(index);
        let rows = frame.data_mut(index).chunks_mut(stride).zip(pixels.chunks(planes.stride));
        for (to, from) in rows {
            to[..row_bytes].copy_from_slice(&from[..row_bytes]);
        }
    }
    frame
}
