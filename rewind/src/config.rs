//! Loads and saves the settings file.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use rewind_core::settings::{InvalidSetting, Settings};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("can't read {path}: {source}")]
    Unreadable { path: PathBuf, source: io::Error },
    #[error("{path} isn't a valid settings file: {source}")]
    Malformed { path: PathBuf, source: Box<toml::de::Error> },
    #[error("{path}: {source}")]
    Invalid { path: PathBuf, source: InvalidSetting },
    #[error("can't write {path}: {source}")]
    Unwritable { path: PathBuf, source: io::Error },
    #[error("these settings can't be written: {0}")]
    Unrepresentable(#[from] toml::ser::Error),
}

/// `%APPDATA%\rewind\config.toml`, or `None` when APPDATA isn't set.
pub fn default_path() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("APPDATA")?).join("rewind").join("config.toml"))
}

/// Loads and checks a settings file. A missing file means default settings.
pub fn load(path: &Path) -> Result<Settings, ConfigError> {
    let path = path.to_owned();
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(source) => return Err(ConfigError::Unreadable { path, source }),
    };
    let settings: Settings = match toml::from_str(&text) {
        Ok(settings) => settings,
        Err(source) => return Err(ConfigError::Malformed { path, source: Box::new(source) }),
    };
    match settings.validate() {
        Ok(()) => Ok(settings),
        Err(source) => Err(ConfigError::Invalid { path, source }),
    }
}

/// Replaces the settings file. A crash leaves the old file or the new one, but never
/// half of one.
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
