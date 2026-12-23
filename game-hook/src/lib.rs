#![allow(unsafe_code)]

mod callers;
mod detour;
mod direct3d11;
mod direct3d12;
mod recorder;
mod session;
mod textures;

use std::ffi::c_void;
use std::panic::{self, AssertUnwindSafe};
use std::sync::OnceLock;

use game_link::START_MESSAGE;
use windows::Win32::Foundation::{HMODULE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, MSG, RegisterWindowMessageW,
};
use windows::core::{HSTRING, PCWSTR};

/// Windows calls this in the game for each message that reaches the hooked thread.
///
/// # Safety
/// Only Windows may call this, as a `WH_GETMESSAGE` hook procedure.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn rewind_receive_message(
    code: i32,
    removed: WPARAM,
    message: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32 {
        guarded(|| {
            // SAFETY: with this code Windows passes a pointer to a live message.
            let message = unsafe { &*(message.0 as *const MSG) };
            if message.message == start_message() {
                if stay_loaded() {
                    session::start(message.wParam.0 as u32);
                }
            }
        });
    }
    // SAFETY: these are the arguments Windows passed.
    unsafe { CallNextHookEx(None, code, removed, message) }
}

fn guarded<T>(run: impl FnOnce() -> T) -> Option<T> {
    panic::catch_unwind(AssertUnwindSafe(run)).inspect_err(|_| session::give_up()).ok()
}

fn start_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    // SAFETY: the string is live for the call.
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(&HSTRING::from(START_MESSAGE)) })
}

fn stay_loaded() -> bool {
    static STAYS: OnceLock<bool> = OnceLock::new();
    *STAYS.get_or_init(|| {
        panic::set_hook(Box::new(|_| {}));
        let address = PCWSTR((stay_loaded as fn() -> bool as *const c_void).cast());
        let flags = GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS;
        let mut module = HMODULE::default();
        // SAFETY: the address is in this file, and the pointer refers to a live local.
        unsafe { GetModuleHandleExW(flags, address, &mut module).is_ok() }
    })
}
