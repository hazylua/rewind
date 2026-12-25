use egui::{
    Align, Color32, Frame, Id, Layout, Margin, Modal, Popup, Sense, Stroke, Ui, UiBuilder, vec2,
};

use super::{Button, Icon};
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
    let modal = Modal::new(Id::unique("self-dialog")).backdrop_color(colors.scrim).frame(frame);
    let is_list_open = Popup::is_any_open(ui.ctx());
    let shown = modal.show(ui.ctx(), |ui| {
        ui.set_width(
            (ui.ctx().content_rect().width() - OUTER_MARGINS)
                .min(WIDTH - 2.0 * f32::from(INNER_MARGIN)),
        );
        let closed = head(ui, title);
        ui.add_space(8.0);
        content(ui);
        ui.add_space(8.0);
        (closed, ui.with_layout(Layout::right_to_left(Align::Center), actions).inner)
    });
    let (closed, decision) = shown.inner;
    let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
    (!closed && (!escaped || is_list_open)).then_some(decision)
}

fn head(ui: &mut Ui, title: &str) -> bool {
    let font = theme::semibold(tokens::SIZE_TYPE_TITLE);
    let width = ui.available_width() - tokens::SIZE_CONTROL_H - 8.0;
    let title = ui.painter().layout(title.to_owned(), font, theme::colors(ui).text, width);
    let height = title.size().y.max(tokens::SIZE_CONTROL_H);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().galley(rect.min, title, Color32::PLACEHOLDER);
    let layout = Layout::right_to_left(Align::Min);
    ui.scope_builder(UiBuilder::new().max_rect(rect).layout(layout), |ui| {
        ui.add(Button::icon(Icon::Close, theme::labels(ui).close)).clicked()
    })
    .inner
}
