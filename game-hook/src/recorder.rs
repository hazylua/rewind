use std::ffi::c_void;
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use game_link::{Frame, Obstacle, Refusal, Stage};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_WAS_STILL_DRAWING,
    DXGI_SWAP_CHAIN_DESC, IDXGIOutput6, IDXGISwapChain,
};
use windows::Win32::System::Performance::QueryPerformanceCounter;
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetClientRect, IsIconic};
use windows::core::{HRESULT, Interface};

use crate::direct3d12::Usage;
use crate::session::{self, Session};
use crate::textures::{Copied, Names, Shape, without_gamma};
use crate::{detour, direct3d11, direct3d12};

const SILENCE: Duration = Duration::from_millis(500);
const SOON: Duration = Duration::from_millis(1);
const MOST_BORDER: u32 = 8;
const NOT_CHOSEN: usize = 0;

static RECORDER: Mutex<Option<Recorder>> = Mutex::new(None);
static HAS_RECORDER: AtomicBool = AtomicBool::new(false);

pub struct Pending {
    session: Arc<Session>,
    attempt: Attempt,
    presented_at: u64,
    spent: u64,
}

#[derive(Clone, std::marker::Copy)]
struct Copy {
    copied: Copied,
    slot: usize,
    shape: Shape,
    runs: u64,
    at: Instant,
}

enum Attempt {
    Copied(Copy),
    Lost,
    NotRecording,
}

struct Recorder {
    session: Arc<Session>,
    chain: usize,
    names_window: bool,
    last_present: Instant,
    checked: Option<DXGI_FORMAT>,
    copier: Option<Copier>,
    is_presenting: bool,
    is_retry: bool,
    refused: Option<Copy>,
    passed_over: u64,
}

enum Copier {
    Direct3D11(direct3d11::Copier),
    Direct3D12(direct3d12::Copier),
}

pub fn before_present(chain: *mut c_void) -> Option<Pending> {
    if !session::is_active() && !HAS_RECORDER.load(Ordering::Acquire) {
        return None;
    }
    let presented_at = now();
    let session = session::current();
    let mut recorder = lock();
    if let Some(old) = &mut *recorder
        && session.as_ref().is_none_or(|session| session.id != old.session.id)
    {
        if !old.is_idle() {
            return None;
        }
        *recorder = None;
        HAS_RECORDER.store(false, Ordering::Release);
    }
    let session = session?;
    if session.shared().refusal().is_some() {
        return None;
    }
    // SAFETY: the game presents this swap chain, so it's live.
    let chain = unsafe { IDXGISwapChain::from_raw_borrowed(&chain)? };
    let window = HWND(session.request.window as *mut c_void);
    // SAFETY: the swap chain is live, and any window handle may be passed.
    let (description, is_minimised) = unsafe { (chain.GetDesc().ok()?, IsIconic(window)) };
    let names_window = !description.OutputWindow.is_invalid();
    let is_followed =
        recorder.as_ref().is_some_and(|recorder| recorder.chain == chain.as_raw() as usize);
    let belongs_to_window = if names_window {
        // SAFETY: any window handle may be passed.
        unsafe { GetAncestor(description.OutputWindow, GA_ROOT) == window }
    } else {
        is_followed || fills(window, &description)
    };
    if !belongs_to_window {
        session.shared().meet(Obstacle::OtherWindow);
        return None;
    }
    if is_minimised.as_bool() {
        return None;
    }
    let recorder = recorder.get_or_insert_with(|| {
        HAS_RECORDER.store(true, Ordering::Release);
        Recorder {
            session: Arc::clone(&session),
            chain: NOT_CHOSEN,
            names_window: false,
            last_present: Instant::now(),
            checked: None,
            copier: None,
            is_presenting: false,
            is_retry: false,
            refused: None,
            passed_over: 0,
        }
    });
    if !recorder.follows(chain, names_window) {
        return None;
    }
    let attempt = match recorder.copy(chain, &description) {
        Ok(attempt) => attempt,
        Err(refusal) => {
            session.shared().refuse(refusal);
            return None;
        }
    };
    recorder.is_presenting = true;
    Some(Pending { session, attempt, presented_at, spent: now().wrapping_sub(presented_at) })
}

