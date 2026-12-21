use egui::{Response, Sense, Ui, vec2};

use super::Tone;
use crate::theme;

const DIAMETER: f32 = 8.0;

/// A state as a colored dot with its word beside it.
pub fn dot(ui: &mut Ui, tone: Tone, word: &str) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(vec2(DIAMETER, DIAMETER), Sense::hover());
        let color = tone.mark(theme::colors(ui));
        ui.painter().circle_filled(rect.center(), DIAMETER / 2.0, color);
        ui.label(word)
    })
    .inner
}
