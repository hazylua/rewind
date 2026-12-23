use rewind_core::settings::{Codec, Quality};

use crate::ffi::d3d::Vendor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderKind {
    Nvenc,
    Amf,
    Qsv,
    MediaFoundation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandOff {
    CpuCopy,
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

pub fn options(
    kind: EncoderKind,
    codec: Codec,
    quality: Quality,
) -> Vec<(&'static str, &'static str)> {
    let mut options = match kind {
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
    };
    if codec == Codec::H264 && matches!(kind, EncoderKind::Nvenc | EncoderKind::Amf) {
        options.push(("profile", "high"));
    }
    options
}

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
