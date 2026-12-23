use std::ffi::c_void;
use std::mem::{ManuallyDrop, forget, transmute_copy};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, PoisonError};

use game_link::{Refusal, SLOTS, fence_name, texture_name};
use windows::Win32::Foundation::{GENERIC_ALL, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain, IDXGISwapChain3};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Error, HSTRING, Interface, Result};

use crate::session;
use crate::textures::{Copied, Names, Shape, adapter_number, next_number};

const PATIENCE_MILLISECONDS: u32 = 1000;

static NOTED: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static QUEUE: Mutex<Option<ID3D12CommandQueue>> = Mutex::new(None);

pub fn note_queue(queue: *mut c_void) {
    if NOTED.load(Ordering::Acquire) == queue || !session::is_active() {
        return;
    }
    // SAFETY: the game calls a method of this queue, so it's live.
    let Some(live) = (unsafe { ID3D12CommandQueue::from_raw_borrowed(&queue) }) else { return };
    // SAFETY: as above.
    if unsafe { live.GetDesc() }.Type == D3D12_COMMAND_LIST_TYPE_DIRECT {
        *lock() = Some(live.clone());
        NOTED.store(queue, Ordering::Release);
    }
}

pub fn take_queue(device: &ID3D12Device) -> Option<ID3D12CommandQueue> {
    let queue = lock().clone()?;
    let mut owner: Option<ID3D12Device> = None;
    // SAFETY: the queue is live, and the pointer refers to a live local.
    unsafe { queue.GetDevice(&mut owner).ok()? };
    (owner.as_ref() == Some(device)).then_some(queue)
}

pub fn forget_queue() {
    NOTED.store(null_mut(), Ordering::Release);
    *lock() = None;
}

fn lock() -> std::sync::MutexGuard<'static, Option<ID3D12CommandQueue>> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Copier {
    device: ID3D12Device,
    objects: ManuallyDrop<Objects>,
    fence: ID3D12Fence,
    fence_number: u64,
    _fence_name: OwnedHandle,
    finished: OwnedHandle,
    submitted: u64,
    names: Names,
}

struct Objects {
    queue: ID3D12CommandQueue,
    list: ID3D12GraphicsCommandList,
    allocators: Vec<(ID3D12CommandAllocator, u64)>,
    slots: [Option<Slot>; SLOTS],
}

struct Slot {
    texture: ID3D12Resource,
    number: u64,
    _name: OwnedHandle,
    shape: Shape,
}

impl Copier {
    pub fn new(
        device: ID3D12Device,
        queue: ID3D12CommandQueue,
        adapter: u64,
        names: Names,
    ) -> std::result::Result<Self, Refusal> {
        // SAFETY: the device is live.
        if adapter_number(unsafe { device.GetAdapterLuid() }) != adapter {
            return Err(Refusal::OtherAdapter);
        }
        Self::open(device, queue, names).map_err(|_| Refusal::Direct3D)
    }

