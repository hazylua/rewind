use std::cell::Cell;
use std::ffi::c_void;
use std::mem::transmute;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use code_patch::{Image, Patch, Start};
use game_link::Refusal;
use windows::Win32::Foundation::{HMODULE, HWND};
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
    DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_PRESENT_TEST, DXGI_SWAP_CHAIN_DESC,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    IDXGIDevice, IDXGIFactory2, IDXGISwapChain, IDXGISwapChain3,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::GetCurrentThreadStackLimits;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
};
use windows::core::{HRESULT, IUnknown, Interface, PCSTR, PCWSTR, Result, s, w};

use crate::{direct3d12, guarded, recorder};

const PRESENT_INDEX: usize = 8;
const RESIZE_BUFFERS_INDEX: usize = 13;
const PRESENT1_INDEX: usize = 22;
const RESIZE_BUFFERS1_INDEX: usize = 39;
const EXECUTE_COMMAND_LISTS_INDEX: usize = 10;
const CREATE_SWAP_CHAIN_INDEX: usize = 10;
const CREATE_SWAP_CHAIN_FOR_WINDOW_INDEX: usize = 15;

const LEAST_STACK: usize = 128 * 1024;
const MOST_RESTORED: u32 = 3;
const MOST_SILENT_CHECKS: u32 = 50;
const NO_DEVICE: usize = 0;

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
type CreateSwapChain = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    *const DXGI_SWAP_CHAIN_DESC,
    *mut *mut c_void,
) -> HRESULT;
type CreateSwapChainForWindow = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    HWND,
    *const c_void,
    *const c_void,
    *mut c_void,
    *mut *mut c_void,
) -> HRESULT;

static PRESENT: Detour = Detour::new(1);
static PRESENT1: Detour = Detour::new(2);
static RESIZE_BUFFERS: Detour = Detour::new(4);
static RESIZE_BUFFERS1: Detour = Detour::new(8);
static EXECUTE_COMMAND_LISTS: Detour = Detour::new(16);
static CREATE_SWAP_CHAIN: Detour = Detour::new(32);
static CREATE_SWAP_CHAIN_FOR_WINDOW: Detour = Detour::new(64);
static EXECUTE_COMMAND_LISTS_OF_GAME: Detour = Detour::new(128);

static INSTALLING: Mutex<()> = Mutex::new(());
static PRESENTS: AtomicU64 = AtomicU64::new(0);
static NOTED_DEVICE: AtomicUsize = AtomicUsize::new(NO_DEVICE);
static DEVICE_TO_HOOK: Mutex<Option<ID3D12Device>> = Mutex::new(None);

thread_local! {
    static RUNNING: Cell<u32> = const { Cell::new(0) };
}

struct Call {
    next: *mut c_void,
    is_outermost: bool,
    before: u32,
}

impl Drop for Call {
    fn drop(&mut self) {
        RUNNING.set(self.before);
    }
}

struct Detour {
    bit: u32,
    next: AtomicPtr<c_void>,
    clean: AtomicPtr<c_void>,
    patch: Mutex<Placed>,
}

#[derive(Default)]
struct Placed {
    patch: Option<Patch>,
    restored: u32,
}

impl Detour {
    const fn new(bit: u32) -> Self {
        Self {
            bit,
            next: AtomicPtr::new(null_mut()),
            clean: AtomicPtr::new(null_mut()),
            patch: Mutex::new(Placed { patch: None, restored: 0 }),
        }
    }

    fn enter(&self) -> Call {
        let before = RUNNING.replace(RUNNING.get() | self.bit);
        let which = if before & self.bit == 0 { &self.next } else { &self.clean };
        Call { next: which.load(Ordering::Acquire), is_outermost: before == 0, before }
    }

    unsafe fn install<T: Interface>(
        &self,
        object: &T,
        index: usize,
        ours: *mut c_void,
    ) -> code_patch::Result<()> {
        // SAFETY: the caller says the live object's table has this many entries.
        let place = unsafe { (*object.as_raw().cast::<*mut *mut c_void>()).add(index) };
        let target = Image::around(place.cast())?.function_at(place.cast())?;
        let mut placed = self.lock();
        match &placed.patch {
            Some(patch) if patch.target() == target => Ok(()),
            Some(_) => Err(code_patch::Error::Changed),
            // SAFETY: the target comes from this method's entry in the file's own table.
            None => unsafe { self.put(&mut placed, target, ours) },
        }
    }

