use egui::{
    Align2, CursorIcon, Frame, Response, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Widget,
    WidgetInfo, vec2,
};

use super::nav_item::one_line;
use super::{Button, Icon};
use crate::{theme, tokens};

const HEIGHT: f32 = 56.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 4.0;

pub fn rows<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let colors = theme::colors(ui);
    Frame::new()
        .fill(colors.surface)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(tokens::COMPACT.size_radius_card)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            content(ui)
        })
        .inner
}

pub struct Row<'a> {
    name: &'a str,
    detail: &'a str,
    first: bool,
    selected: bool,
}

impl<'a> Row<'a> {
    pub fn new(name: &'a str, detail: &'a str) -> Self {
        Self { name, detail, first: false, selected: false }
    }

    pub fn first(mut self, first: bool) -> Self {
        self.first = first;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn show_with_button(self, ui: &mut Ui, icon: Icon, label: &str) -> (Response, Response) {
        let button = vec2(tokens::SIZE_CONTROL_H, tokens::SIZE_CONTROL_H);
        let row = self.show(ui, button.x + GAP);
        let area = row.rect.shrink2(vec2(PADDING / 2.0, 0.0));
        let area = Align2::RIGHT_CENTER.align_size_within_rect(button, area);
        let mut over = ui.new_child(UiBuilder::new().id_salt("button").max_rect(area));
        (row, over.add(Button::icon(icon, label)))
    }

    fn show(self, ui: &mut Ui, reserved: f32) -> Response {
        let colors = theme::colors(ui);
        let size = vec2(ui.available_width(), HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(Role::Button, ui.is_enabled(), self.selected, self.name)
        });
        super::reveal(&response);
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let width = rect.width() - 2.0 * PADDING - reserved;
        let name = one_line(ui, self.name, theme::medium(tokens::SIZE_TYPE_BODY), width);
        let detail = one_line(ui, self.detail, theme::sans(tokens::SIZE_TYPE_META), width);
        let painter = ui.painter();
        let inside = rect.shrink2(vec2(1.0, 1.0));
        let radius = tokens::COMPACT.size_radius_card - 1.0;
        if self.selected {
            let tint = theme::mix(colors.surface, colors.accent, 0.08);
            painter.rect_filled(inside, radius, tint);
        } else if response.contains_pointer() {
            painter.rect_filled(inside, radius, colors.bg);
        }
        if !self.first {
            painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0, colors.border));
        }
        if response.has_focus() {
            let ring = Stroke::new(2.0, colors.accent);
            painter.rect_stroke(inside, radius, ring, StrokeKind::Inside);
        }
        let top = rect.center().y - (name.size().y + GAP + detail.size().y) / 2.0;
        let below = top + name.size().y + GAP;
        painter.galley(egui::pos2(rect.left() + PADDING, top), name, colors.text);
        painter.galley(egui::pos2(rect.left() + PADDING, below), detail, colors.text_muted);
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
}

impl Widget for Row<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        self.show(ui, 0.0)
    }
}