    fn open(device: ID3D12Device, queue: ID3D12CommandQueue, names: Names) -> Result<Self> {
        let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
        let fence_number = next_number();
        // SAFETY: the device is live, and both handles are new and closed once.
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind)?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, kind, &allocator, None)?;
            list.Close()?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_SHARED)?;
            let name = HSTRING::from(fence_name(names.process, names.session, fence_number));
            let handle = device.CreateSharedHandle(&fence, None, GENERIC_ALL.0, &name)?;
            let finished = CreateEventW(None, false, false, None)?;
            let allocators = vec![(allocator, 0)];
            let objects = Objects { queue, list, allocators, slots: Default::default() };
            Ok(Self {
                device,
                objects: ManuallyDrop::new(objects),
                fence,
                fence_number,
                _fence_name: OwnedHandle::from_raw_handle(handle.0),
                finished: OwnedHandle::from_raw_handle(finished.0),
                submitted: 0,
                names,
            })
        }
    }

    pub fn is_for(&self, device: &ID3D12Device) -> bool {
        self.device == *device
    }

    pub fn is_idle(&self) -> bool {
        // SAFETY: the fence is live.
        unsafe { self.fence.GetCompletedValue() >= self.submitted }
    }

    pub fn wait(&self) -> bool {
        if self.is_idle() {
            return true;
        }
        let finished = HANDLE(self.finished.as_raw_handle());
        // SAFETY: the fence and the event are live.
        unsafe {
            self.fence.SetEventOnCompletion(self.submitted, finished).is_ok()
                && WaitForSingleObject(finished, PATIENCE_MILLISECONDS) == WAIT_OBJECT_0
        }
    }

    pub fn copy(&mut self, chain: &IDXGISwapChain, slot: usize, shape: Shape) -> Result<Copied> {
        if self.objects.slots[slot].as_ref().is_none_or(|slot| slot.shape != shape) {
            let created = self.create_slot(shape)?;
            self.objects.slots[slot] = Some(created);
        }
        let allocator = self.free_allocator()?;
        let Objects { queue, list, allocators, slots } = &mut *self.objects;
        let (allocator, used_until) = &mut allocators[allocator];
        let slot = slots[slot].as_ref().ok_or_else(Error::empty)?;
        // SAFETY: the allocator's last list has finished. The game presents this buffer,
        // so nothing writes to it, and it's in the state for presenting before and after.
        // The game keeps it until its own work on this queue, which comes later, is done.
        unsafe {
            let chain: IDXGISwapChain3 = chain.cast()?;
            let buffer: ID3D12Resource = chain.GetBuffer(chain.GetCurrentBackBufferIndex())?;
            allocator.Reset()?;
            list.Reset(&*allocator, None)?;
            let (shown, read) = (D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE);
            let (shared, written) = (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
            list.ResourceBarrier(&[
                transition(&buffer, shown, read),
                transition(&slot.texture, shared, written),
            ]);
            list.CopyResource(&slot.texture, &buffer);
            list.ResourceBarrier(&[
                transition(&buffer, read, shown),
                transition(&slot.texture, written, shared),
            ]);
            list.Close()?;
            queue.ExecuteCommandLists(&[Some(list.cast()?)]);
            self.submitted += 1;
            *used_until = self.submitted;
            queue.Signal(&self.fence, self.submitted)?;
        }
        Ok(Copied { texture: slot.number, fence: self.fence_number, fence_value: self.submitted })
    }

    fn free_allocator(&mut self) -> Result<usize> {
        // SAFETY: the fence is live.
        let completed = unsafe { self.fence.GetCompletedValue() };
        let allocators = &mut self.objects.allocators;
        if let Some(free) = allocators.iter().position(|(_, until)| *until <= completed) {
            return Ok(free);
        }
        // SAFETY: the device is live.
        let allocator =
            unsafe { self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)? };
        allocators.push((allocator, 0));
        Ok(allocators.len() - 1)
    }

    fn create_slot(&self, shape: Shape) -> Result<Slot> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let description = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(shape.width),
            Height: shape.height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: shape.format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let number = next_number();
        let name = HSTRING::from(texture_name(self.names.process, self.names.session, number));
        let mut texture = None;
        // SAFETY: every pointer refers to a live local, and the handle is new and closed
        // once.
        unsafe {
            self.device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_SHARED,
                &description,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut texture,
            )?;
            let texture: ID3D12Resource = texture.ok_or_else(Error::empty)?;
            let handle = self.device.CreateSharedHandle(&texture, None, GENERIC_ALL.0, &name)?;
            Ok(Slot { texture, number, _name: OwnedHandle::from_raw_handle(handle.0), shape })
        }
    }
}

impl Drop for Copier {
    fn drop(&mut self) {
        let finished = self.wait();
        // SAFETY: nothing uses the objects after this.
        let objects = unsafe { ManuallyDrop::take(&mut self.objects) };
        if !finished {
            forget(objects);
        }
    }
}

fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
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
    }
}
