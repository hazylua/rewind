//! What the review window needs to decode segments and show them.

use std::ffi::CString;
use std::path::Path;
use std::ptr::{self, NonNull};

use ffmpeg_next::{Error, format, frame};
use ffmpeg_sys_next as sys;
use rewind_core::placement::Size;

use super::check;

/// Opens a file without reading ahead to find out what is in it. That takes as
/// long as decoding part of it, and the formats in the buffer are known.
pub fn open_known(path: &Path) -> Result<format::context::Input, Error> {
    let path = path.to_str().and_then(|path| CString::new(path).ok()).ok_or(Error::InvalidData)?;
    let mut input = ptr::null_mut();
    // SAFETY: FFmpeg allocates the context, and frees it itself on failure.
    // Afterwards `Input` owns it.
    unsafe {
        check(sys::avformat_open_input(&mut input, path.as_ptr(), ptr::null(), ptr::null_mut()))?;
        Ok(format::context::Input::wrap(input))
    }
}

/// Scales frames and converts them to another format.
pub struct Scaler {
    context: NonNull<sys::SwsContext>,
    from: Shape,
    to: Shape,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shape {
    format: format::Pixel,
    size: Size,
}

impl Shape {
    fn of(frame: &frame::Video) -> Self {
        let size = Size { width: frame.width(), height: frame.height() };
        Self { format: frame.format(), size }
    }
}

// SAFETY: FFmpeg's scaler isn't tied to the thread that made it, and a `Scaler` is
// only used by the thread that currently owns it.
unsafe impl Send for Scaler {}

impl Scaler {
    /// To RGBA, from the colors the encoder wrote: BT.709 in limited range.
    pub fn to_rgba(from: &frame::Video, to: Size) -> Result<Self, Error> {
        let scaler = Self::new(from, Shape { format: format::Pixel::RGBA, size: to }, 1)?;
        // SAFETY: the context is live, and the coefficients are static tables.
        unsafe {
            let bt709 = sys::sws_getCoefficients(sys::SWS_CS_ITU709);
            check(sys::sws_setColorspaceDetails(
                scaler.context.as_ptr(),
                bt709,
                0,
                bt709,
                1,
                0,
                1 << 16,
                1 << 16,
            ))?;
        }
        Ok(scaler)
    }

    /// To a smaller format with the same colors, on `threads` threads.
    pub fn to_planes(from: &frame::Video, to: Size, threads: u32) -> Result<Self, Error> {
        Self::new(from, Shape { format: format::Pixel::YUV420P, size: to }, threads)
    }

    fn new(from: &frame::Video, to: Shape, threads: u32) -> Result<Self, Error> {
        let from = Shape::of(from);
        let length = |length: u32| i32::try_from(length).map_err(|_| Error::InvalidData);
        // SAFETY: `scaler` owns the context from the start and frees it if anything
        // fails. The fields may be set until the context is initialised.
        unsafe {
            let context = NonNull::new(sys::sws_alloc_context());
            let context = context.ok_or(Error::Other { errno: ffmpeg_next::error::ENOMEM })?;
            let scaler = Self { context, from, to };
            let fields = &mut *context.as_ptr();
            fields.flags = sys::SwsFlags::SWS_BILINEAR as u32;
            fields.threads = threads as i32;
            fields.src_w = length(from.size.width)?;
            fields.src_h = length(from.size.height)?;
            fields.src_format = sys::AVPixelFormat::from(from.format) as i32;
            fields.dst_w = length(to.size.width)?;
            fields.dst_h = length(to.size.height)?;
            fields.dst_format = sys::AVPixelFormat::from(to.format) as i32;
            check(sys::sws_init_context(context.as_ptr(), ptr::null_mut(), ptr::null_mut()))?;
            Ok(scaler)
        }
    }

    pub fn fits(&self, from: &frame::Video, to: Size) -> bool {
        self.from == Shape::of(from) && self.to.size == to
    }

    pub fn run(&mut self, frame: &frame::Video) -> Result<frame::Video, Error> {
        if self.from != Shape::of(frame) {
            return Err(Error::InvalidData);
        }
        let Size { width, height } = self.to.size;
        let mut scaled = frame::Video::new(self.to.format, width, height);
        // SAFETY: both frames are live and have the formats and sizes the context was
        // made for. `scaled` has buffers of its own.
        check(unsafe {
            sys::sws_scale_frame(self.context.as_ptr(), scaled.as_mut_ptr(), frame.as_ptr())
        })?;
        Ok(scaled)
    }
}

impl Drop for Scaler {
    fn drop(&mut self) {
        let mut context = self.context.as_ptr();
        // SAFETY: the scaler owns the context, and nothing uses it after this.
        unsafe { sys::sws_free_context(&mut context) }
    }
}

/// The pixels of an RGBA frame row by row, without padding.
pub fn pixels(frame: &frame::Video) -> Vec<u8> {
    let row = frame.width() as usize * 4;
    let height = frame.height() as usize;
    let mut pixels = Vec::with_capacity(row * height);
    for line in frame.data(0).chunks(frame.stride(0)).take(height) {
        pixels.extend_from_slice(&line[..row]);
    }
    pixels
}
