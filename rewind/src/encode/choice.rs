use rewind_core::settings::{Codec, Quality};

use crate::ffi::d3d::Vendor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderKind {
    Nvenc,
    Amf,
    Qsv,
    /// Windows' own encoder, in software.
    MediaFoundation,
}

/// How a frame gets from the GPU to the encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandOff {
    /// Through CPU memory. Works with every encoder.
    CpuCopy,
    /// As a D3D11 texture, on the adapter that captured it.
    ZeroCopy,
}

impl EncoderKind {
    pub fn ffmpeg_name(self, codec: Codec) -> &'static str {
        match (self, codec) {
            (Self::Nvenc, Codec::H264) => "h264_nvenc",
            (Self::Nvenc, Codec::Hevc) => "hevc_nvenc",
            (Self::Amf, Codec::H264) => "h264_amf",
            (Self::Amf, Codec::Hevc) => "hevc_amf",
            (Self::Qsv, Codec::H264) => "h264_qsv",
            (Self::Qsv, Codec::Hevc) => "hevc_qsv",
            (Self::MediaFoundation, Codec::H264) => "h264_mf",
            (Self::MediaFoundation, Codec::Hevc) => "hevc_mf",
        }
    }
}

/// Encoders to try, in order. The adapter's own comes first and takes frames as
/// textures, because uploading them from CPU memory waits for a busy GPU. Then
/// come other vendors' encoders, which may sit on a second adapter, and software.
/// QSV can't take D3D11 textures without a device of its own.
pub fn candidates(vendor: Vendor) -> Vec<(EncoderKind, HandOff)> {
    let own = match vendor {
        Vendor::Nvidia => Some(EncoderKind::Nvenc),
        Vendor::Amd => Some(EncoderKind::Amf),
        Vendor::Intel => Some(EncoderKind::Qsv),
        Vendor::Other => None,
    };
    let zero_copy = own.filter(|kind| *kind != EncoderKind::Qsv);
    let hardware = [EncoderKind::Nvenc, EncoderKind::Amf, EncoderKind::Qsv];
    let through_cpu = own
        .into_iter()
        .chain(hardware.into_iter().filter(|kind| Some(*kind) != own))
        .chain([EncoderKind::MediaFoundation]);
    zero_copy
        .map(|kind| (kind, HandOff::ZeroCopy))
        .into_iter()
        .chain(through_cpu.map(|kind| (kind, HandOff::CpuCopy)))
        .collect()
}

/// FFmpeg options for constant quality, with requested keyframes that start a
/// closed group. The encoder must never skip a frame to save bits.
pub fn options(
    kind: EncoderKind,
    codec: Codec,
    quality: Quality,
) -> Vec<(&'static str, &'static str)> {
    match kind {
        EncoderKind::Nvenc => vec![
            ("preset", "p4"),
            ("tune", "hq"),
            ("rc", "vbr"),
            ("cq", by_quality(quality, ["30", "25", "20"])),
            ("forced-idr", "1"),
        ],
        EncoderKind::Amf => {
            let skip_frames = match codec {
                Codec::H264 => "frame_skipping",
                Codec::Hevc => "skip_frame",
            };
            vec![
                ("usage", "transcoding"),
                ("quality", "balanced"),
                // Constant quality below the maximum bitrate. AMF's own mode for
                // that, QVBR, analyses every frame on the graphics queue, where
                // it waits for the game.
                ("rc", "vbr_peak"),
                ("qmin", by_quality(quality, ["30", "25", "20"])),
                ("forced_idr", "1"),
                (skip_frames, "0"),
            ]
        }
        EncoderKind::Qsv => vec![("preset", "medium"), ("forced_idr", "1")],
        EncoderKind::MediaFoundation => {
            vec![("rate_control", "quality"), ("quality", by_quality(quality, ["55", "70", "85"]))]
        }
    }
}

/// QSV takes its constant-quality level from the codec context, not an option.
pub fn qsv_quality(quality: Quality) -> i32 {
    by_quality(quality, [30, 25, 20])
}

fn by_quality<T>(quality: Quality, [low, medium, high]: [T; 3]) -> T {
    match quality {
        Quality::Low => low,
        Quality::Medium => medium,
        Quality::High => high,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tries_the_adapters_own_encoder_first_and_software_last() {
        use EncoderKind::{Amf, MediaFoundation, Nvenc, Qsv};
        use HandOff::{CpuCopy, ZeroCopy};
        assert_eq!(
            candidates(Vendor::Amd),
            [
                (Amf, ZeroCopy),
                (Amf, CpuCopy),
                (Nvenc, CpuCopy),
                (Qsv, CpuCopy),
                (MediaFoundation, CpuCopy)
            ]
        );
    }

    #[test]
    fn unknown_adapters_still_reach_every_encoder_once() {
        assert_eq!(candidates(Vendor::Other).len(), 4);
    }

    #[test]
    fn only_the_adapters_own_encoder_gets_textures() {
        let zero_copy = |vendor| {
            let mut found = candidates(vendor);
            found.retain(|(_, hand_off)| *hand_off == HandOff::ZeroCopy);
            found
        };
        assert_eq!(zero_copy(Vendor::Nvidia), [(EncoderKind::Nvenc, HandOff::ZeroCopy)]);
        assert_eq!(zero_copy(Vendor::Intel), []);
        assert_eq!(zero_copy(Vendor::Other), []);
    }
}
