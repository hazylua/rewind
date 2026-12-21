//! What the review window needs to decode segments and show them.

use std::ffi::CString;
use std::path::Path;
use std::ptr;

use ffmpeg_next::software::scaling;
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

/// Scales frames and converts them to RGBA, with the colors the encoder wrote:
/// BT.709 in limited range.
pub struct Scaler {
    context: scaling::Context,
    scaled: frame::Video,
}

// SAFETY: FFmpeg's scaler isn't tied to the thread that made it, and a `Scaler` is
// only used by the thread that currently owns it.
unsafe impl Send for Scaler {}

impl Scaler {
    pub fn new(from: &frame::Video, to: Size) -> Result<Self, Error> {
        let mut context = scaling::Context::get(
            from.format(),
            from.width(),
            from.height(),
            format::Pixel::RGBA,
            to.width,
            to.height,
            scaling::Flags::BILINEAR,
        )?;
        // SAFETY: the context is live, and the coefficients are static tables.
        unsafe {
            let bt709 = sys::sws_getCoefficients(sys::SWS_CS_ITU709);
            check(sys::sws_setColorspaceDetails(
                context.as_mut_ptr(),
                bt709,
                0,
                bt709,
                1,
                0,
                1 << 16,
                1 << 16,
            ))?;
        }
        Ok(Self { context, scaled: frame::Video::empty() })
    }

    pub fn fits(&self, from: &frame::Video, to: Size) -> bool {
        let (input, output) = (self.context.input(), self.context.output());
        (input.format, input.width, input.height) == (from.format(), from.width(), from.height())
            && (output.width, output.height) == (to.width, to.height)
    }

    /// The pixels row by row, without padding.
    pub fn run(&mut self, frame: &frame::Video) -> Result<Vec<u8>, Error> {
        self.context.run(frame, &mut self.scaled)?;
        let row = self.scaled.width() as usize * 4;
        let height = self.scaled.height() as usize;
        let mut pixels = Vec::with_capacity(row * height);
        for line in self.scaled.data(0).chunks(self.scaled.stride(0)).take(height) {
            pixels.extend_from_slice(&line[..row]);
        }
        Ok(pixels)
    }
}
