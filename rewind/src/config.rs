use std::path::{Path, PathBuf};
use std::{fs, io};

use rewind_core::settings::{CaptureMethod, InvalidSetting, Settings};

use crate::folders;
use crate::messages::message;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{}", message!("settingsFile.cantRead", path = .path.display(), error = .source))]
    Unreadable { path: PathBuf, source: io::Error },
    #[error("{}", message!("settingsFile.malformed", path = .path.display(), error = .source))]
    Malformed { path: PathBuf, source: Box<toml::de::Error> },
    #[error("{}", describe_invalid(.path, .problem))]
    Invalid { path: PathBuf, problem: InvalidSetting },
    #[error("{}", message!("settingsFile.cantWrite", path = .path.display(), error = .source))]
    Unwritable { path: PathBuf, source: io::Error },
    #[error("{}", message!("settingsFile.cantWriteSettings", error = .0))]
    Unrepresentable(#[from] toml::ser::Error),
}

fn describe_invalid(path: &Path, problem: &InvalidSetting) -> String {
    let path = path.display();
    match problem {
        InvalidSetting::OutOfRange { name, min, max, value } => message!(
            "settingsFile.outOfRange",
            path = path,
            name = name,
            min = min,
            max = max,
            value = value
        ),
        InvalidSetting::Empty { name } => message!("settingsFile.empty", path = path, name = name),
    }
}

pub fn default_path() -> Option<PathBuf> {
    Some(folders::settings()?.join("config.toml"))
}

pub fn load(path: &Path) -> Result<Settings, ConfigError> {
    let path = path.to_owned();
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(source) => return Err(ConfigError::Unreadable { path, source }),
    };
    let mut settings: Settings = match toml::from_str(&text) {
        Ok(settings) => settings,
        Err(source) => return Err(ConfigError::Malformed { path, source: Box::new(source) }),
    };
    if settings.needs_game_capture_accepted() {
        tracing::warn!("game capture isn't accepted in the settings yet: using window capture");
        settings.capture_method = CaptureMethod::Window;
    }
    match settings.validate() {
        Ok(()) => Ok(settings),
        Err(problem) => Err(ConfigError::Invalid { path, problem }),
    }
}

pub fn save(path: &Path, settings: &Settings) -> Result<(), ConfigError> {
    let text = toml::to_string(settings)?;
    let unfinished = path.with_extension("toml.part");
    let write = || {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(&unfinished, text)?;
        fs::rename(&unfinished, path)
    };
    write().map_err(|source| ConfigError::Unwritable { path: path.to_owned(), source })
}

#[cfg(test)]
mod tests {
    use std::env;

    use rewind_core::settings::{Codec, FrameRateCap, OutputScale, Quality};

    use super::*;

    fn load_text(name: &str, text: &str) -> Result<Settings, ConfigError> {
        let path = env::temp_dir().join(format!("rewind-{}-{name}.toml", std::process::id()));
        fs::write(&path, text).unwrap();
        let result = load(&path);
        fs::remove_file(&path).unwrap();
        result
    }

    #[test]
    fn missing_file_means_defaults() {
        let settings = load(Path::new("no-such-folder/config.toml")).unwrap();
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn reads_every_kind_of_value_and_defaults_the_rest() {
        let text = r#"
            buffer_seconds = 120
            frame_rate_cap = "60"
            quality = "medium"
            output_scale = "three-quarters"
            codec = "hevc"
            clips_folder = 'D:\Clips'
            capture_adapter = "Radeon"
        "#;
        let expected = Settings {
            buffer_seconds: 120,
            frame_rate_cap: FrameRateCap::Fps60,
            quality: Quality::Medium,
            output_scale: OutputScale::ThreeQuarters,
            codec: Codec::Hevc,
            clips_folder: Some(PathBuf::from(r"D:\Clips")),
            capture_adapter: Some("Radeon".to_owned()),
            ..Settings::default()
        };
        assert_eq!(load_text("partial", text).unwrap(), expected);
    }

    #[test]
    fn saved_settings_load_again() {
        let folder = env::temp_dir().join(format!("rewind-config-{}", std::process::id()));
        let path = folder.join("config.toml");
        let changed = Settings {
            max_disk_gb: Some(4),
            buffer_folder: Some(PathBuf::from(r"D:\Some 'folder'")),
            frame_rate_cap: FrameRateCap::Fps30,
            ..Settings::default()
        };
        for settings in [Settings::default(), changed] {
            save(&path, &settings).unwrap();
            assert_eq!(load(&path).unwrap(), settings);
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn game_capture_needs_both_the_choice_and_the_accepted_warning() {
        let chosen = load_text("chosen", "capture_method = \"game\"").unwrap();
        assert_eq!(chosen.capture_method, CaptureMethod::Window);
        let text = "capture_method = \"game\"\ngame_capture_accepted = true";
        assert_eq!(load_text("accepted", text).unwrap().capture_method, CaptureMethod::Game);
    }

    #[test]
    fn names_a_misspelled_setting() {
        let error = load_text("typo", "bufer_seconds = 60").unwrap_err();
        assert!(error.to_string().contains("bufer_seconds"), "{error}");
    }

    #[test]
    fn rejects_values_out_of_range() {
        let error = load_text("range", "buffer_seconds = 5").unwrap_err();
        assert!(matches!(error, ConfigError::Invalid { .. }), "{error}");
    }
}
