//! Only one rewind is opened without a window's title at a time. Starting it again
//! brings up the window of the first one.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

pub struct Instance {
    /// Windows releases the lock when this closes, also after a crash.
    _lock: File,
    /// Exists once another start wants the window.
    call: PathBuf,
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
        let instance = Self { _lock: lock, call: call(folder) };
        // Left from a run that ended before it looked.
        instance.take_call();
        Ok(Some(instance))
    }

    /// Whether another start wants the window. Says so once.
    pub fn take_call(&self) -> bool {
        fs::remove_file(&self.call).is_ok()
    }
}

/// Asks the first instance for its window.
pub fn call_first(folder: &Path) -> io::Result<()> {
    fs::write(call(folder), "")
}

fn call(folder: &Path) -> PathBuf {
    folder.join("open-window")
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
}
