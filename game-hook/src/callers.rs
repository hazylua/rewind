use std::ffi::c_void;
use std::ptr::null_mut;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleHandleExW,
};
use windows::core::PCWSTR;

const DEEPEST: usize = 32;

pub struct Callers {
    addresses: [*mut c_void; DEEPEST],
    count: usize,
}

impl Callers {
    pub fn now() -> Self {
        let mut addresses = [null_mut(); DEEPEST];
        // SAFETY: the buffer is live, and this only reads the thread's own stack.
        let count = unsafe { RtlCaptureStackBackTrace(0, &mut addresses, None) };
        Self { addresses, count: count.into() }
    }

    pub fn include(&self, address: usize) -> bool {
        self.addresses[..self.count].iter().any(|caller| *caller as usize == address)
    }

    /// The first caller outside this file and outside the file that called it.
    pub fn beyond_the_nearest(&self) -> Option<usize> {
        let own = module_of(Self::now as fn() -> Self as *const c_void);
        let modules =
            self.addresses[..self.count].iter().map(|caller| (*caller, module_of(*caller)));
        let mut outside = modules.skip_while(|(_, module)| *module == own);
        let (_, nearest) = outside.next()?;
        outside.find(|(_, module)| *module != nearest).map(|(caller, _)| caller as usize)
    }
}

fn module_of(address: *const c_void) -> HMODULE {
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let mut module = HMODULE::default();
    // SAFETY: any address may be passed, and the pointer refers to a live local.
    let _is_none = unsafe { GetModuleHandleExW(flags, PCWSTR(address.cast()), &mut module) };
    module
}
