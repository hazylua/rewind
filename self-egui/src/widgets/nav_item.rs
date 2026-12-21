use egui::{
    Color32, CursorIcon, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, Widget, WidgetInfo,
    pos2, vec2,
};

use crate::{theme, tokens};

const PADDING_BLOCK: f32 = 6.0;
const PADDING_START: f32 = 8.0;
const PADDING_END: f32 = 12.0;
const GAP: f32 = 2.0;

/// One item of a side list, as wide as the list: a name and a line about it.
pub struct NavItem<'a> {
    name: &'a str,
    meta: Option<&'a str>,
    selected: bool,
}

impl<'a> NavItem<'a> {
    pub fn new(name: &'a str) -> Self {
        Self { name, meta: None, selected: false }
    }

    pub fn meta(mut self, meta: &'a str) -> Self {
        self.meta = Some(meta);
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
        let start = tokens::SIZE_RAIL + PADDING_START;
        let width = ui.available_width();
        let line = |text: &str, size: f32, color: Color32| {
            let wrap = (width - start - PADDING_END).max(0.0);
            ui.painter().layout(text.to_owned(), theme::sans(size), color, wrap)
        };
        let name = line(self.name, tokens::SIZE_TYPE_BODY, colors.text);
        let meta = self.meta.map(|meta| line(meta, tokens::SIZE_TYPE_META, colors.text_muted));
        let below = meta.as_ref().map_or(0.0, |meta| GAP + meta.size().y);
        let height = 2.0 * PADDING_BLOCK + name.size().y + below;

        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(Role::Button, ui.is_enabled(), self.selected, self.name)
        });
        super::reveal(&response);
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let painter = ui.painter();
        if self.selected || response.hovered() {
            painter.rect_filled(rect, tokens::SIZE_RADIUS_CTL, colors.surface_2);
        }
        if self.selected {
            let end = pos2(rect.left() + tokens::SIZE_RAIL, rect.bottom());
            painter.rect_filled(
                Rect::from_min_max(rect.min, end),
                tokens::SIZE_RADIUS_CTL,
                colors.accent,
            );
        }
        if response.has_focus() {
            // Inside, since a list that scrolls would cut it off.
            let ring = Stroke::new(2.0, colors.accent);
            painter.rect_stroke(rect, tokens::SIZE_RADIUS_CTL, ring, StrokeKind::Inside);
        }
        let position = rect.min + vec2(start, PADDING_BLOCK);
        let meta_position = position + vec2(0.0, name.size().y + GAP);
        painter.galley(position, name, colors.text);
        if let Some(meta) = meta {
            painter.galley(meta_position, meta, colors.text_muted);
        }
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
}
