use std::ffi::c_void;
use std::mem::{ManuallyDrop, forget, transmute_copy};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use game_link::{Refusal, SLOTS, fence_name, texture_name};
use windows::Win32::Foundation::{GENERIC_ALL, HANDLE};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain, IDXGISwapChain3};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentThreadId, WaitForSingleObject};
use windows::core::{Error, HSTRING, Interface, Result};

use crate::callers::Callers;
use crate::detour::is_inside_another;
use crate::session;
use crate::textures::{Copied, Names, Shape, adapter_number, next_number};

const PATIENCE: Duration = Duration::from_secs(1);
const CHECK_MILLISECONDS: u32 = 100;

const UNUSED_PRESENTS: u32 = 30;
const MOST_QUEUES: usize = 32;
const MOST_ALLOCATORS: usize = 2 * SLOTS;

static IS_WATCHING: AtomicBool = AtomicBool::new(false);
static PRESENTED_FROM: AtomicUsize = AtomicUsize::new(0);
static IS_INSIDE: AtomicBool = AtomicBool::new(false);
static CHOSEN: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static RUNS: AtomicU64 = AtomicU64::new(0);
static SEEN: Mutex<Vec<(u32, ID3D12CommandQueue)>> = Mutex::new(Vec::new());

pub fn note_queue(queue: *mut c_void) {
    if CHOSEN.load(Ordering::Acquire) == queue {
        RUNS.fetch_add(1, Ordering::AcqRel);
        return;
    }
    if !is_watching() {
        return;
    }
    let presented_from = PRESENTED_FROM.load(Ordering::Acquire);
    if presented_from != 0 && Callers::now().include(presented_from) {
        return;
    }
    // SAFETY: the game calls a method of this queue, so it's live.
    let Some(live) = (unsafe { ID3D12CommandQueue::from_raw_borrowed(&queue) }) else { return };
    // SAFETY: as above.
    if unsafe { live.GetDesc() }.Type != D3D12_COMMAND_LIST_TYPE_DIRECT {
        return;
    }
    // SAFETY: this only reads the number of the thread.
    let thread = unsafe { GetCurrentThreadId() };
    let mut seen = lock();
    if !is_watching() || !session::is_active() {
        return;
    }
    seen.retain(|(other, _)| *other != thread);
    if seen.len() == MOST_QUEUES {
        seen.remove(0);
    }
    seen.push((thread, live.clone()));
}

pub fn is_watching() -> bool {
    IS_WATCHING.load(Ordering::Acquire)
}

pub fn watch_queues(chain: &IDXGISwapChain) {
    let is_inside = is_inside_another(chain);
    let presented_from = is_inside.then(|| Callers::now().first_outside_the_calling_file());
    IS_INSIDE.store(is_inside, Ordering::Release);
    PRESENTED_FROM.store(presented_from.flatten().unwrap_or_default(), Ordering::Release);
    lock().clear();
    IS_WATCHING.store(true, Ordering::Release);
}

pub fn is_watch_valid(chain: &IDXGISwapChain) -> bool {
    IS_INSIDE.load(Ordering::Acquire) == is_inside_another(chain)
}

pub fn choose_queue(device: &ID3D12Device) -> Option<(ID3D12CommandQueue, bool)> {
    // SAFETY: this only reads the number of the thread.
    let thread = unsafe { GetCurrentThreadId() };
    let seen = lock();
    let usable = || seen.iter().rev().filter(|(_, queue)| is_of(queue, device));
    let presenting = usable().find(|(other, _)| *other == thread);
    presenting.or_else(|| usable().next()).map(|(other, queue)| (queue.clone(), *other == thread))
}

pub fn settle_on(queue: &ID3D12CommandQueue) {
    let mut seen = lock();
    IS_WATCHING.store(false, Ordering::Release);
    CHOSEN.store(queue.as_raw(), Ordering::Release);
    seen.clear();
}

pub fn forget_queues() {
    let mut seen = lock();
    IS_WATCHING.store(false, Ordering::Release);
    CHOSEN.store(null_mut(), Ordering::Release);
    seen.clear();
}

