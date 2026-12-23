use std::ffi::c_void;
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use game_link::{Frame, Refusal, Stage};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::Win32::Graphics::Dxgi::{DXGI_SWAP_CHAIN_DESC, IDXGIOutput6, IDXGISwapChain};
use windows::Win32::System::Performance::QueryPerformanceCounter;
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, IsIconic};
use windows::core::{HRESULT, Interface};

use crate::session::{self, Session};
use crate::textures::{Copied, Names, Shape, without_gamma};
use crate::{direct3d11, direct3d12};

const SILENCE: Duration = Duration::from_millis(500);

static RECORDER: Mutex<Option<Recorder>> = Mutex::new(None);
static HAS_RECORDER: AtomicBool = AtomicBool::new(false);

pub struct Pending {
    session: Arc<Session>,
    copied: Copied,
    presented_at: u64,
    spent: u64,
}

struct Recorder {
    session: Arc<Session>,
    chain: usize,
    last_present: Instant,
    checked: Option<DXGI_FORMAT>,
    copier: Option<Copier>,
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
    // SAFETY: the swap chain is live, and any window handle may be passed.
    let description = unsafe {
        let description = chain.GetDesc().ok()?;
        let window = GetAncestor(description.OutputWindow, GA_ROOT);
        if window.0 as u64 != session.request.window || IsIconic(window).as_bool() {
            return None;
        }
        description
    };
    let recorder = recorder.get_or_insert_with(|| {
        HAS_RECORDER.store(true, Ordering::Release);
        Recorder {
            session: Arc::clone(&session),
            chain: chain.as_raw() as usize,
            last_present: Instant::now(),
            checked: None,
            copier: None,
        }
    });
    if !recorder.follows(chain) {
        return None;
    }
    let copied = match recorder.copy(chain, &description) {
        Ok(copied) => copied?,
        Err(refusal) => {
            session.shared().refuse(refusal);
            return None;
        }
    };
    Some(Pending { session, copied, presented_at, spent: now().wrapping_sub(presented_at) })
}

pub fn after_present(pending: Pending, result: HRESULT) {
    if result.is_err() {
        return;
    }
    let returned_at = now();
    let Pending { session, copied, presented_at, spent } = pending;
    let _alone = lock();
    session.shared().publish(Frame {
        presented_at,
        fence: copied.fence,
        fence_value: copied.fence_value,
        texture: copied.texture,
        hook_ticks: spent + now().wrapping_sub(returned_at),
    });
    session.wake_owner();
}

pub fn before_resize(chain: *mut c_void) {
    if let Some(recorder) = &mut *lock()
        && recorder.chain == chain as usize
        && let Some(Copier::Direct3D12(copier)) = &recorder.copier
    {
        copier.wait();
    }
}

pub fn before_new_queues(chain: *mut c_void) {
    if let Some(recorder) = &mut *lock()
        && recorder.chain == chain as usize
    {
        recorder.copier = None;
        direct3d12::forget_queue();
    }
}

impl Recorder {
    fn is_idle(&self) -> bool {
        match &self.copier {
            Some(Copier::Direct3D12(copier)) => copier.is_idle(),
            Some(Copier::Direct3D11(_)) | None => true,
        }
    }

    fn follows(&mut self, chain: &IDXGISwapChain) -> bool {
        let chain = chain.as_raw() as usize;
        if self.chain != chain {
            if self.last_present.elapsed() < SILENCE {
                return false;
            }
            self.chain = chain;
            self.checked = None;
            self.copier = None;
            direct3d12::forget_queue();
        }
        self.last_present = Instant::now();
        true
    }

    fn copy(
        &mut self,
        chain: &IDXGISwapChain,
        description: &DXGI_SWAP_CHAIN_DESC,
    ) -> Result<Option<Copied>, Refusal> {
        let buffer = &description.BufferDesc;
        if self.checked != Some(buffer.Format) {
            check_format(chain, buffer.Format)?;
            self.checked = Some(buffer.Format);
        }
        let format = without_gamma(buffer.Format).ok_or(Refusal::PixelFormat)?;
        let shape = Shape { width: buffer.Width, height: buffer.Height, format };
        if !self.open_copier(chain)? {
            return Ok(None);
        }
        let shared = self.session.shared();
        shared.set_size(shape.width, shape.height);
        shared.reach(Stage::Presenting);
        if !shared.is_recording() {
            return Ok(None);
        }
        let Some(slot) = shared.free_slot() else {
            shared.count_lost();
            return Ok(None);
        };
        let copied = match &mut self.copier {
            Some(Copier::Direct3D11(copier)) => copier.copy(chain, slot, shape),
            Some(Copier::Direct3D12(copier)) => copier.copy(chain, slot, shape),
            None => return Ok(None),
        };
        copied.map(Some).map_err(|_| Refusal::Direct3D)
    }

    fn open_copier(&mut self, chain: &IDXGISwapChain) -> Result<bool, Refusal> {
        let names = Names { process: process::id(), session: self.session.id };
        let adapter = self.session.request.adapter;
        // SAFETY: the swap chain is live.
        if let Ok(device) = unsafe { chain.GetDevice::<ID3D11Device>() } {
            if matches!(&self.copier, Some(Copier::Direct3D11(copier)) if copier.is_for(&device)) {
                return Ok(true);
            }
            self.copier = None;
            let copier = direct3d11::Copier::new(device, adapter, names)?;
            self.copier = Some(Copier::Direct3D11(copier));
            return Ok(true);
        }
        // SAFETY: the swap chain is live.
        let device = unsafe { chain.GetDevice::<ID3D12Device>() }.map_err(|_| Refusal::Direct3D)?;
        if matches!(&self.copier, Some(Copier::Direct3D12(copier)) if copier.is_for(&device)) {
            return Ok(true);
        }
        self.copier = None;
        let Some(queue) = direct3d12::take_queue(&device) else { return Ok(false) };
        let copier = direct3d12::Copier::new(device, queue, adapter, names)?;
        self.copier = Some(Copier::Direct3D12(copier));
        Ok(true)
    }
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
