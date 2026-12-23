use std::mem::{ManuallyDrop, transmute_copy};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Error, IUnknown, Interface, Result};

use crate::chain::{Composition, open_for_composition, open_for_window};
use crate::options::Options;
use crate::overlay::Objects;
use crate::own_direct3d12 as own;
use crate::picture::{WHITE, picture};
use crate::window::Window;

const BUFFERS: usize = 3;

pub struct Renderer {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    chain: IDXGISwapChain3,
    allocators: Vec<(ID3D12CommandAllocator, u64)>,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    submitted: u64,
    views: ID3D12DescriptorHeap,
    buffers: Vec<ID3D12Resource>,
    description: DXGI_SWAP_CHAIN_DESC1,
    _second_queue: Option<SecondQueue>,
    _composition: Option<Composition>,
}

struct SecondQueue {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<()>>>,
}

impl SecondQueue {
    fn start(device: ID3D12Device) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stops = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let description = D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() };
            // SAFETY: the device is live, and each run of the list ends before the next.
            unsafe {
                let queue: ID3D12CommandQueue = device.CreateCommandQueue(&description)?;
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind)?;
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, kind, &allocator, None)?;
                list.Close()?;
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
                let mut run = 0;
                while !stops.load(Ordering::Acquire) {
                    run += 1;
                    queue.ExecuteCommandLists(&[Some(list.cast()?)]);
                    queue.Signal(&fence, run)?;
                    fence.SetEventOnCompletion(run, HANDLE::default())?;
                    thread::sleep(Duration::from_micros(200));
                }
            }
            Ok(())
        });
        Self { stop, thread: Some(thread) }
    }
}

impl Drop for SecondQueue {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ended = self.thread.take().map(JoinHandle::join);
    }
}

impl Renderer {
    pub fn new(window: &Window, options: &Options) -> Result<Self> {
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: options.size.0,
            Height: options.size.1,
            Format: options.format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: BUFFERS as u32,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
        // SAFETY: every pointer refers to a live local, and the window is open.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
            let adapter: Option<IUnknown> =
                if options.warp { Some(factory.EnumWarpAdapter()?) } else { None };
            let device = match &options.own_direct3d12 {
                Some(folder) => own::create_device(folder, adapter.as_ref())?,
                None => {
                    let mut device: Option<ID3D12Device> = None;
                    D3D12CreateDevice(adapter.as_ref(), D3D_FEATURE_LEVEL_11_0, &mut device)?;
                    device.ok_or_else(Error::empty)?
                }
            };
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: kind,
                    ..Default::default()
                })?;
            let (chain, composition) = if options.composition {
                let (chain, shown) =
                    open_for_composition(&factory, &queue.cast()?, window, &description)?;
                (chain, Some(shown))
            } else {
                (open_for_window(&factory, &queue.cast()?, window, &description)?, None)
            };
            let mut allocators = Vec::new();
            for _ in 0..BUFFERS {
                allocators.push((device.CreateCommandAllocator(kind)?, 0));
            }
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, kind, &allocators[0].0, None)?;
            list.Close()?;
            let views = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: BUFFERS as u32,
                ..Default::default()
            })?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let second_queue = options.second_queue.then(|| SecondQueue::start(device.clone()));
            let mut renderer = Self {
                _second_queue: second_queue,
                _composition: composition,
                device,
                queue,
                chain: chain.cast()?,
                allocators,
                list,
                fence,
                submitted: 0,
                views,
                buffers: Vec::new(),
                description,
            };
            renderer.open_buffers()?;
            Ok(renderer)
        }
    }

    fn view(&self, index: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        // SAFETY: both interfaces are live.
        unsafe {
            let size = self.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
            let start = self.views.GetCPUDescriptorHandleForHeapStart();
            D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.ptr + index * size as usize }
        }
    }

    fn open_buffers(&mut self) -> Result<()> {
        for index in 0..BUFFERS {
            // SAFETY: the swap chain and the heap have this many entries.
            unsafe {
                let buffer: ID3D12Resource = self.chain.GetBuffer(index as u32)?;
                self.device.CreateRenderTargetView(&buffer, None, self.view(index));
                self.buffers.push(buffer);
            }
        }
        Ok(())
    }

    fn wait_for(&self, value: u64) -> Result<()> {
        // SAFETY: a null event makes this wait instead of returning.
        unsafe { self.fence.SetEventOnCompletion(value, HANDLE::default()) }
    }
}

impl crate::Renderer for Renderer {
    fn draw(&mut self, number: u32) -> Result<()> {
        let size = (self.description.Width, self.description.Height);
        let picture = picture(number, size, self.description.Format);
        // SAFETY: the allocator's last list has finished, and everything the new
        // one refers to stays alive until the fence says it's done.
        unsafe {
            let index = self.chain.GetCurrentBackBufferIndex() as usize;
            self.wait_for(self.allocators[index].1)?;
            let allocator = &self.allocators[index].0;
            allocator.Reset()?;
            self.list.Reset(allocator, None)?;
            let buffer = &self.buffers[index];
            let view = self.view(index);
            let (shown, drawn) = (D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
            transition(&self.list, buffer, shown, drawn);
            self.list.ClearRenderTargetView(view, &picture.background, None);
            self.list.ClearRenderTargetView(view, &picture.row_colour, Some(&[picture.row]));
            self.list.ClearRenderTargetView(view, &WHITE, Some(&picture.white));
            transition(&self.list, buffer, drawn, shown);
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.submitted += 1;
            self.queue.Signal(&self.fence, self.submitted)?;
            self.allocators[index].1 = self.submitted;
        }
        Ok(())
    }

    fn present(&mut self, vsync: bool, flags: DXGI_PRESENT) -> Result<()> {
        // SAFETY: the swap chain is live.
        unsafe { self.chain.Present(vsync.into(), flags).ok() }
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.wait_for(self.submitted)?;
        self.buffers.clear();
        // SAFETY: the queue is idle and nothing refers to the buffers any more.
        unsafe {
            let flags = DXGI_SWAP_CHAIN_FLAG(0);
            self.chain.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, flags)?;
        }
        (self.description.Width, self.description.Height) = (width, height);
        self.open_buffers()
    }

    fn objects(&self) -> Objects {
        Objects { chain: self.chain.as_raw(), queue: self.queue.as_raw() }
    }

    fn lose_device(&self) -> Result<()> {
        // SAFETY: the device is live.
        unsafe { self.device.cast::<ID3D12Device5>()?.RemoveDevice() };
        Ok(())
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        let _finished = self.wait_for(self.submitted);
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
                // SAFETY: an interface and an optional one are both one pointer, and
                // `ManuallyDrop` never releases the reference this doesn't own.
                pResource: unsafe { transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    // SAFETY: the list is open, and the barrier only borrows a live resource.
    unsafe { list.ResourceBarrier(&[barrier]) };
}
