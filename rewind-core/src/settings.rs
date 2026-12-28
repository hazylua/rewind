use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::placement::Size;
use crate::time::Ticks;

const SLOWEST_BUDGETED_RATE: u32 = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub buffer_seconds: u32,
    pub frame_rate_cap: FrameRateCap,
    pub quality: Quality,
    pub custom_bitrate_mbps: Option<u32>,
    pub keyframe_interval_ms: u32,
    pub output_scale: OutputScale,
    pub codec: Codec,
    pub buffer_folder: Option<PathBuf>,
    pub clips_folder: Option<PathBuf>,
    pub max_disk_gb: Option<u32>,
    pub hotkey_save_seconds: u32,
    pub save_hotkey: String,
    pub audio: bool,
    pub capture_cursor: bool,
    pub capture_adapter: Option<String>,
    pub capture_method: CaptureMethod,
    pub game_capture_accepted: bool,
    pub check_for_updates: bool,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureMethod {
    #[default]
    Window,
    Game,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvalidSetting {
    OutOfRange { name: &'static str, min: u32, max: u32, value: u32 },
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
            capture_method: CaptureMethod::default(),
            game_capture_accepted: false,
            check_for_updates: true,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), InvalidSetting> {
        self.problems().into_iter().next().map_or(Ok(()), Err)
    }

    pub fn problems(&self) -> Vec<InvalidSetting> {
        let ranges = [
            ("buffer_seconds", 30, 1800, Some(self.buffer_seconds)),
            ("keyframe_interval_ms", 500, 2000, Some(self.keyframe_interval_ms)),
            ("hotkey_save_seconds", 1, 1800, Some(self.hotkey_save_seconds)),
            ("custom_bitrate_mbps", 1, 500, self.custom_bitrate_mbps),
            ("max_disk_gb", 1, 10_000, self.max_disk_gb),
        ];
        let out_of_range = ranges.into_iter().filter_map(|(name, min, max, value)| {
            let value = value.filter(|value| !(min..=max).contains(value))?;
            Some(InvalidSetting::OutOfRange { name, min, max, value })
        });
        let texts = [
            ("save_hotkey", Some(&self.save_hotkey)),
            ("capture_adapter", self.capture_adapter.as_ref()),
        ];
        let empty = texts.into_iter().filter_map(|(name, text)| {
            text.filter(|text| text.trim().is_empty()).map(|_| InvalidSetting::Empty { name })
        });
        out_of_range.chain(empty).collect()
    }

    pub fn needs_game_capture_accepted(&self) -> bool {
        self.capture_method == CaptureMethod::Game && !self.game_capture_accepted
    }

    pub fn loads_into_games(&self) -> bool {
        self.capture_method == CaptureMethod::Game && self.game_capture_accepted
    }

    pub fn needs_new_buffer(&self, new: &Self) -> bool {
        self.with_changes_to_running(new) != *new
    }

    pub fn with_changes_to_running(&self, new: &Self) -> Self {
        Self {
            buffer_seconds: new.buffer_seconds,
            max_disk_gb: new.max_disk_gb,
            clips_folder: new.clips_folder.clone(),
            hotkey_save_seconds: new.hotkey_save_seconds,
            save_hotkey: new.save_hotkey.clone(),
            game_capture_accepted: new.game_capture_accepted,
            check_for_updates: new.check_for_updates,
            ..self.clone()
        }
    }

    pub fn keyframe_interval(&self) -> Ticks {
        Ticks::from_millis(i64::from(self.keyframe_interval_ms))
    }

    pub fn frame_rate(&self, refresh_rate: u32) -> u32 {
        self.frame_rate_cap.frames_per_second().map_or(refresh_rate, |cap| cap.min(refresh_rate))
    }

    pub fn max_bitrate(&self, encoded: Size, refresh_rate: u32) -> u64 {
        if let Some(megabits) = self.custom_bitrate_mbps {
            return u64::from(megabits) * 1_000_000;
        }
        let millibits_per_pixel = match self.quality {
            Quality::Low => 80,
            Quality::Medium => 140,
            Quality::High => 240,
        };
        let pixels = u64::from(encoded.width) * u64::from(encoded.height);
        let rate = u64::from(self.frame_rate(refresh_rate).max(SLOWEST_BUDGETED_RATE));
        (pixels * rate * millibits_per_pixel / 1000).max(2_000_000)
    }

    pub fn estimated_bytes(&self, encoded: Size, refresh_rate: u32) -> u64 {
        const SOUND: u64 = 160_000;
        (self.max_bitrate(encoded, refresh_rate) + SOUND) / 8 * u64::from(self.buffer_seconds)
    }

    pub fn max_disk_bytes(&self, encoded: Size, refresh_rate: u32) -> u64 {
        match self.max_disk_gb {
            Some(gigabytes) => u64::from(gigabytes) * 1_000_000_000,
            None => self.estimated_bytes(encoded, refresh_rate) * 2,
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

impl InvalidSetting {
    pub fn name(&self) -> &'static str {
        match self {
            Self::OutOfRange { name, .. } | Self::Empty { name } => name,
        }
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
        assert_eq!(settings.estimated_bytes(FULL_HD, 144), 502_000_000);
        assert_eq!(settings.max_disk_bytes(FULL_HD, 144), 1_004_000_000);
        settings.max_disk_gb = Some(3);
        assert_eq!(settings.max_disk_bytes(FULL_HD, 144), 3_000_000_000);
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
        let limit =
            |quality, size| Settings { quality, ..Settings::default() }.max_bitrate(size, 60);
        assert_eq!(limit(Quality::High, FULL_HD), 29_859_840);
        assert!(limit(Quality::Low, FULL_HD) < limit(Quality::Medium, FULL_HD));
        assert_eq!(limit(Quality::Low, Size { width: 160, height: 120 }), 2_000_000);
    }

    #[test]
    fn custom_bitrate_replaces_the_preset_limit() {
        let settings = Settings { custom_bitrate_mbps: Some(50), ..Settings::default() };
        assert_eq!(settings.max_bitrate(FULL_HD, 144), 50_000_000);
    }

    #[test]
    fn bitrate_limit_follows_the_frame_rate_recorded() {
        let limit = |frame_rate_cap, refresh_rate| {
            Settings { frame_rate_cap, ..Settings::default() }.max_bitrate(FULL_HD, refresh_rate)
        };
        assert_eq!(limit(FrameRateCap::Off, 144), 71_663_616);
        assert_eq!(limit(FrameRateCap::Fps60, 144), limit(FrameRateCap::Off, 60));
        assert_eq!(limit(FrameRateCap::Fps120, 60), limit(FrameRateCap::Off, 60));
        assert_eq!(limit(FrameRateCap::Fps30, 144), limit(FrameRateCap::Off, 60));
    }

    #[test]
    fn lists_every_problem() {
        let settings = Settings {
            buffer_seconds: 5,
            max_disk_gb: Some(0),
            save_hotkey: String::new(),
            ..Settings::default()
        };
        let names: Vec<_> = settings.problems().iter().map(InvalidSetting::name).collect();
        assert_eq!(names, ["buffer_seconds", "max_disk_gb", "save_hotkey"]);
    }

    #[test]
    fn loads_into_games_only_once_that_is_accepted() {
        let chosen = Settings { capture_method: CaptureMethod::Game, ..Settings::default() };
        assert!(!Settings::default().loads_into_games());
        assert!(!chosen.loads_into_games());
        assert!(chosen.needs_game_capture_accepted());
        let accepted = Settings { game_capture_accepted: true, ..chosen };
        assert!(accepted.loads_into_games());
        assert!(!accepted.needs_game_capture_accepted());
    }

    #[test]
    fn only_what_changes_the_video_or_its_folder_needs_a_new_buffer() {
        let now = Settings::default();
        let live = Settings {
            buffer_seconds: 60,
            max_disk_gb: Some(3),
            clips_folder: Some("clips".into()),
            hotkey_save_seconds: 10,
            save_hotkey: "F9".to_owned(),
            game_capture_accepted: true,
            ..now.clone()
        };
        assert!(!now.needs_new_buffer(&live));
        let restarting = [
            Settings { quality: Quality::Low, ..live.clone() },
            Settings { custom_bitrate_mbps: Some(9), ..live.clone() },
            Settings { codec: Codec::Hevc, ..live.clone() },
            Settings { output_scale: OutputScale::Half, ..live.clone() },
            Settings { keyframe_interval_ms: 500, ..live.clone() },
            Settings { frame_rate_cap: FrameRateCap::Fps60, ..live.clone() },
            Settings { buffer_folder: Some("buffer".into()), ..live.clone() },
            Settings { capture_cursor: true, ..live.clone() },
            Settings { capture_method: CaptureMethod::Game, ..live.clone() },
            Settings { capture_adapter: Some("Arc".to_owned()), ..live },
        ];
        assert!(restarting.iter().all(|new| now.needs_new_buffer(new)));
    }
}
