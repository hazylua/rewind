#![allow(unsafe_code)]

mod hook;

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::transmute;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hook::{Hook, Style};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, ID3D12CommandQueue, ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, IDXGIFactory2, IDXGISwapChain};
use windows::core::{HRESULT, Interface};

const DEEPEST: u32 = 64;
const LOOPS: i32 = 77;
const CHECK: Duration = Duration::from_millis(50);

static PRESENT: Hook = Hook::new(8);
static PRESENT1: Hook = Hook::new(22);
static RESIZE_BUFFERS: Hook = Hook::new(13);
static EXECUTE_COMMAND_LISTS: Hook = Hook::new(10);
static CREATE_SWAP_CHAIN: Hook = Hook::new(15);

static PRESENTS: AtomicU64 = AtomicU64::new(0);
static STYLE: Mutex<Option<Style>> = Mutex::new(None);
static QUEUE: Mutex<Option<ID3D12CommandQueue>> = Mutex::new(None);
static CHECKER: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
static STOPS: AtomicBool = AtomicBool::new(false);

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

struct Deeper;

impl Deeper {
    fn enter() -> Self {
        let depth = DEPTH.get() + 1;
        DEPTH.set(depth);
        if depth > DEEPEST {
            println!("overlay=loops");
            std::process::exit(LOOPS);
        }
        Self
    }
}

impl Drop for Deeper {
    fn drop(&mut self) {
        DEPTH.set(DEPTH.get() - 1);
    }
}

type Present = unsafe extern "system" fn(*mut c_void, u32, DXGI_PRESENT) -> HRESULT;
type Present1 = unsafe extern "system" fn(*mut c_void, u32, DXGI_PRESENT, *const c_void) -> HRESULT;
type ResizeBuffers =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, DXGI_FORMAT, u32) -> HRESULT;
type ExecuteCommandLists = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);
type CreateSwapChain = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    HWND,
    *const c_void,
    *const c_void,
    *mut c_void,
    *mut *mut c_void,
) -> HRESULT;

unsafe extern "system" fn present(chain: *mut c_void, sync: u32, flags: DXGI_PRESENT) -> HRESULT {
    let _deeper = Deeper::enter();
    draw(chain);
    // SAFETY: the hook leads on to a function with this signature.
    let result = unsafe { transmute::<*mut c_void, Present>(PRESENT.next())(chain, sync, flags) };
    if result.is_err() {
        QUEUE.lock().unwrap_or_else(PoisonError::into_inner).take();
    }
    result
}

unsafe extern "system" fn present1(
    chain: *mut c_void,
    sync: u32,
    flags: DXGI_PRESENT,
    parameters: *const c_void,
) -> HRESULT {
    let _deeper = Deeper::enter();
    draw(chain);
    // SAFETY: the hook leads on to a function with this signature.
    unsafe { transmute::<*mut c_void, Present1>(PRESENT1.next())(chain, sync, flags, parameters) }
}

unsafe extern "system" fn resize_buffers(
    chain: *mut c_void,
    count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: u32,
) -> HRESULT {
    let _deeper = Deeper::enter();
    // SAFETY: the hook leads on to a function with this signature.
    unsafe {
        let next = transmute::<*mut c_void, ResizeBuffers>(RESIZE_BUFFERS.next());
        next(chain, count, width, height, format, flags)
    }
}

unsafe extern "system" fn execute_command_lists(
    queue: *mut c_void,
    count: u32,
    lists: *const *mut c_void,
) {
    let _deeper = Deeper::enter();
    // SAFETY: the hook leads on to a function with this signature.
    unsafe {
        let next = transmute::<*mut c_void, ExecuteCommandLists>(EXECUTE_COMMAND_LISTS.next());
        next(queue, count, lists);
    }
}