pub fn runs() -> u64 {
    RUNS.load(Ordering::Acquire)
}

fn is_of(queue: &ID3D12CommandQueue, device: &ID3D12Device) -> bool {
    let mut owner: Option<ID3D12Device> = None;
    // SAFETY: the queue is live, and the pointer refers to a live local.
    unsafe { queue.GetDevice(&mut owner) }.is_ok() && owner.as_ref() == Some(device)
}

fn lock() -> MutexGuard<'static, Vec<(u32, ID3D12CommandQueue)>> {
    SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub enum Usage {
    Same,
    Other,
    Unknown,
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
    known_runs: u64,
    unused_for: u32,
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
                known_runs: runs(),
                unused_for: 0,
            })
        }
    }

    pub fn has_lost_device(&self) -> bool {
        // SAFETY: the device is live.
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }

    pub fn is_for(&self, device: &ID3D12Device) -> bool {
        self.device == *device
    }

    pub fn check_queue(&mut self, chain: &IDXGISwapChain) -> Usage {
        let runs = runs();
        if runs != self.known_runs {
            self.known_runs = runs;
            return self.keep_queue();
        }
        self.unused_for = self.unused_for.saturating_add(1);
        if self.unused_for == 1 {
            watch_queues(chain);
            return Usage::Unknown;
        }
        if !is_watch_valid(chain) {
            watch_queues(chain);
            return Usage::Unknown;
        }
        match choose_queue(&self.device) {
            Some((queue, _)) if queue == self.objects.queue => self.keep_queue(),
            Some((_, is_presenting)) if is_presenting || self.unused_for > UNUSED_PRESENTS => {
                Usage::Other
            }
            _ => Usage::Unknown,
        }
    }

    pub fn knows_queue(&self) -> bool {
        self.unused_for == 0
    }

    fn keep_queue(&mut self) -> Usage {
        if self.unused_for > 0 {
            settle_on(&self.objects.queue);
            self.unused_for = 0;
        }
        Usage::Same
    }

    pub fn is_idle(&self) -> bool {
        // SAFETY: the fence is live.
        unsafe { self.fence.GetCompletedValue() >= self.submitted }
    }

    pub fn wait(&self) -> bool {
        let start = Instant::now();
        let finished = HANDLE(self.finished.as_raw_handle());
        while !self.is_idle() {
            // SAFETY: the fence and the event are live.
            let is_set = unsafe { self.fence.SetEventOnCompletion(self.submitted, finished) };
            if is_set.is_err() || start.elapsed() > PATIENCE {
                return false;
            }
            // SAFETY: the event is live. An early return only looks at the fence again.
            unsafe { WaitForSingleObject(finished, CHECK_MILLISECONDS) };
        }
        true
    }

    pub fn copy(
        &mut self,
        chain: &IDXGISwapChain,
        slot: usize,
        shape: Shape,
    ) -> Result<Option<Copied>> {
        let Some(allocator) = self.free_allocator()? else { return Ok(None) };
        if self.objects.slots[slot].as_ref().is_none_or(|slot| slot.shape != shape) {
            let created = self.create_slot(shape)?;
            self.objects.slots[slot] = Some(created);
        }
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
        let (fence, fence_value) = (self.fence_number, self.submitted);
        Ok(Some(Copied { texture: slot.number, fence, fence_value }))
    }

    fn free_allocator(&mut self) -> Result<Option<usize>> {
        // SAFETY: the fence is live.
        let completed = unsafe { self.fence.GetCompletedValue() };
        let allocators = &mut self.objects.allocators;
        if let Some(free) = allocators.iter().position(|(_, until)| *until <= completed) {
            return Ok(Some(free));
        }
        if allocators.len() == MOST_ALLOCATORS {
            return Ok(None);
        }
        // SAFETY: the device is live.
        let allocator =
            unsafe { self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)? };
        allocators.push((allocator, 0));
        Ok(Some(allocators.len() - 1))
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
            forget(self.fence.clone());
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
