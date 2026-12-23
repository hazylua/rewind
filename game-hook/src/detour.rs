use std::cell::Cell;
use std::ffi::c_void;
use std::mem::transmute;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::{E_UNEXPECTED, HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, ID3D11Device,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, ID3D12CommandQueue, ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_PRESENT_TEST, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2,
    IDXGISwapChain3,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
};
use windows::core::{Error, HRESULT, IUnknown, Interface, PCSTR, PCWSTR, Result, s, w};

use crate::{direct3d12, guarded, recorder};

const PRESENT_INDEX: usize = 8;
const RESIZE_BUFFERS_INDEX: usize = 13;
const PRESENT1_INDEX: usize = 22;
const RESIZE_BUFFERS1_INDEX: usize = 39;
const EXECUTE_COMMAND_LISTS_INDEX: usize = 10;

type Present = unsafe extern "system" fn(*mut c_void, u32, DXGI_PRESENT) -> HRESULT;
type Present1 = unsafe extern "system" fn(
    *mut c_void,
    u32,
    DXGI_PRESENT,
    *const DXGI_PRESENT_PARAMETERS,
) -> HRESULT;
type ResizeBuffers =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, DXGI_FORMAT, u32) -> HRESULT;
type ResizeBuffers1 = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    DXGI_FORMAT,
    u32,
    *const u32,
    *const *mut c_void,
) -> HRESULT;
type ExecuteCommandLists = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);

static PRESENT: Detour = Detour::new();
static PRESENT1: Detour = Detour::new();
static RESIZE_BUFFERS: Detour = Detour::new();
static RESIZE_BUFFERS1: Detour = Detour::new();
static EXECUTE_COMMAND_LISTS: Detour = Detour::new();

static INSTALLING: Mutex<()> = Mutex::new(());

thread_local! {
    static IS_INSIDE: Cell<bool> = const { Cell::new(false) };
}

struct Inside;

impl Inside {
    fn enter() -> Option<Self> {
        let was_inside = IS_INSIDE.try_with(|inside| inside.replace(true));
        (was_inside == Ok(false)).then_some(Self)
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        let _thread_ends = IS_INSIDE.try_with(|inside| inside.set(false));
    }
}

struct Detour {
    place: AtomicPtr<*mut c_void>,
    original: AtomicPtr<c_void>,
    next: AtomicPtr<c_void>,
}

impl Detour {
    const fn new() -> Self {
        Self {
            place: AtomicPtr::new(null_mut()),
            original: AtomicPtr::new(null_mut()),
            next: AtomicPtr::new(null_mut()),
        }
    }

    fn target(&self, inside: &Option<Inside>) -> *mut c_void {
        let which = if inside.is_some() { &self.next } else { &self.original };
        which.load(Ordering::Acquire)
    }

    unsafe fn install<T: Interface>(
        &self,
        object: &T,
        index: usize,
        ours: *mut c_void,
    ) -> Result<()> {
        // SAFETY: the caller says the live object's table has this many entries.
        let place = unsafe { (*object.as_raw().cast::<*mut *mut c_void>()).add(index) };
        // SAFETY: the entry is a pointer in memory that stays while its module does.
        let entry = unsafe { AtomicPtr::from_ptr(place) };
        let current = entry.load(Ordering::Acquire);
        if current == ours {
            return Ok(());
        }
        let known = self.place.load(Ordering::Acquire);
        if known.is_null() {
            self.original.store(current, Ordering::Release);
            self.place.store(place, Ordering::Release);
        } else if known != place && current != self.original.load(Ordering::Acquire) {
            return Err(E_UNEXPECTED.into());
        }
        self.next.store(current, Ordering::Release);

        let mut before = PAGE_PROTECTION_FLAGS(0);
        // SAFETY: only the protection of this one entry changes, and it's put back.
        unsafe {
            let bytes = size_of::<*mut c_void>();
            VirtualProtect(place.cast(), bytes, PAGE_READWRITE, &mut before)?;
            let swapped =
                entry.compare_exchange(current, ours, Ordering::AcqRel, Ordering::Acquire);
            VirtualProtect(place.cast(), bytes, before, &mut before)?;
            swapped.map(|_| ()).map_err(|_| E_UNEXPECTED.into())
        }
    }
}

unsafe extern "system" fn present(chain: *mut c_void, sync: u32, flags: DXGI_PRESENT) -> HRESULT {
    let inside = Inside::enter();
    // SAFETY: the pointer came from this method's entry in the table.
    let next = unsafe { transmute::<*mut c_void, Present>(PRESENT.target(&inside)) };
    // SAFETY: these are the game's own arguments.
    let call = || unsafe { next(chain, sync, flags) };
    record(&inside, chain, flags, call)
}

