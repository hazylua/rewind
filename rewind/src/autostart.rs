//! Starting with Windows, through the list of programs that Windows starts when the
//! user signs in. That list is also what says whether it's on.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{env, io};

const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "rewind";
/// The program without a terminal.
const PROGRAM: &str = "rewindw.exe";
/// Keeps the tool below from opening a terminal.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Whether Windows starts this copy of rewind.
pub fn is_on() -> bool {
    program().is_ok_and(|program| is_on_in(KEY, &program))
}

pub fn set(on: bool) -> io::Result<()> {
    if on { turn_on_in(KEY, &program()?) } else { turn_off_in(KEY) }
}

fn program() -> io::Result<PathBuf> {
    let program = env::current_exe()?.with_file_name(PROGRAM);
    if program.exists() {
        Ok(program)
    } else {
        Err(io::Error::other(format!("{} is missing", program.display())))
    }
}

fn command_line(program: &Path) -> String {
    format!("\"{}\" --background", program.display())
}

fn is_on_in(key: &str, program: &Path) -> bool {
    let Ok(found) = registry(&["query", key, "/v", NAME]) else { return false };
    // Text in another code page only matters if the path isn't plain letters. Then the
    // box is empty, and ticking it writes the same entry again.
    let text = String::from_utf8_lossy(&found.stdout).to_lowercase();
    found.status.success() && text.contains(&command_line(program).to_lowercase())
}

fn turn_on_in(key: &str, program: &Path) -> io::Result<()> {
    let value = command_line(program);
    check(registry(&["add", key, "/v", NAME, "/t", "REG_SZ", "/d", &value, "/f"])?)
}

fn turn_off_in(key: &str) -> io::Result<()> {
    check(registry(&["delete", key, "/v", NAME, "/f"])?)
}

fn check(done: Output) -> io::Result<()> {
    if done.status.success() {
        return Ok(());
    }
    Err(io::Error::other(String::from_utf8_lossy(&done.stderr).trim().to_owned()))
}

/// Runs Windows' own registry tool.
fn registry(arguments: &[&str]) -> io::Result<Output> {
    let windows = env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?;
    Command::new(Path::new(&windows).join("System32").join("reg.exe"))
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_on_and_off() {
        // Not the real list, or a test that crashes would leave something in it.
        let key = format!(r"HKCU\Software\rewind-test-{}", std::process::id());
        let program = Path::new(r"C:\Some folder\rewindw.exe");
        assert!(!is_on_in(&key, program));
        turn_on_in(&key, program).unwrap();
        assert!(is_on_in(&key, program));
        // Another copy, for example after the folder was moved.
        assert!(!is_on_in(&key, Path::new(r"C:\Other\rewindw.exe")));
        turn_off_in(&key).unwrap();
        assert!(!is_on_in(&key, program));
        assert!(turn_off_in(&key).is_err());
        check(registry(&["delete", &key, "/f"]).unwrap()).unwrap();
    }
}
