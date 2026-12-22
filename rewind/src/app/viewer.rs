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
use crate::messages::message;
use crate::review::{Command, Picture, Playback, Review, Screen};

const ROOM_STEP: u32 = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Showing {
    Buffer(Recording),
    Clip,
}

#[derive(Default)]
pub struct Viewer {
    texture: Option<TextureHandle>,
    picture: Option<Arc<Picture>>,
    room: Option<Size>,
    stepped: Option<Instant>,
}

impl Viewer {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        screen: &Screen,
        review: &Review,
        recorded: Option<Span>,
        showing: Showing,
    ) {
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
            (_, Showing::Clip) => message!("viewer.openingClip"),
            (_, Showing::Buffer(Recording::Stopped | Recording::Failed)) => {
                message!("viewer.nothingRecorded")
            }
            _ => message!("viewer.waitingForPicture"),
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

pub fn row(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), tokens::SIZE_CONTROL_H);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let layout = Layout::left_to_right(Align::Center);
    ui.scope_builder(UiBuilder::new().max_rect(rect).layout(layout), content);
}

pub fn to_image(picture: &Picture) -> ColorImage {
    let size = [picture.size.width as usize, picture.size.height as usize];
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
        if ui
            .add(Button::new(
                Variant::Secondary,
                if paused { message!("viewer.play") } else { message!("viewer.pause") },
            ))
            .clicked()
        {
            review.send(if paused { Command::Play { speed: 1.0 } } else { Command::Pause });
        }
        for (label, forward, hint) in [
            (message!("viewer.previous"), false, message!("viewer.previousHint")),
            (message!("viewer.next"), true, message!("viewer.nextHint")),
        ] {
            let step = Button::new(Variant::Secondary, label);
            if ui.add(step).on_hover_text(hint).clicked() {
                review.send(Command::Step { forward, pressed: Instant::now() });
            }
        }
        if showing == Showing::Clip {
            return;
        }
        let live = Button::new(Variant::Secondary, message!("viewer.live"));
        if ui.add(live.selected(screen.playback == Playback::Live)).clicked() {
            review.send(Command::Live);
        }
    });
    let Some(recorded) = recorded else { return };
    let muted = theme::colors(ui).text_muted;
    let paused = screen.playback == Playback::Paused;
    let frame = screen.picture.as_ref().filter(|_| paused);
    let time = frame.map_or(screen.position, |picture| picture.at);
    ui.label(RichText::new(timecode(time)).monospace());
    let (text, hint) = match showing {
        Showing::Clip => {
            (format!("/ {}", timecode(recorded.end)), message!("viewer.clipLengthHint"))
        }
        Showing::Buffer(_) => {
            let behind = (recorded.end - screen.position).as_millis_f64().max(0.0) / 1000.0;
            (
                message!("viewer.behind", seconds = format!("{behind:.1}")),
                message!("viewer.behindHint"),
            )
        }
    };
    ui.label(RichText::new(text).monospace().color(muted)).on_hover_text(hint);
    if let Playback::Playing(speed) = screen.playback
        && speed != 1.0
    {
        ui.label(RichText::new(format!("{speed}x")).monospace());
    }
    if let Some(picture) = &screen.picture {
        ui.label(
            RichText::new(message!("viewer.frameNumber", number = picture.number))
                .monospace()
                .color(muted),
        );
    }
    if let Some(gap) = screen.since_previous
        && paused
    {
        let ms = gap.as_millis_f64();
        let text = message!(
            "viewer.sincePrevious",
            milliseconds = format!("{ms:.1}"),
            frames = format!("{:.1}", ms * 60.0 / 1000.0)
        );
        ui.add(Label::new(RichText::new(text).monospace().color(muted)).truncate())
            .on_hover_text(message!("viewer.sincePreviousHint"));
    }
}
