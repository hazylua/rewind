use egui::{
    CursorIcon, Popup, Response, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2,
    vec2,
};

use super::menu::{ITEM_GAP, LAYER_PADDING, item, layer};
use super::nav_item::one_line;
use crate::{theme, tokens};

const PADDING: f32 = 12.0;
const GAP: f32 = 12.0;
const CHEVRON: f32 = 12.0;
const LAYER_GAP: f32 = 4.0;
const TALLEST_LIST: f32 = 6.5 * tokens::SIZE_CONTROL_H;

pub fn select(
    ui: &mut Ui,
    name: &str,
    options: &[&str],
    chosen: usize,
    width: f32,
) -> Option<usize> {
    let value = options.get(chosen).copied().unwrap_or_default();
    let control = control(ui, name, value, width);
    let inner_width = width - 2.0 * f32::from(LAYER_PADDING) - 2.0;
    let shown = Popup::menu(&control).gap(LAYER_GAP).width(width).frame(layer(ui)).show(|ui| {
        ui.set_width(inner_width);
        ui.spacing_mut().item_spacing.y = ITEM_GAP;
        let mut picked = None;
        ScrollArea::vertical().max_height(TALLEST_LIST).show(ui, |ui| {
            for (index, option) in options.iter().enumerate() {
                if item(ui, option, Some(index == chosen)).clicked() {
                    picked = Some(index);
                }
            }
        });
        picked
    });
    shown.and_then(|shown| shown.inner)
}

fn control(ui: &mut Ui, name: &str, value: &str, width: f32) -> Response {
    let colors = theme::colors(ui);
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, tokens::SIZE_CONTROL_H), Sense::click());
    super::reveal(&response);
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::ComboBox, ui.is_enabled(), name);
        info.current_text_value = Some(value.to_owned());
        info
    });
    let radius = tokens::SIZE_RADIUS_CTL;
    let border = Stroke::new(1.0, colors.border_strong);
    let room = width - 2.0 * PADDING - GAP - CHEVRON;
    let text = one_line(ui, value, theme::sans(tokens::SIZE_TYPE_BODY), room);
    let painter = ui.painter();
    painter.rect(rect, radius, colors.surface, border, StrokeKind::Inside);
    if response.has_focus() {
        let ring = Stroke::new(2.0, colors.accent);
        painter.rect_stroke(rect.expand(2.0), radius, ring, StrokeKind::Outside);
    }
    let top = rect.center().y - text.size().y / 2.0;
    painter.galley(pos2(rect.left() + PADDING, top), text, colors.text);
    let color = if response.hovered() { colors.text } else { colors.text_muted };
    let center = pos2(rect.right() - PADDING - CHEVRON / 2.0, rect.center().y);
    let (half, rise) = (CHEVRON / 4.0, CHEVRON / 8.0);
    let chevron =
        vec![center + vec2(-half, -rise), center + vec2(0.0, rise), center + vec2(half, -rise)];
    painter.line(chevron, Stroke::new(tokens::SIZE_ICON_STROKE, color));
    response.on_hover_cursor(CursorIcon::PointingHand)
}
