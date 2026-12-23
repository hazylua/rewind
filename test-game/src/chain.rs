use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::{DXGI_SWAP_CHAIN_DESC1, IDXGIFactory2, IDXGISwapChain1};
use windows::core::{IUnknown, Result};

use crate::window::Window;

pub struct Composition {
    _device: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
}

pub fn open_for_window(
    factory: &IDXGIFactory2,
    device: &IUnknown,
    window: &Window,
    description: &DXGI_SWAP_CHAIN_DESC1,
) -> Result<IDXGISwapChain1> {
    // SAFETY: every pointer refers to a live local, and the window is open.
    unsafe { factory.CreateSwapChainForHwnd(device, window.0, description, None, None) }
}

pub fn open_for_composition(
    factory: &IDXGIFactory2,
    device: &IUnknown,
    window: &Window,
    description: &DXGI_SWAP_CHAIN_DESC1,
) -> Result<(IDXGISwapChain1, Composition)> {
    // SAFETY: every pointer refers to a live local, and the window is open.
    unsafe {
        let chain = factory.CreateSwapChainForComposition(device, description, None)?;
        let device: IDCompositionDevice = DCompositionCreateDevice(None)?;
        let target = device.CreateTargetForHwnd(window.0, true)?;
        let visual = device.CreateVisual()?;
        visual.SetContent(&chain)?;
        target.SetRoot(&visual)?;
        device.Commit()?;
        Ok((chain, Composition { _device: device, _target: target, _visual: visual }))
    }
}
