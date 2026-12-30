use egui::{Color32, Sense, Ui, vec2};

use crate::{theme, tokens};

const LABELS: f32 = 128.0;
const COLUMN_GAP: f32 = 24.0;
const ROW_GAP: f32 = 12.0;

pub fn facts(ui: &mut Ui, facts: &[(&str, &str)]) {
    let colors = theme::colors(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        let small = theme::sans(tokens::SIZE_TYPE_SMALL);
        let labels: Vec<_> = facts
            .iter()
            .map(|(label, _)| {
                ui.painter().layout_no_wrap((*label).to_owned(), small.clone(), colors.text_muted)
            })
            .collect();
        let column = labels.iter().fold(LABELS, |widest, label| widest.max(label.size().x));
        for (label, (name, value)) in labels.into_iter().zip(facts) {
            let body = theme::sans(tokens::SIZE_TYPE_BODY);
            let width = ui.available_width() - column - COLUMN_GAP;
            let text = ui.painter().layout((*value).to_owned(), body, colors.text, width);
            let height = text.size().y.max(label.size().y);
            let size = vec2(ui.available_width(), height);
            let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
            response.widget_info(|| {
                let mut info = egui::WidgetInfo::labeled(egui::Role::Label, true, *name);
                info.current_text_value = Some((*value).to_owned());
                info
            });
            let first_line = text.rows.first().map_or(height, |row| row.height());
            let label_top = rect.top() + (first_line - label.size().y) / 2.0;
            ui.painter().galley(egui::pos2(rect.left(), label_top), label, Color32::PLACEHOLDER);
            let value_at = rect.min + vec2(column + COLUMN_GAP, 0.0);
            ui.painter().galley(value_at, text, Color32::PLACEHOLDER);
        }
    });
}