    unsafe fn put(
        &self,
        placed: &mut Placed,
        target: *mut c_void,
        ours: *mut c_void,
    ) -> code_patch::Result<()> {
        // SAFETY: the caller vouches for the target and its signature.
        unsafe {
            let patch = Patch::prepare(target, ours)?;
            self.next.store(patch.next(), Ordering::Release);
            self.clean.store(patch.as_in_file(), Ordering::Release);
            patch.apply()?;
            placed.patch = Some(patch);
        }
        Ok(())
    }

    fn keep(&self, ours: *mut c_void) -> code_patch::Result<bool> {
        let mut placed = self.lock();
        let Some(patch) = &placed.patch else { return Ok(true) };
        match patch.start() {
            Start::Ours => Ok(true),
            Start::Foreign => Ok(false),
            Start::AsInFile if placed.restored == MOST_RESTORED => Err(code_patch::Error::Changed),
            Start::AsInFile => {
                let target = patch.target();
                placed.restored += 1;
                // SAFETY: the target is the one that was patched before.
                unsafe { self.put(&mut placed, target, ours) }.map(|()| true)
            }
        }
    }

    fn has_another_outside(&self, chain: &IDXGISwapChain, index: usize) -> bool {
        // SAFETY: the live swap chain's table has this many entries.
        let entry = unsafe { *(*chain.as_raw().cast::<*const *mut c_void>()).add(index) };
        let placed = self.lock();
        placed
            .patch
            .as_ref()
            .is_some_and(|patch| patch.target() != entry || patch.start() != Start::Ours)
    }

