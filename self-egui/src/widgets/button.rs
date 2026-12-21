use egui::{
    Color32, CursorIcon, Response, Role, Sense, Stroke, StrokeKind, Ui, Widget, WidgetInfo, vec2,
};

use crate::{theme, tokens};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// The main action of a region: one at most.
    Primary,
    Secondary,
    /// Destroys something, after a confirmation.
    Danger,
    /// A quiet action in a band.
    Ghost,
}

/// Acts on something. Its size follows its label.
pub struct Button<'a> {
    label: &'a str,
    variant: Variant,
    selected: bool,
}

impl<'a> Button<'a> {
    pub fn new(variant: Variant, label: &'a str) -> Self {
        Self { label, variant, selected: false }
    }

    /// Marks a button that stands for something that is on.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

impl Widget for Button<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let colors = theme::colors(ui);
        let font = theme::sans(tokens::SIZE_TYPE_BODY);
        let label = ui.painter().layout_no_wrap(self.label.to_owned(), font, Color32::PLACEHOLDER);
        let size = vec2(label.size().x + 24.0, tokens::SIZE_CONTROL_H);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(Role::Button, ui.is_enabled(), self.selected, self.label)
        });

        super::reveal(&response);
        let hovered = response.hovered();
        let (fill, border, text) = match self.variant {
            Variant::Primary => {
                let fill = if hovered { colors.accent_hover } else { colors.accent };
                (fill, Color32::TRANSPARENT, colors.accent_contrast)
            }
            Variant::Secondary => {
                let strong = hovered || response.has_focus();
                let border = if strong { colors.border_strong } else { colors.border };
                (colors.surface_2, border, colors.text)
            }
            Variant::Danger => {
                let hover = theme::mix(colors.danger, colors.text, 0.12);
                let fill = if hovered { hover } else { colors.danger };
                (fill, Color32::TRANSPARENT, colors.surface)
            }
            Variant::Ghost => {
                let fill = if hovered { colors.surface_2 } else { Color32::TRANSPARENT };
                (fill, Color32::TRANSPARENT, colors.text)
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
        let position = rect.center() - label.size() / 2.0;
        painter.galley(position, label, text);
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
}
