//! Copies and converts frames on a D3D12 compute queue. Everything D3D11 submits
//! runs on the graphics queue, where each piece waits behind a whole frame of
//! the game. The compute queue is separate hardware and runs alongside.

use std::mem::{ManuallyDrop, transmute_copy};
use std::slice;

use rewind_core::placement::{Placement, Size};
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, ID3D11Texture2D,
};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIResource1;
use windows::core::{Interface, PCSTR, PCWSTR, s};

use super::{Error, Gpu};

const LUMA: DXGI_FORMAT = DXGI_FORMAT_R8_UNORM;
const CHROMA: DXGI_FORMAT = DXGI_FORMAT_R8G8_UNORM;
/// How many pixels in each direction one shader group covers.
const GROUP: u32 = 16;

/// A texture the compute queue can use.
pub struct Texture {
    pub(super) raw: ID3D12Resource,
    pub size: Size,
}

/// Textures made by D3D11, opened for D3D12. Windows and FFmpeg reuse a few, so
/// each is opened once.
#[derive(Default)]
pub struct SharedTextures(Vec<(ID3D11Texture2D, Texture)>);

impl SharedTextures {
    /// `texture` has to be created as shareable.
    pub fn open(&mut self, gpu: &Gpu, texture: &ID3D11Texture2D) -> Result<&Texture, Error> {
        let index = match self.0.iter().position(|(known, _)| known == texture) {
            Some(index) => index,
            None => {
                self.0.push((texture.clone(), open_shared(gpu, texture)?));
                self.0.len() - 1
            }
        };
        Ok(&self.0[index].1)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

fn open_shared(gpu: &Gpu, texture: &ID3D11Texture2D) -> Result<Texture, Error> {
    let resource: IDXGIResource1 = texture.cast()?;
    let mut description = D3D11_TEXTURE2D_DESC::default();
    let mut raw: Option<ID3D12Resource> = None;
    // SAFETY: the out pointers refer to live locals. An NT handle is new and
    // closed once, after its last use. The older kind belongs to the texture and
    // must not be closed.
    unsafe {
        texture.GetDesc(&mut description);
        let has_nt_handle = D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0 as u32;
        if description.MiscFlags & has_nt_handle == 0 {
            gpu.compute_device.OpenSharedHandle(resource.GetSharedHandle()?, &mut raw)?;
        } else {
            let handle = resource.CreateSharedHandle(None, GENERIC_ALL.0, PCWSTR::null())?;
            let opened = gpu.compute_device.OpenSharedHandle(handle, &mut raw);
            CloseHandle(handle)?;
            opened?;
        }
    }
    let raw = raw.ok_or_else(windows::core::Error::empty)?;
    Ok(Texture { raw, size: Size { width: description.Width, height: description.Height } })
}

/// Runs one piece of work at a time and waits for it. That takes a fraction of a
/// millisecond, also while a game keeps the graphics queue full.
pub struct ComputeQueue {
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    submitted: u64,
}

impl ComputeQueue {
    pub fn new(gpu: &Gpu) -> Result<Self, Error> {
        let device = &gpu.compute_device;
        let kind = D3D12_COMMAND_LIST_TYPE_COMPUTE;
        let description = D3D12_COMMAND_QUEUE_DESC {
            Type: kind,
            // Ahead of normal compute work, where the driver allows it.
            Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0,
            ..Default::default()
        };
        // SAFETY: the device is live and the description a live local.
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind)?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, kind, &allocator, None)?;
            // Lists start out open, and `run` opens them itself.
            list.Close()?;
            Ok(Self {
                queue: device.CreateCommandQueue(&description)?,
                allocator,
                list,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                submitted: 0,
            })
        }
    }

    /// Copies between textures of the same size and format.
    pub fn copy(&mut self, from: &Texture, to: &Texture) -> Result<(), Error> {
        self.run(|list| {
            let from = InState::new(list, &from.raw, D3D12_RESOURCE_STATE_COPY_SOURCE);
            let to = InState::new(list, &to.raw, D3D12_RESOURCE_STATE_COPY_DEST);
            // SAFETY: both textures outlive the wait in `run`, and D3D12 rejects
            // the list if they don't match.
            unsafe { list.CopyResource(to.raw, from.raw) };
        })
    }

    /// Records commands, submits them and waits until the GPU has run them, so
    /// everything they use only has to live through this call.
    pub(super) fn run(
        &mut self,
        record: impl FnOnce(&ID3D12GraphicsCommandList),
    ) -> Result<(), Error> {
        // SAFETY: the previous list has finished, so its memory can be reused. A
        // null event makes `SetEventOnCompletion` wait instead of returning.
        unsafe {
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
            record(&self.list);
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.submitted += 1;
            self.queue.Signal(&self.fence, self.submitted)?;
            Ok(self.fence.SetEventOnCompletion(self.submitted, HANDLE::default())?)
        }
    }
}

