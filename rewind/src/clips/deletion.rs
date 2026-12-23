use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::ERROR_SHARING_VIOLATION;
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

use crate::ffi::recycle_bin::recycle;

pub use crate::ffi::recycle_bin::Owner;

const LONGEST_WAIT: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_millis(20);

pub type Deleted = windows::core::Result<bool>;

pub fn delete(path: &Path, owner: Owner) -> Deleted {
    wait_until_closed(path);
    recycle(path, owner)
}

fn wait_until_closed(path: &Path) {
    let end = Instant::now() + LONGEST_WAIT;
    let shared = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let mut options = OpenOptions::new();
    options.access_mode(DELETE.0).share_mode(shared.0);
    let is_open = || {
        let error = options.open(path).err().and_then(|error| error.raw_os_error());
        error == Some(ERROR_SHARING_VIOLATION.0 as i32)
    };
    while is_open() && Instant::now() < end {
        thread::sleep(RETRY);
    }
}
