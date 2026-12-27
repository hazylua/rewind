use egui::{Response, Role, Sense, Ui, WidgetInfo, vec2};

use crate::{theme, tokens};

const HEIGHT: f32 = 20.0;
const PADDING: f32 = 8.0;

pub fn chip(ui: &mut Ui, label: &str) -> Response {
    let colors = theme::colors(ui);
    let font = theme::mono(tokens::SIZE_TYPE_META);
    let text = ui.painter().layout_no_wrap(label.to_owned(), font, colors.text_muted);
    let size = vec2(text.size().x + 2.0 * PADDING, HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, label));
    ui.painter().rect_filled(rect, tokens::SIZE_RADIUS_CTL, colors.surface_2);
    ui.painter().galley(rect.center() - text.size() / 2.0, text, colors.text_muted);
    response
}
