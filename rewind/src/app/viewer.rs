use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, ColorImage, Label, Layout, Rect, RichText, Sense, TextureHandle,
    TextureOptions, Ui, UiBuilder, Vec2, pos2, vec2,
};
use rewind_core::placement::Size;
use rewind_core::timeline::{Span, timecode};
use self_egui::widgets::{Button, Variant, work_area};
use self_egui::{theme, tokens};

use crate::buffer::Recording;
use crate::messages::message;
use crate::review::{Command, Picture, Playback, Review, Screen};

const RESIZE_SETTLES: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Showing {
    Buffer { recording: Recording, follows_newest: bool, from_start: Option<i64> },
    Clip,
}

#[derive(Default)]
pub struct Viewer {
    texture: Option<TextureHandle>,
    picture: Option<Arc<Picture>>,
    room: Option<Size>,
    resizing: Option<(Size, Instant)>,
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
    ) -> bool {
        if let Some(pressed) = self.stepped.take() {
            let ms = pressed.elapsed().as_secs_f64() * 1000.0;
            tracing::debug!("a step was on screen after {ms:.1} ms");
        }
        let mut goes_live = false;
        row(ui, |ui| goes_live = controls(ui, screen, review, recorded, showing));
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        self.ask_for_size(ui, area, review);
        self.update_texture(ui.ctx(), screen);
        let message = match (&screen.error, showing) {
            (Some(error), _) if recorded.is_some() => error,
            (_, Showing::Clip) => message!("viewer.openingClip"),
            (_, Showing::Buffer { recording, .. }) if !recording.is_active() => {
                message!("viewer.nothingRecorded")
            }
            _ => message!("viewer.waitingForPicture"),
        };
        match (&self.texture, &screen.picture) {
            (Some(texture), Some(_)) if screen.error.is_none() => {
                let picture = placed(area, texture.resolution_vec2(), ui.ctx().pixels_per_point());
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(texture.id(), picture, whole, Color32::WHITE);
            }
            _ => work_area(ui, area, message),
        }
        goes_live
    }

    fn ask_for_size(&mut self, ui: &Ui, area: Rect, review: &Review) {
        let pixels = in_pixels(area, ui.ctx().pixels_per_point());
        let room = Size { width: pixels.x as u32, height: pixels.y as u32 };
        if self.room == Some(room) {
            self.resizing = None;
            return;
        }
        if self.room.is_some() {
            let since = match self.resizing {
                Some((size, since)) if size == room => since,
                _ => self.resizing.insert((room, Instant::now())).1,
            };
            let left = RESIZE_SETTLES.saturating_sub(since.elapsed());
            if !left.is_zero() {
                ui.ctx().request_repaint_after(left);
                return;
            }
        }
        self.resizing = None;
        self.room = Some(room);
        review.send(Command::Resize(room));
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

fn in_pixels(area: Rect, pixels_per_point: f32) -> Vec2 {
    (area.size() * pixels_per_point).round().max(Vec2::splat(1.0))
}

fn placed(area: Rect, picture: Vec2, pixels_per_point: f32) -> Rect {
    let room = in_pixels(area, pixels_per_point);
    let size = (picture * (room / picture).min_elem()).round();
    let corner = (area.center() * pixels_per_point - size / 2.0).round();
    Rect::from_min_size(corner / pixels_per_point, size / pixels_per_point)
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
) -> bool {
    let mut goes_live = false;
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
        let Showing::Buffer { recording, follows_newest, .. } = showing else { return };
        if !recording.is_active() {
            return;
        }
        let is_live = follows_newest && screen.playback == Playback::Live;
        let live = Button::new(Variant::Secondary, message!("viewer.live"));
        if ui.add(live.selected(is_live)).clicked() {
            goes_live = true;
            review.send(Command::Live);
        }
    });
    let Some(recorded) = recorded else { return goes_live };
    let muted = theme::colors(ui).text_muted;
    let paused = screen.playback == Playback::Paused;
    let frame = screen.picture.as_ref().filter(|_| paused);
    let time = frame.map_or(screen.position, |picture| picture.at);
    ui.label(timecode(time));
    let (text, hint) = match showing {
        Showing::Clip => {
            (format!("/ {}", timecode(recorded.end)), message!("viewer.clipLengthHint"))
        }
        Showing::Buffer { .. } => {
            let behind = (recorded.end - screen.position).as_millis_f64().max(0.0) / 1000.0;
            (
                message!("viewer.behind", seconds = format!("{behind:.1}")),
                message!("viewer.behindHint"),
            )
        }
    };
    ui.label(RichText::new(text).color(muted)).on_hover_text(hint);
    if let Playback::Playing(speed) = screen.playback
        && speed != 1.0
    {
        ui.label(format!("{speed}x"));
    }
    if let Showing::Buffer { from_start: Some(frames), .. } = showing {
        let text = message!("viewer.framesFromStart", count = frames);
        ui.label(RichText::new(text).color(muted));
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
        ui.add(Label::new(RichText::new(text).color(muted)).truncate())
            .on_hover_text(message!("viewer.sincePreviousHint"));
    }
    goes_live
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_made_for_the_room_covers_whole_pixels_one_to_one() {
        for pixels_per_point in [1.0, 1.25, 1.5] {
            for (x, width, picture) in [(240.3, 669.1, 836.0), (17.7, 801.0, 1001.0)] {
                let width = width * 1.25 / pixels_per_point;
                let area = Rect::from_min_size(pos2(x, 51.4), vec2(width, 700.0));
                let picture = vec2(picture, 470.0);
                let shown = placed(area, picture, pixels_per_point);
                let size = shown.size() * pixels_per_point;
                let corner = shown.min.to_vec2() * pixels_per_point;
                assert!((size - picture).length() < 0.01, "{size} instead of {picture}");
                assert!((corner - corner.round()).length() < 0.01, "{corner}");
            }
        }
    }

    #[test]
    fn a_small_picture_is_enlarged_to_the_room() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 1000.0));
        let shown = placed(area, vec2(320.0, 240.0), 1.0);
        assert_eq!((shown.min, shown.size()), (pos2(0.0, 125.0), vec2(1000.0, 750.0)));
    }
}
