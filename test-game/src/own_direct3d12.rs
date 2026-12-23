use std::ffi::c_void;
use std::path::{Path, absolute};

use windows::Win32::Foundation::{E_UNEXPECTED, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::{
    CLSID_D3D12SDKConfiguration, D3D12GetInterface, ID3D12Device, ID3D12DeviceFactory,
    ID3D12SDKConfiguration1,
};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows::core::{Error, IUnknown, Interface, PCSTR, PCWSTR, Result};

const VERSION: u32 = 619;
const LONGEST_PATH: usize = 1024;

pub fn create_device(folder: &str, adapter: Option<&IUnknown>) -> Result<ID3D12Device> {
    let folder = absolute(folder).map_err(Error::from)?;
    let path = format!("{}\\\0", folder.display());
    // SAFETY: the path ends with a zero and is live for the call, as are the pointers.
    let device = unsafe {
        let mut configuration: Option<ID3D12SDKConfiguration1> = None;
        D3D12GetInterface(&CLSID_D3D12SDKConfiguration, &mut configuration)?;
        let configuration = configuration.ok_or_else(Error::empty)?;
        let factory: ID3D12DeviceFactory =
            configuration.CreateDeviceFactory(VERSION, PCSTR(path.as_ptr()))?;
        let mut device: Option<ID3D12Device> = None;
        factory.CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut device)?;
        device.ok_or_else(Error::empty)?
    };
    let file = file_behind(&device)?;
    let is_own = Path::new(&file)
        .parent()
        .is_some_and(|parent| parent.as_os_str().eq_ignore_ascii_case(&folder));
    if is_own { Ok(device) } else { Err(Error::new(E_UNEXPECTED, file)) }
}

fn file_behind(device: &ID3D12Device) -> Result<String> {
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let mut module = HMODULE::default();
    let mut path = [0; LONGEST_PATH];
    // SAFETY: a live object starts with the address of its table, and the pointers refer to
    // live locals.
    let length = unsafe {
        let table = *device.as_raw().cast::<*const c_void>();
        GetModuleHandleExW(flags, PCWSTR(table.cast()), &mut module)?;
        GetModuleFileNameW(Some(module), &mut path)
    };
    Ok(String::from_utf16_lossy(&path[..length as usize]))
}