/// A texture switched to a state for as long as this lives. Between uses all
/// textures are in the common state, which D3D11 and other queues expect.
pub(super) struct InState<'a> {
    list: &'a ID3D12GraphicsCommandList,
    raw: &'a ID3D12Resource,
    state: D3D12_RESOURCE_STATES,
}

impl<'a> InState<'a> {
    pub(super) fn new(
        list: &'a ID3D12GraphicsCommandList,
        raw: &'a ID3D12Resource,
        state: D3D12_RESOURCE_STATES,
    ) -> Self {
        transition(list, raw, D3D12_RESOURCE_STATE_COMMON, state);
        Self { list, raw, state }
    }
}

impl Drop for InState<'_> {
    fn drop(&mut self) {
        transition(self.list, self.raw, self.state, D3D12_RESOURCE_STATE_COMMON);
    }
}

fn transition(
    list: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: borrow(resource),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    // SAFETY: the list is open, and the barrier only borrows a live resource.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// For structs that hold an interface without owning it. The result must not
/// outlive `resource`.
fn borrow(resource: &ID3D12Resource) -> ManuallyDrop<Option<ID3D12Resource>> {
    // SAFETY: an interface and an optional interface are both one pointer, and
    // `ManuallyDrop` never releases the reference this doesn't own.
    unsafe { transmute_copy(resource) }
}

/// A compute shader and its bindings, which the shader source declares.
pub(super) struct Pipeline {
    signature: ID3D12RootSignature,
    state: ID3D12PipelineState,
}

impl Pipeline {
    pub(super) fn new(device: &ID3D12Device, source: &str) -> Result<Self, Error> {
        let shader = compile_shader(source)?;
        // SAFETY: the shader bytes and the description are live for each call,
        // and the shader holds the root signature.
        unsafe {
            let signature: ID3D12RootSignature = device.CreateRootSignature(0, &shader)?;
            let mut description = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: shader.as_ptr().cast(),
                    BytecodeLength: shader.len(),
                },
                ..Default::default()
            };
            let state = device.CreateComputePipelineState(&description);
            ManuallyDrop::drop(&mut description.pRootSignature);
            Ok(Self { signature, state: state? })
        }
    }

    pub(super) fn bind(&self, list: &ID3D12GraphicsCommandList) {
        // SAFETY: the list is open, and `ComputeQueue::run` waits for it while
        // this is borrowed.
        unsafe {
            list.SetComputeRootSignature(&self.signature);
            list.SetPipelineState(&self.state);
        }
    }
}

/// Converts captured textures to NV12 video of one size.
pub struct Nv12Converter {
    gpu: Gpu,
    queue: ComputeQueue,
    pipeline: Pipeline,
    /// The source, luma and chroma, in this order.
    descriptors: ID3D12DescriptorHeap,
    luma: ID3D12Resource,
    chroma: ID3D12Resource,
    size: Size,
}

/// NV12 pixels in CPU memory. Both planes have rows of `stride` bytes.
pub struct Nv12Planes<'a> {
    pub luma: &'a [u8],
    pub chroma: &'a [u8],
    pub stride: usize,
}

/// CPU-readable memory for one converted frame.
pub struct Nv12Readback {
    buffer: ID3D12Resource,
    stride: u32,
    luma_bytes: u32,
    chroma_bytes: u32,
}

