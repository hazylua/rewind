//! Only one rewind is opened without a window's title at a time. Starting it again
//! brings up the window of the first one, and `rewind quit` ends it.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::bail;

pub struct Instance {
    /// Windows releases the lock when this closes, also after a crash.
    _lock: File,
    /// Exists once another start wants the window.
    call: PathBuf,
    /// Exists once something wants rewind to end.
    end: PathBuf,
}

impl Instance {
    /// `None` if another rewind has the folder already.
    pub fn first(folder: &Path) -> io::Result<Option<Self>> {
        fs::create_dir_all(folder)?;
        let lock = File::create(folder.join("window.lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        let instance = Self { _lock: lock, call: call(folder), end: end(folder) };
        // Left from a run that ended before it looked.
        instance.take_call();
        instance.take_end();
        Ok(Some(instance))
    }

    /// Whether another start wants the window. Says so once.
    pub fn take_call(&self) -> bool {
        fs::remove_file(&self.call).is_ok()
    }

    /// Whether rewind should end. Says so once.
    pub fn take_end(&self) -> bool {
        fs::remove_file(&self.end).is_ok()
    }
}

/// Asks the first instance for its window.
pub fn call_first(folder: &Path) -> io::Result<()> {
    fs::write(call(folder), "")
}

/// Ends the first instance, if there is one, and waits until it's gone.
pub fn end_first(folder: &Path, patience: Duration) -> anyhow::Result<()> {
    let asked = Instant::now();
    while Instance::first(folder)?.is_none() {
        if asked.elapsed() > patience {
            // Or it would end much later, when nobody expects it.
            let _taken_meanwhile = fs::remove_file(end(folder));
            bail!("rewind is still busy");
        }
        fs::write(end(folder), "")?;
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn call(folder: &Path) -> PathBuf {
    folder.join("open-window")
}

fn end(folder: &Path) -> PathBuf {
    folder.join("quit")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_calls_the_first() {
        let folder = std::env::temp_dir().join(format!("rewind-instance-{}", std::process::id()));
        let first = Instance::first(&folder).unwrap().unwrap();
        assert!(Instance::first(&folder).unwrap().is_none());
        assert!(!first.take_call());
        call_first(&folder).unwrap();
        assert!(first.take_call() && !first.take_call());

        call_first(&folder).unwrap();
        drop(first);
        let next = Instance::first(&folder).unwrap().unwrap();
        assert!(!next.take_call());
        drop(next);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn ends_the_first_and_waits_for_it() {
        let folder = std::env::temp_dir().join(format!("rewind-end-{}", std::process::id()));
        let patience = Duration::from_millis(300);
        end_first(&folder, patience).unwrap();

        let first = Instance::first(&folder).unwrap().unwrap();
        assert!(end_first(&folder, patience).is_err());
        // Given up, so it doesn't end later.
        assert!(!first.take_end());

        let running = thread::spawn(move || {
            while !first.take_end() {
                thread::sleep(Duration::from_millis(10));
            }
        });
        end_first(&folder, Duration::from_secs(20)).unwrap();
        running.join().unwrap();
        assert!(!end(&folder).exists());
        fs::remove_dir_all(&folder).unwrap();
    }
}