pub fn after_present(pending: Pending, result: HRESULT) {
    let returned_at = now();
    let Pending { session, attempt, presented_at, spent } = pending;
    let mut recorder = lock();
    if let Some(recorder) = &mut *recorder
        && recorder.session.id == session.id
    {
        recorder.is_presenting = false;
        recorder.is_retry = result == DXGI_ERROR_WAS_STILL_DRAWING;
        recorder.refused = match &attempt {
            Attempt::Copied(copy) if recorder.is_retry => Some(*copy),
            _ => None,
        };
        if [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET].contains(&result) {
            recorder.close_copier();
        }
    }
    if result.is_err() {
        return;
    }
    let copied = match attempt {
        Attempt::Copied(copy) => copy.copied,
        Attempt::Lost => return session.shared().count_lost(1),
        Attempt::NotRecording => return,
    };
    session.shared().publish(Frame {
        presented_at,
        fence: copied.fence,
        fence_value: copied.fence_value,
        texture: copied.texture,
        hook_ticks: spent + now().wrapping_sub(returned_at),
    });
    session.wake_owner();
}

pub fn pass_over() {
    if let Some(session) = session::current()
        && session.shared().is_recording()
    {
        session.shared().count_lost(1);
    }
}

pub fn let_go_of_lost_device() {
    if !HAS_RECORDER.load(Ordering::Acquire) {
        return;
    }
    if let Some(recorder) = &mut *lock()
        && recorder.copier.as_ref().is_some_and(Copier::has_lost_device)
    {
        recorder.close_copier();
    }
}

pub fn before_resize(chain: *mut c_void) {
    if let Some(recorder) = &mut *lock()
        && recorder.chain == chain as usize
    {
        recorder.refused = None;
        recorder.is_retry = false;
        if let Some(Copier::Direct3D12(copier)) = &recorder.copier {
            copier.wait();
        }
    }
}

pub fn before_new_queues(chain: *mut c_void) {
    if let Some(recorder) = &mut *lock()
        && recorder.chain == chain as usize
    {
        recorder.close_copier();
    }
}

pub fn before_new_swap_chain(window: HWND) {
    if !HAS_RECORDER.load(Ordering::Acquire) {
        return;
    }
    // SAFETY: any window handle may be passed.
    let window = unsafe { GetAncestor(window, GA_ROOT) };
    if let Some(recorder) = &mut *lock()
        && recorder.session.request.window == window.0 as u64
    {
        recorder.close_copier();
    }
}

impl Copier {
    fn has_lost_device(&self) -> bool {
        match self {
            Self::Direct3D11(copier) => copier.has_lost_device(),
            Self::Direct3D12(copier) => copier.has_lost_device(),
        }
    }
}

impl Recorder {
    fn is_idle(&self) -> bool {
        match &self.copier {
            Some(Copier::Direct3D12(copier)) => copier.is_idle(),
            Some(Copier::Direct3D11(_)) | None => true,
        }
    }

    fn follows(&mut self, chain: &IDXGISwapChain, names_window: bool) -> bool {
        let chain = chain.as_raw() as usize;
        if self.chain != chain {
            if self.names_window && !names_window {
                return false;
            }
            let shared = self.session.shared();
            let takes_over = names_window && !self.names_window;
            let is_silent = self.last_present.elapsed() >= SILENCE;
            if self.is_presenting || !(takes_over || is_silent) {
                self.passed_over += u64::from(shared.is_recording());
                return false;
            }
            shared.count_lost(self.passed_over);
            self.chain = chain;
            self.names_window = names_window;
            self.checked = None;
            self.close_copier();
        }
        self.passed_over = 0;
        self.last_present = Instant::now();
        true
    }

    fn close_copier(&mut self) {
        self.copier = None;
        self.refused = None;
        self.is_retry = false;
        direct3d12::forget_queues();
    }

    fn copy(
        &mut self,
        chain: &IDXGISwapChain,
        description: &DXGI_SWAP_CHAIN_DESC,
    ) -> Result<Attempt, Refusal> {
        let buffer = &description.BufferDesc;
        if self.checked != Some(buffer.Format) {
            check_format(chain, buffer.Format)?;
            self.checked = Some(buffer.Format);
        }
        let format = without_gamma(buffer.Format).ok_or(Refusal::PixelFormat)?;
        let shape = Shape { width: buffer.Width, height: buffer.Height, format };
        let is_open = self.open_copier(chain)?;
        let shared = self.session.shared();
        if !is_open {
            shared.meet(Obstacle::NoQueue);
            return Ok(if shared.is_recording() { Attempt::Lost } else { Attempt::NotRecording });
        }
        shared.set_size(shape.width, shape.height);
        shared.reach(Stage::Presenting);
        if !shared.is_recording() {
            return Ok(Attempt::NotRecording);
        }
        let Some(slot) = shared.free_slot() else {
            return Ok(Attempt::Lost);
        };
        let runs = direct3d12::runs();
        if let Some(refused) = self.refused.take()
            && (refused.slot, refused.shape) == (slot, shape)
            && match &self.copier {
                Some(Copier::Direct3D12(_)) => refused.runs == runs,
                _ => refused.at.elapsed() < SOON,
            }
        {
            return Ok(Attempt::Copied(refused));
        }
        let copied = match &mut self.copier {
            Some(Copier::Direct3D11(copier)) => copier.copy(chain, slot, shape).map(Some),
            Some(Copier::Direct3D12(copier)) => copier.copy(chain, slot, shape),
            None => return Ok(Attempt::Lost),
        };
        let Some(copied) = copied.map_err(|_| Refusal::Direct3D)? else {
            return Ok(Attempt::Lost);
        };
        Ok(Attempt::Copied(Copy { copied, slot, shape, runs, at: Instant::now() }))
    }

