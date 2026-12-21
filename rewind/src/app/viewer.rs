//! The picture at the playhead, with the controls for playing.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Color32, ColorImage, Layout, Rect, RichText, Sense, TextureHandle, TextureOptions,
    Ui, pos2, vec2,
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

#[derive(Default)]
pub struct Viewer {
    texture: Option<TextureHandle>,
    /// What the texture shows.
    picture: Option<Arc<Picture>>,
    room: Option<Size>,
}

impl Viewer {
    /// Fills what is left of a bottom-up layout: the controls and the picture above.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        screen: &Screen,
        review: &Review,
        recorded: Option<Span>,
        recording: Recording,
    ) {
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), tokens::SIZE_CONTROL_H),
            Layout::left_to_right(Align::Center),
            |ui| controls(ui, screen, review, recorded),
        );
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        self.ask_for_size(ui, area, review);
        self.update_texture(ui.ctx(), screen);
        let message = match (&screen.error, recording) {
            (Some(error), _) if recorded.is_some() => error,
            (_, Recording::Stopped | Recording::Failed) => "Nothing was recorded.",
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
        self.picture = Some(Arc::clone(picture));
    }
}

pub fn to_image(picture: &Picture) -> ColorImage {
    let size = [picture.size.width as usize, picture.size.height as usize];
    // Video has no transparency, so there is nothing to multiply.
    ColorImage::from_rgba_premultiplied(size, &picture.rgba)
}

fn controls(ui: &mut Ui, screen: &Screen, review: &Review, recorded: Option<Span>) {
    ui.add_enabled_ui(recorded.is_some(), |ui| {
        let paused = screen.playback == Playback::Paused;
        if ui.add(Button::new(Variant::Secondary, if paused { "Play" } else { "Pause" })).clicked()
        {
            review.send(if paused { Command::Play { speed: 1.0 } } else { Command::Pause });
        }
        let live = Button::new(Variant::Secondary, "Live");
        if ui.add(live.selected(screen.playback == Playback::Live)).clicked() {
            review.send(Command::Live);
        }
    });
    let Some(recorded) = recorded else { return };
    let muted = theme::colors(ui).text_muted;
    ui.label(RichText::new(timecode(screen.position)).monospace());
    let behind = (recorded.end - screen.position).as_millis_f64().max(0.0) / 1000.0;
    ui.label(RichText::new(format!("-{behind:.1} s")).monospace().color(muted))
        .on_hover_text("Behind the newest recorded frame");
    if let Playback::Playing(speed) = screen.playback
        && speed != 1.0
    {
        ui.label(RichText::new(format!("{speed}x")).monospace());
    }
    if let Some(picture) = &screen.picture {
        ui.label(RichText::new(format!("frame {}", picture.number)).monospace().color(muted));
    }
}
