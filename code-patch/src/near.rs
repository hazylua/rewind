use std::ffi::c_void;
use std::ptr::null_mut;

use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::Memory::{
    MEM_ADDRESS_REQUIREMENTS, MEM_COMMIT, MEM_EXTENDED_PARAMETER, MEM_EXTENDED_PARAMETER_0,
    MEM_EXTENDED_PARAMETER_1, MEM_RELEASE, MEM_RESERVE, MemExtendedParameterAddressRequirements,
    PAGE_EXECUTE_READ, PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualAlloc2, VirtualFree,
    VirtualProtect,
};
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows::Win32::System::Threading::GetCurrentProcess;

use crate::{Error, Result};

const BLOCK: usize = 0x1_0000;
const REACH: usize = 0x7000_0000;

pub struct Page(*mut c_void);

impl Page {
    pub const SIZE: usize = 0x1000;

    pub fn open(near: usize) -> Result<Self> {
        let end = (near + REACH).min(last_address() + 1) & !(BLOCK - 1);
        let start = near.saturating_sub(REACH).next_multiple_of(BLOCK).max(BLOCK);
        let mut limits = MEM_ADDRESS_REQUIREMENTS {
            LowestStartingAddress: start as *mut _,
            HighestEndingAddress: (end - 1) as *mut _,
            Alignment: 0,
        };
        let mut parameters = [MEM_EXTENDED_PARAMETER {
            Anonymous1: MEM_EXTENDED_PARAMETER_0 {
                _bitfield: MemExtendedParameterAddressRequirements.0 as u64,
            },
            Anonymous2: MEM_EXTENDED_PARAMETER_1 { Pointer: (&raw mut limits).cast() },
        }];
        let kind = MEM_RESERVE | MEM_COMMIT;
        let access = PAGE_READWRITE.0;
        // SAFETY: the parameter and the limits it points to are live for the call.
        let page =
            unsafe { VirtualAlloc2(None, None, Self::SIZE, kind, access, Some(&mut parameters)) };
        if page.is_null() {
            Err(windows::core::Error::from_thread().into())
        } else {
            Ok(Self(page))
        }
    }

    pub fn address(&self) -> usize {
        self.0 as usize
    }

    pub fn write(&mut self, at: usize, code: &[u8]) -> Result<()> {
        if at + code.len() > Self::SIZE {
            return Err(Error::UnknownCode);
        }
        // SAFETY: the page is this large and writable, and only this borrow knows of it.
        unsafe { self.0.cast::<u8>().add(at).copy_from_nonoverlapping(code.as_ptr(), code.len()) };
        Ok(())
    }

    pub fn keep_as_code(mut self) -> Result<()> {
        let mut before = PAGE_PROTECTION_FLAGS(0);
        // SAFETY: the page belongs to this value.
        unsafe {
            VirtualProtect(self.0, Self::SIZE, PAGE_EXECUTE_READ, &mut before)?;
            FlushInstructionCache(GetCurrentProcess(), Some(self.0), Self::SIZE)?;
        }
        self.0 = null_mut();
        Ok(())
    }
}

fn last_address() -> usize {
    let mut system = SYSTEM_INFO::default();
    // SAFETY: the pointer refers to a live local.
    unsafe { GetSystemInfo(&mut system) };
    system.lpMaximumApplicationAddress as usize
}

impl Drop for Page {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: nothing runs or reads this page yet.
            let _freed = unsafe { VirtualFree(self.0, 0, MEM_RELEASE) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAST: usize = 0x7FFF_FFFE_FFFF;

    #[test]
    fn finds_a_page_near_the_end_of_a_programs_memory() {
        for near in [LAST - REACH - BLOCK, LAST - REACH + BLOCK, LAST - BLOCK] {
            let page = Page::open(near).unwrap();
            assert!(page.address().abs_diff(near) <= REACH);
        }
    }
}
