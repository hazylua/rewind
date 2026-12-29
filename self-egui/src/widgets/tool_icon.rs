use egui::{Color32, Id, Rect, Sense, TextureHandle, TextureOptions, Ui, Vec2, pos2};

use super::wordmark::{Shape, rasterize, snap};
use crate::{theme, tokens};

const GRID: f32 = 48.0;
const MARGIN: f32 = 1.0;
const STEPS: u8 = 8;

type Contour = Vec<(f32, f32)>;

pub fn tool_icon(ui: &mut Ui, svg: &'static str) {
    let size = Vec2::splat(tokens::SIZE_WORDMARK_ICON);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let colors = theme::colors(ui);
    let pixels_per_point = ui.pixels_per_point();
    let side = GRID - 2.0 * MARGIN;
    let scale = size.x / side * pixels_per_point;
    let key = (scale, colors.brand, colors.surface);
    let id = Id::unique("self-tool-icon");
    let cached = ui.data(|data| data.get_temp::<((f32, Color32, Color32), TextureHandle)>(id));
    let texture = match cached {
        Some((drawn, texture)) if drawn == key => texture,
        _ => {
            let paths: Vec<Vec<Contour>> = paths(svg).map(contours).collect();
            let borrowed: Vec<Vec<&[(f32, f32)]>> =
                paths.iter().map(|path| path.iter().map(Vec::as_slice).collect()).collect();
            let shapes: Vec<Shape> = borrowed
                .iter()
                .zip([colors.brand, colors.surface])
                .map(|(contours, color)| Shape { x: -MARGIN, contours, color })
                .collect();
            let image = rasterize(&shapes, Vec2::splat(side), MARGIN, scale);
            let texture = ui.ctx().load_texture("self-tool-icon", image, TextureOptions::NEAREST);
            ui.data_mut(|data| data.insert_temp(id, (key, texture.clone())));
            texture
        }
    };
    let origin = pos2(snap(rect.min.x, pixels_per_point), snap(rect.min.y, pixels_per_point));
    let whole = Rect::from_min_size(origin, texture.resolution_vec2() / pixels_per_point);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(texture.id(), whole, uv, Color32::WHITE);
}

fn paths(svg: &str) -> impl Iterator<Item = &str> {
    svg.split(" d=\"").skip(1).filter_map(|rest| rest.split('"').next())
}

fn contours(path: &str) -> Vec<Contour> {
    let mut contours: Vec<Contour> = Vec::new();
    let is_command = |c: char| c.is_ascii_alphabetic();
    for (start, command) in path.match_indices(is_command) {
        let rest = &path[start + 1..];
        let numbers = &rest[..rest.find(is_command).unwrap_or(rest.len())];
        let numbers: Vec<f32> =
            numbers.split([' ', ',']).filter_map(|number| number.parse().ok()).collect();
        match (command, contours.last_mut()) {
            ("M", _) => contours.push(points(&numbers).collect()),
            ("L", Some(contour)) => contour.extend(points(&numbers)),
            ("C", Some(contour)) => {
                numbers.as_chunks::<6>().0.iter().for_each(|curve| bend(contour, curve));
            }
            _ => debug_assert!(command == "Z", "an icon's path has {command:?}"),
        }
    }
    contours
}

fn points(numbers: &[f32]) -> impl Iterator<Item = (f32, f32)> {
    numbers.as_chunks::<2>().0.iter().map(|&[x, y]| (x, y))
}

fn bend(contour: &mut Contour, curve: &[f32; 6]) {
    let Some(&(from_x, from_y)) = contour.last() else { return };
    for step in 1..=STEPS {
        let t = f32::from(step) / f32::from(STEPS);
        let u = 1.0 - t;
        let at = |from: f32, a: f32, b: f32, to: f32| {
            u * u * u * from + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * to
        };
        let x = at(from_x, curve[0], curve[2], curve[4]);
        let y = at(from_y, curve[1], curve[3], curve[5]);
        contour.push((x, y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_each_path_and_bends_its_curves() {
        let svg = r#"<svg><path fill="a" d="M0 0C0 4 4 8 8 8C8 4 4 0 0 0Z M1 1C1 2 2 2 2 1Z"/><path d="M3 3L4 4L5 3Z"/></svg>"#;
        let paths: Vec<_> = paths(svg).map(contours).collect();
        assert_eq!(paths.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(paths[0][0].len(), 17);
        assert_eq!(paths[0][0][4], (2.5, 5.5));
        assert_eq!(paths[0][0][8], (8.0, 8.0));
        assert_eq!(paths[1][0], [(3.0, 3.0), (4.0, 4.0), (5.0, 3.0)]);
    }
}
