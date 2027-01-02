use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Color32, Id, LayerId, Order, Painter, Pos2, Rect, Ui, pos2};

use crate::hand_drawn::{
    BOX_HEIGHT, BOX_WIDTH, DIVIDER, DIVIDER_LENGTH, EDGE, EDGE_LENGTH, EDGE_SHADOW, FocusBox, Line,
};
use crate::theme;

const LINE_BOX: f32 = 8.0;
const RING_MIDDLE: f32 = 1.0;
const INK: f32 = 0.32;
const DIVIDER_INSET: f32 = 16.0;
const EDGE_OUTSIDE: f32 = 5.0;

#[derive(Clone, Copy)]
enum Runs {
    Across,
    Down,
}

struct Place {
    runs: Runs,
    start: Pos2,
    drawn_length: f32,
    length: f32,
}

pub(super) fn sidebar_edge(ui: &Ui, sidebar: Rect) {
    let colors = theme::colors(ui);
    let layer = LayerId::new(Order::Middle, Id::unique("self-sidebar-edge"));
    let painter = ui.ctx().layer_painter(layer).with_clip_rect(ui.ctx().content_rect());
    let left = sidebar.right() + EDGE_OUTSIDE - LINE_BOX;
    let mut top = sidebar.top();
    while top < sidebar.bottom() {
        let start = pos2(left, top);
        let place =
            Place { runs: Runs::Down, start, drawn_length: EDGE_LENGTH, length: EDGE_LENGTH };
        let tile = Rect::from_min_size(start, egui::vec2(LINE_BOX, EDGE_LENGTH));
        let painter = painter.with_clip_rect(tile.intersect(sidebar.expand2(egui::vec2(8.0, 0.0))));
        draw(&painter, EDGE_SHADOW, &place, colors.shadow_edge);
        draw(&painter, EDGE, &place, theme::mix(colors.bg, colors.text, INK));
        top += EDGE_LENGTH;
    }
}

pub(super) fn divider(ui: &Ui, head: Rect) {
    let colors = theme::colors(ui);
    let place = Place {
        runs: Runs::Across,
        start: pos2(head.left() + DIVIDER_INSET, head.bottom() - LINE_BOX / 2.0),
        drawn_length: DIVIDER_LENGTH,
        length: head.width() - 2.0 * DIVIDER_INSET,
    };
    draw(ui.painter(), DIVIDER, &place, theme::mix(colors.bg, colors.text, INK));
}

pub(super) fn focus_box(ui: &Ui, around: Rect, strokes: &FocusBox) {
    let color = theme::colors(ui).accent;
    let ring = around.expand(RING_MIDDLE);
    let half = LINE_BOX / 2.0;
    let across = |y: f32| Place {
        runs: Runs::Across,
        start: pos2(ring.left(), y - half),
        drawn_length: BOX_WIDTH,
        length: ring.width(),
    };
    let down = |x: f32| Place {
        runs: Runs::Down,
        start: pos2(x - half, ring.top()),
        drawn_length: BOX_HEIGHT,
        length: ring.height(),
    };
    for (line, place) in [
        (strokes.top, across(ring.top())),
        (strokes.end, down(ring.right())),
        (strokes.bottom, across(ring.bottom())),
        (strokes.start, down(ring.left())),
    ] {
        draw(ui.painter(), line, &place, color);
    }
}

impl Place {
    fn at(&self, along: f32, across: f32) -> Pos2 {
        let inside = along.clamp(0.0, self.drawn_length);
        let past = along - inside;
        let along = inside * self.length / self.drawn_length + past;
        match self.runs {
            Runs::Across => self.start + egui::vec2(along, across),
            Runs::Down => self.start + egui::vec2(across, along),
        }
    }
}

fn draw(painter: &Painter, line: Line, place: &Place, color: Color32) {
    let feather = 1.0 / painter.pixels_per_point();
    let mut mesh = Mesh::default();
    for slice in line {
        let width = slice.to - slice.from;
        let solid = color.gamma_multiply((width / feather).min(1.0));
        let inset = (feather / 2.0).min(width / 2.0);
        for (across, color) in [
            (slice.from - feather / 2.0, Color32::TRANSPARENT),
            (slice.from + inset, solid),
            (slice.to - inset, solid),
            (slice.to + feather / 2.0, Color32::TRANSPARENT),
        ] {
            mesh.vertices.push(Vertex { pos: place.at(slice.along, across), uv: WHITE_UV, color });
        }
        let row = mesh.vertices.len() as u32;
        if row > 4 {
            for lane in 0..3 {
                let (before, now) = (row - 8 + lane, row - 4 + lane);
                mesh.add_triangle(before, before + 1, now);
                mesh.add_triangle(before + 1, now + 1, now);
            }
        }
    }
    painter.add(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stretched_stroke_keeps_how_far_it_runs_past_its_side() {
        let place = Place {
            runs: Runs::Across,
            start: pos2(10.0, 20.0),
            drawn_length: 100.0,
            length: 300.0,
        };
        assert_eq!(place.at(-2.0, 4.0), pos2(8.0, 24.0));
        assert_eq!(place.at(50.0, 4.0), pos2(160.0, 24.0));
        assert_eq!(place.at(102.0, 4.0), pos2(312.0, 24.0));
    }
}
