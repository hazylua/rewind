use std::env;
use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::messages::message;

const PORTABLE_MARKER: &str = "portable.txt";

pub fn data() -> anyhow::Result<PathBuf> {
    if let Some(folder) = portable() {
        return Ok(folder);
    }
    let local = env::var_os("LOCALAPPDATA")
        .with_context(|| message!("app.missingVariable", name = "LOCALAPPDATA"))?;
    Ok(PathBuf::from(local).join("rewind"))
}

pub fn settings() -> Option<PathBuf> {
    portable().or_else(|| Some(PathBuf::from(env::var_os("APPDATA")?).join("rewind")))
}

fn portable() -> Option<PathBuf> {
    portable_in(env::current_exe().ok()?.parent()?)
}

fn portable_in(program_folder: &Path) -> Option<PathBuf> {
    program_folder.join(PORTABLE_MARKER).is_file().then(|| program_folder.join("data"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn only_a_folder_with_the_marker_holds_its_own_data() {
        let folder = env::temp_dir().join(format!("rewind-portable-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(portable_in(&folder), None);
        fs::write(folder.join(PORTABLE_MARKER), "").unwrap();
        assert_eq!(portable_in(&folder), Some(folder.join("data")));
        fs::remove_dir_all(&folder).unwrap();
    }
}
