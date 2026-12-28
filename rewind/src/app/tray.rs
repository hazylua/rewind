use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crossbeam_channel::Sender;
use eframe::egui::{Context, IconData};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::buffer::{BufferView, Change, Recording};
use crate::ffi::shell;
use crate::messages::message;

const OPEN: &str = "open";
const SAVE: &str = "save";
const STOP: &str = "stop";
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

    pub fn ask_to_quit(&self) {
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
            (STOP, Some((_, changes))) => {
                let _delivered = changes.send(Change::StopRecording);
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

pub fn show(requests: &Arc<Requests>) -> anyhow::Result<Tray> {
    let save = MenuItem::with_id(SAVE, message!("tray.saveClip"), false, None);
    let stop = MenuItem::with_id(STOP, message!("recording.stop"), false, None);
    let menu = Menu::with_items(&[
        &MenuItem::with_id(OPEN, message!("tray.open"), true, None),
        &save,
        &stop,
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id(QUIT, message!("tray.quit"), true, None),
    ])?;
    let look = TrayLook::now();
    let icon = TrayIconBuilder::new()
        .with_tooltip("rewind")
        .with_icon(tray_icon(look)?)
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
    Ok(Tray { icon, look, save, stop, recording: None })
}

pub fn window_icon() -> IconData {
    IconData { rgba: WINDOW_ICON.to_vec(), width: WINDOW_SIZE, height: WINDOW_SIZE }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct TrayLook {
    is_light: bool,
    size: u32,
}

impl TrayLook {
    fn now() -> Self {
        Self { is_light: shell::is_taskbar_light(), size: shell::small_icon_size() }
    }
}

pub struct Tray {
    icon: TrayIcon,
    look: TrayLook,
    save: MenuItem,
    stop: MenuItem,
    recording: Option<Recording>,
}

impl Tray {
    pub fn set_tooltip(&self, text: &str) -> tray_icon::Result<()> {
        self.icon.set_tooltip(Some(text))
    }

    pub fn follow_recording(&mut self, recording: Option<Recording>) {
        if recording != self.recording {
            self.recording = recording;
            self.save.set_enabled(recording.is_some_and(Recording::can_save));
            self.stop.set_enabled(recording.is_some_and(Recording::is_active));
        }
    }

    pub fn notifier(&self) -> impl Fn(&str) + Send + Sync + use<> {
        let window = self.icon.window_handle() as usize;
        move |text| {
            if !shell::notify(window, message!("capture.window"), text) {
                tracing::warn!("Windows didn't take the notification");
            }
        }
    }

    pub fn follow_taskbar(&mut self) {
        let look = TrayLook::now();
        if look == self.look {
            return;
        }
        self.look = look;
        match tray_icon(look) {
            Ok(icon) => {
                if let Err(error) = self.icon.set_icon(Some(icon)) {
                    tracing::warn!(%error, "can't change the icon beside the clock");
                }
            }
            Err(error) => tracing::warn!(%error, "can't draw the icon beside the clock"),
        }
    }
}

fn tray_icon(look: TrayLook) -> Result<Icon, tray_icon::BadIcon> {
    let (size, pixels) = tray_pixels(look);
    Icon::from_rgba(pixels.to_vec(), size, size)
}

fn tray_pixels(look: TrayLook) -> (u32, &'static [u8]) {
    let drawings = if look.is_light { &INK } else { &CREAM };
    let fits = drawings.iter().find(|(size, _)| *size >= look.size);
    let &(size, pixels) = fits.unwrap_or(&drawings[drawings.len() - 1]);
    (size, pixels)
}

const CREAM: [(u32, &[u8]); 4] = [
    (16, include_bytes!("../../assets/icon/tray-cream-16.rgba")),
    (20, include_bytes!("../../assets/icon/tray-cream-20.rgba")),
    (24, include_bytes!("../../assets/icon/tray-cream-24.rgba")),
    (32, include_bytes!("../../assets/icon/tray-cream-32.rgba")),
];
const INK: [(u32, &[u8]); 4] = [
    (16, include_bytes!("../../assets/icon/tray-ink-16.rgba")),
    (20, include_bytes!("../../assets/icon/tray-ink-20.rgba")),
    (24, include_bytes!("../../assets/icon/tray-ink-24.rgba")),
    (32, include_bytes!("../../assets/icon/tray-ink-32.rgba")),
];
const WINDOW_SIZE: u32 = 64;
const WINDOW_ICON: &[u8] = include_bytes!("../../assets/icon/icon-64.rgba");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_holds_one_rgba_pixel_per_point() {
        assert_eq!(WINDOW_ICON.len(), (WINDOW_SIZE * WINDOW_SIZE * 4) as usize);
        for (size, pixels) in CREAM.iter().chain(&INK) {
            assert_eq!(pixels.len(), (size * size * 4) as usize);
            assert!(pixels.chunks(4).any(|pixel| pixel[3] == 0));
        }
    }

    #[test]
    fn the_border_has_a_solid_pixel_on_every_side() {
        for (size, pixels) in CREAM.iter().chain(&INK) {
            let last = size - 1;
            let middle = size / 2;
            let opacity = |x: u32, y: u32| pixels[((y * size + x) * 4 + 3) as usize];
            let is_solid = |edge: [u8; 2]| edge.iter().any(|&opacity| opacity > 230);
            assert!(is_solid([0, 1].map(|x| opacity(x, middle))), "left at {size}");
            assert!(is_solid([0, 1].map(|x| opacity(last - x, middle))), "right at {size}");
            assert!(is_solid([0, 1].map(|y| opacity(middle, y))), "top at {size}");
            assert!(is_solid([0, 1].map(|y| opacity(middle, last - y))), "bottom at {size}");
        }
    }

    #[test]
    fn the_tray_takes_the_smallest_drawing_that_fills_it() {
        let dark = |size| tray_pixels(TrayLook { is_light: false, size });
        let light = |size| tray_pixels(TrayLook { is_light: true, size });
        assert_eq!(dark(16), (16, CREAM[0].1));
        assert_eq!(dark(18).0, 20);
        assert_eq!(dark(24), (24, CREAM[2].1));
        assert_eq!(dark(40).0, 32);
        assert_eq!(dark(0).0, 16);
        assert_eq!(light(20), (20, INK[1].1));
    }

    #[test]
    fn stopping_and_quitting_reach_the_recorder_and_the_window() {
        let requests = Requests::default();
        let (sender, changes) = crossbeam_channel::unbounded();
        requests.set_recorder(&Arc::new(BufferView::new(|| {})), &sender);
        requests.handle(OPEN);
        assert!(requests.take_open() && !requests.take_open());
        assert!(!requests.quit() && changes.is_empty());
        requests.handle(STOP);
        assert!(!requests.quit() && matches!(changes.try_recv(), Ok(Change::StopRecording)));
        requests.ask_to_quit();
        assert!(requests.quit() && matches!(changes.try_recv(), Ok(Change::Stop)));
    }
}
