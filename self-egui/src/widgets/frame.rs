use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, CentralPanel, Frame, InnerResponse, Label, Layout, Margin, RichText, Sense, Ui,
    UiBuilder, vec2,
};

use super::has_sidebar;
use crate::{theme, tokens};

const HEAD: f32 = 56.0;
const SMALL_HEAD: f32 = 40.0;

pub fn main_area<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let side = gap(ui) as i8;
    let margin = Margin { left: side, right: side, top: side, bottom: side };
    let frame = Frame::new().fill(theme::colors(ui).bg).inner_margin(margin);
    CentralPanel::no_frame().frame(frame).show(ui, content)
}

pub fn page_head<R>(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui) -> R) -> R {
    let height = if has_sidebar(ui) { HEAD } else { SMALL_HEAD };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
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
    ui.add_space(gap(ui) - ui.spacing().item_spacing.y);
    result.inner
}

fn gap(ui: &Ui) -> f32 {
    if has_sidebar(ui) { 6.0 * tokens::SIZE_SPACE } else { 4.0 * tokens::SIZE_SPACE }
}

pub(super) fn wordmark(ui: &Ui, tool: &str) -> LayoutJob {
    let colors = theme::colors(ui);
    let mut job = LayoutJob::default();
    for (text, color, tracking) in [
        ("hazy", colors.brand_haze, -0.03),
        ("lua", colors.text, -0.03),
        ("://", colors.brand_haze, -0.02),
        (tool, colors.text, -0.03),
    ] {
        let size = tokens::SIZE_TYPE_TITLE;
        let format = TextFormat {
            extra_letter_spacing: tracking * size,
            ..TextFormat::simple(theme::medium(size), color)
        };
        job.append(text, 0.0, format);
    }
    job
}