    fn lock(&self) -> MutexGuard<'_, Placed> {
        self.patch.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

unsafe extern "system" fn present(chain: *mut c_void, sync: u32, flags: DXGI_PRESENT) -> HRESULT {
    let call = PRESENT.enter();
    // SAFETY: the pointer leads to this method.
    let next = unsafe { transmute::<*mut c_void, Present>(call.next) };
    // SAFETY: these are the game's own arguments.
    let go_on = || unsafe { next(chain, sync, flags) };
    record(&call, chain, flags, go_on)
}

unsafe extern "system" fn present1(
    chain: *mut c_void,
    sync: u32,
    flags: DXGI_PRESENT,
    parameters: *const DXGI_PRESENT_PARAMETERS,
) -> HRESULT {
    let call = PRESENT1.enter();
    // SAFETY: the pointer leads to this method.
    let next = unsafe { transmute::<*mut c_void, Present1>(call.next) };
    // SAFETY: these are the game's own arguments.
    let go_on = || unsafe { next(chain, sync, flags, parameters) };
    record(&call, chain, flags, go_on)
}

fn record(
    call: &Call,
    chain: *mut c_void,
    flags: DXGI_PRESENT,
    present: impl FnOnce() -> HRESULT,
) -> HRESULT {
    if !call.is_outermost || flags.contains(DXGI_PRESENT_TEST) {
        return present();
    }
    PRESENTS.fetch_add(1, Ordering::Relaxed);
    if !has_room() {
        guarded(recorder::pass_over);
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
    let call = RESIZE_BUFFERS.enter();
    // SAFETY: the pointer leads to this method.
    let next = unsafe { transmute::<*mut c_void, ResizeBuffers>(call.next) };
    if call.is_outermost {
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
    let call = RESIZE_BUFFERS1.enter();
    // SAFETY: the pointer leads to this method.
    let next = unsafe { transmute::<*mut c_void, ResizeBuffers1>(call.next) };
    if call.is_outermost {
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
    // SAFETY: these are the game's own arguments.
    unsafe { execute(&EXECUTE_COMMAND_LISTS, queue, count, lists) }
}

unsafe extern "system" fn execute_command_lists_of_game(
    queue: *mut c_void,
    count: u32,
    lists: *const *mut c_void,
) {
    // SAFETY: these are the game's own arguments.
    unsafe { execute(&EXECUTE_COMMAND_LISTS_OF_GAME, queue, count, lists) }
}

unsafe fn execute(detour: &Detour, queue: *mut c_void, count: u32, lists: *const *mut c_void) {
    let call = detour.enter();
    // SAFETY: the pointer leads to this method.
    let next = unsafe { transmute::<*mut c_void, ExecuteCommandLists>(call.next) };
    if call.is_outermost {
        guarded(|| direct3d12::note_queue(queue));
    }
    // SAFETY: the caller passes on the game's own arguments.
    unsafe { next(queue, count, lists) }
}

unsafe extern "system" fn create_swap_chain(
    factory: *mut c_void,
    device: *mut c_void,
    description: *const DXGI_SWAP_CHAIN_DESC,
    chain: *mut *mut c_void,
) -> HRESULT {
    let call = CREATE_SWAP_CHAIN.enter();
    // SAFETY: the pointer leads to this method.
    let next = unsafe { transmute::<*mut c_void, CreateSwapChain>(call.next) };
    // SAFETY: the game passes a live description or none.
    if let Some(description) = unsafe { description.as_ref() } {
        guarded(|| recorder::before_new_swap_chain(description.OutputWindow));
    }
    // SAFETY: these are the game's own arguments.
    unsafe { next(factory, device, description, chain) }
}

unsafe extern "system" fn create_swap_chain_for_window(
    factory: *mut c_void,
    device: *mut c_void,
    window: HWND,
    description: *const c_void,
    fullscreen: *const c_void,
    output: *mut c_void,
    chain: *mut *mut c_void,
) -> HRESULT {
    let call = CREATE_SWAP_CHAIN_FOR_WINDOW.enter();
    // SAFETY: the pointer leads to this method.
    let next = unsafe { transmute::<*mut c_void, CreateSwapChainForWindow>(call.next) };
    guarded(|| recorder::before_new_swap_chain(window));
    // SAFETY: these are the game's own arguments.
    unsafe { next(factory, device, window, description, fullscreen, output, chain) }
}

pub fn is_inside_another(chain: &IDXGISwapChain) -> bool {
    PRESENT.has_another_outside(chain, PRESENT_INDEX)
        || PRESENT1.has_another_outside(chain, PRESENT1_INDEX)
}

pub fn presents() -> u64 {
    PRESENTS.load(Ordering::Relaxed)
}

pub fn note_device(device: &ID3D12Device) {
    let address = device.as_raw() as usize;
    if NOTED_DEVICE.swap(address, Ordering::AcqRel) != address {
        *lock_device() = Some(device.clone());
    }
}

pub fn forget_device() {
    let device = lock_device().take();
    NOTED_DEVICE.store(NO_DEVICE, Ordering::Release);
    drop(device);
}

fn lock_device() -> MutexGuard<'static, Option<ID3D12Device>> {
    DEVICE_TO_HOOK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn has_room() -> bool {
    let (mut low, mut high) = (0, 0);
    // SAFETY: both pointers refer to live locals.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    (&raw const low as usize).saturating_sub(low) > LEAST_STACK
}

#[derive(Debug)]
pub enum Error {
    Patch(code_patch::Error),
    Direct3D(windows::core::Error),
}

impl From<code_patch::Error> for Error {
    fn from(error: code_patch::Error) -> Self {
        Self::Patch(error)
    }
}

impl From<windows::core::Error> for Error {
    fn from(error: windows::core::Error) -> Self {
        Self::Direct3D(error)
    }
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        match error {
            Error::Patch(_) => Self::OtherProgram,
            Error::Direct3D(_) => Self::Direct3D,
        }
    }
}

#[derive(Default)]
pub struct Installed {
    direct3d11: bool,
    direct3d12: bool,
    presents: u64,
    silent_checks: u32,
}

impl Installed {
    pub fn any(&self) -> bool {
        self.direct3d11 || self.direct3d12
    }

    pub fn install_missing(&mut self) -> std::result::Result<(), Error> {
        let _alone = INSTALLING.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.direct3d11 && is_loaded(w!("d3d11.dll")) && is_loaded(w!("dxgi.dll")) {
            install_on_swap_chain(&create_direct3d11_device()?.cast()?)?;
            self.direct3d11 = true;
        }
        if !self.direct3d12 && is_loaded(w!("d3d12.dll")) && is_loaded(w!("dxgi.dll")) {
            let queue = create_direct3d12_queue()?;
            install_on_queue(&queue)?;
            install_on_swap_chain(&queue.cast()?)?;
            self.direct3d12 = true;
        }
        let device = lock_device().take();
        if let Some(device) = device {
            match create_queue(&device) {
                Ok(queue) => install_on_queue(&queue)?,
                Err(_) => NOTED_DEVICE.store(NO_DEVICE, Ordering::Release),
            }
        }
        self.keep_in_place()
    }

    fn keep_in_place(&mut self) -> std::result::Result<(), Error> {
        let mut are_first = true;
        for (detour, _, ours) in on_swap_chain() {
            are_first &= detour.keep(ours)?;
        }
        for (detour, _, ours) in on_factory() {
            detour.keep(ours)?;
        }
        for (detour, ours) in on_queues() {
            detour.keep(ours)?;
        }
        let presents = presents();
        if are_first || presents != self.presents {
            self.silent_checks = 0;
        } else {
            self.silent_checks += 1;
        }
        self.presents = presents;
        if self.silent_checks > MOST_SILENT_CHECKS {
            return Err(code_patch::Error::Changed.into());
        }
        Ok(())
    }
}

fn on_queues() -> [(&'static Detour, *mut c_void); 2] {
    [
        (&EXECUTE_COMMAND_LISTS, execute_command_lists as ExecuteCommandLists as *mut c_void),
        (
            &EXECUTE_COMMAND_LISTS_OF_GAME,
            execute_command_lists_of_game as ExecuteCommandLists as *mut c_void,
        ),
    ]
}

fn install_on_queue(queue: &ID3D12CommandQueue) -> code_patch::Result<()> {
    let mut installed = Err(code_patch::Error::Changed);
    for (detour, ours) in on_queues() {
        // SAFETY: every command queue has this method at this index.
        installed = unsafe { detour.install(queue, EXECUTE_COMMAND_LISTS_INDEX, ours) };
        if !matches!(installed, Err(code_patch::Error::Changed)) {
            break;
        }
    }
    installed
}

fn on_swap_chain() -> [(&'static Detour, usize, *mut c_void); 4] {
    [
        (&RESIZE_BUFFERS, RESIZE_BUFFERS_INDEX, resize_buffers as ResizeBuffers as *mut c_void),
        (&RESIZE_BUFFERS1, RESIZE_BUFFERS1_INDEX, resize_buffers1 as ResizeBuffers1 as *mut c_void),
        (&PRESENT, PRESENT_INDEX, present as Present as *mut c_void),
        (&PRESENT1, PRESENT1_INDEX, present1 as Present1 as *mut c_void),
    ]
}

fn on_factory() -> [(&'static Detour, usize, *mut c_void); 2] {
    [
        (
            &CREATE_SWAP_CHAIN,
            CREATE_SWAP_CHAIN_INDEX,
            create_swap_chain as CreateSwapChain as *mut c_void,
        ),
        (
            &CREATE_SWAP_CHAIN_FOR_WINDOW,
            CREATE_SWAP_CHAIN_FOR_WINDOW_INDEX,
            create_swap_chain_for_window as CreateSwapChainForWindow as *mut c_void,
        ),
    ]
}

fn install_on_swap_chain(device: &IUnknown) -> std::result::Result<(), Error> {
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
        for (detour, index, ours) in on_swap_chain() {
            detour.install(&chain, index, ours)?;
        }
        for (detour, index, ours) in on_factory() {
            detour.install(&factory, index, ours)?;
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
    unsafe { GetProcAddress(GetModuleHandleW(module)?, name) }
        .ok_or_else(windows::core::Error::from_thread)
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
    factory.ok_or_else(windows::core::Error::empty)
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
    device.ok_or_else(windows::core::Error::empty)?.cast()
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
    // SAFETY: this is the function's documented signature, a null adapter asks for the
    // default one, and it fills in a live local.
    unsafe {
        let create = transmute::<unsafe extern "system" fn() -> isize, Create>(create);
        create(null_mut(), D3D_FEATURE_LEVEL_11_0, &ID3D12Device::IID, (&raw mut device).cast())
            .ok()?;
    }
    create_queue(&device.ok_or_else(windows::core::Error::empty)?)
}

fn create_queue(device: &ID3D12Device) -> Result<ID3D12CommandQueue> {
    let description =
        D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() };
    // SAFETY: the device is live, and the description is a live local.
    unsafe { device.CreateCommandQueue(&description) }
}
