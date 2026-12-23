mod compare;
mod compute;
mod shared;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Direct3D12::{D3D12CreateDevice, ID3D12Device};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::core::Interface;
use windows_capture::monitor::Monitor;

use crate::messages::message;

pub use compare::Comparer;
pub use compute::{
    ComputeQueue, Nv12Converter, Nv12Planes, Nv12Readback, SharedTextures, Texture,
    create_bgra_texture, create_texture_like,
};
pub use shared::{SharedFence, open_texture};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}", message!("graphics.noAdapterForMonitor"))]
    NoAdapterForMonitor,
    #[error("{}", message!("graphics.noAdapterNamed", name = .0))]
    NoAdapterNamed(String),
    #[error("{}", message!("graphics.cantCompileShader", error = .0))]
    Shader(String),
    #[error("{}", message!("graphics.direct3dFailed", error = .0))]
    Direct3D(#[from] windows::core::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

#[derive(Clone)]
pub struct Gpu {
    device: ID3D11Device,
    compute_device: ID3D12Device,
    pub adapter_name: String,
    pub luid: u64,
    pub vendor: Vendor,
}

impl Gpu {
    pub fn open(monitor: &Monitor, adapter_name: Option<&str>) -> Result<Self, Error> {
        let adapter = match adapter_name {
            Some(name) => {
                find_adapter_named(name)?.ok_or_else(|| Error::NoAdapterNamed(name.to_owned()))?
            }
            None => find_adapter(|adapter| drives_monitor(adapter, monitor))?
                .ok_or(Error::NoAdapterForMonitor)?,
        };

        let mut device = None;
        let mut context = None;
        let mut compute_device = None;
        // SAFETY: the out pointers refer to live locals for the whole call.
        let description = unsafe {
            let description = adapter.GetDesc1()?;
            let video = if is_software(&adapter)? {
                Default::default()
            } else {
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT
            };
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | video,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut compute_device)?;
            description
        };
        let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
        let compute_device = compute_device.ok_or_else(windows::core::Error::empty)?;
        let context: ID3D11DeviceContext = context.ok_or_else(windows::core::Error::empty)?;
        // SAFETY: the interface comes from the live device. The capture and
        // encode threads both use the immediate context, which needs this lock.
        unsafe {
            let _was_protected = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        }

        Ok(Self {
            device,
            compute_device,
            adapter_name: wide_to_string(&description.Description),
            luid: u64::from(description.AdapterLuid.HighPart as u32) << 32
                | u64::from(description.AdapterLuid.LowPart),
            vendor: match description.VendorId {
                0x10DE => Vendor::Nvidia,
                0x1002 => Vendor::Amd,
                0x8086 => Vendor::Intel,
                _ => Vendor::Other,
            },
        })
    }

    pub(super) fn raw_device(&self) -> &ID3D11Device {
        &self.device
    }
}

fn find_adapter(
    matches: impl Fn(&IDXGIAdapter1) -> Result<bool, Error>,
) -> Result<Option<IDXGIAdapter1>, Error> {
    // SAFETY: creating a factory has no preconditions.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    for index in 0.. {
        // SAFETY: the factory is live. Listing ends with an error past the last adapter.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else { break };
        if matches(&adapter)? {
            return Ok(Some(adapter));
        }
    }
    Ok(None)
}

fn find_adapter_named(name: &str) -> Result<Option<IDXGIAdapter1>, Error> {
    let software =
        find_adapter(|adapter| Ok(is_software(adapter)? && adapter_name_contains(adapter, name)?))?;
    match software {
        Some(adapter) => Ok(Some(adapter)),
        None => find_adapter(|adapter| adapter_name_contains(adapter, name)),
    }
}

fn is_software(adapter: &IDXGIAdapter1) -> Result<bool, Error> {
    // SAFETY: the adapter is live.
    let description = unsafe { adapter.GetDesc1()? };
    Ok(description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0)
}

fn adapter_name_contains(adapter: &IDXGIAdapter1, name: &str) -> Result<bool, Error> {
    // SAFETY: the adapter is live.
    let description = unsafe { adapter.GetDesc1()? };
    let adapter_name = wide_to_string(&description.Description).to_lowercase();
    Ok(adapter_name.contains(&name.trim().to_lowercase()))
}

fn drives_monitor(adapter: &IDXGIAdapter1, monitor: &Monitor) -> Result<bool, Error> {
    let monitor = HMONITOR(monitor.as_raw_hmonitor());
    for index in 0.. {
        // SAFETY: the adapter is live. Listing ends with an error past the last output.
        let Ok(output) = (unsafe { adapter.EnumOutputs(index) }) else { break };
        // SAFETY: the output was just returned by the live adapter.
        if unsafe { output.GetDesc()? }.Monitor == monitor {
            return Ok(true);
        }
    }
    Ok(false)
}

fn wide_to_string(wide: &[u16]) -> String {
    let end = wide.iter().position(|unit| *unit == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}
