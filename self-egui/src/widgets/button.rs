use egui::{
    Color32, CursorIcon, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, Widget, WidgetInfo,
    vec2,
};

use super::Icon;
use crate::{theme, tokens};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

pub struct Button<'a> {
    label: &'a str,
    variant: Variant,
    selected: bool,
    icon: Option<Icon>,
}

impl<'a> Button<'a> {
    pub fn new(variant: Variant, label: &'a str) -> Self {
        Self { label, variant, selected: false, icon: None }
    }

    pub fn icon(icon: Icon, label: &'a str) -> Self {
        Self { icon: Some(icon), ..Self::new(Variant::Ghost, label) }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

impl Widget for Button<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let colors = theme::colors(ui);
        let font = match self.variant {
            Variant::Primary | Variant::Danger => theme::sans(tokens::SIZE_TYPE_BODY),
            Variant::Secondary | Variant::Ghost => theme::medium(tokens::SIZE_TYPE_BODY),
        };
        let label = ui.painter().layout_no_wrap(self.label.to_owned(), font, Color32::PLACEHOLDER);
        let width = match self.icon {
            Some(_) => tokens::SIZE_CONTROL_H,
            None => label.size().x + 24.0,
        };
        let size = vec2(width, tokens::SIZE_CONTROL_H);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(Role::Button, ui.is_enabled(), self.selected, self.label)
        });

        super::reveal(&response);
        let hovered = response.hovered();
        let (fill, border, text) = match self.variant {
            Variant::Primary => {
                let fill = if hovered { colors.accent_fill_hover } else { colors.accent_fill };
                (fill, Color32::TRANSPARENT, colors.accent_contrast)
            }
            Variant::Secondary => {
                let strong = hovered || response.has_focus();
                let border = if strong { colors.border_strong } else { colors.border };
                (colors.surface, border, colors.text)
            }
            Variant::Danger => {
                let hover = theme::mix(colors.danger, colors.text, 0.12);
                let fill = if hovered { hover } else { colors.danger };
                (fill, Color32::TRANSPARENT, colors.surface)
            }
            Variant::Ghost => {
                let fill = if hovered { colors.surface_2 } else { Color32::TRANSPARENT };
                let quiet = self.icon.is_some() && !hovered;
                let text = if quiet { colors.text_muted } else { colors.text };
                (fill, Color32::TRANSPARENT, text)
            }
        };
        let border = if self.selected { colors.accent } else { border };
        let painter = ui.painter();
        let stroke = Stroke::new(1.0, border);
        painter.rect(rect, tokens::SIZE_RADIUS_CTL, fill, stroke, StrokeKind::Inside);
        if response.has_focus() {
            let ring = Stroke::new(2.0, colors.accent);
            painter.rect_stroke(
                rect.expand(2.0),
                tokens::SIZE_RADIUS_CTL,
                ring,
                StrokeKind::Outside,
            );
        }
        if let Some(icon) = self.icon {
            icon.paint(painter, Rect::from_center_size(rect.center(), Icon::SIZE), text);
        } else {
            painter.galley(rect.center() - label.size() / 2.0, label, text);
        }
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
}
