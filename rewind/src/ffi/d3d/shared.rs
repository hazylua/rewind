use std::os::windows::io::{FromRawHandle, OwnedHandle};

use rewind_core::placement::Size;
use windows::Win32::Foundation::{GENERIC_ALL, HANDLE};
use windows::Win32::Graphics::Direct3D12::{ID3D12Fence, ID3D12Resource};
use windows::core::{Error as WindowsError, HSTRING, Interface};

use super::{Error, Gpu, Texture};

pub fn open_texture(gpu: &Gpu, name: &str) -> Result<Texture, Error> {
    let raw: ID3D12Resource = open(gpu, name)?;
    // SAFETY: the resource is live.
    let description = unsafe { raw.GetDesc() };
    let size = Size { width: description.Width as u32, height: description.Height };
    Ok(Texture { raw, size })
}

const VALUE_AFTER_DEVICE_REMOVAL: u64 = u64::MAX;

pub struct SharedFence(ID3D12Fence);

impl SharedFence {
    pub fn open(gpu: &Gpu, name: &str) -> Result<Self, Error> {
        Ok(Self(open(gpu, name)?))
    }

    pub fn has_passed(&self, value: u64) -> bool {
        self.completed() >= value
    }

    pub fn is_of_removed_device(&self) -> bool {
        self.completed() == VALUE_AFTER_DEVICE_REMOVAL
    }

    fn completed(&self) -> u64 {
        // SAFETY: the fence is live.
        unsafe { self.0.GetCompletedValue() }
    }

    pub fn signal_at(&self, value: u64, event: HANDLE) -> Result<(), Error> {
        // SAFETY: the fence is live, and the caller's event is open.
        unsafe { self.0.SetEventOnCompletion(value, event)? };
        Ok(())
    }
}

fn open<T: Interface>(gpu: &Gpu, name: &str) -> Result<T, Error> {
    let device = &gpu.compute_device;
    let mut object = None;
    // SAFETY: the pointer refers to a live local, and the handle is new and closed once.
    unsafe {
        let handle = device.OpenSharedHandleByName(&HSTRING::from(name), GENERIC_ALL.0)?;
        let _closed_later = OwnedHandle::from_raw_handle(handle.0);
        device.OpenSharedHandle(handle, &mut object)?;
    }
    Ok(object.ok_or_else(WindowsError::empty)?)
}
