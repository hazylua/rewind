use std::mem::ManuallyDrop;
use std::thread;
use std::time::Duration;

use rewind_core::placement::{Placement, Rect, Size};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_WAS_STILL_DRAWING, IDXGIAdapter1, IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::core::Interface;
use windows_capture::monitor::Monitor;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no graphics adapter drives the captured monitor")]
    NoAdapterForMonitor,
    #[error("no graphics adapter has \"{0}\" in its name")]
    NoAdapterNamed(String),
    #[error("the graphics driver can't convert {from:?} to NV12 video at {to:?}")]
    ConversionUnsupported { from: Size, to: Size },
    #[error("Direct3D call failed: {0}")]
    Direct3D(#[from] windows::core::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

/// The one D3D11 device that capture, conversion and encoding share.
#[derive(Clone)]
pub struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    pub adapter_name: String,
    pub luid: u64,
    pub vendor: Vendor,
}

#[derive(Clone)]
pub struct Texture {
    raw: ID3D11Texture2D,
    /// Index into the texture array, 0 for a plain texture.
    slice: u32,
    pub size: Size,
}

impl Gpu {
    /// Opens the adapter that drives `monitor`, or the first one whose name
    /// contains `adapter_name`, ignoring case.
    pub fn open(monitor: &Monitor, adapter_name: Option<&str>) -> Result<Self, Error> {
        let adapter = match adapter_name {
            Some(name) => find_adapter(|adapter| adapter_name_contains(adapter, name))?
                .ok_or_else(|| Error::NoAdapterNamed(name.to_owned()))?,
            None => find_adapter(|adapter| drives_monitor(adapter, monitor))?
                .ok_or(Error::NoAdapterForMonitor)?,
        };

        let mut device = None;
        let mut context = None;
        // SAFETY: the out pointers refer to live locals for the whole call.
        let description = unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            adapter.GetDesc1()?
        };
        let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
        let context: ID3D11DeviceContext = context.ok_or_else(windows::core::Error::empty)?;
        // SAFETY: the interface comes from the live device. The capture and
        // encode threads both use the immediate context, which needs this lock.
        unsafe {
            let _was_protected = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        }

        Ok(Self {
            device,
            context,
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

    pub(super) fn raw_context(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    /// A BGRA texture that can receive captured frames and be converted.
    pub fn create_bgra_texture(&self, size: Size) -> Result<Texture, Error> {
        let bind = D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0;
        self.create_texture(size, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, bind)
    }

    fn create_texture(
        &self,
        size: Size,
        format: DXGI_FORMAT,
        usage: D3D11_USAGE,
        bind: i32,
    ) -> Result<Texture, Error> {
        let cpu_access = if usage == D3D11_USAGE_STAGING { D3D11_CPU_ACCESS_READ.0 } else { 0 };
        let description = D3D11_TEXTURE2D_DESC {
            Width: size.width,
            Height: size.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: usage,
            BindFlags: bind as u32,
            CPUAccessFlags: cpu_access as u32,
            MiscFlags: 0,
        };
        let mut raw = None;
        // SAFETY: both pointers refer to live locals for the whole call.
        unsafe { self.device.CreateTexture2D(&description, None, Some(&mut raw))? };
        let raw = raw.ok_or_else(windows::core::Error::empty)?;
        Ok(Texture { raw, slice: 0, size })
    }

    /// Queues a GPU copy between two textures of the same size and format and
    /// submits it, so `from` may be handed back to its owner right away.
    pub fn copy(&self, from: &Texture, to: &Texture) {
        // SAFETY: both textures belong to this device and stay alive during the
        // call. D3D11 ignores a copy whose sizes or formats don't match.
        unsafe {
            self.context
                .CopySubresourceRegion(&to.raw, to.slice, 0, 0, 0, &from.raw, from.slice, None);
            self.context.Flush();
        }
    }
}

impl Texture {
    /// Wraps a texture created elsewhere on the shared device.
    pub(super) fn from_raw(raw: ID3D11Texture2D, slice: u32) -> Self {
        let mut description = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the out pointer refers to a live local.
        unsafe { raw.GetDesc(&mut description) };
        Self { raw, slice, size: Size { width: description.Width, height: description.Height } }
    }
}

/// Converts captured BGRA textures to NV12 on the GPU's video processor,
/// scaling and letterboxing in the same pass.
pub struct Nv12Converter {
    gpu: Gpu,
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    processors: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    from: Size,
    to: Size,
}

impl Nv12Converter {
    pub fn new(gpu: &Gpu, from: Size, to: Size) -> Result<Self, Error> {
        let device: ID3D11VideoDevice = gpu.device.cast()?;
        let context: ID3D11VideoContext1 = gpu.context.cast()?;
        // The rates only matter for frame-rate conversion, which isn't used.
        let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: from.width,
            InputHeight: from.height,
            OutputFrameRate: rate,
            OutputWidth: to.width,
            OutputHeight: to.height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        // SAFETY: all interfaces come from the same live device, and the
        // pointers refer to live locals.
        unsafe {
            let processors = device.CreateVideoProcessorEnumerator(&content)?;
            let input = processors.CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM)?;
            let output = processors.CheckVideoProcessorFormat(DXGI_FORMAT_NV12)?;
            if input & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32 == 0
                || output & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32 == 0
            {
                return Err(Error::ConversionUnsupported { from, to });
            }
            let processor = device.CreateVideoProcessor(&processors, 0)?;

            context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            // Off, or some drivers sharpen and denoise the picture.
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamColorSpace1(
                &processor,
                0,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
            context.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            );
            Ok(Self { gpu: gpu.clone(), device, context, processors, processor, from, to })
        }
    }

    pub fn source_size(&self) -> Size {
        self.from
    }

    /// Queues the conversion of `source` into `target`, an NV12 texture.
    pub fn convert(
        &self,
        source: &Texture,
        placement: Placement,
        target: &Texture,
    ) -> Result<(), Error> {
        let input_view = self.input_view(source)?;
        let output_view = self.output_view(target)?;
        let whole_target = to_rect(Rect { x: 0, y: 0, size: self.to });

        // SAFETY: the views and the processor share one device, and every pointer
        // refers to a local that outlives the call using it. The stream struct
        // holds the input view as `ManuallyDrop`; it is released once, below.
        unsafe {
            self.context.VideoProcessorSetOutputTargetRect(
                &self.processor,
                true,
                Some(&whole_target),
            );
            self.context.VideoProcessorSetStreamSourceRect(
                &self.processor,
                0,
                true,
                Some(&to_rect(placement.source)),
            );
            self.context.VideoProcessorSetStreamDestRect(
                &self.processor,
                0,
                true,
                Some(&to_rect(placement.target)),
            );

            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(input_view)),
                ..Default::default()
            };
            let result = self.context.VideoProcessorBlt(
                &self.processor,
                &output_view,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            self.gpu.context.Flush();
            Ok(result?)
        }
    }

    fn input_view(&self, source: &Texture) -> Result<ID3D11VideoProcessorInputView, Error> {
        let description = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: source.slice },
            },
        };
        let mut view = None;
        // SAFETY: the texture and enumerator share one device, and both pointers
        // refer to live locals.
        unsafe {
            self.device.CreateVideoProcessorInputView(
                &source.raw,
                &self.processors,
                &description,
                Some(&mut view),
            )?;
        }
        Ok(view.ok_or_else(windows::core::Error::empty)?)
    }

    fn output_view(&self, target: &Texture) -> Result<ID3D11VideoProcessorOutputView, Error> {
        let description = if target.slice == 0 {
            D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            }
        } else {
            D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                        MipSlice: 0,
                        FirstArraySlice: target.slice,
                        ArraySize: 1,
                    },
                },
            }
        };
        let mut view = None;
        // SAFETY: the texture and enumerator share one device, and both pointers
        // refer to live locals.
        unsafe {
            self.device.CreateVideoProcessorOutputView(
                &target.raw,
                &self.processors,
                &description,
                Some(&mut view),
            )?;
        }
        Ok(view.ok_or_else(windows::core::Error::empty)?)
    }
}

