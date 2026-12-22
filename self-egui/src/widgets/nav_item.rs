use egui::text::LayoutJob;
use egui::{
    Color32, CornerRadius, CursorIcon, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, Widget,
    WidgetInfo, pos2, vec2,
};

use crate::{theme, tokens};

const PADDING: f32 = 8.0;
const GAP: f32 = 8.0;

pub struct NavItem<'a> {
    name: &'a str,
    count: Option<&'a str>,
    selected: bool,
}

impl<'a> NavItem<'a> {
    pub fn new(name: &'a str) -> Self {
        Self { name, count: None, selected: false }
    }

    pub fn count(mut self, count: &'a str) -> Self {
        self.count = Some(count);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

impl Widget for NavItem<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let colors = theme::colors(ui);
        let size = vec2(ui.available_width(), tokens::SIZE_CONTROL_H);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(Role::Button, ui.is_enabled(), self.selected, self.name)
        });
        super::reveal(&response);
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let painter = ui.painter();
        let radius = tokens::SIZE_RADIUS_CTL as u8;
        let corners = CornerRadius { ne: radius, se: radius, ..CornerRadius::ZERO };
        let (fill, text) = if self.selected {
            (colors.brand_tint, colors.text)
        } else if response.hovered() {
            (colors.surface_2, colors.text)
        } else {
            (Color32::TRANSPARENT, colors.text_muted)
        };
        painter.rect_filled(rect, corners, fill);
        if self.selected {
            let end = pos2(rect.left() + tokens::SIZE_RAIL, rect.bottom());
            painter.rect_filled(Rect::from_min_max(rect.min, end), 0.0, colors.brand);
        }
        if response.has_focus() {
            let ring = Stroke::new(2.0, colors.accent);
            painter.rect_stroke(rect, corners, ring, StrokeKind::Inside);
        }

        let mut right = rect.right() - PADDING;
        if let Some(count) = self.count {
            let font = theme::sans(tokens::SIZE_TYPE_META);
            let count = painter.layout_no_wrap(count.to_owned(), font, colors.text_muted);
            right -= count.size().x;
            let position = pos2(right, rect.center().y - count.size().y / 2.0);
            painter.galley(position, count, colors.text_muted);
            right -= GAP;
        }
        let left = rect.left() + tokens::SIZE_RAIL + PADDING;
        let name = one_line(ui, self.name, theme::medium(tokens::SIZE_TYPE_BODY), right - left);
        let position = pos2(left, rect.center().y - name.size().y / 2.0);
        ui.painter().galley(position, name, text);
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
}

pub(super) fn one_line(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, Color32::PLACEHOLDER);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}
