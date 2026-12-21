use std::mem::size_of;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use crossbeam_channel::{Sender, bounded};
use rewind_core::placement::Size;
use rewind_core::time::Ticks;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
    RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostThreadMessageW, TranslateMessage, WM_QUIT,
};
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::{self, GraphicsCaptureApi, InternalCaptureControl};
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    GraphicsCaptureItemType, MinimumUpdateIntervalSettings, SecondaryWindowSettings,
};
use windows_capture::window::Window;

use super::d3d::{self, Gpu, Texture};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Windows can't capture this window: {0}")]
    WindowNotCapturable(windows::core::Error),
    #[error("Windows Graphics Capture failed: {0}")]
    Capture(#[from] graphics_capture_api::Error),
    #[error(transparent)]
    Direct3D(#[from] d3d::Error),
    #[error("Windows call failed: {0}")]
    Windows(#[from] windows::core::Error),
    #[error("the capture thread stopped unexpectedly")]
    ThreadStopped,
}

/// Called on the capture thread for each frame. The texture goes back to
/// Windows when the call returns, so it has to be copied, not kept.
pub type OnFrame = Box<dyn FnMut(&Texture, Ticks) -> Result<(), d3d::Error> + Send>;

/// A running capture. It ends when `stop` is called or the window closes, and
/// drops its `OnFrame` then.
pub struct Capture {
    thread_id: u32,
    thread: JoinHandle<Result<(), Error>>,
}

/// The size of the frames Windows will deliver for this window.
pub fn window_size(window: Window) -> Result<Size, Error> {
    let (GraphicsCaptureItemType::Window((item, _))
    | GraphicsCaptureItemType::Monitor((item, _))
    | GraphicsCaptureItemType::Unknown((item, _))) = capture_item(window)?;
    let size = item.Size()?;
    Ok(Size { width: size.Width.max(0) as u32, height: size.Height.max(0) as u32 })
}

impl Capture {
    /// Starts capturing on a new thread and returns once Windows accepted it.
    pub fn start(
        gpu: &Gpu,
        window: Window,
        cursor: CursorCaptureSettings,
        on_frame: OnFrame,
    ) -> Result<Self, Error> {
        let (started, wait_for_start) = bounded(1);
        let gpu = gpu.clone();
        let thread = thread::Builder::new()
            .name("capture".to_owned())
            .spawn(move || capture_until_stopped(&gpu, window, cursor, on_frame, &started))
            .map_err(|_| Error::ThreadStopped)?;
        match wait_for_start.recv() {
            Ok(thread_id) => Ok(Self { thread_id, thread }),
            // The thread ended before it could report, so its result says why.
            Err(_) => match thread.join() {
                Ok(Err(error)) => Err(error),
                _ => Err(Error::ThreadStopped),
            },
        }
    }

    pub fn stop(self) -> Result<(), Error> {
        // SAFETY: posting to a thread id has no memory preconditions. It fails
        // when the thread has already ended, and then there's nothing to stop.
        let _already_ended =
            unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        self.thread.join().map_err(|_| Error::ThreadStopped)?
    }
}

fn capture_until_stopped(
    gpu: &Gpu,
    window: Window,
    cursor: CursorCaptureSettings,
    on_frame: OnFrame,
    started: &Sender<u32>,
) -> Result<(), Error> {
    let _winrt = WinRt::initialize()?;
    let options = DispatcherQueueOptions {
        dwSize: size_of::<DispatcherQueueOptions>() as u32,
        threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_NONE,
    };
    // SAFETY: `options` is fully initialised and carries its own size. The queue
    // has to exist before the frame pool, which delivers its events through it.
    let _queue = unsafe { CreateDispatcherQueueController(options)? };
    // SAFETY: no preconditions.
    let thread_id = unsafe { GetCurrentThreadId() };

    let border = if GraphicsCaptureApi::is_border_settings_supported()? {
        DrawBorderSettings::WithoutBorder
    } else {
        DrawBorderSettings::Default
    };
    // `into` builds the mutex type `GraphicsCaptureApi` wants without naming
    // it: it comes from a crate windows-capture doesn't re-export.
    let handler = Arc::new(FrameHandler { on_frame }.into());
    let handler_error = Arc::new(None.into());
    let mut capture = GraphicsCaptureApi::new(
        gpu.raw_device().clone(),
        gpu.raw_context().clone(),
        capture_item(window)?,
        handler,
        cursor,
        border,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Default,
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        thread_id,
        Arc::clone(&handler_error),
    )?;
    capture.start_capture()?;
    let _starter_gone = started.send(thread_id);

    run_message_loop()?;
    capture.stop_capture();

    let error = handler_error.lock().take();
    error.map_or(Ok(()), Err)
}

/// Runs until `WM_QUIT`. `stop` posts it, and the capture itself does when the
/// window closes or the handler fails.
fn run_message_loop() -> Result<(), Error> {
    let mut message = MSG::default();
    loop {
        // SAFETY: `message` is a live local, and the loop runs on the thread
        // that owns the dispatcher queue.
        unsafe {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(windows::core::Error::from_thread().into()),
                0 => return Ok(()),
                _ => {
                    let _translated = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    }
}

fn capture_item(window: Window) -> Result<GraphicsCaptureItemType, Error> {
    window.try_into().map_err(Error::WindowNotCapturable)
}

struct FrameHandler {
    on_frame: OnFrame,
}

impl GraphicsCaptureApiHandler for FrameHandler {
    type Flags = OnFrame;
    type Error = Error;

    fn new(context: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { on_frame: context.flags })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        // `SystemRelativeTime` is QPC time in 100 ns units.
        let captured_at = Ticks(frame.timestamp()?.Duration);
        let texture = Texture::from_raw(frame.as_raw_texture().clone(), 0);
        (self.on_frame)(&texture, captured_at)?;
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        tracing::info!("the captured window closed");
        Ok(())
    }
}

struct WinRt;

impl WinRt {
    fn initialize() -> Result<Self, Error> {
        // SAFETY: called once on a thread this module created, and paired with
        // `RoUninitialize` in `drop`.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}

impl Drop for WinRt {
    fn drop(&mut self) {
        // SAFETY: `initialize` succeeded on this thread.
        unsafe { RoUninitialize() };
    }
}
