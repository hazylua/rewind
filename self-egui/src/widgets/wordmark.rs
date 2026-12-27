use std::time::Duration;

use egui::{
    Color32, ColorImage, Id, Rect, Role, Sense, TextureHandle, TextureOptions, Ui, WidgetInfo,
    pos2, vec2,
};

use crate::drawing::{self, Contours};
use crate::{theme, tokens};

const HALF_BLINK: f64 = 0.55;
const BELOW: f32 = 15.0;
const LINES_PER_PIXEL: usize = 8;

struct Shape {
    x: f32,
    contours: Contours,
    color: Color32,
}

struct Drawing {
    shapes: Vec<Shape>,
    caret: f32,
    width: f32,
}

#[derive(Clone, PartialEq)]
struct Key {
    start: &'static str,
    tool: String,
    pixels_per_unit: f32,
    colors: tokens::Colors,
}

pub fn wordmark(ui: &mut Ui, tool: &str) {
    address(ui, "hazylua://", tool);
}

pub fn short_wordmark(ui: &mut Ui, tool: &str) {
    address(ui, "://", tool);
}

fn address(ui: &mut Ui, start: &'static str, tool: &str) {
    let colors = theme::colors(ui);
    let drawing = compose(start, tool, colors);
    let unit = tokens::SIZE_TYPE_TITLE / drawing::HEIGHT;
    let size = vec2(drawing.width, drawing::HEIGHT) * unit;
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{start}{tool}")));
    if !ui.is_rect_visible(rect) {
        return;
    }

    let pixels_per_point = ui.pixels_per_point();
    let pixels_per_unit = unit * pixels_per_point;
    let key = Key { start, tool: tool.to_owned(), pixels_per_unit, colors: *colors };
    let id = Id::unique("self-wordmark");
    let cached = ui.data(|data| data.get_temp::<(Key, TextureHandle)>(id));
    let texture = match cached {
        Some((drawn, texture)) if drawn == key => texture,
        _ => {
            let image = rasterize(&drawing, pixels_per_unit);
            let texture = ui.ctx().load_texture("self-wordmark", image, TextureOptions::NEAREST);
            ui.data_mut(|data| data.insert_temp(id, (key, texture.clone())));
            texture
        }
    };
    let origin = pos2(snap(rect.min.x, pixels_per_point), snap(rect.min.y, pixels_per_point));
    let whole = Rect::from_min_size(origin, texture.resolution_vec2() / pixels_per_point);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(texture.id(), whole, uv, Color32::WHITE);

    let opacity = caret_opacity(ui, response.id, response.hovered());
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(opacity);
    for contour in drawing::CARET {
        let corners =
            contour.iter().map(|(x, y)| origin + vec2(drawing.caret + x, y - drawing::TOP) * unit);
        let caret = Rect::from_points(&corners.collect::<Vec<_>>());
        painter.rect_filled(caret, 0.0, colors.brand);
    }
}

fn snap(point: f32, pixels_per_point: f32) -> f32 {
    (point * pixels_per_point).round() / pixels_per_point
}

fn caret_opacity(ui: &Ui, id: Id, pointed_at: bool) -> f32 {
    let shown = ui.ctx().animate_bool_with_time(id, pointed_at, tokens::DURATION_FAST);
    if !pointed_at {
        ui.data_mut(|data| data.remove::<f64>(id));
        return shown;
    }
    let now = ui.input(|input| input.time);
    let start = ui.data_mut(|data| *data.get_temp_mut_or(id, now));
    let halves = (now - start) / HALF_BLINK;
    ui.ctx().request_repaint_after(Duration::from_secs_f64((1.0 - halves.fract()) * HALF_BLINK));
    if (halves as u64).is_multiple_of(2) { shown } else { 0.0 }
}

fn compose(start: &str, tool: &str, colors: &tokens::Colors) -> Drawing {
    let mut shapes = Vec::new();
    let mut x = 0.0;
    if start.starts_with("hazylua") {
        x = write(&mut shapes, x, "hazy", colors.brand_haze);
        x = write(&mut shapes, x, "lua", colors.text) + drawing::SCHEME_BEFORE;
    }
    shapes.push(Shape { x, contours: drawing::SCHEME, color: colors.brand });
    shapes.push(Shape { x, contours: drawing::SCHEME_END, color: colors.brand_scheme_end });
    x += drawing::SCHEME_ADVANCE;
    let (first_words, end) = tool.rsplit_once('-').unwrap_or(("", tool));
    for word in first_words.split('-').filter(|word| !word.is_empty()) {
        x = write(&mut shapes, x, word, colors.brand_haze) + drawing::WORD_GAP;
    }
    let caret = write(&mut shapes, x, end, colors.text) + drawing::CARET_BEFORE;
    Drawing { shapes, caret, width: caret + drawing::CARET_ADVANCE }
}

