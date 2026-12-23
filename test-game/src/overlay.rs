use std::ffi::c_void;
use std::mem::transmute;

use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{Error, HSTRING, PCSTR, Result, s};

pub const STYLES: [&str; 7] =
    ["jump", "long-jump", "table", "follow", "jump-again", "table-again", "overwrite"];

type Start = unsafe extern "C" fn(u32, *mut c_void, *mut c_void) -> bool;
type Stop = unsafe extern "C" fn();
type Presents = unsafe extern "C" fn() -> u64;

pub struct Overlay {
    pub is_hooked: bool,
    stop: Stop,
    presents: Presents,
}

pub struct Objects {
    pub chain: *mut c_void,
    pub queue: *mut c_void,
}

impl Overlay {
    pub fn start(style: u32, objects: Objects) -> Result<Self> {
        let folder = std::env::current_exe().unwrap_or_default();
        let file = HSTRING::from(folder.with_file_name("test_overlay.dll").as_path());
        // SAFETY: the file is the project's own, its functions have these signatures, and
        // the objects are live.
        unsafe {
            let module = LoadLibraryW(&file)?;
            let find = |name: PCSTR| GetProcAddress(module, name).ok_or_else(Error::from_thread);
            type Any = unsafe extern "system" fn() -> isize;
            let start = transmute::<Any, Start>(find(s!("overlay_start"))?);
            Ok(Self {
                is_hooked: start(style, objects.chain, objects.queue),
                stop: transmute::<Any, Stop>(find(s!("overlay_stop"))?),
                presents: transmute::<Any, Presents>(find(s!("overlay_presents"))?),
            })
        }
    }

    pub fn stop(&self) {
        // SAFETY: the file stays loaded.
        unsafe { (self.stop)() };
    }

    pub fn presents(&self) -> u64 {
        // SAFETY: the file stays loaded.
        unsafe { (self.presents)() }
    }
}

pub fn start_of_present(objects: &Objects) -> [u8; 5] {
    const PRESENT_INDEX: usize = 8;
    // SAFETY: the swap chain is live, and its table has this many entries.
    unsafe { *(*(*objects.chain.cast::<*const *const c_void>()).add(PRESENT_INDEX)).cast() }
}