unsafe extern "system" fn present1(
    chain: *mut c_void,
    sync: u32,
    flags: DXGI_PRESENT,
    parameters: *const DXGI_PRESENT_PARAMETERS,
) -> HRESULT {
    let inside = Inside::enter();
    // SAFETY: the pointer came from this method's entry in the table.
    let next = unsafe { transmute::<*mut c_void, Present1>(PRESENT1.target(&inside)) };
    // SAFETY: these are the game's own arguments.
    let call = || unsafe { next(chain, sync, flags, parameters) };
    record(&inside, chain, flags, call)
}

fn record(
    inside: &Option<Inside>,
    chain: *mut c_void,
    flags: DXGI_PRESENT,
    present: impl FnOnce() -> HRESULT,
) -> HRESULT {
    if inside.is_none() || flags.contains(DXGI_PRESENT_TEST) {
        return present();
    }
    let copied = guarded(|| recorder::before_present(chain)).flatten();
    let result = present();
    if let Some(copied) = copied {
        guarded(|| recorder::after_present(copied, result));
    }
    result
}

unsafe extern "system" fn resize_buffers(
    chain: *mut c_void,
    count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: u32,
) -> HRESULT {
    let inside = Inside::enter();
    // SAFETY: the pointer came from this method's entry in the table.
    let next = unsafe { transmute::<*mut c_void, ResizeBuffers>(RESIZE_BUFFERS.target(&inside)) };
    if inside.is_some() {
        guarded(|| recorder::before_resize(chain));
    }
    // SAFETY: these are the game's own arguments.
    unsafe { next(chain, count, width, height, format, flags) }
}

unsafe extern "system" fn resize_buffers1(
    chain: *mut c_void,
    count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: u32,
    nodes: *const u32,
    queues: *const *mut c_void,
) -> HRESULT {
    let inside = Inside::enter();
    // SAFETY: the pointer came from this method's entry in the table.
    let next = unsafe { transmute::<*mut c_void, ResizeBuffers1>(RESIZE_BUFFERS1.target(&inside)) };
    if inside.is_some() {
        guarded(|| recorder::before_new_queues(chain));
    }
    // SAFETY: these are the game's own arguments.
    unsafe { next(chain, count, width, height, format, flags, nodes, queues) }
}

unsafe extern "system" fn execute_command_lists(
    queue: *mut c_void,
    count: u32,
    lists: *const *mut c_void,
) {
    let inside = Inside::enter();
    let target = EXECUTE_COMMAND_LISTS.target(&inside);
    // SAFETY: the pointer came from this method's entry in the table.
    let next = unsafe { transmute::<*mut c_void, ExecuteCommandLists>(target) };
    if inside.is_some() {
        guarded(|| direct3d12::note_queue(queue));
    }
    // SAFETY: these are the game's own arguments.
    unsafe { next(queue, count, lists) }
}

#[derive(Default)]
pub struct Installed {
    direct3d11: bool,
    direct3d12: bool,
}

impl Installed {
    pub fn any(&self) -> bool {
        self.direct3d11 || self.direct3d12
    }

    pub fn install_missing(&mut self) -> Result<()> {
        let _alone = INSTALLING.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.direct3d11 && is_loaded(w!("d3d11.dll")) && is_loaded(w!("dxgi.dll")) {
            install_on_swap_chain(&create_direct3d11_device()?.cast()?)?;
            self.direct3d11 = true;
        }
        if !self.direct3d12 && is_loaded(w!("d3d12.dll")) && is_loaded(w!("dxgi.dll")) {
            let queue = create_direct3d12_queue()?;
            // SAFETY: every command queue has this method at this index.
            unsafe {
                let ours = execute_command_lists as ExecuteCommandLists as *mut c_void;
                EXECUTE_COMMAND_LISTS.install(&queue, EXECUTE_COMMAND_LISTS_INDEX, ours)?;
            }
            install_on_swap_chain(&queue.cast()?)?;
            self.direct3d12 = true;
        }
        Ok(())
    }
}

