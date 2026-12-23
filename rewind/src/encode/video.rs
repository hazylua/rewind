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
use crate::ffi::d3d::{
    self, Gpu, Nv12Converter, Nv12Planes, Nv12Readback, SharedTextures, Texture,
};
use crate::ffi::ffmpeg::HardwareFrames;
use crate::messages::message;

pub const TIME_BASE: Rational = Rational(1, Ticks::PER_SECOND as i32);

#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("{}", message!("encoder.noneWorks", failures = .0.join("; ")))]
    NoEncoder(Vec<String>),
    #[error("{}", message!("encoder.noZeroCopy", adapter = .0))]
    NoZeroCopyEncoder(String),
    #[error("{}", message!("encoder.noPicture"))]
    NothingEncoded,
    #[error("{}", message!("encoder.failed", error = .0))]
    Ffmpeg(#[from] ffmpeg_next::Error),
    #[error(transparent)]
    Direct3D(#[from] d3d::Error),
}

#[derive(Clone, Copy, Debug)]
pub struct VideoFormat {
    pub size: Size,
    pub refresh_rate: u32,
}

pub struct VideoEncoder {
    stream: PacketStream,
    pub kind: EncoderKind,
    pub hand_off: HandOff,
    format: VideoFormat,
    settings: Settings,
    converter: Nv12Converter,
    frames: FrameSource,
    gpu: Gpu,
}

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

pub struct FrameEncoder {
    stream: PacketStream,
}

impl FrameEncoder {
    pub fn open(
        kind: EncoderKind,
        format: VideoFormat,
        settings: &Settings,
    ) -> Result<Self, ffmpeg_next::Error> {
        let encoder = open_encoder(kind, format, settings, None)?;
        Ok(Self { stream: PacketStream { encoder, finished: VecDeque::new() } })
    }

    pub fn parameters(&self) -> codec::Parameters {
        codec::Parameters::from(&self.stream.encoder)
    }

    pub fn send(
        &mut self,
        mut frame: frame::Video,
        keyframe: bool,
    ) -> Result<(), ffmpeg_next::Error> {
        frame.set_kind(if keyframe { picture::Type::I } else { picture::Type::None });
        self.stream.send(&frame)
    }

    pub fn finish(&mut self) -> Result<(), ffmpeg_next::Error> {
        self.stream.end()
    }

    pub fn receive(&mut self) -> Result<Option<Packet>, ffmpeg_next::Error> {
        self.stream.receive()
    }
}

enum FrameSource {
    Cpu(Nv12Readback),
    Gpu(HardwareFrames, SharedTextures),
}

const FASTEST_SOFTWARE: u32 = 120;

const UNFORCED_KEYFRAME_SECONDS: u32 = 10;

const POLL: Duration = Duration::from_micros(200);
const TRY_AGAIN: ffmpeg_next::Error =
    ffmpeg_next::Error::Other { errno: ffmpeg_next::error::EAGAIN };

impl VideoEncoder {
    pub(crate) fn open(
        gpu: &Gpu,
        captured: VideoFormat,
        settings: &Settings,
        require_zero_copy: bool,
    ) -> Result<Self, EncodeError> {
        let mut candidates = candidates(gpu.vendor);
        if require_zero_copy {
            candidates.retain(|(_, hand_off)| *hand_off == HandOff::ZeroCopy);
            if candidates.is_empty() {
                return Err(EncodeError::NoZeroCopyEncoder(gpu.adapter_name.clone()));
            }
        }

        let mut failures = Vec::new();
        for (kind, hand_off) in candidates {
            let name = kind.ffmpeg_name(settings.codec);
            match Self::open_one(gpu, captured, settings, kind, hand_off) {
                Ok(encoder) => {
                    let (size, luid) = (encoder.format.size, format!("{:#x}", gpu.luid));
                    let adapter = &gpu.adapter_name;
                    tracing::info!(name, ?hand_off, ?size, adapter, luid, "opened the encoder");
                    return Ok(encoder);
                }
                Err(error) => {
                    tracing::warn!(name, ?hand_off, %error, "this encoder doesn't work");
                    failures.push(format!("{name} ({error})"));
                }
            }
        }
        Err(EncodeError::NoEncoder(failures))
    }

    pub(super) fn open_one(
        gpu: &Gpu,
        captured: VideoFormat,
        settings: &Settings,
        kind: EncoderKind,
        hand_off: HandOff,
    ) -> Result<Self, EncodeError> {
        let size = encoded_size(captured.size, settings.output_scale);
        let format = VideoFormat { size, ..captured };
        let converter = Nv12Converter::new(gpu, size)?;
        let (stream, frames) = start(gpu, &converter, format, settings, kind, hand_off)?;
        let (gpu, settings) = (gpu.clone(), settings.clone());
        let mut encoder = Self { stream, kind, hand_off, format, settings, converter, frames, gpu };
        encoder.try_out()?;
        Ok(encoder)
    }

    fn try_out(&mut self) -> Result<(), EncodeError> {
        let blank = d3d::create_bgra_texture(&self.gpu, self.format.size)?;
        self.send(&blank, FrameTiming { pts: Ticks(0), keyframe: true, adjusted: false })?;
        self.finish()?;
        if !self.receive()?.is_some_and(|packet| packet.is_key()) {
            return Err(EncodeError::NothingEncoded);
        }
        self.reopen()
    }

    pub(crate) fn reopen(&mut self) -> Result<(), EncodeError> {
        let Self { gpu, converter, settings, kind, hand_off, format, .. } = &*self;
        (self.stream, self.frames) = start(gpu, converter, *format, settings, *kind, *hand_off)?;
        Ok(())
    }

    pub fn context(&self) -> &codec::Context {
        self.stream.encoder.as_ref()
    }

    pub fn parameters(&self) -> codec::Parameters {
        codec::Parameters::from(&self.stream.encoder)
    }

    pub(crate) fn send(
        &mut self,
        texture: &Texture,
        timing: FrameTiming,
    ) -> Result<(), EncodeError> {
        let placement = place(texture.size, self.format.size);
        let mut frame = match &mut self.frames {
            FrameSource::Cpu(readback) => {
                self.converter.convert_to_memory(texture, placement, readback, |planes| {
                    to_frame(self.format.size, &planes)
                })?
            }
            FrameSource::Gpu(pool, textures) => {
                let (frame, target) = pool.next_frame()?;
                self.converter.convert(texture, placement, textures.open(&self.gpu, &target)?)?;
                frame
            }
        };
        frame.set_pts(Some(timing.pts.0));
        frame.set_kind(if timing.keyframe { picture::Type::I } else { picture::Type::None });
        Ok(self.stream.send(&frame)?)
    }

    pub fn finish(&mut self) -> Result<(), EncodeError> {
        Ok(self.stream.end()?)
    }

    pub fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        Ok(self.stream.receive()?)
    }
}

