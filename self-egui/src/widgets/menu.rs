use egui::{
    CursorIcon, Frame, Margin, Popup, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};

use super::nav_item::one_line;
use crate::{theme, tokens};

pub(super) const LAYER_PADDING: i8 = 4;
pub(super) const ITEM_GAP: f32 = 2.0;
const ITEM_PADDING: f32 = 8.0;
const CHECK: f32 = 16.0;
const NARROWEST: f32 = 160.0;

pub fn context_menu(ui: &Ui, of: &Response, items: &[&str]) -> Option<usize> {
    let shown = Popup::context_menu(of).frame(layer(ui)).show(|ui| {
        let font = theme::sans(tokens::SIZE_TYPE_BODY);
        let widths =
            items.iter().map(|name| one_line(ui, name, font.clone(), f32::INFINITY).size().x);
        let widest = widths.fold(0.0, f32::max).ceil() + 2.0 * ITEM_PADDING;
        ui.set_width(widest.max(NARROWEST));
        ui.spacing_mut().item_spacing.y = ITEM_GAP;
        let mut picked = None;
        for (index, name) in items.iter().enumerate() {
            if item(ui, name, None).clicked() {
                picked = Some(index);
            }
        }
        picked
    });
    shown.and_then(|shown| shown.inner)
}

pub(super) fn layer(ui: &Ui) -> Frame {
    let colors = theme::colors(ui);
    Frame::new()
        .fill(colors.room)
        .stroke(Stroke::new(1.0, colors.border_strong))
        .corner_radius(tokens::COMPACT.size_radius_card)
        .shadow(ui.visuals().popup_shadow)
        .inner_margin(Margin::same(LAYER_PADDING))
}

pub(super) fn item(ui: &mut Ui, name: &str, is_chosen: Option<bool>) -> Response {
    let colors = theme::colors(ui);
    let size = vec2(ui.available_width(), tokens::SIZE_CONTROL_H);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    super::reveal(&response);
    response.widget_info(|| match is_chosen {
        Some(is_chosen) => WidgetInfo::selected(Role::MenuItem, ui.is_enabled(), is_chosen, name),
        None => WidgetInfo::labeled(Role::MenuItem, ui.is_enabled(), name),
    });
    let mark = if is_chosen.is_some() { ITEM_PADDING + CHECK } else { 0.0 };
    let room = rect.width() - 2.0 * ITEM_PADDING - mark;
    let text = one_line(ui, name, theme::sans(tokens::SIZE_TYPE_BODY), room);
    let is_cut = text.elided;
    let painter = ui.painter();
    let radius = tokens::SIZE_RADIUS_CTL;
    if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, radius, colors.surface_2);
    }
    if response.has_focus() {
        let ring = Stroke::new(2.0, colors.accent);
        painter.rect_stroke(rect, radius, ring, StrokeKind::Inside);
    }
    let top = rect.center().y - text.size().y / 2.0;
    painter.galley(pos2(rect.left() + ITEM_PADDING, top), text, colors.text);
    if is_chosen == Some(true) {
        let corner = pos2(rect.right() - ITEM_PADDING - CHECK, rect.center().y - CHECK / 2.0);
        let mark = Rect::from_min_size(corner, vec2(CHECK, CHECK));
        let at = |x: f32, y: f32| mark.min + vec2(x, y) * (CHECK / 24.0);
        let check = vec![at(20.0, 6.0), at(9.0, 17.0), at(4.0, 12.0)];
        painter.line(check, Stroke::new(tokens::SIZE_ICON_STROKE, colors.accent));
    }
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if is_cut { response.on_hover_text(name) } else { response }
}
