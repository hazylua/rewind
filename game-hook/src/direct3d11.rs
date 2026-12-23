use std::os::windows::io::{FromRawHandle, OwnedHandle};

use game_link::{Refusal, SLOTS, fence_name, texture_name};
use windows::Win32::Foundation::GENERIC_ALL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIResource1, IDXGISwapChain};
use windows::core::{Error, HSTRING, Interface, Result};

use crate::textures::{Copied, Names, Shape, adapter_number, next_number};

pub struct Copier {
    device: ID3D11Device,
    context: ID3D11DeviceContext4,
    fence: ID3D11Fence,
    fence_number: u64,
    _fence_name: OwnedHandle,
    submitted: u64,
    names: Names,
    slots: [Option<Slot>; SLOTS],
    resolved: Option<Resolved>,
}

struct Slot {
    texture: ID3D11Texture2D,
    number: u64,
    _name: OwnedHandle,
    shape: Shape,
}

struct Resolved {
    texture: ID3D11Texture2D,
    shape: Shape,
}

impl Copier {
    pub fn new(
        device: ID3D11Device,
        adapter: u64,
        names: Names,
    ) -> std::result::Result<Self, Refusal> {
        if adapter_of(&device).map_err(|_| Refusal::Direct3D)? != adapter {
            return Err(Refusal::OtherAdapter);
        }
        Self::open(device, names).map_err(|_| Refusal::Direct3D)
    }

    fn open(device: ID3D11Device, names: Names) -> Result<Self> {
        let fence_number = next_number();
        let mut fence: Option<ID3D11Fence> = None;
        // SAFETY: the device is live, the pointer refers to a live local, and the handle
        // is new and closed once.
        unsafe {
            let context = device.GetImmediateContext()?.cast()?;
            let device5: ID3D11Device5 = device.cast()?;
            device5.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence)?;
            let fence = fence.ok_or_else(Error::empty)?;
            let name = HSTRING::from(fence_name(names.process, names.session, fence_number));
            let handle = fence.CreateSharedHandle(None, GENERIC_ALL.0, &name)?;
            Ok(Self {
                device,
                context,
                fence,
                fence_number,
                _fence_name: OwnedHandle::from_raw_handle(handle.0),
                submitted: 0,
                names,
                slots: Default::default(),
                resolved: None,
            })
        }
    }

    pub fn has_lost_device(&self) -> bool {
        // SAFETY: the device is live.
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }

    pub fn is_for(&self, device: &ID3D11Device) -> bool {
        self.device == *device
    }

    pub fn copy(&mut self, chain: &IDXGISwapChain, slot: usize, shape: Shape) -> Result<Copied> {
        if self.slots[slot].as_ref().is_none_or(|slot| slot.shape != shape) {
            self.slots[slot] = None;
            self.slots[slot] = Some(self.create_slot(shape)?);
        }
        let mut description = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: this runs on the thread that presents, which may use the immediate
        // context. The textures are of one device, and have the same size and channels.
        unsafe {
            let buffer: ID3D11Texture2D = chain.GetBuffer(0)?;
            buffer.GetDesc(&mut description);
            let source = if description.SampleDesc.Count > 1 {
                self.resolve(&buffer, shape, description.Format)?
            } else {
                buffer
            };
            let slot = self.slots[slot].as_ref().ok_or_else(Error::empty)?;
            self.context.CopyResource(&slot.texture, &source);
            self.submitted += 1;
            self.context.Signal(&self.fence, self.submitted)?;
            Ok(Copied {
                texture: slot.number,
                fence: self.fence_number,
                fence_value: self.submitted,
            })
        }
    }

    fn resolve(
        &mut self,
        buffer: &ID3D11Texture2D,
        shape: Shape,
        format: DXGI_FORMAT,
    ) -> Result<ID3D11Texture2D> {
        let shape = Shape { format, ..shape };
        let known = self.resolved.take().filter(|resolved| resolved.shape == shape);
        let resolved = match known {
            Some(resolved) => resolved,
            None => Resolved { texture: self.create_texture(shape, 0)?, shape },
        };
        // SAFETY: both textures have the same size and format, and one has one sample.
        unsafe { self.context.ResolveSubresource(&resolved.texture, 0, buffer, 0, format) };
        Ok(self.resolved.insert(resolved).texture.clone())
    }

    fn create_slot(&self, shape: Shape) -> Result<Slot> {
        let shared = D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0;
        let texture = self.create_texture(shape, shared)?;
        let number = next_number();
        let name = HSTRING::from(texture_name(self.names.process, self.names.session, number));
        let resource: IDXGIResource1 = texture.cast()?;
        // SAFETY: the texture is live, and the handle is new and closed once.
        let handle = unsafe {
            let handle = resource.CreateSharedHandle(None, GENERIC_ALL.0, &name)?;
            OwnedHandle::from_raw_handle(handle.0)
        };
        Ok(Slot { texture, number, _name: handle, shape })
    }

    fn create_texture(&self, shape: Shape, flags: i32) -> Result<ID3D11Texture2D> {
        let description = D3D11_TEXTURE2D_DESC {
            Width: shape.width,
            Height: shape.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: shape.format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            MiscFlags: flags as u32,
            ..Default::default()
        };
        let mut texture = None;
        // SAFETY: both pointers refer to live locals.
        unsafe { self.device.CreateTexture2D(&description, None, Some(&mut texture))? };
        texture.ok_or_else(Error::empty)
    }
}

fn adapter_of(device: &ID3D11Device) -> Result<u64> {
    // SAFETY: the device is live.
    let description = unsafe { device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? };
    Ok(adapter_number(description.AdapterLuid))
}
