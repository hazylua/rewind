use std::mem::size_of;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rewind_core::placement::Size;
use rewind_core::time::Ticks;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsIconic, IsWindow, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx,
    PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
};
use windows::core::Interface;
use windows_capture::graphics_capture_api::{self, GraphicsCaptureApi};
use windows_capture::settings::GraphicsCaptureItemType;
use windows_capture::window::Window;

use super::d3d::{self, Gpu, SharedTextures, Texture};
use super::game;

use crate::messages::message;

const POOL_BUFFERS: i32 = 3;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}", message!("capture.unsupported"))]
    Unsupported,
    #[error("{}", message!("capture.cantCaptureWindow", error = .0))]
    WindowNotCapturable(windows::core::Error),
    #[error("{}", message!("capture.failed", error = .0))]
    Support(#[from] graphics_capture_api::Error),
    #[error(transparent)]
    Direct3D(#[from] d3d::Error),
    #[error("{}", message!("capture.failed", error = .0))]
    Windows(#[from] windows::core::Error),
    #[error(transparent)]
    Game(game::Refusal),
}

pub type OnFrame = Box<dyn FnMut(&Texture, Ticks) -> Result<(), d3d::Error> + Send>;

pub struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame_arrived: i64,
    state: Arc<Mutex<State>>,
}

struct State {
    on_frame: Option<OnFrame>,
    gpu: Gpu,
    pool_size: SizeInt32,
    surfaces: SharedTextures,
    error: Option<Error>,
}

pub fn visible_size(window: Window) -> Result<Size, Error> {
    let mut bounds = RECT::default();
    // SAFETY: this attribute is a `RECT`, and the pointer and size describe a
    // live local of that type.
    unsafe {
        DwmGetWindowAttribute(
            HWND(window.as_raw_hwnd()),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut bounds).cast(),
            size_of::<RECT>() as u32,
        )?;
    }
    Ok(Size {
        width: (bounds.right - bounds.left).max(0) as u32,
        height: (bounds.bottom - bounds.top).max(0) as u32,
    })
}

pub fn is_open(window: Window) -> bool {
    // SAFETY: any handle value may be passed, valid or not.
    unsafe { IsWindow(Some(HWND(window.as_raw_hwnd()))).as_bool() }
}

pub fn is_showing(window: Window) -> bool {
    is_open(window) && !is_minimised(window)
}

pub fn is_minimised(window: Window) -> bool {
    // SAFETY: any handle value may be passed, valid or not.
    unsafe { IsIconic(HWND(window.as_raw_hwnd())).as_bool() }
}

