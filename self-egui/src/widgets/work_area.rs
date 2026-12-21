use egui::{Color32, CornerRadius, Painter, Rect, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::{theme, tokens};

const GAP: f32 = 8.0;

/// Where something will be, with a sentence that says what it's waiting for.
pub fn work_area(ui: &Ui, rect: Rect, message: &str) {
    let colors = theme::colors(ui);
    let painter = ui.painter();
    let corner = CornerRadius::same(tokens::COMPACT.size_radius_card as u8);
    let hairline = Stroke::new(1.0, colors.border);
    painter.rect(rect, corner, colors.bg, hairline, StrokeKind::Inside);
    hatch(painter, rect.shrink(1.0), theme::mix(colors.bg, colors.text, 0.12));

    let font = theme::sans(tokens::SIZE_TYPE_BODY);
    let width = (rect.width() - 56.0).clamp(0.0, 260.0);
    let text = painter.layout(message.to_owned(), font, colors.text, width);
    let frame = Rect::from_center_size(rect.center(), text.size() + vec2(24.0, 16.0));
    painter.rect(frame, corner, colors.surface, hairline, StrokeKind::Inside);
    painter.galley(frame.min + vec2(12.0, 8.0), text, colors.text);
}

/// Thin diagonal lines across `rect`.
pub fn hatch(painter: &Painter, rect: Rect, color: Color32) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let visible = painter.clip_rect();
    // On a grid that belongs to the screen, so a hatch that moves or grows
    // doesn't crawl.
    let step = GAP * std::f32::consts::SQRT_2;
    let first = ((visible.left() + visible.top()) / step).floor() as i32;
    let last = ((visible.right() + visible.bottom()) / step).ceil() as i32;
    painter.extend((first..=last).map(|line| {
        let sum = line as f32 * step;
        let points = [
            pos2(sum - visible.top(), visible.top()),
            pos2(sum - visible.bottom(), visible.bottom()),
        ];
        Shape::line_segment(points, Stroke::new(1.0, color))
    }));
}