unsafe extern "system" fn create_swap_chain(
    factory: *mut c_void,
    device: *mut c_void,
    window: HWND,
    description: *const c_void,
    fullscreen: *const c_void,
    output: *mut c_void,
    chain: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: the hook leads on to a function with this signature, and on success it
    // fills in a live swap chain.
    unsafe {
        let next = transmute::<*mut c_void, CreateSwapChain>(CREATE_SWAP_CHAIN.next());
        let result = next(factory, device, window, description, fullscreen, output, chain);
        if result.is_ok() {
            for (hook, ours) in chain_hooks() {
                hook.follow(*chain, ours);
            }
        }
        result
    }
}

fn chain_hooks() -> [(&'static Hook, *mut c_void); 3] {
    [
        (&PRESENT, present as Present as *mut c_void),
        (&PRESENT1, present1 as Present1 as *mut c_void),
        (&RESIZE_BUFFERS, resize_buffers as ResizeBuffers as *mut c_void),
    ]
}

fn draw(chain: *mut c_void) {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
    let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
    if queue.is_none() {
        // SAFETY: the game presents this swap chain, so it's live.
        *queue = unsafe {
            IDXGISwapChain::from_raw_borrowed(&chain)
                .and_then(|chain| chain.GetDevice::<ID3D12Device>().ok())
                .and_then(|device| {
                    let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
                    let kind = D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() };
                    device.CreateCommandQueue(&kind).ok()
                })
        };
    }
    let own = queue.clone();
    drop(queue);
    if let Some(own) = own {
        // SAFETY: the queue is live, and running no lists is allowed.
        unsafe { own.ExecuteCommandLists(&[]) };
    }
}

/// Hooks the functions of the swap chain and, if there is one, of the queue.
///
/// # Safety
/// Both must be live objects of their kinds, except that the queue may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn overlay_start(style: u32, chain: *mut c_void, queue: *mut c_void) -> bool {
    let Some(style) = Style::from_number(style) else { return false };
    // SAFETY: the caller passes live objects.
    let is_hooked = unsafe {
        let mut hooks = chain_hooks().map(|(hook, ours)| hook.start(style, chain, ours));
        let creation = IDXGISwapChain::from_raw_borrowed(&chain)
            .and_then(|chain| chain.GetParent::<IDXGIFactory2>().ok());
        let follows = match creation {
            Some(factory) if style == Style::Follow => {
                let ours = create_swap_chain as CreateSwapChain as *mut c_void;
                CREATE_SWAP_CHAIN.start(Style::Jump, factory.as_raw(), ours)
            }
            _ => Ok(()),
        };
        let runs = if queue.is_null() {
            Ok(())
        } else {
            let ours = execute_command_lists as ExecuteCommandLists as *mut c_void;
            EXECUTE_COMMAND_LISTS.start(style, queue, ours)
        };
        let failed = hooks
            .iter_mut()
            .chain(&mut [follows, runs])
            .find_map(|hook| hook.as_ref().err().map(|error| println!("overlay_error={error:?}")));
        failed.is_none()
    };
    *STYLE.lock().unwrap_or_else(PoisonError::into_inner) = Some(style);
    let checker = thread::spawn(|| {
        while !STOPS.load(Ordering::Acquire) {
            for hook in [&PRESENT, &PRESENT1, &RESIZE_BUFFERS, &EXECUTE_COMMAND_LISTS] {
                hook.check();
            }
            thread::sleep(CHECK);
        }
    });
    *CHECKER.lock().unwrap_or_else(PoisonError::into_inner) = Some(checker);
    is_hooked
}

#[unsafe(no_mangle)]
pub extern "C" fn overlay_stop() {
    STOPS.store(true, Ordering::Release);
    let _ended =
        CHECKER.lock().unwrap_or_else(PoisonError::into_inner).take().map(JoinHandle::join);
    let all = [&CREATE_SWAP_CHAIN, &PRESENT, &PRESENT1, &RESIZE_BUFFERS, &EXECUTE_COMMAND_LISTS];
    for hook in all {
        hook.stop();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn overlay_presents() -> u64 {
    PRESENTS.load(Ordering::Relaxed)
}
