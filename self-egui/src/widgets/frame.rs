use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, CentralPanel, Frame, InnerResponse, Layout, Margin, Panel, RichText, Sense, Ui, vec2,
};

use crate::{theme, tokens};

pub fn header<R>(
    ui: &mut Ui,
    tool: &str,
    title: &str,
    actions: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    band(Panel::top("self-header"), ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.label(wordmark(ui, tool));
            let colors = theme::colors(ui);
            let (divider, _) = ui.allocate_exact_size(vec2(1.0, 16.0), Sense::hover());
            ui.painter().rect_filled(divider, 0.0, colors.border_strong);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let result = actions(ui);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let title = RichText::new(title).size(tokens::SIZE_TYPE_TITLE);
                    ui.add(egui::Label::new(title).truncate());
                });
                result
            })
            .inner
        })
        .inner
    })
}

pub fn footer<R>(ui: &mut Ui, status: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    band(Panel::bottom("self-footer"), ui, |ui| {
        ui.visuals_mut().override_text_color = Some(theme::colors(ui).text_muted);
        ui.style_mut().override_font_id = Some(theme::sans(tokens::SIZE_TYPE_META));
        ui.horizontal(status).inner
    })
}

pub fn main_area<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let margin = Margin::same((3.0 * tokens::SIZE_SPACE) as i8);
    let frame = Frame::new().fill(theme::colors(ui).bg).inner_margin(margin);
    CentralPanel::no_frame().frame(frame).show(ui, content)
}

fn band<R>(panel: Panel, ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let frame = Frame::new().fill(theme::colors(ui).room).inner_margin(Margin::symmetric(16, 8));
    panel.resizable(false).frame(frame).show(ui, content)
}

fn wordmark(ui: &Ui, tool: &str) -> LayoutJob {
    let colors = theme::colors(ui);
    let mut job = LayoutJob::default();
    for (text, color, tracking) in [
        ("hazy", colors.brand_haze, -0.03),
        ("lua", colors.accent, -0.03),
        ("://", colors.brand_haze, -0.02),
        (tool, colors.text, -0.03),
    ] {
        let size = tokens::SIZE_TYPE_TITLE;
        let format = TextFormat {
            extra_letter_spacing: tracking * size,
            ..TextFormat::simple(theme::sans(size), color)
        };
        job.append(text, 0.0, format);
    }
    job
}
