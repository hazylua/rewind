use egui::{Align, Frame, Layout, Margin, RichText, Stroke, Ui, pos2, vec2};

use super::{Button, Tone, Variant};
use crate::{theme, tokens};

/// A message in a tone that stays until it's closed. Returns whether its close
/// button was pressed.
pub fn notice(ui: &mut Ui, tone: Tone, message: &str) -> bool {
    let colors = theme::colors(ui);
    let fill = match tone {
        Tone::Neutral => colors.surface_2,
        _ => theme::mix(colors.bg, tone.mark(colors), 0.12),
    };
    let border = if tone == Tone::Danger { colors.danger } else { colors.border };
    let shown = Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(tokens::COMPACT.size_radius_card)
        .inner_margin(Margin { left: 12, right: 12, top: 8, bottom: 8 })
        .show(ui, |ui| {
            let width = ui.available_width();
            let text = vec2((width - 80.0).max(0.0), 0.0);
            ui.horizontal(|ui| {
                let layout = Layout::top_down(Align::Min);
                ui.allocate_ui_with_layout(text, layout, |ui| {
                    ui.set_width(text.x);
                    ui.label(RichText::new(message).size(tokens::SIZE_TYPE_SMALL));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(Button::new(Variant::Ghost, "Close")).clicked()
                })
                .inner
            })
            .inner
        });
    let rect = shown.response.rect;
    let rail = egui::Rect::from_min_max(
        rect.min,
        pos2(rect.left() + tokens::COMPACT.size_rail_edge, rect.bottom()),
    );
    ui.painter().rect_filled(rail, tokens::COMPACT.size_radius_card, tone.mark(colors));
    shown.inner
}
