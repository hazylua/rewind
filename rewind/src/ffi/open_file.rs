use std::path::Path;

use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::UI::Shell::{
    OAIF_EXEC, OPENASINFO, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    SHOpenWithDialog, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, Result};

use super::window::{Apartment, Owner};

pub fn open_in_default_app(path: &Path, owner: Owner) -> Result<()> {
    let _apartment = Apartment::enter()?;
    let path = HSTRING::from(std::path::absolute(path)?.as_os_str());
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: owner.window(),
        lpFile: PCWSTR(path.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the pointer refers to a live local with its size in it, the path in it ends
    // with a zero and outlives the call, and any number may be passed as the window.
    unsafe { ShellExecuteExW(&raw mut request) }
}

pub fn choose_app(path: &Path, owner: Owner) -> Result<()> {
    let _apartment = Apartment::enter()?;
    let path = HSTRING::from(std::path::absolute(path)?.as_os_str());
    let request = OPENASINFO {
        pcszFile: PCWSTR(path.as_ptr()),
        pcszClass: PCWSTR::null(),
        oaifInFlags: OAIF_EXEC,
    };
    // SAFETY: the pointer refers to a live local, the path in it ends with a zero and
    // outlives the call, and any number may be passed as the window.
    match unsafe { SHOpenWithDialog(Some(owner.window()), &raw const request) } {
        Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => Ok(()),
        result => result,
    }
}
