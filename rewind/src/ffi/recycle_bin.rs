use std::path::Path;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING, FOFX_RECYCLEONDELETE,
    FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{HSTRING, Result};

#[derive(Clone, Copy)]
pub struct Owner(usize);

impl Owner {
    pub fn foreground() -> Self {
        // SAFETY: asking for the window in the foreground has no preconditions.
        Self(unsafe { GetForegroundWindow() }.0 as usize)
    }

    #[cfg(test)]
    pub fn none() -> Self {
        Self(0)
    }
}

struct Apartment;

impl Apartment {
    fn enter() -> Result<Self> {
        // SAFETY: the reserved pointer is left out, and `drop` undoes a call that
        // succeeded, on the same thread, because `Apartment` never leaves this file.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: it only exists after `CoInitializeEx` succeeded on this thread.
        unsafe { CoUninitialize() };
    }
}

pub fn recycle(path: &Path, owner: Owner) -> Result<bool> {
    let _apartment = Apartment::enter()?;
    let path = HSTRING::from(std::path::absolute(path)?.as_os_str());
    // SAFETY: COM is initialised on this thread until `_apartment` is dropped, after
    // the interfaces, the path is a live string that ends with a zero, and any number
    // may be passed as the owner's window.
    unsafe {
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        operation.SetOwnerWindow(HWND(owner.0 as *mut _))?;
        operation.SetOperationFlags(
            FOF_ALLOWUNDO
                | FOFX_RECYCLEONDELETE
                | FOF_NOCONFIRMATION
                | FOF_WANTNUKEWARNING
                | FOF_SILENT,
        )?;
        let item: IShellItem = SHCreateItemFromParsingName(&path, None)?;
        operation.DeleteItem(&item, None)?;
        operation.PerformOperations()?;
        Ok(!operation.GetAnyOperationsAborted()?.as_bool())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;
    use std::{env, fs, thread};

    use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};

    use super::*;

    fn recycled_files(drive: &Path) -> i64 {
        let mut found =
            SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        // SAFETY: the pointer refers to a live local with its size in it.
        unsafe { SHQueryRecycleBinW(&HSTRING::from(drive.as_os_str()), &raw mut found) }.unwrap();
        found.i64NumItems
    }

    #[test]
    fn a_deleted_file_is_in_the_recycle_bin() {
        let file = env::temp_dir().join(format!("rewind-recycled-{}.txt", std::process::id()));
        let drive = file.ancestors().last().unwrap().to_owned();
        fs::write(&file, "A test of rewind made this file.").unwrap();
        let before = recycled_files(&drive);
        let (sender, result) = mpsc::channel();
        let path = file.clone();
        thread::spawn(move || sender.send(recycle(&path, Owner::none())));
        assert!(result.recv_timeout(Duration::from_secs(30)).expect("Windows asked").unwrap());
        assert!(!file.exists());
        assert_eq!(recycled_files(&drive), before + 1);
    }
}