fn write(shapes: &mut Vec<Shape>, mut x: f32, word: &str, color: Color32) -> f32 {
    for (index, letter) in word.char_indices() {
        let Some(glyph) = drawing::GLYPHS.iter().find(|glyph| glyph.letter == letter) else {
            debug_assert!(false, "SELF's wordmark has no {letter:?}");
            continue;
        };
        let pair = index.checked_sub(1).and_then(|before| word.get(before..=index));
        let kerning = drawing::KERNING.iter().find(|(letters, _)| Some(*letters) == pair);
        x += kerning.map_or(0.0, |(_, closer)| *closer);
        shapes.push(Shape { x, contours: glyph.contours, color });
        x += glyph.advance;
    }
    x
}

fn rasterize(drawing: &Drawing, scale: f32) -> ColorImage {
    let width = (drawing.width * scale).ceil() as usize;
    let height = ((drawing::HEIGHT + BELOW) * scale).ceil() as usize;
    let mut image = ColorImage::filled([width, height], Color32::TRANSPARENT);
    let mut covered = vec![0.0; width];
    for shape in &drawing.shapes {
        for row in 0..height {
            covered.fill(0.0);
            for line in 0..LINES_PER_PIXEL {
                let y = row as f32 + (line as f32 + 0.5) / LINES_PER_PIXEL as f32;
                cover_line(&mut covered, shape, scale, y);
            }
            for (x, cover) in covered.iter().enumerate().filter(|(_, cover)| **cover > 0.0) {
                let share = (cover / LINES_PER_PIXEL as f32).min(1.0);
                image[(x, row)] = image[(x, row)] + shape.color.gamma_multiply(share);
            }
        }
    }
    image
}

fn cover_line(covered: &mut [f32], shape: &Shape, scale: f32, y: f32) {
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for contour in shape.contours {
        let ends = contour.iter().cycle().skip(1);
        for (&(from_x, from_y), &(to_x, to_y)) in contour.iter().zip(ends) {
            let (from_y, to_y) = ((from_y - drawing::TOP) * scale, (to_y - drawing::TOP) * scale);
            if (from_y <= y) != (to_y <= y) {
                let along = (y - from_y) / (to_y - from_y);
                let x = (shape.x + from_x + (to_x - from_x) * along) * scale;
                crossings.push((x, if to_y > from_y { 1 } else { -1 }));
            }
        }
    }
    crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut winding = 0;
    for pair in crossings.windows(2) {
        winding += pair[0].1;
        if winding != 0 {
            cover_span(covered, pair[0].0, pair[1].0);
        }
    }
}

fn cover_span(covered: &mut [f32], from: f32, to: f32) {
    let first = from.max(0.0) as usize;
    for (x, cover) in covered.iter_mut().enumerate().skip(first) {
        let left = x as f32;
        if left >= to {
            break;
        }
        *cover += to.min(left + 1.0) - from.max(left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_an_address_as_wide_as_self_does() {
        for (tool, width) in [("rewind", 773.76), ("my-history", 903.17), ("rocky-v2", 819.85)] {
            let drawing = compose("hazylua://", tool, &tokens::LIGHT);
            assert!((drawing.width - width).abs() < 0.02, "{tool}: {} {width}", drawing.width);
        }
    }

    #[test]
    fn a_short_address_leaves_out_only_the_name_of_the_site() {
        let long = compose("hazylua://", "rewind", &tokens::LIGHT);
        let short = compose("://", "rewind", &tokens::LIGHT);
        assert_eq!(short.shapes.len(), long.shapes.len() - "hazylua".len());
        assert_eq!(short.shapes[0].x, 0.0);
    }

    #[test]
    fn draws_filled_shapes_and_leaves_their_holes_empty() {
        let colors = tokens::LIGHT;
        let o = drawing::GLYPHS.iter().find(|glyph| glyph.letter == 'o').unwrap();
        let shapes = vec![Shape { x: 0.0, contours: o.contours, color: colors.text }];
        let image = rasterize(&Drawing { shapes, caret: 0.0, width: o.advance }, 1.0);
        let middle = (-drawing::TOP) as usize - 25;
        assert_eq!(image[(o.advance as usize / 2, middle)], Color32::TRANSPARENT);
        assert_eq!(image[(8, middle)], colors.text);
        assert_eq!(image[(0, 0)], Color32::TRANSPARENT);
    }
}
