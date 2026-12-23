#![allow(unsafe_code)]

mod direct3d11;
mod direct3d12;
mod load;
mod options;
mod picture;
mod window;

use std::io::Write;
use std::thread;
use std::time::{Duration, Instant};

use rewind_core::frame_pattern::MAX_NUMBER;
use windows::core::Result;

use options::{Api, Options};
use window::Window;

const SIZES: [(u32, u32); 4] = [(800, 450), (640, 360), (960, 540), (720, 480)];

trait Renderer {
    fn draw(&mut self, number: u32) -> Result<()>;
    fn present(&mut self, vsync: bool) -> Result<()>;
    fn resize(&mut self, width: u32, height: u32) -> Result<()>;
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let options = Options::from_arguments(std::env::args().skip(1))?;
    if options.load {
        return Ok(load::run(options.duration)?);
    }
    let window = Window::open(&options.title, options.size, options.hidden)?;
    println!("window={}", window.id());
    std::io::stdout().flush()?;
    let mut renderer: Box<dyn Renderer> = match options.api {
        Api::Direct3D11 => Box::new(direct3d11::Renderer::new(&window, &options)?),
        Api::Direct3D12 => Box::new(direct3d12::Renderer::new(&window, &options)?),
    };

    let start = Instant::now();
    let mut due = start;
    let mut resized = start;
    let mut size = 0;
    let mut number = 0;
    let mut times = Vec::new();
    while start.elapsed() < options.duration && window.handle_messages() && number < MAX_NUMBER {
        if options.resize && resized.elapsed() > Duration::from_millis(200) {
            resized = Instant::now();
            size = (size + 1) % SIZES.len();
            let (width, height) = SIZES[size];
            window.resize(width, height)?;
            renderer.resize(width, height)?;
        }
        renderer.draw(number)?;
        let before = Instant::now();
        renderer.present(options.vsync)?;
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

    println!("presented={number}");
    println!("seconds={:.3}", start.elapsed().as_secs_f64());
    times.sort();
    for (name, percent) in [("median", 50), ("p99", 99)] {
        let time = times.get(times.len() * percent / 100).copied().unwrap_or_default();
        println!("present_{name}_us={:.1}", time.as_secs_f64() * 1e6);
    }
    Ok(())
}
