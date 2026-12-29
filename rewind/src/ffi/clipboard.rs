use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT, CLIPBOARD_FORMAT};
use windows::Win32::UI::Shell::DROPFILES;
use windows::core::{Error, Result};

use super::window::Owner;

const TRIES: u32 = 20;
const RETRY: Duration = Duration::from_millis(10);

struct Clipboard;

impl Clipboard {
    fn open(owner: Owner) -> Result<Self> {
        let mut tries = 1;
        loop {
            // SAFETY: any number may be passed as the window, and `drop` closes the clipboard.
            match unsafe { OpenClipboard(Some(owner.window())) } {
                Ok(()) => return Ok(Self),
                Err(error) if tries == TRIES => return Err(error),
                Err(_) => thread::sleep(RETRY),
            }
            tries += 1;
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: it only exists while this thread has the clipboard open.
        let _was_open = unsafe { CloseClipboard() };
    }
}

pub fn copy_file(path: &Path, owner: Owner) -> Result<()> {
    put(CF_HDROP, &file_list(&std::path::absolute(path)?), owner)
}

pub fn copy_path(path: &Path, owner: Owner) -> Result<()> {
    let path = std::path::absolute(path)?;
    put(CF_UNICODETEXT, &utf16_bytes(path.as_os_str().encode_wide().chain([0])), owner)
}

pub fn copy_text(text: &str, owner: Owner) -> Result<()> {
    put(CF_UNICODETEXT, &utf16_bytes(text.encode_utf16().chain([0])), owner)
}

fn put(format: CLIPBOARD_FORMAT, content: &[u8], owner: Owner) -> Result<()> {
    let _clipboard = Clipboard::open(owner)?;
    // SAFETY: this thread has the clipboard open. The memory has room for the whole content
    // and is unlocked before Windows takes it, and it's only freed if Windows didn't.
    unsafe {
        EmptyClipboard()?;
        let memory = GlobalAlloc(GMEM_MOVEABLE, content.len())?;
        let place = GlobalLock(memory);
        if place.is_null() {
            let error = Error::from_thread();
            let _freed = GlobalFree(Some(memory));
            return Err(error);
        }
        place.cast::<u8>().copy_from_nonoverlapping(content.as_ptr(), content.len());
        let _still_locked = GlobalUnlock(memory);
        if let Err(error) = SetClipboardData(format.0.into(), Some(HANDLE(memory.0))) {
            let _freed = GlobalFree(Some(memory));
            return Err(error);
        }
    }
    Ok(())
}

fn file_list(path: &Path) -> Vec<u8> {
    let start = size_of::<DROPFILES>() as u32;
    let (no_point, no, wide) = (0u32, 0u32, 1u32);
    let header = [start, no_point, no_point, no, wide];
    let letters = path.as_os_str().encode_wide().chain([0, 0]);
    let header = header.into_iter().flat_map(u32::to_le_bytes);
    header.chain(utf16_bytes(letters)).collect()
}

fn utf16_bytes(letters: impl Iterator<Item = u16>) -> Vec<u8> {
    letters.flat_map(u16::to_le_bytes).collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::GetClipboardData;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    use windows::core::PCWSTR;

    use super::*;

    fn copied_files() -> Vec<PathBuf> {
        let _clipboard = Clipboard::open(Owner::none()).unwrap();
        // SAFETY: the clipboard is open, so its file list lives until the end of this
        // function, and the buffer is a live local.
        unsafe {
            let list = HDROP(GetClipboardData(CF_HDROP.0.into()).unwrap().0);
            let count = DragQueryFileW(list, u32::MAX, None);
            let path = |index| {
                let mut path = [0; 512];
                let length = DragQueryFileW(list, index, Some(&mut path)) as usize;
                PathBuf::from(String::from_utf16(&path[..length]).unwrap())
            };
            (0..count).map(path).collect()
        }
    }

    fn copied_text() -> String {
        let _clipboard = Clipboard::open(Owner::none()).unwrap();
        // SAFETY: the clipboard is open, so its text lives until the end of this function,
        // and Windows ends it with a zero.
        unsafe {
            let text = GetClipboardData(CF_UNICODETEXT.0.into()).unwrap();
            let place = PCWSTR(GlobalLock(HGLOBAL(text.0)).cast());
            let copied = place.to_string().unwrap();
            let _still_locked = GlobalUnlock(HGLOBAL(text.0));
            copied
        }
    }

    #[test]
    fn a_copied_file_and_its_path_can_be_pasted() {
        let file = std::env::temp_dir().join("rewind é, 29 December.mp4");
        copy_file(&file, Owner::none()).unwrap();
        assert_eq!(copied_files(), std::slice::from_ref(&file));
        copy_path(&file, Owner::none()).unwrap();
        assert_eq!(copied_text(), file.to_str().unwrap());
        copy_text("https://youtu.be/a", Owner::none()).unwrap();
        assert_eq!(copied_text(), "https://youtu.be/a");
    }
}