impl Nv12Converter {
    /// `size` has to be even in both directions.
    pub fn new(gpu: &Gpu, size: Size) -> Result<Self, Error> {
        let device = &gpu.compute_device;
        let writable = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let luma = create_texture(device, size, LUMA, writable)?;
        let chroma = create_texture(device, half(size), CHROMA, writable)?;
        let heap = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 3,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        };
        // SAFETY: the description is a live local, and the heap has 3 entries.
        unsafe {
            let descriptors: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&heap)?;
            for (index, plane) in [(1, &luma), (2, &chroma)] {
                let entry = descriptor(device, &descriptors, index);
                device.CreateUnorderedAccessView(plane, None, None, entry);
            }
            Ok(Self {
                queue: ComputeQueue::new(gpu)?,
                gpu: gpu.clone(),
                pipeline: Pipeline::new(device, include_str!("nv12.hlsl"))?,
                descriptors,
                luma,
                chroma,
                size,
            })
        }
    }

    /// Converts `source` into `target`, an NV12 texture of the video's size.
    pub fn convert(
        &mut self,
        source: &Texture,
        placement: Placement,
        target: &Texture,
    ) -> Result<(), Error> {
        let luma_to = subresource(&target.raw, 0);
        let chroma_to = subresource(&target.raw, 1);
        self.run(source, placement, |list, luma, chroma| {
            let _target = InState::new(list, &target.raw, D3D12_RESOURCE_STATE_COPY_DEST);
            // SAFETY: the locations borrow textures that outlive the wait. NV12
            // planes accept copies from the formats of `luma` and `chroma`.
            unsafe {
                list.CopyTextureRegion(&luma_to, 0, 0, 0, luma, None);
                list.CopyTextureRegion(&chroma_to, 0, 0, 0, chroma, None);
            }
        })
    }

    pub fn create_readback(&self) -> Result<Nv12Readback, Error> {
        let Size { width, height } = self.size;
        let stride = width.next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT);
        let luma_bytes = (stride * height).next_multiple_of(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT);
        let chroma_bytes = stride * height / 2;
        let description = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: u64::from(luma_bytes + chroma_bytes),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let buffer = create_resource(
            &self.gpu.compute_device,
            D3D12_HEAP_TYPE_READBACK,
            &description,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )?;
        Ok(Nv12Readback { buffer, stride, luma_bytes, chroma_bytes })
    }

    /// Converts `source` and passes the pixels to `read`.
    pub fn convert_to_memory<T>(
        &mut self,
        source: &Texture,
        placement: Placement,
        readback: &mut Nv12Readback,
        read: impl FnOnce(Nv12Planes) -> T,
    ) -> Result<T, Error> {
        let luma_to = readback.plane(0, LUMA, self.size);
        let chroma_to = readback.plane(readback.luma_bytes, CHROMA, half(self.size));
        self.run(source, placement, |list, luma, chroma| {
            // SAFETY: the locations borrow resources that outlive the wait, and
            // the buffer was sized for both planes.
            unsafe {
                list.CopyTextureRegion(&luma_to, 0, 0, 0, luma, None);
                list.CopyTextureRegion(&chroma_to, 0, 0, 0, chroma, None);
            }
        })?;

        let mut data = std::ptr::null_mut();
        // SAFETY: the GPU has finished writing. The buffer is this long, and
        // `read` can't keep the slices, since its result can't borrow them.
        unsafe {
            readback.buffer.Map(0, None, Some(&mut data))?;
            let bytes = (readback.luma_bytes + readback.chroma_bytes) as usize;
            let pixels = slice::from_raw_parts(data.cast::<u8>(), bytes);
            let (luma, chroma) = pixels.split_at(readback.luma_bytes as usize);
            let value = read(Nv12Planes { luma, chroma, stride: readback.stride as usize });
            readback.buffer.Unmap(0, None);
            Ok(value)
        }
    }

    /// Converts `source` into the two planes, then runs the copies out of them.
    fn run(
        &mut self,
        source: &Texture,
        placement: Placement,
        copy_out: impl FnOnce(
            &ID3D12GraphicsCommandList,
            &D3D12_TEXTURE_COPY_LOCATION,
            &D3D12_TEXTURE_COPY_LOCATION,
        ),
    ) -> Result<(), Error> {
        let device = &self.gpu.compute_device;
        let constants = shader_constants(placement, source.size);
        let (luma, chroma) = (&self.luma, &self.chroma);
        // SAFETY: the queue is idle between calls, so the descriptor isn't in use.
        unsafe {
            let entry = descriptor(device, &self.descriptors, 0);
            device.CreateShaderResourceView(&source.raw, None, entry);
        }
        self.queue.run(|list| {
            {
                let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
                let write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
                let _source = InState::new(list, &source.raw, read);
                let _luma = InState::new(list, luma, write);
                let _chroma = InState::new(list, chroma, write);
                self.pipeline.bind(list);
                // SAFETY: the bindings match the root signature in the shader,
                // and everything bound outlives the wait in `ComputeQueue::run`.
                unsafe {
                    list.SetDescriptorHeaps(&[Some(self.descriptors.clone())]);
                    list.SetComputeRoot32BitConstants(
                        0,
                        constants.len() as u32,
                        constants.as_ptr().cast(),
                        0,
                    );
                    list.SetComputeRootDescriptorTable(
                        1,
                        self.descriptors.GetGPUDescriptorHandleForHeapStart(),
                    );
                    let Size { width, height } = self.size;
                    list.Dispatch(width.div_ceil(GROUP), height.div_ceil(GROUP), 1);
                }
            }
            let _luma = InState::new(list, luma, D3D12_RESOURCE_STATE_COPY_SOURCE);
            let _chroma = InState::new(list, chroma, D3D12_RESOURCE_STATE_COPY_SOURCE);
            copy_out(list, &subresource(luma, 0), &subresource(chroma, 0));
        })
    }
}

