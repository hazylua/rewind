use windows::Win32::Foundation::{E_NOTIMPL, HMODULE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Error, Interface, Result};

use crate::chain::{Composition, open_for_composition, open_for_window};
use crate::options::Options;
use crate::overlay::Objects;
use crate::picture::{WHITE, picture};
use crate::window::Window;

pub struct Renderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext1,
    chain: IDXGISwapChain1,
    target: Option<ID3D11RenderTargetView>,
    description: DXGI_SWAP_CHAIN_DESC1,
    _composition: Option<Composition>,
}

impl Renderer {
    pub fn new(window: &Window, options: &Options) -> Result<Self> {
        let driver = if options.warp { D3D_DRIVER_TYPE_WARP } else { D3D_DRIVER_TYPE_HARDWARE };
        let (mut device, mut context) = (None, None);
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: options.size.0,
            Height: options.size.1,
            Format: options.format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: options.samples, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: if options.blit {
                DXGI_SWAP_EFFECT_DISCARD
            } else {
                DXGI_SWAP_EFFECT_FLIP_DISCARD
            },
            ..Default::default()
        };
        // SAFETY: every pointer refers to a live local, and the window is open.
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device: ID3D11Device = device.ok_or_else(Error::empty)?;
            let context = context.ok_or_else(Error::empty)?.cast()?;
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let (chain, composition) = if options.composition {
                let (chain, shown) =
                    open_for_composition(&factory, &device.cast()?, window, &description)?;
                (chain, Some(shown))
            } else {
                (open_for_window(&factory, &device.cast()?, window, &description)?, None)
            };
            let mut renderer = Self {
                device,
                context,
                chain,
                target: None,
                description,
                _composition: composition,
            };
            renderer.open_target()?;
            Ok(renderer)
        }
    }

    fn open_target(&mut self) -> Result<()> {
        // SAFETY: the swap chain has a first buffer, and the pointer a live field.
        unsafe {
            let buffer: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            self.device.CreateRenderTargetView(&buffer, None, Some(&mut self.target))
        }
    }
}

impl crate::Renderer for Renderer {
    fn draw(&mut self, number: u32) -> Result<()> {
        let target = self.target.as_ref().ok_or_else(Error::empty)?;
        let size = (self.description.Width, self.description.Height);
        let picture = picture(number, size, self.description.Format);
        // SAFETY: the view is of the current device.
        unsafe {
            self.context.ClearView(target, &picture.background, None);
            self.context.ClearView(target, &picture.row_colour, Some(&[picture.row]));
            self.context.ClearView(target, &WHITE, Some(&picture.white));
        }
        Ok(())
    }

    fn present(&mut self, vsync: bool, flags: DXGI_PRESENT) -> Result<()> {
        // SAFETY: the swap chain is live.
        unsafe { self.chain.Present(vsync.into(), flags).ok() }
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.target = None;
        // SAFETY: nothing refers to the buffers any more.
        unsafe {
            self.context.ClearState();
            self.context.Flush();
            let flags = DXGI_SWAP_CHAIN_FLAG(0);
            self.chain.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, flags)?;
        }
        (self.description.Width, self.description.Height) = (width, height);
        self.open_target()
    }

    fn objects(&self) -> Objects {
        Objects { chain: self.chain.as_raw(), queue: std::ptr::null_mut() }
    }

    fn lose_device(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
