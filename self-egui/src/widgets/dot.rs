use egui::{Align, Layout, Response, Sense, TextWrapMode, Ui, vec2};

use super::Tone;
use crate::theme;

const DIAMETER: f32 = 8.0;

pub fn dot(ui: &mut Ui, tone: Tone, word: &str) -> Response {
    let line = ui.text_style_height(&egui::TextStyle::Body);
    let layout = Layout::left_to_right(Align::Min);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), line), layout, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(vec2(DIAMETER, line), Sense::hover());
        let color = tone.mark(theme::colors(ui));
        ui.painter().circle_filled(rect.center(), DIAMETER / 2.0, color);
        ui.add(egui::Label::new(word).wrap_mode(TextWrapMode::Wrap))
    })
    .inner
}
