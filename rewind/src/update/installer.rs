use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{env, fs, io, thread};

use super::{Error, current_version};

const UNINSTALLER: &str = "unins000.exe";
const ATTEMPTS: u32 = 40;
const PAUSE: Duration = Duration::from_millis(500);

pub struct Installer {
    program_folder: PathBuf,
    downloads: PathBuf,
    log: PathBuf,
}

impl Installer {
    pub fn for_this_program(data_folder: &Path) -> io::Result<Self> {
        let program = env::current_exe()?;
        let folder = program.parent().ok_or(io::ErrorKind::NotFound)?;
        Ok(Self::new(folder, data_folder))
    }

    pub fn new(program_folder: &Path, data_folder: &Path) -> Self {
        Self {
            program_folder: program_folder.to_owned(),
            downloads: data_folder.join("update"),
            log: data_folder.join("logs").join("rewind.update.log"),
        }
    }

    pub fn log(&self) -> &Path {
        &self.log
    }

    pub fn delete_downloads(&self) {
        for _ in 0..ATTEMPTS {
            match fs::remove_dir_all(&self.downloads) {
                Ok(()) => return,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return,
                Err(error) => tracing::debug!(%error, "the installer is still running"),
            }
            thread::sleep(PAUSE);
        }
        tracing::warn!("can't delete {}", self.downloads.display());
    }

    pub fn save(&self, name: &str, installer: &[u8]) -> io::Result<PathBuf> {
        let file = self.downloads.join(name);
        fs::create_dir_all(&self.downloads)?;
        fs::write(&file, installer)?;
        Ok(file)
    }

    pub fn run(&self, file: &Path, is_recording: bool) -> Result<(), Error> {
        let mut installer = Command::new(file)
            .args(self.options(is_recording))
            .spawn()
            .map_err(Error::NotStarted)?;
        let ended = installer.wait().map_err(Error::NotStarted)?;
        tracing::error!(%ended, "the installer ended and left this rewind running");
        Err(Error::Ended(self.log.clone()))
    }

    fn options(&self, is_recording: bool) -> Vec<String> {
        let go_on = if is_recording { " --continue" } else { "" };
        let mut options = vec![
            "/SILENT".to_owned(),
            "/SUPPRESSMSGBOXES".to_owned(),
            "/NORESTART".to_owned(),
            format!("/LOG={}", self.log.display()),
            format!("/DIR={}", self.program_folder.display()),
            format!("/START=--updated-from {}{go_on}", current_version()),
        ];
        if !self.program_folder.join(UNINSTALLER).exists() {
            options.push("/PORTABLE=yes".to_owned());
        }
        options
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("rewind-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn updates_the_folder_it_runs_from() {
        let folder = scratch("update-options");
        let installer = Installer::new(&folder, Path::new("data"));
        let options = installer.options(true);
        assert!(options.contains(&format!("/DIR={}", folder.display())));
        assert!(options.contains(&"/PORTABLE=yes".to_owned()));
        let start = format!("/START=--updated-from {}", current_version());
        assert!(options.contains(&format!("{start} --continue")));

        fs::write(folder.join(UNINSTALLER), "").unwrap();
        let options = installer.options(false);
        assert!(!options.contains(&"/PORTABLE=yes".to_owned()));
        assert!(options.contains(&start));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn deletes_what_it_downloaded() {
        let folder = scratch("update-downloads");
        let installer = Installer::new(&folder, &folder);
        let file = installer.save("rewind-9.9.9-installer.exe", b"program").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"program");
        installer.delete_downloads();
        assert!(!file.exists() && folder.exists());
        installer.delete_downloads();
        fs::remove_dir_all(&folder).unwrap();
    }
}
