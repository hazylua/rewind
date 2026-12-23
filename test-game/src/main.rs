#![allow(unsafe_code)]

mod chain;
mod deep;
mod direct3d11;
mod direct3d12;
mod load;
mod options;
mod overlay;
mod own_direct3d12;
mod picture;
mod window;

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rewind_core::frame_pattern::MAX_NUMBER;
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_WAS_STILL_DRAWING, DXGI_PRESENT, DXGI_PRESENT_DO_NOT_WAIT,
};
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::core::{HSTRING, Result};

use options::{Api, Options};
use overlay::{Objects, Overlay, STYLES};
use window::Window;

const SECOND_WINDOW_STARTS: u32 = 10_000;
const SIZES_IN_PERCENT: [u32; 4] = [100, 80, 120, 90];

trait Renderer {
    fn draw(&mut self, number: u32) -> Result<()>;
    fn present(&mut self, vsync: bool, flags: DXGI_PRESENT) -> Result<()>;
    fn resize(&mut self, width: u32, height: u32) -> Result<()>;
    fn objects(&self) -> Objects;
    fn lose_device(&self) -> Result<()>;
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let options = Options::from_arguments(std::env::args().skip(1))?;
    if options.load {
        return Ok(load::run(options.duration)?);
    }
    if let Some(file) = &options.load_file {
        // SAFETY: whoever runs this names the file, to see how it gets on with the hook.
        unsafe { LoadLibraryW(&HSTRING::from(file))? };
    }
    let window = Window::open(&options.title, with_border(options.size, &options), options.hidden)?;
    let mut overlay = None;
    let mut presented_before = 0;
    let mut presented_with = 0;
    let mut is_overlay_closed = false;
    let mut renderer = open_renderer(&window, &options)?;
    if let Some(style) = options.overlay
        && options.overlay_after.is_zero()
    {
        overlay = Some(Overlay::start(style, renderer.objects())?);
    }
    println!("window={}", window.id());
    std::io::stdout().flush()?;
    let flags = if options.retry { DXGI_PRESENT_DO_NOT_WAIT } else { DXGI_PRESENT(0) };

    let second_window = if options.decoy {
        Some(SecondWindow::open(Options { composition: true, ..options.clone() }))
    } else {
        let small = Options { size: (320, 200), ..options.clone() };
        options.second_window.then(|| SecondWindow::open(small))
    };
    let mut is_lost = false;
    let start = Instant::now();
    let mut due = start;
    let mut resized = start;
    let mut renewed = start;
    let mut retried = 0;
    let mut size = 0;
    let mut number = 0;
    let mut times = Vec::new();
    while start.elapsed() < options.duration && window.handle_messages() && number < MAX_NUMBER {
        if options.resize && resized.elapsed() > Duration::from_millis(200) {
            resized = Instant::now();
            size = (size + 1) % SIZES_IN_PERCENT.len();
            let scaled = |length: u32| (length * SIZES_IN_PERCENT[size] / 100).next_multiple_of(2);
            let (width, height) = (scaled(options.size.0), scaled(options.size.1));
            let (outer_width, outer_height) = with_border((width, height), &options);
            window.resize(outer_width, outer_height)?;
            renderer.resize(width, height)?;
        }
        if options.renew && renewed.elapsed() > Duration::from_millis(1500) {
            renewed = Instant::now();
            drop(renderer);
            renderer = open_renderer(&window, &options)?;
        }
        if let (None, Some(style)) = (&overlay, options.overlay)
            && start.elapsed() > options.overlay_after
        {
            presented_before = number;
            overlay = Some(Overlay::start(style, renderer.objects())?);
        }
        if let (Some(running), Some(until)) = (&overlay, options.overlay_until)
            && start.elapsed() > until
            && !is_overlay_closed
        {
            is_overlay_closed = true;
            running.stop();
            presented_with = number - presented_before;
        }
        if options.lose_device && !is_lost && start.elapsed() > options.duration / 2 {
            is_lost = true;
            renderer.lose_device()?;
            let lost = renderer.present(false, flags).err().map(|error| error.code());
            println!("lost_device={}", lost == Some(DXGI_ERROR_DEVICE_REMOVED));
            drop(renderer);
            renderer = open_renderer(&window, &options)?;
        }
        renderer.draw(number)?;
        let before = Instant::now();
        let is_deep = options.deep && number % 10 == 0;
        let mut present = || {
            if is_deep {
                deep::run_deep(&mut || renderer.present(options.vsync, flags))
            } else {
                renderer.present(options.vsync, flags)
            }
        };
        while let Err(error) = present() {
            if error.code() != DXGI_ERROR_WAS_STILL_DRAWING {
                return Err(error.into());
            }
            retried += 1;
            thread::yield_now();
        }
        times.push(before.elapsed());
        number += 1;
        if let Some(frame_time) = options.frame_time {
            due += frame_time;
            match due.checked_duration_since(Instant::now()) {
                Some(early) => thread::sleep(early),
                None => due = Instant::now(),
            }
        }
    }

    if let Some(second) = second_window {
        println!("second_window={}", second.close());
    }
    if options.load_file.is_some() {
        println!("present_starts_with={:x?}", overlay::start_of_present(&renderer.objects()));
    }
    if options.deep {
        println!("deep=true");
    }
    println!("presented={number}");
    if let Some(overlay) = &overlay {
        if !is_overlay_closed {
            presented_with = number - presented_before;
        }
        println!("overlay_hooked={}", overlay.is_hooked);
        if is_overlay_closed {
            println!("overlay_closed=true");
        }
        if options.overlay.is_some_and(|style| STYLES[style as usize] == "jump-again") {
            println!("overlay_draws_again=true");
        }
        println!("overlaid={}/{presented_with}", overlay.presents());
    }
    if options.retry {
        println!("retried={retried}");
    }
    println!("seconds={:.3}", start.elapsed().as_secs_f64());
    times.sort();
    for (name, percent) in [("median", 50), ("p99", 99)] {
        let time = times.get(times.len() * percent / 100).copied().unwrap_or_default();
        println!("present_{name}_us={:.1}", time.as_secs_f64() * 1e6);
    }
    Ok(())
}

fn with_border((width, height): (u32, u32), options: &Options) -> (u32, u32) {
    (width + options.border, height)
}

fn open_renderer(window: &Window, options: &Options) -> Result<Box<dyn Renderer>> {
    Ok(match options.api {
        Api::Direct3D11 => Box::new(direct3d11::Renderer::new(window, options)?),
        Api::Direct3D12 => Box::new(direct3d12::Renderer::new(window, options)?),
    })
}

struct SecondWindow {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Result<u32>>,
}

impl SecondWindow {
    fn open(options: Options) -> Self {
        let options = Options { title: "second".to_owned(), ..options };
        let stop = Arc::new(AtomicBool::new(false));
        let stops = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let window = Window::open(&options.title, options.size, options.hidden)?;
            let mut renderer = open_renderer(&window, &options)?;
            let mut number = 0;
            while !stops.load(Ordering::Acquire) && window.handle_messages() {
                renderer.draw(SECOND_WINDOW_STARTS + number)?;
                renderer.present(false, DXGI_PRESENT(0))?;
                number += 1;
                thread::sleep(Duration::from_millis(2));
            }
            Ok(number)
        });
        Self { stop, thread }
    }

    fn close(self) -> bool {
        self.stop.store(true, Ordering::Release);
        self.thread.join().is_ok_and(|presented| presented.is_ok_and(|presented| presented > 0))
    }
}
