use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crossbeam_channel::Sender;
use eframe::egui::{Context, IconData};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::buffer::{BufferView, Change};

const OPEN: &str = "open";
const SAVE: &str = "save";
const QUIT: &str = "quit";

#[derive(Default)]
pub struct Requests {
    open: AtomicBool,
    quit: AtomicBool,
    recorder: Mutex<Option<(Arc<BufferView>, Sender<Change>)>>,
    window: OnceLock<Context>,
}

impl Requests {
    pub fn take_open(&self) -> bool {
        self.open.swap(false, Ordering::Relaxed)
    }

    pub fn quit(&self) -> bool {
        self.quit.load(Ordering::Relaxed)
    }

    pub fn set_recorder(&self, view: &Arc<BufferView>, changes: &Sender<Change>) {
        let recorder = Some((Arc::clone(view), changes.clone()));
        *self.recorder.lock().unwrap_or_else(PoisonError::into_inner) = recorder;
    }

    pub fn clear_recorder(&self) {
        *self.recorder.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub fn set_window(&self, ctx: &Context) {
        let _first = self.window.set(ctx.clone());
    }

    pub fn stop_and_quit(&self) {
        self.handle(QUIT);
    }

    fn handle(&self, chosen: &str) {
        let recorder = self.recorder.lock().unwrap_or_else(PoisonError::into_inner);
        match (chosen, &*recorder) {
            (OPEN, _) => self.open.store(true, Ordering::Relaxed),
            (SAVE, Some((view, _))) => {
                if !view.save_clip() {
                    tracing::error!("can't save a clip: the recorder is busy or has ended");
                }
            }
            (QUIT, recorder) => {
                self.quit.store(true, Ordering::Relaxed);
                if let Some((_, changes)) = recorder {
                    let _delivered = changes.send(Change::Stop);
                }
            }
            _ => {}
        }
        drop(recorder);
        if let Some(ctx) = self.window.get() {
            ctx.request_repaint();
        }
    }
}

pub fn show(requests: &Arc<Requests>) -> anyhow::Result<TrayIcon> {
    let menu = Menu::with_items(&[
        &MenuItem::with_id(OPEN, "Open rewind", true, None),
        &MenuItem::with_id(SAVE, "Save clip", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id(QUIT, "Stop and quit", true, None),
    ])?;
    let icon = TrayIconBuilder::new()
        .with_tooltip("rewind")
        .with_icon(Icon::from_rgba(draw(), SIZE, SIZE)?)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;

    let on_menu = Arc::clone(requests);
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        on_menu.handle(&event.id().0);
    })));
    let on_click = Arc::clone(requests);
    TrayIconEvent::set_event_handler(Some(move |event| {
        let is_click = matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        );
        if is_click {
            on_click.handle(OPEN);
        }
    }));
    Ok(icon)
}

pub fn window_icon() -> IconData {
    IconData { rgba: draw(), width: SIZE, height: SIZE }
}

const SIZE: u32 = 32;

fn draw() -> Vec<u8> {
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE as i32 {
        for x in 0..SIZE as i32 {
            let twice_from_middle = (2 * y + 1 - SIZE as i32).abs();
            let in_triangle =
                |tip: i32| (tip..tip + 10).contains(&x) && twice_from_middle <= (x - tip) * 2;
            let lit = in_triangle(5) || in_triangle(16);
            pixels.extend(if lit { [240, 246, 252, 255] } else { [13, 17, 23, 255] });
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_the_same_above_and_below_the_middle() {
        let pixels = draw();
        let rows: Vec<&[u8]> = pixels.chunks(SIZE as usize * 4).collect();
        assert_eq!(rows.len(), SIZE as usize);
        assert!(rows.iter().eq(rows.iter().rev()));
        assert!(pixels.chunks(4).any(|pixel| pixel[0] == 240));
    }

    #[test]
    fn quitting_reaches_the_recorder_and_the_window() {
        let requests = Requests::default();
        let (sender, changes) = crossbeam_channel::unbounded();
        requests.set_recorder(&Arc::new(BufferView::new(|| {})), &sender);
        requests.handle(OPEN);
        assert!(requests.take_open() && !requests.take_open());
        assert!(!requests.quit() && changes.is_empty());
        requests.stop_and_quit();
        assert!(requests.quit() && matches!(changes.try_recv(), Ok(Change::Stop)));
    }
}