pub fn is_cloaked(window: Window) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: this attribute is a `u32`, and the pointer and size describe a live local
    // of that type.
    let read = unsafe {
        DwmGetWindowAttribute(
            HWND(window.as_raw_hwnd()),
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    read.is_ok() && cloaked != 0
}

pub fn now() -> Result<Ticks, Error> {
    let mut count = 0;
    // SAFETY: the pointer refers to a live local.
    unsafe { QueryPerformanceCounter(&mut count)? };
    Ok(ticks(count)?)
}

pub fn ticks(count: i64) -> windows::core::Result<Ticks> {
    let mut frequency = 0;
    // SAFETY: the pointer refers to a live local.
    unsafe { QueryPerformanceFrequency(&mut frequency)? };
    let ticks = i128::from(count) * i128::from(Ticks::PER_SECOND) / i128::from(frequency);
    Ok(Ticks(ticks as i64))
}

pub fn handle_messages(duration: Duration) {
    let end = Instant::now() + duration;
    loop {
        let mut message = MSG::default();
        // SAFETY: the pointer refers to a live local, and only messages that
        // Windows filled in are passed on.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _had_text = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let left = left.as_millis() as u32 + 1;
        // SAFETY: no handles are passed.
        unsafe { MsgWaitForMultipleObjectsEx(None, left, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    }
}

impl Capture {
    pub fn start(
        gpu: &Gpu,
        window: Window,
        size: Size,
        show_cursor: bool,
        on_frame: OnFrame,
    ) -> Result<Self, Error> {
        if !GraphicsCaptureApi::is_supported()? {
            return Err(Error::Unsupported);
        }
        let item = capture_item(window)?;
        let pool_size = SizeInt32 { Width: size.width as i32, Height: size.height as i32 };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device(gpu)?,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            POOL_BUFFERS,
            pool_size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        if GraphicsCaptureApi::is_cursor_settings_supported()? {
            session.SetIsCursorCaptureEnabled(show_cursor)?;
        }
        if GraphicsCaptureApi::is_border_settings_supported()? {
            session.SetIsBorderRequired(false)?;
        }

        let state = Arc::new(Mutex::new(State {
            on_frame: Some(on_frame),
            gpu: gpu.clone(),
            pool_size,
            surfaces: SharedTextures::default(),
            error: None,
        }));
        let frame_arrived = pool.FrameArrived(&TypedEventHandler::new({
            let state = Arc::clone(&state);
            move |pool: windows::core::Ref<Direct3D11CaptureFramePool>, _| {
                lock(&state).receive(pool.ok()?);
                Ok(())
            }
        }))?;
        let capture = Self { pool, session, frame_arrived, state };
        capture.session.StartCapture()?;
        Ok(capture)
    }

    pub fn has_failed(&self) -> bool {
        lock(&self.state).error.is_some()
    }

    pub fn stop(self) -> Result<(), Error> {
        let error = lock(&self.state).error.take();
        error.map_or(Ok(()), Err)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        lock(&self.state).on_frame = None;
        let _closed = self.pool.RemoveFrameArrived(self.frame_arrived);
        let _closed = self.session.Close();
        let _closed = self.pool.Close();
    }
}

impl State {
    fn receive(&mut self, pool: &Direct3D11CaptureFramePool) {
        while let Ok(frame) = pool.TryGetNextFrame() {
            let Some(on_frame) = &mut self.on_frame else { return };
            let result =
                handle(&frame, pool, &self.gpu, &mut self.pool_size, &mut self.surfaces, on_frame);
            if let Err(error) = result {
                tracing::error!(%error, "the capture stopped");
                self.error = Some(error);
                self.on_frame = None;
            }
        }
    }
}

fn handle(
    frame: &Direct3D11CaptureFrame,
    pool: &Direct3D11CaptureFramePool,
    gpu: &Gpu,
    pool_size: &mut SizeInt32,
    surfaces: &mut SharedTextures,
    on_frame: &mut OnFrame,
) -> Result<(), Error> {
    let size = frame.ContentSize()?;
    if size != *pool_size {
        tracing::info!(width = size.Width, height = size.Height, "the captured size changed");
        let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        pool.Recreate(&winrt_device(gpu)?, format, POOL_BUFFERS, size)?;
        *pool_size = size;
        surfaces.clear();
        return Ok(());
    }
    let surface: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    // SAFETY: a capture surface is always backed by a D3D11 texture, and a wrong
    // interface would be an error, not undefined behaviour.
    let texture: ID3D11Texture2D = unsafe { surface.GetInterface()? };
    // QPC time, as a `Duration` in 100 ns units:
    // https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframe.systemrelativetime
    // https://learn.microsoft.com/en-us/uwp/api/windows.foundation.timespan
    let captured_at = Ticks(frame.SystemRelativeTime()?.Duration);
    on_frame(surfaces.open(gpu, &texture)?, captured_at)?;
    Ok(frame.Close()?)
}

fn capture_item(window: Window) -> Result<GraphicsCaptureItem, Error> {
    let (GraphicsCaptureItemType::Window((item, _))
    | GraphicsCaptureItemType::Monitor((item, _))
    | GraphicsCaptureItemType::Unknown((item, _))) =
        window.try_into().map_err(Error::WindowNotCapturable)?;
    Ok(item)
}

fn winrt_device(gpu: &Gpu) -> Result<IDirect3DDevice, Error> {
    let device: IDXGIDevice = gpu.raw_device().cast()?;
    // SAFETY: the device is live.
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device)? };
    Ok(inspectable.cast()?)
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}
