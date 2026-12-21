use egui::{Align2, Area, Frame, Id, Margin, Modal, Order, Panel, Stroke, Ui, UiKind, vec2};

use super::{Button, Variant};
use crate::{theme, tokens};

const WIDTH: f32 = 184.0;
/// Narrower windows have no room for a sidebar.
const WINDOW_CUT: f32 = 1024.0;

/// Whether the window is wide enough for a sidebar beside the content.
pub fn has_sidebar(ui: &Ui) -> bool {
    ui.ctx().content_rect().width() >= WINDOW_CUT
}

/// The app's places, beside the content. In a narrow window it's a drawer that lies
/// over the content while `open`, and needs a button that opens it.
pub fn sidebar(ui: &mut Ui, open: &mut bool, content: impl FnOnce(&mut Ui)) {
    let colors = theme::colors(ui);
    let frame = Frame::new().fill(colors.room).inner_margin(Margin::same(8));
    if has_sidebar(ui) {
        *open = false;
        let panel = Panel::left("self-sidebar").resizable(false).exact_size(WIDTH);
        panel.frame(frame).show(ui, |ui| list(ui, content));
        return;
    }
    if !*open {
        return;
    }
    let id = Id::unique("self-sidebar-drawer");
    let height = ui.ctx().content_rect().height() - f32::from(frame.inner_margin.top) * 2.0;
    let area = Area::new(id)
        .kind(UiKind::Modal)
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_TOP, vec2(0.0, 0.0));
    let drawer = Modal::new(id)
        .area(area)
        .frame(frame.stroke(Stroke::new(1.0, colors.border)))
        .show(ui.ctx(), |ui| {
            ui.set_width(WIDTH);
            ui.set_min_height(height);
            let close = ui.add(Button::new(Variant::Ghost, "Close")).clicked();
            list(ui, content);
            close
        });
    if drawer.inner || drawer.should_close() {
        *open = false;
    }
}

fn list(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().item_spacing.y = tokens::SIZE_SPACE / 2.0;
    content(ui);
}
