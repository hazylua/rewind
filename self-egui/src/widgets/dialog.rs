use egui::{Align, Frame, Id, Layout, Margin, Modal, RichText, Stroke, Ui};

use crate::{theme, tokens};

const WIDTH: f32 = 520.0;

/// Asks for a decision, over everything else. The `actions` are laid out from the
/// end, so the main one comes first. Returns `None` if it was left with Escape.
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
        .inner_margin(Margin::same(24));
    let shown = Modal::new(Id::unique("self-dialog")).frame(frame).show(ui.ctx(), |ui| {
        // Not wider than a small window, with the margins inside and outside of it.
        ui.set_width((ui.ctx().content_rect().width() - 80.0).min(WIDTH - 48.0));
        ui.label(RichText::new(title).size(tokens::SIZE_TYPE_TITLE));
        ui.add_space(8.0);
        content(ui);
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), actions).inner
    });
    // A press outside doesn't close a dialog, which waits for its decision.
    let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
    (!escaped).then_some(shown.inner)
}