fn start(
    gpu: &Gpu,
    converter: &Nv12Converter,
    format: VideoFormat,
    settings: &Settings,
    kind: EncoderKind,
    hand_off: HandOff,
) -> Result<(PacketStream, FrameSource), EncodeError> {
    let frames = frame_source(gpu, converter, format.size, hand_off)?;
    let pool = match &frames {
        FrameSource::Cpu(_) => None,
        FrameSource::Gpu(pool, _) => Some(pool),
    };
    let encoder = open_encoder(kind, format, settings, pool)?;
    Ok((PacketStream { encoder, finished: VecDeque::new() }, frames))
}

fn frame_source(
    gpu: &Gpu,
    converter: &Nv12Converter,
    size: Size,
    hand_off: HandOff,
) -> Result<FrameSource, EncodeError> {
    Ok(match hand_off {
        HandOff::CpuCopy => FrameSource::Cpu(converter.create_readback()?),
        HandOff::ZeroCopy => {
            FrameSource::Gpu(HardwareFrames::new(gpu, size)?, SharedTextures::default())
        }
    })
}

fn open_encoder(
    kind: EncoderKind,
    format: VideoFormat,
    settings: &Settings,
    pool: Option<&HardwareFrames>,
) -> Result<encoder::video::Encoder, ffmpeg_next::Error> {
    let codec = encoder::find_by_name(kind.ffmpeg_name(settings.codec))
        .ok_or(ffmpeg_next::Error::EncoderNotFound)?;
    let mut video = codec::Context::new_with_codec(codec).encoder().video()?;
    video.set_width(format.size.width);
    video.set_height(format.size.height);
    video.set_format(format::Pixel::NV12);
    video.set_time_base(TIME_BASE);
    let recorded = settings.frame_rate(format.refresh_rate);
    let rate = match kind {
        EncoderKind::MediaFoundation => recorded.min(FASTEST_SOFTWARE),
        _ => recorded,
    };
    video.set_frame_rate(Some(Rational(rate as i32, 1)));
    video.set_gop(format.refresh_rate * UNFORCED_KEYFRAME_SECONDS);
    video.set_max_b_frames(0);
    video.set_colorspace(color::Space::BT709);
    video.set_color_primaries(color::Primaries::BT709);
    video.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
    video.set_color_range(color::Range::MPEG);
    video.set_flags(codec::Flags::GLOBAL_HEADER);
    if kind == EncoderKind::Qsv {
        video.set_global_quality(qsv_quality(settings.quality));
    } else {
        let limit = settings.max_bitrate(format.size, format.refresh_rate) as usize;
        video.set_bit_rate(limit);
        video.set_max_bit_rate(limit);
    }
    if let Some(pool) = pool {
        pool.attach(&mut video)?;
    }

    let mut dictionary = Dictionary::new();
    for (key, value) in options(kind, settings.codec, settings.quality) {
        dictionary.set(key, value);
    }
    video.open_as_with(codec, dictionary)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_software_encoder_opens_for_fast_monitors() {
        for refresh_rate in [30, 144, 240, 500] {
            let format = VideoFormat { size: Size { width: 1920, height: 1080 }, refresh_rate };
            let encoder =
                FrameEncoder::open(EncoderKind::MediaFoundation, format, &Settings::default());
            assert!(encoder.is_ok(), "{refresh_rate}");
        }
    }
}
