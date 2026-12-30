use egui::{
    Color32, CursorIcon, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, vec2,
};

use crate::{theme, tokens};

const INSET: f32 = 3.0;
const PADDING: f32 = 12.0;

pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    show(ui, value, options, 0.0)
}

pub fn wide_segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let width = ui.available_width();
    show(ui, value, options, width)
}

fn show<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str)],
    narrowest: f32,
) -> bool {
    let colors = theme::colors(ui);
    let font = theme::medium(tokens::SIZE_TYPE_SMALL);
    let layout = |label: &str| {
        ui.painter().layout_no_wrap(label.to_owned(), font.clone(), Color32::PLACEHOLDER)
    };
    let labels: Vec<_> = options.iter().map(|(_, label)| layout(label)).collect();
    let hugged: f32 = labels.iter().map(|label| label.size().x + 2.0 * PADDING).sum();
    let whole = (hugged + 2.0 * INSET).max(narrowest);
    let extra = (whole - 2.0 * INSET - hugged) / labels.len().max(1) as f32;
    let width = |label: f32| label + 2.0 * PADDING + extra;

    let (well, group) = ui.allocate_exact_size(vec2(whole, tokens::SIZE_CONTROL_H), Sense::hover());
    let hairline = Stroke::new(1.0, colors.border);
    let radius = tokens::SIZE_RADIUS_CTL;
    ui.painter().rect(well, radius, colors.surface_2, hairline, StrokeKind::Inside);

    let mut changed = false;
    let mut left = well.left() + INSET;
    for (position, ((option, name), label)) in options.iter().zip(labels).enumerate() {
        let size = vec2(width(label.size().x), well.height() - 2.0 * INSET);
        let rect = Rect::from_min_size(egui::pos2(left, well.top() + INSET), size);
        left += size.x;
        let response: Response = ui.interact(rect, group.id.with(position), Sense::click());
        if response.clicked() && *value != *option {
            *value = *option;
            changed = true;
        }
        super::reveal(&response);
        let chosen = *value == *option;
        response.widget_info(|| {
            WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), chosen, *name)
        });
        let painter = ui.painter();
        if chosen {
            painter.rect(rect, radius, colors.surface, hairline, StrokeKind::Inside);
        }
        if response.has_focus() {
            let ring = Stroke::new(2.0, colors.accent);
            painter.rect_stroke(rect, radius, ring, StrokeKind::Outside);
        }
        let is_plain = chosen || response.hovered();
        let color = if is_plain { colors.text } else { colors.text_muted };
        painter.galley(rect.center() - label.size() / 2.0, label, color);
        response.on_hover_cursor(CursorIcon::PointingHand);
    }
    changed
}
