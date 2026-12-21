//! Tells whether two captured frames show the same picture.

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

use super::compute::{ComputeQueue, InState, Pipeline, create_resource, descriptor};
use super::{Error, Gpu, Texture};

/// How many pixels in each direction one shader group covers.
const GROUP: u32 = 32;
const COUNTER_BYTES: u64 = 4;

/// Compares every pixel, so a change of a single one counts.
pub struct Comparer {
    gpu: Gpu,
    queue: ComputeQueue,
    pipeline: Pipeline,
    descriptors: ID3D12DescriptorHeap,
    /// Goes up by one for each differing block, and is never reset.
    counter: ID3D12Resource,
    readback: ID3D12Resource,
    count: u32,
}

impl Comparer {
    pub fn new(gpu: &Gpu) -> Result<Self, Error> {
        let device = &gpu.compute_device;
        let heap = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 2,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        };
        let buffer = |heap, flags, state| {
            let description = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: COUNTER_BYTES,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: flags,
                ..Default::default()
            };
            create_resource(device, heap, &description, state)
        };
        Ok(Self {
            gpu: gpu.clone(),
            queue: ComputeQueue::new(gpu)?,
            pipeline: Pipeline::new(device, include_str!("same.hlsl"))?,
            // SAFETY: the description is a live local.
            descriptors: unsafe { device.CreateDescriptorHeap(&heap)? },
            // New resources are filled with zeros.
            counter: buffer(
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COMMON,
            )?,
            readback: buffer(
                D3D12_HEAP_TYPE_READBACK,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?,
            count: 0,
        })
    }

    pub fn same(&mut self, one: &Texture, other: &Texture) -> Result<bool, Error> {
        if one.size != other.size {
            return Ok(false);
        }
        let device = &self.gpu.compute_device;
        for (index, texture) in [one, other].into_iter().enumerate() {
            // SAFETY: the heap has two entries, and the queue is idle between
            // calls, so they aren't in use.
            unsafe {
                let entry = descriptor(device, &self.descriptors, index);
                device.CreateShaderResourceView(&texture.raw, None, entry);
            }
        }
        let (descriptors, counter) = (&self.descriptors, &self.counter);
        let (pipeline, readback) = (&self.pipeline, &self.readback);
        self.queue.run(|list| {
            {
                let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
                let _one = InState::new(list, &one.raw, read);
                let _other = InState::new(list, &other.raw, read);
                let _counter = InState::new(list, counter, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                pipeline.bind(list);
                // SAFETY: the bindings match the root signature in the shader,
                // and everything bound outlives the wait in `ComputeQueue::run`.
                unsafe {
                    list.SetDescriptorHeaps(&[Some(descriptors.clone())]);
                    list.SetComputeRootDescriptorTable(
                        0,
                        descriptors.GetGPUDescriptorHandleForHeapStart(),
                    );
                    list.SetComputeRootUnorderedAccessView(1, counter.GetGPUVirtualAddress());
                    let size = one.size;
                    list.Dispatch(size.width.div_ceil(GROUP), size.height.div_ceil(GROUP), 1);
                }
            }
            let _counter = InState::new(list, counter, D3D12_RESOURCE_STATE_COPY_SOURCE);
            // SAFETY: both buffers have this many bytes and outlive the wait.
            unsafe { list.CopyBufferRegion(readback, 0, counter, 0, COUNTER_BYTES) };
        })?;

        let mut data = std::ptr::null_mut();
        // SAFETY: the GPU has finished writing, and the buffer holds one `u32`.
        let count = unsafe {
            self.readback.Map(0, None, Some(&mut data))?;
            let count = data.cast::<u32>().read();
            self.readback.Unmap(0, None);
            count
        };
        Ok(std::mem::replace(&mut self.count, count) == count)
    }
}
