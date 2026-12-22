use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crossbeam_channel::Sender;
use eframe::egui::{Context, IconData};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::buffer::{BufferView, Change};
use crate::messages::message;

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
        &MenuItem::with_id(OPEN, message!("tray.open"), true, None),
        &MenuItem::with_id(SAVE, message!("tray.saveClip"), true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id(QUIT, message!("app.stopAndQuit"), true, None),
    ])?;
    let icon = TrayIconBuilder::new()
        .with_tooltip("rewind")
        .with_icon(Icon::from_rgba(TRAY_ICON.to_vec(), TRAY_SIZE, TRAY_SIZE)?)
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
    IconData { rgba: WINDOW_ICON.to_vec(), width: WINDOW_SIZE, height: WINDOW_SIZE }
}

const TRAY_SIZE: u32 = 32;
const TRAY_ICON: &[u8] = include_bytes!("../../assets/icon/icon-32.rgba");
const WINDOW_SIZE: u32 = 64;
const WINDOW_ICON: &[u8] = include_bytes!("../../assets/icon/icon-64.rgba");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icons_hold_one_rgba_pixel_per_point() {
        assert_eq!(TRAY_ICON.len(), (TRAY_SIZE * TRAY_SIZE * 4) as usize);
        assert_eq!(WINDOW_ICON.len(), (WINDOW_SIZE * WINDOW_SIZE * 4) as usize);
        assert!(TRAY_ICON.chunks(4).any(|pixel| pixel[3] == 0));
        assert!(TRAY_ICON.chunks(4).any(|pixel| pixel[3] == 255));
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
