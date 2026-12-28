use egui::{Align, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui, vec2};

use super::{Button, Icon, Tone};
use crate::{theme, tokens};

const GAP: f32 = 12.0;

pub fn notice(ui: &mut Ui, tone: Tone, message: &str) -> bool {
    let colors = theme::colors(ui);
    let (fill, icon, mark) = match tone {
        Tone::Neutral => (colors.surface_2, Icon::Info, colors.text_muted),
        _ => (theme::mix(colors.surface, tone.mark(colors), 0.12), tone.icon(), tone.mark(colors)),
    };
    let border = if tone == Tone::Danger { colors.danger } else { fill };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(tokens::COMPACT.size_radius_card)
        .inner_margin(Margin { left: 16, right: 8, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let taken = Icon::SIZE.x + 2.0 * GAP + tokens::SIZE_CONTROL_H;
            let width = (ui.available_width() - taken).max(0.0);
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                let first_line = vec2(Icon::SIZE.x, tokens::SIZE_CONTROL_H);
                let (rect, _) = ui.allocate_exact_size(first_line, Sense::hover());
                icon.paint(ui.painter(), Rect::from_center_size(rect.center(), Icon::SIZE), mark);
                let layout = Layout::top_down(Align::Min);
                ui.allocate_ui_with_layout(vec2(width, 0.0), layout, |ui| {
                    ui.set_width(width);
                    let text = RichText::new(message).size(tokens::SIZE_TYPE_SMALL);
                    let line = ui
                        .fonts_mut(|fonts| fonts.row_height(&theme::sans(tokens::SIZE_TYPE_SMALL)));
                    ui.add_space(((tokens::SIZE_CONTROL_H - line) / 2.0).floor());
                    ui.label(text);
                });
                ui.add(Button::icon(Icon::Close, theme::labels(ui).close)).clicked()
            })
            .inner
        })
        .inner
}
