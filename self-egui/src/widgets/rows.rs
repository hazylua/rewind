use std::f32::consts::TAU;

use egui::{
    Align2, Color32, CursorIcon, Frame, Mesh, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2, Widget, WidgetInfo, vec2,
};

use super::nav_item::one_line;
use super::{Button, Icon};
use crate::{theme, tokens};

const PADDING: f32 = 16.0;
const GAP: f32 = 4.0;
const CORNER_STEPS: u32 = 8;

pub fn rows<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let colors = theme::colors(ui);
    let radius = tokens::COMPACT.size_radius_card;
    let border = Stroke::new(1.0, colors.border);
    let shown =
        Frame::new().fill(colors.surface).stroke(border).corner_radius(radius).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.spacing_mut().scroll.floating_allocated_width = 0.0;
            content(ui)
        });
    let area = shown.response.rect;
    ui.painter().add(outside_corners(area, radius, colors.bg));
    ui.painter().rect_stroke(area, radius, border, StrokeKind::Inside);
    shown.inner
}

fn outside_corners(area: Rect, radius: f32, ground: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    for (corner, inwards, from) in [
        (area.right_bottom(), vec2(-1.0, -1.0), 0.0),
        (area.left_bottom(), vec2(1.0, -1.0), 0.25),
        (area.left_top(), vec2(1.0, 1.0), 0.5),
        (area.right_top(), vec2(-1.0, 1.0), 0.75),
    ] {
        let center = corner + radius * inwards;
        let first = mesh.vertices.len() as u32;
        mesh.colored_vertex(corner, ground);
        for step in 0..=CORNER_STEPS {
            let turned = from + 0.25 * step as f32 / CORNER_STEPS as f32;
            mesh.colored_vertex(center + radius * Vec2::angled(turned * TAU), ground);
        }
        for step in 1..=CORNER_STEPS {
            mesh.add_triangle(first, first + step, first + step + 1);
        }
    }
    mesh
}

pub struct Row<'a> {
    name: &'a str,
    detail: &'a str,
    first: bool,
    selected: bool,
}

impl Row<'_> {
    pub const HEIGHT: f32 = 56.0;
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
        let id = over.next_auto_id();
        if !is_under_pointer(ui, &row)
            && !row.has_focus()
            && !over.memory(|memory| memory.has_focus(id))
        {
            over.set_opacity(0.0);
        }
        (row, over.add(Button::icon(icon, label)))
    }

    fn show(self, ui: &mut Ui, reserved: f32) -> Response {
        let colors = theme::colors(ui);
        let size = vec2(ui.available_width(), Self::HEIGHT);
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
        let is_cut = name.elided;
        let painter = ui.painter();
        if self.selected {
            let tint = theme::mix(colors.surface, colors.accent, 0.08);
            painter.rect_filled(rect, 0.0, tint);
        } else if is_under_pointer(ui, &response) {
            painter.rect_filled(rect, 0.0, colors.bg);
        }
        if !self.first {
            painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0, colors.border));
        }
        if response.has_focus() {
            let ring = Stroke::new(2.0, colors.accent);
            painter.rect_stroke(rect, 0.0, ring, StrokeKind::Inside);
        }
        let top = rect.center().y - (name.size().y + GAP + detail.size().y) / 2.0;
        let below = top + name.size().y + GAP;
        painter.galley(egui::pos2(rect.left() + PADDING, top), name, colors.text);
        painter.galley(egui::pos2(rect.left() + PADDING, below), detail, colors.text_muted);
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        if is_cut { response.on_hover_text(self.name) } else { response }
    }
}

fn is_under_pointer(ui: &Ui, row: &Response) -> bool {
    let pointer = ui.input(|input| input.pointer.hover_pos());
    row.contains_pointer() && pointer.is_some_and(|pointer| pointer.y < row.rect.bottom())
}

impl Widget for Row<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        self.show(ui, 0.0)
    }
}
