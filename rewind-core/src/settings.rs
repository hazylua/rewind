use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::placement::Size;
use crate::time::Ticks;

/// Everything the user can configure. Missing fields take their defaults, and
/// unknown ones are rejected, so a typo doesn't silently do nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub buffer_seconds: u32,
    pub frame_rate_cap: FrameRateCap,
    pub quality: Quality,
    /// Replaces the bitrate limit that comes with `quality`.
    pub custom_bitrate_mbps: Option<u32>,
    pub keyframe_interval_ms: u32,
    pub output_scale: OutputScale,
    pub codec: Codec,
    /// `None` means the app's own folder.
    pub buffer_folder: Option<PathBuf>,
    pub clips_folder: Option<PathBuf>,
    /// `None` means twice the estimated size of the buffer.
    pub max_disk_gb: Option<u32>,
    pub hotkey_save_seconds: u32,
    pub save_hotkey: String,
    pub audio: bool,
    pub capture_cursor: bool,
    /// Part of a graphics adapter's name. A name, because the LUID changes when
    /// Windows restarts. `None` means the adapter driving the captured monitor.
    pub capture_adapter: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameRateCap {
    #[default]
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "120")]
    Fps120,
    #[serde(rename = "60")]
    Fps60,
    #[serde(rename = "30")]
    Fps30,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Low,
    Medium,
    #[default]
    High,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutputScale {
    #[default]
    Full,
    ThreeQuarters,
    Half,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    #[default]
    H264,
    Hevc,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InvalidSetting {
    #[error("{name} must be between {min} and {max}, but it is {value}")]
    OutOfRange { name: &'static str, min: u32, max: u32, value: u32 },
    #[error("{name} can't be empty")]
    Empty { name: &'static str },
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            buffer_seconds: 300,
            frame_rate_cap: FrameRateCap::default(),
            quality: Quality::default(),
            custom_bitrate_mbps: None,
            keyframe_interval_ms: 1000,
            output_scale: OutputScale::default(),
            codec: Codec::default(),
            buffer_folder: None,
            clips_folder: None,
            max_disk_gb: None,
            hotkey_save_seconds: 60,
            save_hotkey: "Ctrl+Alt+F10".to_owned(),
            audio: true,
            capture_cursor: false,
            capture_adapter: None,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), InvalidSetting> {
        in_range("buffer_seconds", 30, 1800, self.buffer_seconds)?;
        in_range("keyframe_interval_ms", 500, 2000, self.keyframe_interval_ms)?;
        in_range("hotkey_save_seconds", 1, 1800, self.hotkey_save_seconds)?;
        if let Some(value) = self.custom_bitrate_mbps {
            in_range("custom_bitrate_mbps", 1, 500, value)?;
        }
        if let Some(value) = self.max_disk_gb {
            in_range("max_disk_gb", 1, 10_000, value)?;
        }
        if self.save_hotkey.trim().is_empty() {
            return Err(InvalidSetting::Empty { name: "save_hotkey" });
        }
        // An empty name would match every adapter.
        if self.capture_adapter.as_deref().is_some_and(|name| name.trim().is_empty()) {
            return Err(InvalidSetting::Empty { name: "capture_adapter" });
        }
        Ok(())
    }

    pub fn keyframe_interval(&self) -> Ticks {
        Ticks::from_millis(i64::from(self.keyframe_interval_ms))
    }

    /// The most the encoder may spend, in bits per second. Constant quality
    /// usually stays well below it.
    pub fn max_bitrate(&self, encoded: Size) -> u64 {
        if let Some(megabits) = self.custom_bitrate_mbps {
            return u64::from(megabits) * 1_000_000;
        }
        let millibits_per_pixel = match self.quality {
            Quality::Low => 80,
            Quality::Medium => 140,
            Quality::High => 240,
        };
        let pixels = u64::from(encoded.width) * u64::from(encoded.height);
        // The limit is sized for 60 frames per second at any refresh rate: faster
        // capture has smaller differences between frames.
        (pixels * 60 * millibits_per_pixel / 1000).max(2_000_000)
    }

    /// The most the whole buffer can take on disk, with sound.
    pub fn estimated_bytes(&self, encoded: Size) -> u64 {
        const SOUND: u64 = 160_000;
        (self.max_bitrate(encoded) + SOUND) / 8 * u64::from(self.buffer_seconds)
    }

    /// The disk cap. Without a setting it leaves room for as much again in pinned
    /// segments.
    pub fn max_disk_bytes(&self, encoded: Size) -> u64 {
        match self.max_disk_gb {
            Some(gigabytes) => u64::from(gigabytes) * 1_000_000_000,
            None => self.estimated_bytes(encoded) * 2,
        }
    }
}

impl FrameRateCap {
    pub fn frames_per_second(self) -> Option<u32> {
        match self {
            Self::Off => None,
            Self::Fps120 => Some(120),
            Self::Fps60 => Some(60),
            Self::Fps30 => Some(30),
        }
    }
}

impl OutputScale {
    pub fn percent(self) -> u32 {
        match self {
            Self::Full => 100,
            Self::ThreeQuarters => 75,
            Self::Half => 50,
        }
    }
}

fn in_range(name: &'static str, min: u32, max: u32, value: u32) -> Result<(), InvalidSetting> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(InvalidSetting::OutOfRange { name, min, max, value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_HD: Size = Size { width: 1920, height: 1080 };

    #[test]
    fn defaults_are_valid() {
        assert_eq!(Settings::default().validate(), Ok(()));
    }

    #[test]
    fn the_disk_cap_defaults_to_twice_the_largest_buffer() {
        let mut settings =
            Settings { custom_bitrate_mbps: Some(40), buffer_seconds: 100, ..Settings::default() };
        assert_eq!(settings.estimated_bytes(FULL_HD), 502_000_000);
        assert_eq!(settings.max_disk_bytes(FULL_HD), 1_004_000_000);
        settings.max_disk_gb = Some(3);
        assert_eq!(settings.max_disk_bytes(FULL_HD), 3_000_000_000);
    }

    #[test]
    fn accepts_the_ends_of_each_range() {
        for (buffer_seconds, keyframe_interval_ms) in [(30, 500), (1800, 2000)] {
            let settings = Settings { buffer_seconds, keyframe_interval_ms, ..Settings::default() };
            assert_eq!(settings.validate(), Ok(()));
        }
    }

    #[test]
    fn rejects_values_outside_their_range() {
        let too_short = Settings { buffer_seconds: 29, ..Settings::default() };
        assert_eq!(
            too_short.validate(),
            Err(InvalidSetting::OutOfRange {
                name: "buffer_seconds",
                min: 30,
                max: 1800,
                value: 29
            })
        );
        let no_bitrate = Settings { custom_bitrate_mbps: Some(0), ..Settings::default() };
        assert!(no_bitrate.validate().is_err());
    }

    #[test]
    fn rejects_blank_names() {
        let hotkey = Settings { save_hotkey: " ".to_owned(), ..Settings::default() };
        assert_eq!(hotkey.validate(), Err(InvalidSetting::Empty { name: "save_hotkey" }));
        let adapter = Settings { capture_adapter: Some(String::new()), ..Settings::default() };
        assert_eq!(adapter.validate(), Err(InvalidSetting::Empty { name: "capture_adapter" }));
    }

    #[test]
    fn bitrate_limit_follows_quality_and_size() {
        let limit = |quality, size| Settings { quality, ..Settings::default() }.max_bitrate(size);
        assert_eq!(limit(Quality::High, FULL_HD), 29_859_840);
        assert!(limit(Quality::Low, FULL_HD) < limit(Quality::Medium, FULL_HD));
        assert_eq!(limit(Quality::Low, Size { width: 160, height: 120 }), 2_000_000);
    }

    #[test]
    fn custom_bitrate_replaces_the_preset_limit() {
        let settings = Settings { custom_bitrate_mbps: Some(50), ..Settings::default() };
        assert_eq!(settings.max_bitrate(FULL_HD), 50_000_000);
    }
}
