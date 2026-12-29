use egui::{Align2, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, vec2};

use super::work_area::hatch_every;
use crate::{theme, tokens};

const HEIGHT: f32 = 16.0;
const GAP: f32 = 12.0;
const HATCH_GAP: f32 = 4.0;

pub fn progress(ui: &mut Ui, value: f32, detail: &str) -> Response {
    let value = value.clamp(0.0, 1.0);
    let colors = theme::colors(ui);
    let shown = format!("{:.0}%", value * 100.0);
    let font = theme::medium(tokens::SIZE_TYPE_HEADLINE);
    let number = ui.painter().layout_no_wrap(shown.clone(), font, colors.text);
    let size = vec2(ui.available_width(), number.size().y + GAP + HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::ProgressIndicator, true, detail);
        info.current_text_value = Some(shown.clone());
        info
    });

    let painter = ui.painter();
    let number_row = number.rows.first().map(|row| row.glyphs.first().map_or(0.0, |g| g.pos.y));
    let baseline = rect.top() + number_row.unwrap_or_default();
    painter.galley(rect.min, number, colors.text);
    let small = theme::sans(tokens::SIZE_TYPE_BODY);
    let detail = painter.layout_no_wrap(detail.to_owned(), small, colors.text_muted);
    let detail_row =
        detail.rows.first().and_then(|row| row.glyphs.first()).map_or(0.0, |g| g.pos.y);
    let at = egui::pos2(rect.right() - detail.size().x, baseline - detail_row);
    painter.galley(at, detail, colors.text_muted);

    let bar = Align2::LEFT_BOTTOM.align_size_within_rect(vec2(rect.width(), HEIGHT), rect);
    let radius = tokens::SIZE_RADIUS_CTL;
    painter.rect_filled(bar, radius, colors.surface_2);
    let fill = Rect::from_min_size(bar.min, vec2(bar.width() * value, HEIGHT));
    let inside = painter.with_clip_rect(fill.intersect(painter.clip_rect()));
    inside.rect_filled(bar, radius, colors.accent_fill);
    let shade = theme::mix(colors.accent_fill, colors.surface, 0.16);
    hatch_every(HATCH_GAP, &inside, fill.shrink2(vec2(1.0, 1.0)), shade);
    painter.rect_stroke(bar, radius, Stroke::new(1.0, colors.border), StrokeKind::Inside);
    response
}
