use std::f32::consts::TAU;

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, vec2};

use crate::tokens;

const GRID: f32 = 24.0;
const DOT_RADIUS: f32 = 1.0;
const ARC_POINTS: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Info,
    Check,
    Warning,
    Failure,
    Close,
    Delete,
    Download,
    Upload,
    Youtube,
}

impl Icon {
    pub const SIZE: Vec2 = Vec2::splat(16.0);

    pub fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        let scale = rect.width() / GRID;
        let stroke = Stroke::new(tokens::SIZE_ICON_STROKE, color);
        let at = |x: f32, y: f32| rect.min + vec2(x, y) * scale;
        let line = |points: &[(f32, f32)]| {
            painter.line(points.iter().map(|&(x, y)| at(x, y)).collect(), stroke);
        };
        let rounded = |start: (f32, f32), corners: &[(f32, f32, f32)], end: (f32, f32)| {
            let mut points = vec![at(start.0, start.1)];
            for &(x, y, from) in corners {
                points.extend(corner(at(x, y), 2.0 * scale, from, 90.0));
            }
            points.push(at(end.0, end.1));
            painter.line(points, stroke);
        };
        let dot = |x, y| painter.circle_filled(at(x, y), DOT_RADIUS * scale, color);
        match self {
            Icon::Info => {
                painter.circle_stroke(at(12.0, 12.0), 10.0 * scale, stroke);
                line(&[(12.0, 16.0), (12.0, 12.0)]);
                dot(12.0, 8.0);
            }
            Icon::Check => {
                painter.circle_stroke(at(12.0, 12.0), 10.0 * scale, stroke);
                line(&[(16.0, 9.0), (10.5, 14.5), (8.0, 12.0)]);
            }
            Icon::Failure => {
                painter.circle_stroke(at(12.0, 12.0), 10.0 * scale, stroke);
                line(&[(12.0, 8.0), (12.0, 12.0)]);
                dot(12.0, 16.0);
            }
            Icon::Warning => {
                let corners = [(12.0, 5.0, -150.0), (20.0, 19.0, -30.0), (4.0, 19.0, 90.0)];
                let outline = corners
                    .into_iter()
                    .flat_map(|(x, y, from)| corner(at(x, y), 2.0 * scale, from, 120.0))
                    .collect();
                painter.add(Shape::closed_line(outline, stroke));
                line(&[(12.0, 9.0), (12.0, 13.0)]);
                dot(12.0, 17.0);
            }
            Icon::Close => {
                line(&[(18.0, 6.0), (6.0, 18.0)]);
                line(&[(6.0, 6.0), (18.0, 18.0)]);
            }
            Icon::Delete => {
                line(&[(3.0, 6.0), (21.0, 6.0)]);
                rounded((19.0, 6.0), &[(17.0, 20.0, 0.0), (7.0, 20.0, 90.0)], (5.0, 6.0));
                rounded((8.0, 6.0), &[(10.0, 4.0, 180.0), (14.0, 4.0, 270.0)], (16.0, 6.0));
                line(&[(10.0, 11.0), (10.0, 17.0)]);
                line(&[(14.0, 11.0), (14.0, 17.0)]);
            }
            Icon::Download => {
                line(&[(12.0, 3.0), (12.0, 15.0)]);
                line(&[(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)]);
                rounded((21.0, 15.0), &[(19.0, 19.0, 0.0), (5.0, 19.0, 90.0)], (3.0, 15.0));
            }
            Icon::Upload => {
                line(&[(12.0, 3.0), (12.0, 15.0)]);
                line(&[(17.0, 8.0), (12.0, 3.0), (7.0, 8.0)]);
                rounded((21.0, 15.0), &[(19.0, 19.0, 0.0), (5.0, 19.0, 90.0)], (3.0, 15.0));
            }
            Icon::Youtube => {
                let corners =
                    [(4.0, 7.5, 180.0), (20.0, 7.5, 270.0), (20.0, 16.5, 0.0), (4.0, 16.5, 90.0)];
                let outline = corners
                    .into_iter()
                    .flat_map(|(x, y, from)| corner(at(x, y), 4.0 * scale, from, 90.0))
                    .collect();
                let page = painter.ctx().global_style().visuals.panel_fill;
                let play = vec![at(9.6, 8.4), at(15.8, 12.0), at(9.6, 15.6)];
                let fill = |points, color| Shape::convex_polygon(points, color, Stroke::NONE);
                painter.add(fill(outline, color));
                painter.add(fill(play, page));
            }
        }
    }
}

fn corner(
    center: Pos2,
    radius: f32,
    from_degrees: f32,
    turn_degrees: f32,
) -> impl Iterator<Item = Pos2> {
    (0..=ARC_POINTS).map(move |point| {
        let turned = turn_degrees * f32::from(point) / f32::from(ARC_POINTS);
        center + radius * Vec2::angled((from_degrees + turned) / 360.0 * TAU)
    })
}