fn install_on_swap_chain(device: &IUnknown) -> Result<()> {
    let window = HiddenWindow::open()?;
    let description = DXGI_SWAP_CHAIN_DESC1 {
        Width: 8,
        Height: 8,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        ..Default::default()
    };
    // SAFETY: every pointer refers to a live local, the window is open, and all swap
    // chains since Windows 10 have these methods at these indexes.
    unsafe {
        let factory: IDXGIFactory2 = create_factory()?;
        let chain = factory.CreateSwapChainForHwnd(device, window.0, &description, None, None)?;
        let chain: IDXGISwapChain3 = chain.cast()?;
        for (detour, index, ours) in [
            (&RESIZE_BUFFERS, RESIZE_BUFFERS_INDEX, resize_buffers as ResizeBuffers as *mut c_void),
            (
                &RESIZE_BUFFERS1,
                RESIZE_BUFFERS1_INDEX,
                resize_buffers1 as ResizeBuffers1 as *mut c_void,
            ),
            (&PRESENT, PRESENT_INDEX, present as Present as *mut c_void),
            (&PRESENT1, PRESENT1_INDEX, present1 as Present1 as *mut c_void),
        ] {
            detour.install(&chain, index, ours)?;
        }
    }
    Ok(())
}

struct HiddenWindow(HWND);

impl HiddenWindow {
    fn open() -> Result<Self> {
        let class = w!("STATIC");
        let style = WINDOW_EX_STYLE(0);
        // SAFETY: the class is one of Windows' own.
        let window = unsafe {
            let (parent, menu, instance, data) = (None, None, None, None);
            CreateWindowExW(style, class, None, WS_POPUP, 0, 0, 8, 8, parent, menu, instance, data)?
        };
        Ok(Self(window))
    }
}

impl Drop for HiddenWindow {
    fn drop(&mut self) {
        // SAFETY: this thread opened the window.
        let _closed = unsafe { DestroyWindow(self.0) };
    }
}

fn is_loaded(module: PCWSTR) -> bool {
    // SAFETY: the name is a live string.
    unsafe { GetModuleHandleW(module) }.is_ok()
}

fn loaded_function(module: PCWSTR, name: PCSTR) -> Result<unsafe extern "system" fn() -> isize> {
    // SAFETY: both names are live strings.
    unsafe { GetProcAddress(GetModuleHandleW(module)?, name) }.ok_or_else(Error::from_thread)
}

fn create_factory() -> Result<IDXGIFactory2> {
    type Create =
        unsafe extern "system" fn(*const windows::core::GUID, *mut *mut c_void) -> HRESULT;
    let create = loaded_function(w!("dxgi.dll"), s!("CreateDXGIFactory1"))?;
    let mut factory: Option<IDXGIFactory2> = None;
    // SAFETY: this is the function's documented signature, and it fills in a live local
    // with an interface of the type that belongs to the identifier.
    unsafe {
        let create = transmute::<unsafe extern "system" fn() -> isize, Create>(create);
        create(&IDXGIFactory2::IID, (&raw mut factory).cast()).ok()?;
    }
    factory.ok_or_else(Error::empty)
}

fn create_direct3d11_device() -> Result<IDXGIDevice> {
    type Create = unsafe extern "system" fn(
        *mut c_void,
        windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE,
        HMODULE,
        D3D11_CREATE_DEVICE_FLAG,
        *const windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL,
        u32,
        u32,
        *mut *mut c_void,
        *mut windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL,
        *mut *mut c_void,
    ) -> HRESULT;
    let create = loaded_function(w!("d3d11.dll"), s!("D3D11CreateDevice"))?;
    let mut device: Option<ID3D11Device> = None;
    // SAFETY: this is the function's documented signature, null pointers ask for the
    // defaults, and it fills in a live local.
    unsafe {
        let create = transmute::<unsafe extern "system" fn() -> isize, Create>(create);
        let mut open = |driver| {
            create(
                null_mut(),
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                std::ptr::null(),
                0,
                D3D11_SDK_VERSION,
                (&raw mut device).cast(),
                null_mut(),
                null_mut(),
            )
            .ok()
        };
        open(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| open(D3D_DRIVER_TYPE_WARP))?;
    }
    device.ok_or_else(Error::empty)?.cast()
}

fn create_direct3d12_queue() -> Result<ID3D12CommandQueue> {
    type Create = unsafe extern "system" fn(
        *mut c_void,
        windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL,
        *const windows::core::GUID,
        *mut *mut c_void,
    ) -> HRESULT;
    let create = loaded_function(w!("d3d12.dll"), s!("D3D12CreateDevice"))?;
    let mut device: Option<ID3D12Device> = None;
    let description =
        D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() };
    // SAFETY: this is the function's documented signature, a null adapter asks for the
    // default one, and it fills in a live local.
    unsafe {
        let create = transmute::<unsafe extern "system" fn() -> isize, Create>(create);
        create(null_mut(), D3D_FEATURE_LEVEL_11_0, &ID3D12Device::IID, (&raw mut device).cast())
            .ok()?;
        device.ok_or_else(Error::empty)?.CreateCommandQueue(&description)
    }
}
