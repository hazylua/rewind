use egui::{Align, Frame, Id, Layout, Margin, Modal, RichText, Stroke, Ui};

use crate::{theme, tokens};

const WIDTH: f32 = 520.0;
const INNER_MARGIN: i8 = 24;
const OUTER_MARGINS: f32 = 80.0;

pub fn dialog<R>(
    ui: &Ui,
    title: &str,
    content: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let colors = theme::colors(ui);
    let frame = Frame::new()
        .fill(colors.surface)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(tokens::COMPACT.size_radius_card)
        .shadow(ui.visuals().window_shadow)
        .inner_margin(Margin::same(INNER_MARGIN));
    let shown = Modal::new(Id::unique("self-dialog")).frame(frame).show(ui.ctx(), |ui| {
        ui.set_width(
            (ui.ctx().content_rect().width() - OUTER_MARGINS)
                .min(WIDTH - 2.0 * f32::from(INNER_MARGIN)),
        );
        ui.label(RichText::new(title).size(tokens::SIZE_TYPE_TITLE));
        ui.add_space(8.0);
        content(ui);
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), actions).inner
    });
    let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
    (!escaped).then_some(shown.inner)
}
