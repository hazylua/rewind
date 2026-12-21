//! The picture at the playhead, with the controls for playing.

use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{
    self, Align, Color32, ColorImage, Label, Layout, Rect, RichText, Sense, TextureHandle,
    TextureOptions, Ui, UiBuilder, pos2, vec2,
};
use rewind_core::placement::Size;
use rewind_core::timeline::{Span, timecode};
use self_egui::widgets::{Button, Variant, work_area};
use self_egui::{theme, tokens};

use crate::buffer::Recording;
use crate::review::{Command, Picture, Playback, Review, Screen};

/// The room for pictures changes in steps of this many pixels, so that dragging
/// the window's edge doesn't decode the same frame again for every pixel.
const ROOM_STEP: u32 = 32;

/// What the pictures are from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Showing {
    Buffer(Recording),
    Clip,
}

#[derive(Default)]
pub struct Viewer {
    texture: Option<TextureHandle>,
    /// What the texture shows.
    picture: Option<Arc<Picture>>,
    room: Option<Size>,
    /// When the key was pressed for the step that is being put on screen.
    stepped: Option<Instant>,
}

impl Viewer {
    /// Fills what is left of a bottom-up layout: the controls and the picture above.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        screen: &Screen,
        review: &Review,
        recorded: Option<Span>,
        showing: Showing,
    ) {
        // The window's frame before this one is on screen by now.
        if let Some(pressed) = self.stepped.take() {
            let ms = pressed.elapsed().as_secs_f64() * 1000.0;
            tracing::debug!("a step was on screen after {ms:.1} ms");
        }
        row(ui, |ui| controls(ui, screen, review, recorded, showing));
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        self.ask_for_size(ui, area, review);
        self.update_texture(ui.ctx(), screen);
        let message = match (&screen.error, showing) {
            (Some(error), _) if recorded.is_some() => error,
            (_, Showing::Clip) => "Opening the clip.",
            (_, Showing::Buffer(Recording::Stopped | Recording::Failed)) => "Nothing was recorded.",
            _ => "The first picture is here in a few seconds.",
        };
        match (&self.texture, &screen.picture) {
            (Some(texture), Some(_)) if screen.error.is_none() => {
                let size = texture.resolution_vec2();
                let scale = (area.width() / size.x).min(area.height() / size.y);
                let picture = Rect::from_center_size(area.center(), size * scale);
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(texture.id(), picture, whole, Color32::WHITE);
            }
            _ => work_area(ui, area, message),
        }
    }

    fn ask_for_size(&mut self, ui: &Ui, area: Rect, review: &Review) {
        let pixels = area.size() * ui.ctx().pixels_per_point();
        let stepped = |length: f32| (length as u32).next_multiple_of(ROOM_STEP).max(ROOM_STEP);
        let room = Size { width: stepped(pixels.x), height: stepped(pixels.y) };
        if self.room != Some(room) {
            self.room = Some(room);
            review.send(Command::Resize(room));
        }
    }

    fn update_texture(&mut self, ctx: &egui::Context, screen: &Screen) {
        let Some(picture) = &screen.picture else { return };
        if self.picture.as_ref().is_some_and(|shown| Arc::ptr_eq(shown, picture)) {
            return;
        }
        let image = to_image(picture);
        match &mut self.texture {
            Some(texture) => texture.set(image, TextureOptions::LINEAR),
            None => {
                self.texture = Some(ctx.load_texture("picture", image, TextureOptions::LINEAR));
            }
        }
        if picture.asked.is_some() {
            self.stepped = picture.asked;
            ctx.request_repaint();
        }
        self.picture = Some(Arc::clone(picture));
    }
}

/// Controls beside each other. What doesn't fit is cut off, and never makes the row
/// wider than the picture above.
pub fn row(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), tokens::SIZE_CONTROL_H);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let layout = Layout::left_to_right(Align::Center);
    ui.scope_builder(UiBuilder::new().max_rect(rect).layout(layout), content);
}

pub fn to_image(picture: &Picture) -> ColorImage {
    let size = [picture.size.width as usize, picture.size.height as usize];
    // Video has no transparency, so there is nothing to multiply.
    ColorImage::from_rgba_premultiplied(size, &picture.rgba)
}

fn controls(
    ui: &mut Ui,
    screen: &Screen,
    review: &Review,
    recorded: Option<Span>,
    showing: Showing,
) {
    ui.add_enabled_ui(recorded.is_some(), |ui| {
        let paused = screen.playback == Playback::Paused;
        if ui.add(Button::new(Variant::Secondary, if paused { "Play" } else { "Pause" })).clicked()
        {
            review.send(if paused { Command::Play { speed: 1.0 } } else { Command::Pause });
        }
        for (label, forward, hint) in
            [("Previous", false, "The frame before ( , )"), ("Next", true, "The next frame ( . )")]
        {
            let step = Button::new(Variant::Secondary, label);
            if ui.add(step).on_hover_text(hint).clicked() {
                review.send(Command::Step { forward, pressed: Instant::now() });
            }
        }
        if showing == Showing::Clip {
            return;
        }
        let live = Button::new(Variant::Secondary, "Live");
        if ui.add(live.selected(screen.playback == Playback::Live)).clicked() {
            review.send(Command::Live);
        }
    });
    let Some(recorded) = recorded else { return };
    let muted = theme::colors(ui).text_muted;
    // While paused, the playhead can be anywhere between this frame and the next.
    let paused = screen.playback == Playback::Paused;
    let frame = screen.picture.as_ref().filter(|_| paused);
    let time = frame.map_or(screen.position, |picture| picture.at);
    ui.label(RichText::new(timecode(time)).monospace());
    let (text, hint) = match showing {
        Showing::Clip => (format!("/ {}", timecode(recorded.end)), "The clip's length"),
        Showing::Buffer(_) => {
            let behind = (recorded.end - screen.position).as_millis_f64().max(0.0) / 1000.0;
            (format!("-{behind:.1} s"), "Behind the newest recorded frame")
        }
    };
    ui.label(RichText::new(text).monospace().color(muted)).on_hover_text(hint);
    if let Playback::Playing(speed) = screen.playback
        && speed != 1.0
    {
        ui.label(RichText::new(format!("{speed}x")).monospace());
    }
    if let Some(picture) = &screen.picture {
        ui.label(RichText::new(format!("frame {}", picture.number)).monospace().color(muted));
    }
    if let Some(gap) = screen.since_previous
        && paused
    {
        let ms = gap.as_millis_f64();
        let text = format!("+{ms:.1} ms, {:.1} frames at 60 Hz", ms * 60.0 / 1000.0);
        ui.add(Label::new(RichText::new(text).monospace().color(muted)).truncate())
            .on_hover_text("Since the frame before");
    }
}
