use std::marker::PhantomData;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::Result;

#[derive(Clone, Copy)]
pub struct Owner(usize);

impl Owner {
    pub fn foreground() -> Self {
        // SAFETY: asking for the window in the foreground has no preconditions.
        Self(unsafe { GetForegroundWindow() }.0 as usize)
    }

    pub fn window(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    #[cfg(test)]
    pub fn none() -> Self {
        Self(0)
    }
}

pub struct Apartment(PhantomData<*const ()>);

impl Apartment {
    pub fn enter() -> Result<Self> {
        // SAFETY: the reserved pointer is left out, and `drop` undoes a call that
        // succeeded, on the same thread, because `Apartment` can't be sent to another one.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
        Ok(Self(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: it only exists after `CoInitializeEx` succeeded on this thread.
        unsafe { CoUninitialize() };
    }
}
