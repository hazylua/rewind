use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::Common::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub width: u32,
    pub height: u32,
    pub format: DXGI_FORMAT,
}

#[derive(Clone, Copy)]
pub struct Names {
    pub process: u32,
    pub session: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Copied {
    pub texture: u64,
    pub fence: u64,
    pub fence_value: u64,
}

pub fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn adapter_number(id: LUID) -> u64 {
    u64::from(id.HighPart as u32) << 32 | u64::from(id.LowPart)
}

pub fn without_gamma(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
        | DXGI_FORMAT_B8G8R8A8_TYPELESS => Some(DXGI_FORMAT_B8G8R8A8_UNORM),
        DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        | DXGI_FORMAT_R8G8B8A8_TYPELESS => Some(DXGI_FORMAT_R8G8B8A8_UNORM),
        DXGI_FORMAT_R10G10B10A2_UNORM | DXGI_FORMAT_R10G10B10A2_TYPELESS => {
            Some(DXGI_FORMAT_R10G10B10A2_UNORM)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_keep_the_channels_and_drop_the_gamma_conversion() {
        let same = [
            (DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_FORMAT_B8G8R8A8_UNORM),
            (DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, DXGI_FORMAT_R8G8B8A8_UNORM),
            (DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM),
        ];
        for (from, to) in same {
            assert_eq!(without_gamma(from), Some(to));
        }
        assert_eq!(without_gamma(DXGI_FORMAT_R16G16B16A16_FLOAT), None);
    }
}