/// Brings converted frames into CPU memory.
pub struct Nv12Readback {
    gpu: Gpu,
    /// Where the converter writes the frame to read next.
    pub target: Texture,
    staging: Texture,
}

/// NV12 pixels in CPU memory. Both planes have rows of `stride` bytes.
pub struct Nv12Planes<'a> {
    pub luma: &'a [u8],
    pub chroma: &'a [u8],
    pub stride: usize,
}

impl Nv12Readback {
    pub fn new(gpu: &Gpu, size: Size) -> Result<Self, Error> {
        let target = gpu.create_texture(
            size,
            DXGI_FORMAT_NV12,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET.0,
        )?;
        let staging = gpu.create_texture(size, DXGI_FORMAT_NV12, D3D11_USAGE_STAGING, 0)?;
        Ok(Self { gpu: gpu.clone(), target, staging })
    }

    /// Waits for the GPU to finish `target` and passes its pixels to `read`.
    pub fn read(&mut self, read: impl FnOnce(Nv12Planes)) -> Result<(), Error> {
        self.gpu.copy(&self.target, &self.staging);
        let mapped = self.map_when_ready()?;

        let stride = mapped.RowPitch as usize;
        let rows = self.staging.size.height as usize;
        // SAFETY: a mapped NV12 texture is `rows` rows of luma followed by half
        // as many rows of interleaved chroma, all `RowPitch` bytes long. The
        // slice ends before `Unmap`, because `read` can't keep what it borrows.
        unsafe {
            let pixels =
                std::slice::from_raw_parts(mapped.pData.cast::<u8>(), stride * (rows + rows / 2));
            let (luma, chroma) = pixels.split_at(stride * rows);
            read(Nv12Planes { luma, chroma, stride });
            self.gpu.context.Unmap(&self.staging.raw, 0);
        }
        Ok(())
    }

    /// Polls instead of blocking in `Map`: a blocking call holds the device's
    /// multithread lock, and the capture callback would wait for it.
    fn map_when_ready(&self) -> Result<D3D11_MAPPED_SUBRESOURCE, Error> {
        loop {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: the staging texture was created for CPU reads and isn't
            // mapped yet; the out pointer refers to a live local.
            let result = unsafe {
                self.gpu.context.Map(
                    &self.staging.raw,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
            };
            match result {
                Ok(()) => return Ok(mapped),
                Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                    thread::sleep(Duration::from_micros(200));
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}

fn to_rect(rect: Rect) -> RECT {
    RECT {
        left: rect.x as i32,
        top: rect.y as i32,
        right: (rect.x + rect.size.width) as i32,
        bottom: (rect.y + rect.size.height) as i32,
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
