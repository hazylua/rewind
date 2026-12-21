//! A window that counts its own frames, 60 per second. It draws each number
//! large for people and as a row of cells for `check_frames`. With `--click` it also
//! makes a quiet click with every 60th frame, for `check_sound`.

mod clicks;

use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, FontId, Rect, pos2, vec2};
use eframe::egui_wgpu::{WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu;
use rewind_core::frame_pattern::{CELLS, MAX_NUMBER, ROW_HEIGHT, cells};

const FRAME_TIME: Duration = Duration::from_nanos(1_000_000_000 / 60);

fn main() -> eframe::Result {
    let drawn = Arc::new(Mutex::new((0, Instant::now())));
    if std::env::args().any(|argument| argument == "--click") {
        let drawn = Arc::clone(&drawn);
        thread::spawn(move || {
            if let Err(error) = clicks::play(&drawn) {
                eprintln!("can't play the clicks: {error}");
            }
        });
    }
    let mut gpu = WgpuSetupCreateNew::without_display_handle();
    gpu.instance_descriptor.backends = wgpu::Backends::DX12;
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([800.0, 450.0])
            .with_resizable(false),
        ..Default::default()
    };
    options.wgpu_options.wgpu_setup = WgpuSetup::CreateNew(gpu);
    // Queued frames each stay up for at least one refresh. Without vsync a frame
    // could be replaced before it's ever shown, and its number would be missing
    // from any recording.
    options.wgpu_options.surface.present_mode = wgpu::PresentMode::Fifo;

    eframe::run_native(
        "framecounter",
        options,
        Box::new(move |creation| {
            // A second pass would run `ui` again and skip a number.
            creation.egui_ctx.options_mut(|options| {
                options.max_passes = std::num::NonZeroUsize::MIN;
            });
            Ok(Box::new(FrameCounter { number: 0, due: Instant::now(), drawn }))
        }),
    )
}

struct FrameCounter {
    number: u32,
    due: Instant,
    /// The last frame drawn and when it was due, for the clicks.
    drawn: Arc<Mutex<(u32, Instant)>>,
}

impl eframe::App for FrameCounter {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.wait_for_next_frame();
        *self.drawn.lock().unwrap_or_else(PoisonError::into_inner) =
            (self.number, self.due - FRAME_TIME);
        draw(ui, self.number);
        self.number = if self.number == MAX_NUMBER { 0 } else { self.number + 1 };
        ui.ctx().request_repaint();
    }
}

impl FrameCounter {
    /// Holds each frame to the 60 per second grid, whatever caused the repaint.
    /// After a stall the grid starts over: catching up would show frames faster
    /// than the monitor does.
    fn wait_for_next_frame(&mut self) {
        let now = Instant::now();
        if let Some(early) = self.due.checked_duration_since(now) {
            thread::sleep(early);
            self.due += FRAME_TIME;
        } else if now - self.due < FRAME_TIME / 2 {
            self.due += FRAME_TIME;
        } else {
            self.due = now + FRAME_TIME;
        }
    }
}

fn draw(ui: &egui::Ui, number: u32) {
    let area = ui.max_rect();
    let painter = ui.painter();
    painter.rect_filled(area, 0.0, Color32::BLACK);
    painter.text(
        area.center() - vec2(0.0, ROW_HEIGHT / 2.0),
        Align2::CENTER_CENTER,
        number,
        FontId::monospace(180.0),
        Color32::WHITE,
    );

    let width = area.width() / CELLS as f32;
    for (index, white) in cells(number).into_iter().enumerate() {
        let left = area.left() + index as f32 * width;
        let cell = Rect::from_min_max(
            pos2(left, area.bottom() - ROW_HEIGHT),
            pos2(left + width, area.bottom()),
        );
        painter.rect_filled(cell, 0.0, if white { Color32::WHITE } else { Color32::BLACK });
    }
}
