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
    encoder: encoder::video::Encoder,
    pub kind: EncoderKind,
    size: Size,
    converter: Nv12Converter,
    frames: FrameSource,
    gpu: Gpu,
}

enum FrameSource {
    Cpu(Nv12Readback),
    Gpu(HardwareFrames),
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
            HandOff::CpuCopy => FrameSource::Cpu(Nv12Readback::new(gpu, size)?),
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
                    return Ok(Self { encoder, kind, size, converter, frames, gpu: gpu.clone() });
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
        self.encoder.as_ref()
    }

    pub(crate) fn send(
        &mut self,
        texture: &Texture,
        timing: FrameTiming,
    ) -> Result<(), EncodeError> {
        if self.converter.source_size() != texture.size {
            self.converter = Nv12Converter::new(&self.gpu, texture.size, self.size)?;
        }
        let placement = place(texture.size, self.size);
        let mut frame = match &mut self.frames {
            FrameSource::Cpu(readback) => {
                self.converter.convert(texture, placement, &readback.target)?;
                let mut frame =
                    frame::Video::new(format::Pixel::NV12, self.size.width, self.size.height);
                readback.read(|planes| fill(&mut frame, &planes))?;
                frame
            }
            FrameSource::Gpu(pool) => {
                let (frame, target) = pool.next_frame()?;
                self.converter.convert(texture, placement, &target)?;
                frame
            }
        };
        frame.set_pts(Some(timing.pts.0));
        frame.set_kind(if timing.keyframe { picture::Type::I } else { picture::Type::None });
        Ok(self.encoder.send_frame(&frame)?)
    }

    /// Tells the encoder that no more frames follow, so it releases what it holds.
    pub fn finish(&mut self) -> Result<(), EncodeError> {
        Ok(self.encoder.send_eof()?)
    }

    /// The next finished packet. `None` means it needs more frames, or that it
    /// has returned everything after `finish`.
    pub fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        let mut packet = Packet::empty();
        match self.encoder.receive_packet(&mut packet) {
            Ok(()) => Ok(Some(packet)),
            Err(
                ffmpeg_next::Error::Eof
                | ffmpeg_next::Error::Other { errno: ffmpeg_next::error::EAGAIN },
            ) => Ok(None),
            Err(error) => Err(error.into()),
        }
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

fn fill(frame: &mut frame::Video, planes: &Nv12Planes) {
    let row_bytes = frame.width() as usize;
    for (index, pixels) in [planes.luma, planes.chroma].into_iter().enumerate() {
        let stride = frame.stride(index);
        let rows = frame.data_mut(index).chunks_mut(stride).zip(pixels.chunks(planes.stride));
        for (to, from) in rows {
            to[..row_bytes].copy_from_slice(&from[..row_bytes]);
        }
    }
}
