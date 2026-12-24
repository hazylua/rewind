use egui::{
    Align, CentralPanel, Frame, InnerResponse, Label, Layout, Margin, Rect, RichText, Sense,
    Stroke, Ui, UiBuilder, pos2, vec2,
};

use super::has_sidebar;
use crate::{theme, tokens};

const HEAD: f32 = 40.0;
const INSET: f32 = 4.0 * tokens::SIZE_SPACE;

pub fn main_area<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let inset = INSET as i8;
    let top = if has_sidebar(ui) { 6.0 * tokens::SIZE_SPACE } else { INSET } as i8;
    let margin = Margin { left: inset, right: inset, top, bottom: 0 };
    let frame = Frame::new().fill(theme::colors(ui).surface).inner_margin(margin);
    CentralPanel::no_frame().frame(frame).show(ui, content)
}

pub fn page_head<R>(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD), Sense::hover());
    let layout = Layout::right_to_left(Align::Max);
    let result = ui.scope_builder(UiBuilder::new().max_rect(rect).layout(layout), |ui| {
        let result = actions(ui);
        ui.add_space(8.0);
        ui.with_layout(Layout::left_to_right(Align::Max), |ui| {
            let title = RichText::new(title).font(theme::display(tokens::SIZE_TYPE_HEADLINE));
            ui.add(Label::new(title).truncate());
        });
        result
    });
    ui.add_space(INSET - ui.spacing().item_spacing.y);
    result.inner
}

pub fn sheet<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let area = ui.available_rect_before_wrap().expand2(vec2(INSET, 0.0));
    let line = Stroke::new(1.0, theme::colors(ui).border);
    ui.painter().hline(area.x_range(), area.top() + 0.5, line);
    let below = Rect::from_min_max(pos2(area.left(), area.top() + 1.0), area.max);
    ui.scope_builder(UiBuilder::new().max_rect(below), content).inner
}

pub fn inset<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new().inner_margin(Margin::same(INSET as i8)).show(ui, content).inner
}

pub fn sheet_foot<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let line = Stroke::new(1.0, theme::colors(ui).border);
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), line);
    inset(ui, content)
}
