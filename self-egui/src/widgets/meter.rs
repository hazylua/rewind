use egui::{Rect, Response, Sense, Stroke, StrokeKind, Ui, vec2};

use super::hatch;
use crate::theme;

const WIDTH: f32 = 64.0;
const HEIGHT: f32 = 8.0;
const RADIUS: f32 = 2.0;
/// The cap on the leading edge.
const CAP: f32 = 2.0;

/// A share of a whole from 0 to 1, as a short bar with the number beside it.
pub fn meter(ui: &mut Ui, value: f32) -> Response {
    let value = value.clamp(0.0, 1.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, HEIGHT), Sense::hover());
        let colors = theme::colors(ui);
        ui.painter().rect_filled(bar, RADIUS, colors.surface_2);
        let fill = Rect::from_min_size(bar.min, vec2(WIDTH * value, HEIGHT));
        ui.painter().rect_filled(fill, RADIUS, colors.accent);
        let shade = theme::mix(colors.accent, colors.surface, 0.32);
        hatch(&ui.painter().with_clip_rect(fill), fill, shade);
        let cap = Rect::from_min_max(fill.right_top() - vec2(CAP.min(fill.width()), 0.0), fill.max);
        ui.painter().rect_filled(cap, 0.0, colors.accent_contrast.gamma_multiply(0.7));
        let hairline = Stroke::new(1.0, colors.border);
        ui.painter().rect_stroke(bar, RADIUS, hairline, StrokeKind::Inside);
        ui.monospace(format!("{:.0}%", value * 100.0))
    })
    .inner
}
