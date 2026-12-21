mod decode;

use std::ptr::NonNull;
use std::slice;

use ffmpeg_next::codec::encoder;
use ffmpeg_next::{Error, codec, format, frame};
use ffmpeg_sys_next as sys;
use rewind_core::placement::Size;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_RESOURCE_MISC_SHARED, ID3D11Texture2D,
};
use windows::core::Interface;

pub use decode::{
    IndexEntry, Scaler, index_entries, is_reordered, open_known, pixels, seek_to_keyframe,
};

use super::d3d::Gpu;

/// A pool of NV12 textures on the shared device that FFmpeg's hardware encoders
/// read directly.
pub struct HardwareFrames {
    device: Buffer,
    frames: Buffer,
}

impl HardwareFrames {
    pub fn new(gpu: &Gpu, size: Size) -> Result<Self, Error> {
        // SAFETY: each FFmpeg object is initialised in the order its headers ask
        // for: allocate, fill in the public fields, then init. `data` and `hwctx`
        // have the types documented for D3D11VA contexts. FFmpeg releases the
        // device when the context is freed, so it gets its own reference.
        unsafe {
            let device = Buffer::own(sys::av_hwdevice_ctx_alloc(
                sys::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA,
            ))?;
            let context = (*device.0.as_ptr()).data.cast::<sys::AVHWDeviceContext>();
            let d3d11 = (*context).hwctx.cast::<sys::AVD3D11VADeviceContext>();
            (*d3d11).device = gpu.raw_device().clone().into_raw().cast();
            check(sys::av_hwdevice_ctx_init(device.0.as_ptr()))?;

            let frames = Buffer::own(sys::av_hwframe_ctx_alloc(device.0.as_ptr()))?;
            let context = (*frames.0.as_ptr()).data.cast::<sys::AVHWFramesContext>();
            (*context).format = sys::AVPixelFormat::AV_PIX_FMT_D3D11;
            (*context).sw_format = sys::AVPixelFormat::AV_PIX_FMT_NV12;
            (*context).width = size.width as i32;
            (*context).height = size.height as i32;
            // 0 lets the pool grow to what the encoder holds on to.
            (*context).initial_pool_size = 0;
            let d3d11 = (*context).hwctx.cast::<sys::AVD3D11VAFramesContext>();
            (*d3d11).BindFlags = D3D11_BIND_RENDER_TARGET.0 as u32;
            // Lets D3D12 write to them. AMD's encoder hangs on textures shared with
            // an NT handle, so this is the older kind.
            (*d3d11).MiscFlags = D3D11_RESOURCE_MISC_SHARED.0 as u32;
            check(sys::av_hwframe_ctx_init(frames.0.as_ptr()))?;

            Ok(Self { device, frames })
        }
    }

    /// Makes an encoder that isn't open yet take frames from this pool.
    pub fn attach(&self, encoder: &mut encoder::video::Video) -> Result<(), Error> {
        encoder.set_format(format::Pixel::D3D11);
        let device = self.device.share()?;
        let frames = self.frames.share()?;
        // SAFETY: the context is live and not open. It owns the two references
        // from here on and frees them with itself.
        unsafe {
            let context = encoder.as_mut_ptr();
            (*context).sw_pix_fmt = sys::AVPixelFormat::AV_PIX_FMT_NV12;
            (*context).hw_device_ctx = device.into_raw();
            (*context).hw_frames_ctx = frames.into_raw();
        }
        Ok(())
    }

    /// Takes a free texture from the pool. It returns there when the frame and
    /// the encoder's references to it are dropped.
    pub fn next_frame(&self) -> Result<(frame::Video, ID3D11Texture2D), Error> {
        let mut frame = frame::Video::empty();
        // SAFETY: the frame is empty and the pool initialised. For D3D11 frames
        // `data[0]` is the texture, and a pool that grows makes no texture arrays.
        // It is borrowed and cloned, which takes a reference of its own.
        unsafe {
            let raw = frame.as_mut_ptr();
            check(sys::av_hwframe_get_buffer(self.frames.0.as_ptr(), raw, 0))?;
            let pointer = (*raw).data[0].cast();
            let texture = ID3D11Texture2D::from_raw_borrowed(&pointer).ok_or(Error::Bug)?;
            let texture = texture.clone();
            Ok((frame, texture))
        }
    }
}

/// Everything a decoder needs to know about a stream, as text to compare.
pub fn describe(stream: &codec::Parameters) -> String {
    // SAFETY: the parameters are live, and FFmpeg keeps `extradata_size` bytes at
    // `extradata` unless that is null.
    let (width, height, rate, header) = unsafe {
        let raw = &*stream.as_ptr();
        let header = match NonNull::new(raw.extradata) {
            Some(data) => slice::from_raw_parts(data.as_ptr(), raw.extradata_size.max(0) as usize),
            None => &[],
        };
        (raw.width, raw.height, raw.sample_rate, header)
    };
    let header: String = header.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{:?} {width}x{height} {rate} {header}", stream.id())
}

/// An owned reference to an FFmpeg buffer.
struct Buffer(NonNull<sys::AVBufferRef>);

// SAFETY: FFmpeg counts buffer references atomically, and a `Buffer` is only
// used by the thread that currently owns it.
unsafe impl Send for Buffer {}

impl Buffer {
    /// Takes over a reference FFmpeg returned, which is null when out of memory.
    fn own(pointer: *mut sys::AVBufferRef) -> Result<Self, Error> {
        NonNull::new(pointer).map(Self).ok_or(Error::Other { errno: ffmpeg_next::error::ENOMEM })
    }

    fn share(&self) -> Result<Self, Error> {
        // SAFETY: `self` holds a live reference.
        Self::own(unsafe { sys::av_buffer_ref(self.0.as_ptr()) })
    }

    fn into_raw(self) -> *mut sys::AVBufferRef {
        let pointer = self.0.as_ptr();
        std::mem::forget(self);
        pointer
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let mut pointer = self.0.as_ptr();
        // SAFETY: `self` owns this reference and is going away.
        unsafe { sys::av_buffer_unref(&mut pointer) };
    }
}

fn check(code: i32) -> Result<(), Error> {
    if code < 0 { Err(Error::from(code)) } else { Ok(()) }
}