impl Nv12Readback {
    fn plane(&self, offset: u32, format: DXGI_FORMAT, size: Size) -> D3D12_TEXTURE_COPY_LOCATION {
        D3D12_TEXTURE_COPY_LOCATION {
            pResource: borrow(&self.buffer),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: u64::from(offset),
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: format,
                        Width: size.width,
                        Height: size.height,
                        Depth: 1,
                        RowPitch: self.stride,
                    },
                },
            },
        }
    }
}

fn half(size: Size) -> Size {
    Size { width: size.width / 2, height: size.height / 2 }
}

/// In the order of the shader's `Placement` block.
fn shader_constants(placement: Placement, source: Size) -> [f32; 10] {
    let Placement { source: from, target: to } = placement;
    [
        from.x as f32,
        from.y as f32,
        from.size.width as f32,
        from.size.height as f32,
        to.x as f32,
        to.y as f32,
        to.size.width as f32,
        to.size.height as f32,
        1.0 / source.width as f32,
        1.0 / source.height as f32,
    ]
}

/// The compiler is part of Windows.
fn compile_shader(source: &str) -> Result<Vec<u8>, Error> {
    let (mut code, mut messages) = (None, None);
    // SAFETY: the pointers refer to live data of the given length and to live
    // locals. A blob's pointer and size describe its memory while it lives.
    unsafe {
        let result = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut messages),
        );
        if let Err(error) = result {
            let text = messages.map(|blob| {
                let bytes =
                    slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize());
                String::from_utf8_lossy(bytes).into_owned()
            });
            return Err(Error::Shader(text.unwrap_or_else(|| error.to_string())));
        }
        let code = code.ok_or_else(windows::core::Error::empty)?;
        Ok(slice::from_raw_parts(code.GetBufferPointer().cast(), code.GetBufferSize()).to_vec())
    }
}

/// # Safety
///
/// `index` must be within the heap.
pub(super) unsafe fn descriptor(
    device: &ID3D12Device,
    heap: &ID3D12DescriptorHeap,
    index: usize,
) -> D3D12_CPU_DESCRIPTOR_HANDLE {
    // SAFETY: both interfaces are live.
    unsafe {
        let size = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        let start = heap.GetCPUDescriptorHandleForHeapStart();
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.ptr + index * size as usize }
    }
}

fn subresource(resource: &ID3D12Resource, index: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: borrow(resource),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: index },
    }
}

/// A BGRA texture that can receive captured frames and be converted.
pub fn create_bgra_texture(gpu: &Gpu, size: Size) -> Result<Texture, Error> {
    let format = DXGI_FORMAT_B8G8R8A8_UNORM;
    let raw = create_texture(&gpu.compute_device, size, format, D3D12_RESOURCE_FLAG_NONE)?;
    Ok(Texture { raw, size })
}

fn create_texture(
    device: &ID3D12Device,
    size: Size,
    format: DXGI_FORMAT,
    flags: D3D12_RESOURCE_FLAGS,
) -> Result<ID3D12Resource, Error> {
    let description = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size.width),
        Height: size.height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    };
    create_resource(device, D3D12_HEAP_TYPE_DEFAULT, &description, D3D12_RESOURCE_STATE_COMMON)
}

pub(super) fn create_resource(
    device: &ID3D12Device,
    heap: D3D12_HEAP_TYPE,
    description: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource, Error> {
    let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
    let mut raw = None;
    // SAFETY: every pointer refers to a live local or parameter.
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            description,
            state,
            None,
            &mut raw,
        )?;
    }
    Ok(raw.ok_or_else(windows::core::Error::empty)?)
}