    fn open_copier(&mut self, chain: &IDXGISwapChain) -> Result<bool, Refusal> {
        let names = Names { process: process::id(), session: self.session.id };
        let adapter = self.session.request.adapter;
        // SAFETY: the swap chain is live.
        if let Ok(device) = unsafe { chain.GetDevice::<ID3D11Device>() } {
            if matches!(&self.copier, Some(Copier::Direct3D11(copier)) if copier.is_for(&device)) {
                return Ok(true);
            }
            self.close_copier();
            let copier = direct3d11::Copier::new(device, adapter, names)?;
            self.copier = Some(Copier::Direct3D11(copier));
            return Ok(true);
        }
        // SAFETY: the swap chain is live.
        let device = unsafe { chain.GetDevice::<ID3D12Device>() }.map_err(|_| Refusal::Direct3D)?;
        if let Some(Copier::Direct3D12(copier)) = &mut self.copier
            && copier.is_for(&device)
        {
            if self.is_retry {
                return Ok(copier.knows_queue());
            }
            match copier.check_queue(chain) {
                Usage::Same => return Ok(true),
                Usage::Unknown => return Ok(false),
                Usage::Other => {}
            }
        }
        self.copier = None;
        self.refused = None;
        detour::note_device(&device);
        if !direct3d12::is_watching() || !direct3d12::is_watch_valid(chain) {
            direct3d12::forget_queues();
            direct3d12::watch_queues(chain);
            return Ok(false);
        }
        if self.is_retry {
            return Ok(false);
        }
        let Some((queue, _)) = direct3d12::choose_queue(&device) else { return Ok(false) };
        direct3d12::settle_on(&queue);
        let copier = direct3d12::Copier::new(device, queue, adapter, names)?;
        self.copier = Some(Copier::Direct3D12(copier));
        Ok(true)
    }
}

fn fills(window: HWND, description: &DXGI_SWAP_CHAIN_DESC) -> bool {
    let mut inside = RECT::default();
    // SAFETY: the pointer refers to a live local, and any window handle may be passed.
    if unsafe { GetClientRect(window, &mut inside) }.is_err() {
        return false;
    }
    let buffer = &description.BufferDesc;
    is_near(buffer.Width, inside.right) && is_near(buffer.Height, inside.bottom)
}

fn is_near(length: u32, window_length: i32) -> bool {
    u32::try_from(window_length).is_ok_and(|window| window.abs_diff(length) <= MOST_BORDER)
}

fn check_format(chain: &IDXGISwapChain, format: DXGI_FORMAT) -> Result<(), Refusal> {
    if format == DXGI_FORMAT_R16G16B16A16_FLOAT {
        return Err(Refusal::HighDynamicRange);
    }
    let format = without_gamma(format).ok_or(Refusal::PixelFormat)?;
    if format != DXGI_FORMAT_R10G10B10A2_UNORM {
        return Ok(());
    }
    // SAFETY: the swap chain and the output it returns are live.
    let space = unsafe {
        chain
            .GetContainingOutput()
            .and_then(|output| output.cast::<IDXGIOutput6>())
            .and_then(|output| output.GetDesc1())
            .map(|description| description.ColorSpace)
    };
    if space == Ok(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) {
        return Err(Refusal::HighDynamicRange);
    }
    Ok(())
}

fn now() -> u64 {
    let mut count = 0;
    // SAFETY: the pointer refers to a live local. This can't fail since Windows XP.
    let _always_works = unsafe { QueryPerformanceCounter(&mut count) };
    count as u64
}

fn lock() -> MutexGuard<'static, Option<Recorder>> {
    RECORDER.lock().unwrap_or_else(PoisonError::into_inner)
}
